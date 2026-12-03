//! Resolve shader bytecode from a pipeline source and pass it to the PSO builder.
//! This module does not load pack files or submit work to a device queue.

use riptide_pack::{PackLookupError, PackMiss, PackReader, PipelineKey, Stage};

use crate::pso::{
    CreatedPipeline, PipelineDevice, PipelineKind, PsoError, RootSignatureDesc,
    build_and_create_with,
};

/// A source of bytecode for a pipeline key and shader stage.
pub trait PipelineSource {
    /// Return bytecode for `key` at the requested `stage`.
    fn resolve(&mut self, key: &PipelineKey, stage: Stage) -> Result<&[u8], SourceError>;
}

/// Why a source could not supply the requested bytecode.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum SourceError {
    #[error("pipeline source miss: {0}")]
    Miss(#[from] PackMiss),
    #[error(
        "blob hash mismatch at entry {entry} for {stage:?} at pack key {hash:02x?}",
        stage = .key.stage, hash = .key.hash
    )]
    BlobHashMismatch { key: PipelineKey, entry: usize },
    #[error("stage mismatch for key {key:02x?}: requested {requested:?}, found {actual:?}")]
    StageMismatch {
        key: [u8; 32],
        requested: Stage,
        actual: Stage,
    },
    #[error(transparent)]
    Pack(PackLookupError),
}

/// A source that uses the pack reader's lazy blob verification.
#[derive(Debug)]
pub struct PackSource<'a> {
    reader: &'a mut PackReader,
    // Keep the sorted keys separate so error handling can inspect the directory
    // while a successful lookup lends bytes from the reader.
    keys: Vec<PipelineKey>,
}

impl<'a> PackSource<'a> {
    /// Borrow an open reader and keep its existing verification state.
    pub fn new(reader: &'a mut PackReader) -> Self {
        let keys = reader.entries().map(|entry| entry.key).collect();
        Self { reader, keys }
    }
}

impl PipelineSource for PackSource<'_> {
    fn resolve(&mut self, key: &PipelineKey, stage: Stage) -> Result<&[u8], SourceError> {
        let mismatch = |actual| SourceError::StageMismatch {
            key: key.hash,
            requested: stage,
            actual,
        };
        if stage != key.stage {
            return Err(mismatch(key.stage));
        }
        self.reader.lookup(key).map_err(|error| match error {
            PackLookupError::Miss(miss) => {
                match self.keys.binary_search_by_key(&key.hash, |key| key.hash) {
                    Ok(index) => mismatch(self.keys[index].stage),
                    Err(_) => SourceError::Miss(miss),
                }
            }
            PackLookupError::BlobHashMismatch { entry } => {
                SourceError::BlobHashMismatch { key: *key, entry }
            }
            error => SourceError::Pack(error),
        })
    }
}

/// Why a pipeline could not be built from a source.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SourcePsoError<E> {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Pso(#[from] PsoError<E>),
}

/// The handles or typed failure from a source-backed creation request.
pub type CreatePipelineFromSourceResult<D> = Result<
    CreatedPipeline<<D as PipelineDevice>::RootSignature, <D as PipelineDevice>::Pipeline>,
    SourcePsoError<<D as PipelineDevice>::Error>,
>;

/// Resolve the required stages and create a pipeline with the supplied state.
/// A source or validation error makes no creation calls.
pub fn build_and_create_from_source<D: PipelineDevice>(
    device: &mut D,
    source: &mut (impl PipelineSource + ?Sized),
    keys: &[PipelineKey],
    root_desc: &RootSignatureDesc<'_>,
    kind: PipelineKind<'_>,
) -> CreatePipelineFromSourceResult<D> {
    build_and_create_with(device, keys, root_desc, kind, |key| {
        // A source lends each slice until its next mutable lookup.
        Ok(source.resolve(key, key.stage)?.to_vec())
    })
}
