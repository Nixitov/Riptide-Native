//! Offline storage for opaque shader and pipeline blobs. This crate does not
//! compile shaders or provide fallback blobs.
//!
//! # `.hsh` version 1
//!
//! All integers are unsigned and little-endian. There is no padding.
//!
//! | File offset | Size | Header field |
//! | --- | --- | --- |
//! | 0 | 4 | Magic: ASCII `HSH` followed by a zero byte |
//! | 4 | 4 | Version (`1`) |
//! | 8 | 4 | Directory entry count |
//! | 12 | 32 | Root hash |
//! | 44 | 81 × entry count | Directory, sorted by key hash in byte order |
//! | After directory | Variable | Blobs in directory order, without gaps |
//!
//! | Entry offset | Size | Directory field |
//! | --- | --- | --- |
//! | 0 | 32 | Pipeline key hash |
//! | 32 | 1 | Stage: `0` VS, `1` PS, `2` CS, `3` GS, `4` HS, `5` DS, `6` MS, `7` AS |
//! | 33 | 8 | Absolute blob offset |
//! | 41 | 8 | Blob length in bytes |
//! | 49 | 32 | BLAKE3 hash of the blob bytes |
//!
//! Key hashes must be unique. An empty pack or a zero-length blob is valid.
//! The root is the BLAKE3 hash of the complete directory bytes. The blob hashes
//! make the root depend on blob content as well as pipeline keys. The reader
//! verifies both the root hash and the blob hashes before any lookup.
//!
//! The key hash is BLAKE3 over the ASCII bytes `riptide-pack-key`, the format
//! version as a `u32`, then the stage byte, source bytes, and flags bytes in
//! that order. Each of those three fields starts with its byte length as a
//! `u64`. If flags contain a pipeline descriptor, defines, or a build version,
//! the caller must supply their canonical encoding.

pub mod cache;
pub mod census;
pub mod report;
pub use cache::TranslationCache;
pub use census::{Census, CensusError};

use std::{
    cmp::Ordering,
    collections::{BTreeMap, btree_map::Entry as BTreeEntry},
    ops::Range,
};

const MAGIC: &[u8; 4] = b"HSH\0";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 44;
const ENTRY_LEN: usize = 81;

/// The shader stage used to derive a pipeline key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Stage {
    Vs = 0,
    Ps = 1,
    Cs = 2,
    Gs = 3,
    Hs = 4,
    Ds = 5,
    Ms = 6,
    As = 7,
}

impl Stage {
    /// All stages, in wire order.
    pub const ALL: [Self; 8] = [
        Self::Vs,
        Self::Ps,
        Self::Cs,
        Self::Gs,
        Self::Hs,
        Self::Ds,
        Self::Ms,
        Self::As,
    ];

    /// Stable short name used by the manifest and lookup CLI.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Vs => "VS",
            Self::Ps => "PS",
            Self::Cs => "CS",
            Self::Gs => "GS",
            Self::Hs => "HS",
            Self::Ds => "DS",
            Self::Ms => "MS",
            Self::As => "AS",
        }
    }

    fn from_wire(value: u8) -> Option<Self> {
        Self::ALL.get(usize::from(value)).copied()
    }

    /// Parse the manifest/CLI short name, case-insensitively.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|stage| stage.name().eq_ignore_ascii_case(name))
    }
}

/// A pipeline's content hash and stage. Keep the stage to report misses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PipelineKey {
    pub hash: [u8; 32],
    pub stage: Stage,
}

impl PipelineKey {
    /// Derive the key from source bytes and caller-canonical flags.
    pub fn derive(stage: Stage, source: &[u8], flags: &[u8]) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"riptide-pack-key");
        hasher.update(&VERSION.to_le_bytes());
        for field in [&[stage as u8][..], source, flags] {
            hasher.update(&(field.len() as u64).to_le_bytes());
            hasher.update(field);
        }
        Self {
            hash: *hasher.finalize().as_bytes(),
            stage,
        }
    }
}

