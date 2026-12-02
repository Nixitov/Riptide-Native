//! Build and check an offline pack without translating any shaders.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    Census, Coverage, Pack, PackBuilder, PackError, PipelineKey, Stage,
    census::{CensusNote, PipelineKind, StageInput, stage_name},
};

/// A non-fatal reason why a declared stage is not in the pack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissReason {
    BlobMissing,
    EmptyBlob,
    UnsupportedStage,
}

/// A stage named in a pipeline miss.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StageMiss {
    pub stage: Stage,
    pub reason: MissReason,
}

/// A pipeline hits only if every declared stage is in the pack.
#[derive(Debug, Eq, PartialEq)]
pub enum PipelineOutcome {
    Hit,
    Miss { reasons: Vec<StageMiss> },
}

/// A census pipeline's keys and build result.
#[derive(Debug, Eq, PartialEq)]
pub struct PipelineReport {
    pub id: String,
    pub kind: PipelineKind,
    pub keys: Vec<PipelineKey>,
    pub outcome: PipelineOutcome,
}

/// Results of writing and loading the pack.
#[derive(Debug)]
pub struct BuildReport {
    pub root_hash: [u8; 32],
    pub pipelines: Vec<PipelineReport>,
    /// Entries count unique stored keys; hits and misses count census stage references.
    pub coverage: Coverage,
    /// Scan notes in census order. These do not affect pack contents.
    pub notes: Vec<CensusNote>,
    /// The scan omitted input. An unknown stage counts because it has no pipeline row.
    pub incomplete: bool,
    pub pack_size_bytes: usize,
    /// Time to read and validate the pack after writing it.
    pub load_time: Duration,
}

impl BuildReport {
    /// Render the report without the variable load-time line.
    pub fn render_without_timing(&self) -> String {
        let mut text = String::new();
        let root = blake3::Hash::from_bytes(self.root_hash).to_hex();
        writeln!(
            text,
            "root hash: {root}\npack size bytes: {}",
            self.pack_size_bytes
        )
        .unwrap();
        let mut counts = BTreeMap::new();
        for note in &self.notes {
            *counts.entry(note.kind).or_insert(0usize) += 1;
        }
        if self.incomplete {
            let reasons: Vec<_> = counts.keys().map(ToString::to_string).collect();
            writeln!(text, "coverage: INCOMPLETE ({})", reasons.join(", ")).unwrap();
        } else {
            text.push_str("coverage: complete\n");
        }
        text.push_str("\nstage entries hits misses\n");
        for stage in Stage::ALL {
            let row = self.coverage.get(stage);
            let status = if row.entries == 0 { " no entries" } else { "" };
            writeln!(
                text,
                "{} {} {} {}{status}",
                stage_name(stage),
                row.entries,
                row.hits,
                row.misses
            )
            .unwrap();
        }
        text.push_str("\npipeline kind outcome\n");
        for pipeline in &self.pipelines {
            write!(text, "{} {} ", pipeline.id, pipeline.kind).unwrap();
            match &pipeline.outcome {
                PipelineOutcome::Hit => text.push_str("Hit"),
                PipelineOutcome::Miss { reasons } => {
                    text.push_str("Miss");
                    for miss in reasons {
                        write!(text, " {}:{:?}", stage_name(miss.stage), miss.reason).unwrap();
                    }
                }
            }
            text.push('\n');
            for key in &pipeline.keys {
                writeln!(
                    text,
                    "  {} key {}",
                    stage_name(key.stage),
                    blake3::Hash::from_bytes(key.hash).to_hex()
                )
                .unwrap();
            }
        }
        if !self.notes.is_empty() {
            text.push_str("\nscan notes\n");
            for (kind, count) in counts {
                writeln!(text, "{kind}: {count}").unwrap();
            }
            for note in &self.notes {
                write!(text, "  {}", note.kind).unwrap();
                if let Some(module) = &note.module {
                    write!(text, " module={module}").unwrap();
                }
                if let Some(offset) = note.offset {
                    write!(text, " offset={offset:#x}").unwrap();
                }
                if !note.detail.is_empty() {
                    write!(text, " {}", note.detail).unwrap();
                }
                text.push('\n');
            }
        }
        text
    }

