//! Read the line-based input to `pack-build`.
//!
//! Each `pipeline <id> <graphics|compute|mesh>` line starts a group.
//! Its `stage <stage> <source-hash> <flags>` lines follow it. The ID is a
//! unique printable ASCII token. Stage names are uppercase. Source hashes are
//! 32 bytes in hex. Flags are canonical bytes in hex, or `-` for no flags.
//! Fields are separated by whitespace. Blank lines and lines that start
//! with `#` after indentation are ignored.

use std::{collections::BTreeSet, fmt};

use crate::Stage;

/// Pipeline kind recorded by the census.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipelineKind {
    Graphics,
    Compute,
    Mesh,
}

impl fmt::Display for PipelineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Graphics => "graphics",
            Self::Compute => "compute",
            Self::Mesh => "mesh",
        })
    }
}

/// One stage's pretranslated source identity and key flags.
#[derive(Debug)]
pub struct StageInput {
    pub stage: Stage,
    pub source_hash: [u8; 32],
    pub flags: Vec<u8>,
}

/// A pipeline ID and all stages declared for that pipeline.
#[derive(Debug)]
pub struct PipelineInput {
    pub id: String,
    pub kind: PipelineKind,
    pub stages: Vec<StageInput>,
}

/// The validated pipelines of a census, in ID order.
#[derive(Debug)]
pub struct Census(Vec<PipelineInput>);

/// Why a census could not be parsed. Line numbers start at 1.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CensusError {
    #[error("line {line}: malformed census line")]
    MalformedLine { line: usize },
    #[error("line {line}: unknown pipeline kind {kind:?}")]
    UnknownKind { line: usize, kind: String },
    #[error("line {line}: unknown stage {stage:?}")]
    UnknownStage { line: usize, stage: String },
    #[error("line {line}: duplicate pipeline ID {id:?}")]
    DuplicatePipelineId { line: usize, id: String },
    #[error("line {line}: duplicate stage {}", stage_name(*stage))]
    DuplicateStage { line: usize, stage: Stage },
    #[error("line {line}: bad source hash (expected 64 hex digits)")]
    BadHash { line: usize },
    #[error("line {line}: bad flags (expected hex byte pairs or '-')")]
    BadFlags { line: usize },
    #[error("line {line}: pipeline {id:?} has no stages")]
    EmptyPipeline { line: usize, id: String },
}

impl Census {
    /// Parse a census. Each pipeline must declare at least one stage.
    pub fn parse(input: &str) -> Result<Self, CensusError> {
        let mut pipelines = Vec::new();
        let mut ids = BTreeSet::new();
        let mut current: Option<(usize, PipelineInput)> = None;
        for (index, text) in input.lines().enumerate() {
            let line = index + 1;
            let text = text.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            let mut fields = text.split_whitespace();
            match (fields.next(), fields.next(), fields.next(), fields.next()) {
                (Some("pipeline"), Some(id), Some(kind), None)
                    if id.bytes().all(|byte| byte.is_ascii_graphic()) =>
                {
                    if let Some(previous) = current.take() {
                        pipelines.push(finish_pipeline(previous)?);
                    }
                    if !ids.insert(id) {
                        return Err(CensusError::DuplicatePipelineId {
                            line,
                            id: id.to_owned(),
                        });
                    }
                    let kind = match kind {
                        "graphics" => PipelineKind::Graphics,
                        "compute" => PipelineKind::Compute,
                        "mesh" => PipelineKind::Mesh,
                        _ => {
                            return Err(CensusError::UnknownKind {
                                line,
                                kind: kind.to_owned(),
                            });
                        }
                    };
                    current = Some((
                        line,
                        PipelineInput {
                            id: id.to_owned(),
                            kind,
                            stages: Vec::new(),
                        },
                    ));
                }
                (Some("stage"), Some(name), Some(hash), Some(flags)) if fields.next().is_none() => {
                    let (_, pipeline) = current
                        .as_mut()
                        .ok_or(CensusError::MalformedLine { line })?;
                    let stage = Stage::ALL
                        .into_iter()
                        .find(|&stage| stage_name(stage) == name)
                        .ok_or_else(|| CensusError::UnknownStage {
                            line,
                            stage: name.to_owned(),
                        })?;
                    if pipeline.stages.iter().any(|input| input.stage == stage) {
                        return Err(CensusError::DuplicateStage { line, stage });
                    }
                    let source_hash = *blake3::Hash::from_hex(hash)
                        .map_err(|_| CensusError::BadHash { line })?
                        .as_bytes();
                    let flags = parse_flags(flags).ok_or(CensusError::BadFlags { line })?;
                    pipeline.stages.push(StageInput {
                        stage,
                        source_hash,
                        flags,
                    });
                }
                _ => return Err(CensusError::MalformedLine { line }),
            }
        }
        if let Some(last) = current {
            pipelines.push(finish_pipeline(last)?);
        }
        pipelines.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Self(pipelines))
    }

    /// Return pipelines in ID order, with each pipeline's stages in wire order.
    pub fn pipelines(&self) -> &[PipelineInput] {
        &self.0
    }
}

fn finish_pipeline(
    (line, mut pipeline): (usize, PipelineInput),
) -> Result<PipelineInput, CensusError> {
    if pipeline.stages.is_empty() {
        return Err(CensusError::EmptyPipeline {
            line,
            id: pipeline.id,
        });
    }
    pipeline
        .stages
        .sort_unstable_by_key(|input| input.stage as u8);
    Ok(pipeline)
}

fn parse_flags(token: &str) -> Option<Vec<u8>> {
    if token == "-" {
        return Some(Vec::new());
    }
    if !token.len().is_multiple_of(2) || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    (0..token.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&token[i..i + 2], 16).ok())
        .collect()
}

pub(crate) fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Vs => "VS",
        Stage::Ps => "PS",
        Stage::Cs => "CS",
        Stage::Gs => "GS",
        Stage::Hs => "HS",
        Stage::Ds => "DS",
        Stage::Ms => "MS",
        Stage::As => "AS",
    }
}