/// Why a pack could not be built or parsed.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum PackError {
    #[error("invalid pack magic")]
    BadMagic,
    #[error("unsupported pack version {0}")]
    UnsupportedVersion(u32),
    #[error("truncated pack header or directory")]
    Truncated,
    #[error("duplicate pipeline key")]
    DuplicateKey,
    #[error("pipeline keys are not in ascending order")]
    UnsortedKeys,
    #[error("invalid stage {0}")]
    InvalidStage(u8),
    #[error("blob at entry {0} is outside the payload")]
    BlobOutOfRange(usize),
    #[error("blob at entry {0} overlaps a previous blob")]
    OverlappingBlobs(usize),
    #[error("blobs do not fill the payload in directory order")]
    NonContiguousBlobs,
    #[error("root hash does not match the directory")]
    RootHashMismatch,
    #[error("blob hash does not match the bytes at entry {0}")]
    BlobHashMismatch(usize),
    #[error("pack size or entry count exceeds supported limits")]
    TooLarge,
}

/// A lookup that did not find the requested pipeline.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
#[error("pipeline {} ({stage:?}) is not in the pack", blake3::Hash::from_bytes(*key).to_hex())]
pub struct PackMiss {
    pub key: [u8; 32],
    pub stage: Stage,
}

/// One directory entry, without copying its blob.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub key: PipelineKey,
    pub blob_range: Range<usize>,
    pub blob_hash: [u8; 32],
}

/// Why a runtime lookup could not return a blob.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum PackLookupError {
    #[error("pack has not been built")]
    NotBuilt,
    #[error(transparent)]
    Miss(#[from] PackMiss),
    #[error("blob hash does not match the bytes at entry {entry}")]
    BlobHashMismatch { entry: usize },
    #[error("root hash does not match the directory")]
    RootHashMismatch,
}

/// A pipeline entry in the build manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PipelineHash {
    pub key: PipelineKey,
    pub blob_len: u64,
    pub blob_hash: [u8; 32],
}

/// The number of available blobs and lookup results for one stage.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StageCoverage {
    pub entries: u32,
    pub hits: u64,
    pub misses: u64,
}

/// The coverage counts for every stage, including stages with no entries.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Coverage {
    stages: [StageCoverage; Stage::ALL.len()],
}

impl Coverage {
    /// Return the counts for a stage.
    pub fn get(&self, stage: Stage) -> &StageCoverage {
        &self.stages[stage as usize]
    }
}

/// The pack's content identity and the pipeline hashes in directory order.
#[derive(Debug, Eq, PartialEq)]
pub struct Manifest {
    pub root_hash: [u8; 32],
    pub pipelines: Vec<PipelineHash>,
    /// Initial coverage. The build does not perform any lookups.
    pub coverage: Coverage,
}

/// Collects pipeline inputs and builds a pack in key order.
#[derive(Default)]
pub struct PackBuilder {
    entries: BTreeMap<[u8; 32], (Stage, Vec<u8>)>,
}

impl PackBuilder {
    /// Add a compiled blob and return its input key. Reject duplicate keys.
    pub fn add(
        &mut self,
        stage: Stage,
        source: &[u8],
        flags: &[u8],
        blob: Vec<u8>,
    ) -> Result<PipelineKey, PackError> {
        let key = PipelineKey::derive(stage, source, flags);
        match self.entries.entry(key.hash) {
            BTreeEntry::Vacant(entry) => {
                entry.insert((stage, blob));
                Ok(key)
            }
            BTreeEntry::Occupied(_) => Err(PackError::DuplicateKey),
        }
    }