    /// Render the coverage report and measured load time.
    pub fn render(&self) -> String {
        let mut text = self.render_without_timing();
        writeln!(text, "\nload time ns: {}", self.load_time.as_nanos()).unwrap();
        text
    }
}

/// A fatal build or pack I/O error. Stage misses are in the report instead.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("cannot open blob directory {path:?}: {source}")]
    BlobDirectory { path: PathBuf, source: io::Error },
    #[error("cannot read blob {path:?}: {source}")]
    ReadBlob { path: PathBuf, source: io::Error },
    #[error("cannot write pack {path:?}: {source}")]
    WritePack { path: PathBuf, source: io::Error },
    #[error("cannot read written pack {path:?}: {source}")]
    ReadPack { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Pack(#[from] PackError),
}

/// Write a pack from the census and a directory of pretranslated blobs, then
/// read and validate it. Blob filenames are lowercase source hashes without
/// an extension. The decoded 32 hash bytes are the pack key's source field.
///
/// A found blob is stored even if another stage of its pipeline misses.
/// Multiple census references to the same key share one pack entry.
pub fn build_pack(census: &Census, blobs: &Path, out: &Path) -> Result<BuildReport, BuildError> {
    fs::read_dir(blobs).map_err(|source| BuildError::BlobDirectory {
        path: blobs.to_owned(),
        source,
    })?;
    let mut builder = PackBuilder::default();
    let mut stored = BTreeSet::new();
    let mut pipelines = Vec::new();
    let mut coverage = Coverage::default();
    for pipeline in census.pipelines() {
        let mut keys = Vec::new();
        let mut reasons = Vec::new();
        for input in &pipeline.stages {
            let key = PipelineKey::derive(input.stage, &input.source_hash, &input.flags);
            keys.push(key);
            let row = &mut coverage.stages[input.stage as usize];
            if stored.contains(&key.hash) {
                row.hits += 1;
                continue;
            }
            match load_blob(blobs, input)? {
                Ok(blob) => {
                    builder.add(input.stage, &input.source_hash, &input.flags, blob)?;
                    stored.insert(key.hash);
                    row.hits += 1;
                }
                Err(reason) => {
                    row.misses += 1;
                    reasons.push(StageMiss {
                        stage: input.stage,
                        reason,
                    });
                }
            }
        }
        pipelines.push(PipelineReport {
            id: pipeline.id.clone(),
            kind: pipeline.kind,
            keys,
            outcome: if reasons.is_empty() {
                PipelineOutcome::Hit
            } else {
                PipelineOutcome::Miss { reasons }
            },
        });
    }
    let (bytes, _) = builder.build()?;
    fs::write(out, bytes).map_err(|source| BuildError::WritePack {
        path: out.to_owned(),
        source,
    })?;
    let start = Instant::now();
    let bytes = fs::read(out).map_err(|source| BuildError::ReadPack {
        path: out.to_owned(),
        source,
    })?;
    let pack = Pack::parse(&bytes)?;
    let load_time = start.elapsed();
    for stage in Stage::ALL {
        coverage.stages[stage as usize].entries = pack.coverage().get(stage).entries;
    }
    Ok(BuildReport {
        root_hash: pack.root_hash(),
        pipelines,
        coverage,
        notes: census.notes().to_vec(),
        incomplete: !census.notes().is_empty(),
        pack_size_bytes: bytes.len(),
        load_time,
    })
}

fn load_blob(blobs: &Path, input: &StageInput) -> Result<Result<Vec<u8>, MissReason>, BuildError> {
    if matches!(input.stage, Stage::Hs | Stage::Ds | Stage::Gs | Stage::As) {
        return Ok(Err(MissReason::UnsupportedStage));
    }
    let hash = blake3::Hash::from_bytes(input.source_hash).to_hex();
    let path = blobs.join(hash.as_str());
    match fs::read(&path) {
        Ok(blob) if blob.is_empty() => Ok(Err(MissReason::EmptyBlob)),
        Ok(blob) => Ok(Ok(blob)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Err(MissReason::BlobMissing)),
        Err(source) => Err(BuildError::ReadBlob { path, source }),
    }
}
