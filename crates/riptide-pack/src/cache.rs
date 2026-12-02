//! In-memory storage for translated blobs, keyed by source content.

use std::collections::{BTreeMap, btree_map::Entry};

/// A source blob's BLAKE3 hash in the pack's 32-byte hash format.
pub type SourceHash = [u8; 32];

/// Hash the source bytes with the same algorithm used for pack blobs.
pub fn source_hash(source: &[u8]) -> SourceHash {
    *blake3::hash(source).as_bytes()
}

/// No translation is stored for the requested source hash.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
#[error("no cached translation for source {}", blake3::Hash::from_bytes(*source_hash).to_hex())]
pub struct CacheMiss {
    pub source_hash: SourceHash,
}

/// Why a translation could not be stored.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CachePutError {
    #[error("translated blob is empty")]
    EmptyBlob,
    #[error("a different translation is already stored for source {}", blake3::Hash::from_bytes(*source_hash).to_hex())]
    Conflict { source_hash: SourceHash },
}

/// Counts for operations on a translation cache.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CacheCounters {
    /// Lookups that returned a blob.
    pub hits: u64,
    /// Lookups that found no blob.
    pub misses: u64,
    /// Calls to `put`, including identical repeats and rejected inputs.
    pub puts: u64,
    /// Total length of the translated blobs supplied to `put`.
    pub bytes_translated: u64,
    /// Total bytes added to the cache. Repeats and rejected inputs add zero.
    pub bytes_stored: u64,
}

/// Stores translated blobs without inspecting or compiling them.
#[derive(Debug, Default)]
pub struct TranslationCache {
    entries: BTreeMap<SourceHash, Vec<u8>>,
    counters: CacheCounters,
}

impl TranslationCache {
    /// Return the counters for this cache.
    pub fn counters(&self) -> &CacheCounters {
        &self.counters
    }

    /// Return the cached translation, if present, and count the lookup.
    pub fn get(&mut self, source_hash: &SourceHash) -> Option<&[u8]> {
        let blob = self.entries.get(source_hash);
        if blob.is_some() {
            self.counters.hits = self.counters.hits.saturating_add(1);
        } else {
            self.counters.misses = self.counters.misses.saturating_add(1);
        }
        blob.map(Vec::as_slice)
    }

    /// Like [`Self::get`], but report the requested hash on a miss.
    pub fn lookup(&mut self, source_hash: &SourceHash) -> Result<&[u8], CacheMiss> {
        self.get(source_hash).ok_or(CacheMiss {
            source_hash: *source_hash,
        })
    }

    /// Store a translated blob for this hash without replacing an existing blob.
    ///
    /// An identical repeat succeeds without changing the stored blob.
    pub fn put(
        &mut self,
        source_hash: SourceHash,
        translated: Vec<u8>,
    ) -> Result<(), CachePutError> {
        let len = translated.len() as u64;
        self.counters.puts = self.counters.puts.saturating_add(1);
        self.counters.bytes_translated = self.counters.bytes_translated.saturating_add(len);
        if translated.is_empty() {
            return Err(CachePutError::EmptyBlob);
        }
        match self.entries.entry(source_hash) {
            Entry::Vacant(entry) => {
                entry.insert(translated);
                self.counters.bytes_stored = self.counters.bytes_stored.saturating_add(len);
            }
            Entry::Occupied(entry) if entry.get() == &translated => {}
            Entry::Occupied(_) => return Err(CachePutError::Conflict { source_hash }),
        }
        Ok(())
    }
}