    /// Insert an already-compiled blob by its key. Used to merge packs: the
    /// source bytes and flags of an entry are not kept in a pack, but its key
    /// and blob are enough to carry it forward.
    pub fn insert(&mut self, key: [u8; 32], stage: Stage, blob: Vec<u8>) -> Result<(), PackError> {
        match self.entries.entry(key) {
            BTreeEntry::Vacant(entry) => {
                entry.insert((stage, blob));
                Ok(())
            }
            BTreeEntry::Occupied(_) => Err(PackError::DuplicateKey),
        }
    }

    /// Return the serialized pack and its manifest.
    pub fn build(self) -> Result<(Vec<u8>, Manifest), PackError> {
        let count = u32::try_from(self.entries.len()).map_err(|_| PackError::TooLarge)?;
        let directory_end = directory_end(self.entries.len()).ok_or(PackError::TooLarge)?;
        let total_len = self
            .entries
            .values()
            .try_fold(directory_end, |len, (_, blob)| {
                len.checked_add(blob.len()).ok_or(PackError::TooLarge)
            })?;
        let mut offset = directory_end;
        let mut bytes = Vec::new();
        let mut pipelines = Vec::new();
        let mut coverage = Coverage::default();
        bytes
            .try_reserve_exact(total_len)
            .map_err(|_| PackError::TooLarge)?;
        pipelines
            .try_reserve_exact(self.entries.len())
            .map_err(|_| PackError::TooLarge)?;
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.resize(HEADER_LEN, 0);
        for (&hash, (stage, blob)) in &self.entries {
            let blob_hash = *blake3::hash(blob).as_bytes();
            bytes.extend_from_slice(&hash);
            bytes.push(*stage as u8);
            bytes.extend_from_slice(&(offset as u64).to_le_bytes());
            bytes.extend_from_slice(&(blob.len() as u64).to_le_bytes());
            bytes.extend_from_slice(&blob_hash);
            offset += blob.len();
            coverage.stages[*stage as usize].entries += 1;
            pipelines.push(PipelineHash {
                key: PipelineKey {
                    hash,
                    stage: *stage,
                },
                blob_len: blob.len() as u64,
                blob_hash,
            });
        }
        let root_hash = *blake3::hash(&bytes[HEADER_LEN..]).as_bytes();
        bytes[12..HEADER_LEN].copy_from_slice(&root_hash);
        for (_, blob) in self.entries.into_values() {
            bytes.extend_from_slice(&blob);
        }
        Ok((
            bytes,
            Manifest {
                root_hash,
                pipelines,
                coverage,
            },
        ))
    }
}

fn directory_end(count: usize) -> Option<usize> {
    count.checked_mul(ENTRY_LEN)?.checked_add(HEADER_LEN)
}

fn blob_range(entry: &[u8; ENTRY_LEN]) -> Option<Range<usize>> {
    let start = u64::from_le_bytes(entry[33..41].try_into().expect("fixed offset width"));
    let len = u64::from_le_bytes(entry[41..49].try_into().expect("fixed length width"));
    Some(usize::try_from(start).ok()?..usize::try_from(start.checked_add(len)?).ok()?)
}

/// A reader that borrows the pack bytes.
#[derive(Debug)]
pub struct Pack<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
    coverage: Coverage,
    blob_checks: Vec<Option<bool>>,
    blob_hashes: u64,
}

impl<'a> Pack<'a> {
    /// Validate the header, directory, and blobs before allowing lookups.
    ///
    /// A short header or directory is truncated. A blob is out of range if
    /// its declared range extends outside the payload, including if the input
    /// ends before the declared end of the blob.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, PackError> {
        let parsed = parse_structure(bytes, true)?;
        let blob_checks = vec![Some(true); parsed.entries.len()];
        Ok(Self {
            bytes,
            entries: parsed.entries,
            coverage: parsed.coverage,
            blob_checks,
            blob_hashes: 0,
        })
    }

    /// Return the pack's content hash.
    pub fn root_hash(&self) -> [u8; 32] {
        self.bytes[12..HEADER_LEN]
            .try_into()
            .expect("fixed root width")
    }

    /// Return the entry and lookup counts since this pack was loaded.
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    /// Return how many blob hashes this reader has actually computed.
    pub fn blob_hashes(&self) -> u64 {
        self.blob_hashes
    }

    /// Yield every directory entry without copying its blob.
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        self.entries.iter().cloned()
    }

    /// Return the blob for the key, verifying its hash on first use.
    pub fn lookup(&mut self, key: &PipelineKey) -> Result<&'a [u8], PackLookupError> {
        let Some(index) = entry_index(&self.entries, key) else {
            self.record_miss(key);
            return Err(PackLookupError::Miss(PackMiss {
                key: key.hash,
                stage: key.stage,
            }));
        };
        verify_blob(
            self.bytes,
            &self.entries[index],
            index,
            &mut self.blob_checks,
            &mut self.blob_hashes,
        )?;
        self.coverage.stages[key.stage as usize].hits = self.coverage.stages[key.stage as usize]
            .hits
            .saturating_add(1);
        Ok(&self.bytes[self.entries[index].blob_range.clone()])
    }

    /// Return the blob for the key. A missing key never triggers a fallback.
    pub fn resolve(&mut self, key: PipelineKey) -> Result<&'a [u8], PackMiss> {
        let Some(index) = entry_index(&self.entries, &key) else {
            self.record_miss(&key);
            return Err(PackMiss {
                key: key.hash,
                stage: key.stage,
            });
        };
        self.coverage.stages[key.stage as usize].hits = self.coverage.stages[key.stage as usize]
            .hits
            .saturating_add(1);
        Ok(&self.bytes[self.entries[index].blob_range.clone()])
    }

    fn record_miss(&mut self, key: &PipelineKey) {
        let row = &mut self.coverage.stages[key.stage as usize];
        row.misses = row.misses.saturating_add(1);
    }
}

/// A runtime reader that owns the pack bytes and verifies blobs lazily.
#[derive(Debug)]
pub struct PackReader {
    bytes: Vec<u8>,
    entries: Vec<Entry>,
    coverage: Coverage,
    blob_checks: Vec<Option<bool>>,
    blob_hashes: u64,
}

impl PackReader {
    /// Open a pack, validating its structure and root but not every blob.
    pub fn open(bytes: Vec<u8>) -> Result<Self, PackError> {
        let parsed = parse_structure(&bytes, false)?;
        let blob_checks = vec![None; parsed.entries.len()];
        Ok(Self {
            bytes,
            entries: parsed.entries,
            coverage: parsed.coverage,
            blob_checks,
            blob_hashes: 0,
        })
    }

    /// Return the pack's content hash.
    pub fn root_hash(&self) -> [u8; 32] {
        self.bytes[12..HEADER_LEN]
            .try_into()
            .expect("fixed root width")
    }

    /// Return the entry and lookup counts since this reader was opened.
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    /// Return how many blob hashes this reader has actually computed.
    pub fn blob_hashes(&self) -> u64 {
        self.blob_hashes
    }

    /// Yield every directory entry without copying its blob.
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        self.entries.iter().cloned()
    }

    /// Return the blob for the key, verifying its hash on first use.
    pub fn lookup(&mut self, key: &PipelineKey) -> Result<&[u8], PackLookupError> {
        let Some(index) = entry_index(&self.entries, key) else {
            let row = &mut self.coverage.stages[key.stage as usize];
            row.misses = row.misses.saturating_add(1);
            return Err(PackLookupError::Miss(PackMiss {
                key: key.hash,
                stage: key.stage,
            }));
        };
        verify_blob(
            &self.bytes,
            &self.entries[index],
            index,
            &mut self.blob_checks,
            &mut self.blob_hashes,
        )?;
        let row = &mut self.coverage.stages[key.stage as usize];
        row.hits = row.hits.saturating_add(1);
        Ok(&self.bytes[self.entries[index].blob_range.clone()])
    }
}

#[derive(Debug)]
struct ParsedPack {
    entries: Vec<Entry>,
    coverage: Coverage,
}

fn parse_structure(bytes: &[u8], verify_blobs: bool) -> Result<ParsedPack, PackError> {
    let header = bytes
        .first_chunk::<HEADER_LEN>()
        .ok_or(PackError::Truncated)?;
    if &header[..4] != MAGIC {
        return Err(PackError::BadMagic);
    }
    let version = u32::from_le_bytes(header[4..8].try_into().expect("fixed version width"));
    if version != VERSION {
        return Err(PackError::UnsupportedVersion(version));
    }
    let count = u32::from_le_bytes(header[8..12].try_into().expect("fixed count width"));
    let count = usize::try_from(count).map_err(|_| PackError::Truncated)?;
    let end = directory_end(count).ok_or(PackError::Truncated)?;
    let directory = bytes.get(HEADER_LEN..end).ok_or(PackError::Truncated)?;
    let (raw_entries, _) = directory.as_chunks::<ENTRY_LEN>();
    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut coverage = Coverage::default();
    let mut previous_key: Option<[u8; 32]> = None;
    let mut next_offset = end;
    for (index, entry) in raw_entries.iter().enumerate() {
        let key: [u8; 32] = entry[..32].try_into().expect("fixed key width");
        if let Some(previous) = previous_key {
            match previous.cmp(&key) {
                Ordering::Equal => return Err(PackError::DuplicateKey),
                Ordering::Greater => return Err(PackError::UnsortedKeys),
                Ordering::Less => {}
            }
        }
        previous_key = Some(key);
        let stage = Stage::from_wire(entry[32]).ok_or(PackError::InvalidStage(entry[32]))?;
        coverage.stages[stage as usize].entries += 1;
        let range = blob_range(entry).ok_or(PackError::BlobOutOfRange(index))?;
        if range.start < end || range.end > bytes.len() {
            return Err(PackError::BlobOutOfRange(index));
        }
        match range.start.cmp(&next_offset) {
            Ordering::Less => return Err(PackError::OverlappingBlobs(index)),
            Ordering::Greater => return Err(PackError::NonContiguousBlobs),
            Ordering::Equal => next_offset = range.end,
        }
        entries.push(Entry {
            key: PipelineKey { hash: key, stage },
            blob_range: range,
            blob_hash: entry[49..81].try_into().expect("fixed blob hash width"),
        });
    }
    if next_offset != bytes.len() {
        return Err(PackError::NonContiguousBlobs);
    }
    if blake3::hash(directory).as_bytes() != &header[12..HEADER_LEN] {
        return Err(PackError::RootHashMismatch);
    }
    if verify_blobs {
        for (index, entry) in entries.iter().enumerate() {
            if blake3::hash(&bytes[entry.blob_range.clone()]).as_bytes() != &entry.blob_hash {
                return Err(PackError::BlobHashMismatch(index));
            }
        }
    }
    Ok(ParsedPack { entries, coverage })
}

fn entry_index(entries: &[Entry], key: &PipelineKey) -> Option<usize> {
    entries
        .binary_search_by(|entry| entry.key.hash.cmp(&key.hash))
        .ok()
        .filter(|&index| entries[index].key.stage == key.stage)
}

fn verify_blob(
    bytes: &[u8],
    entry: &Entry,
    index: usize,
    blob_checks: &mut [Option<bool>],
    blob_hashes: &mut u64,
) -> Result<(), PackLookupError> {
    let matches = *blob_checks[index].get_or_insert_with(|| {
        let hash = blake3::hash(&bytes[entry.blob_range.clone()]);
        *blob_hashes += 1;
        hash.as_bytes() == &entry.blob_hash
    });
    if matches {
        Ok(())
    } else {
        Err(PackLookupError::BlobHashMismatch { entry: index })
    }
}
