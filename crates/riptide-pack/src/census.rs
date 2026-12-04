//! Read the line-based input to `pack-build`.
//!
//! Each `pipeline <id> <graphics|compute|mesh>` line starts a group.
//! Its `stage <stage> <source-hash> <flags>` lines follow it. The ID is a
//! unique printable ASCII token. Stage names are uppercase. Source hashes are
//! 32 bytes in hex. Flags are canonical bytes in hex, or `-` for no flags.
//! Fields are separated by whitespace. Blank lines are ignored. After
//! indentation, `#` followed by whitespace and one of `timeout`,
//! `skip-file-cap`, `skip-container-cap`, `skip-malformed`, or `unknown-stage`
//! starts a scan note. All other `#` lines are ignored, including unknown names.
//! Graphics pipelines accept VS, PS, GS, HS, and DS; compute accepts CS; mesh
//! accepts MS, AS, and PS. A mesh census may therefore include a pixel stage
//! even though the scanner classifies a single PS row as graphics.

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

/// A diagnostic emitted by `shader-census` for an incomplete scan.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CensusNoteKind {
    Timeout,
    SkipFileCap,
    SkipContainerCap,
    SkipMalformed,
    UnknownStage,
}

impl fmt::Display for CensusNoteKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Timeout => "timeout",
            Self::SkipFileCap => "skip-file-cap",
            Self::SkipContainerCap => "skip-container-cap",
            Self::SkipMalformed => "skip-malformed",
            Self::UnknownStage => "unknown-stage",
        })
    }
}

/// A scan note and its location. A named note still counts if it lacks
/// location fields or has an invalid offset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CensusNote {
    pub kind: CensusNoteKind,
    /// The scanner's escaped module basename, when present.
    pub module: Option<String>,
    /// The byte offset in the module. File-cap notes do not have an offset.
    pub offset: Option<u64>,
    /// Text after the parsed location fields, such as `size` and `limit`.
    pub detail: String,
}

impl CensusNote {
    fn parse(comment: &str) -> Option<Self> {
        let (name, fields) = split_token(comment.strip_prefix(char::is_whitespace)?);
        let kind = match name {
            "timeout" => CensusNoteKind::Timeout,
            "skip-file-cap" => CensusNoteKind::SkipFileCap,
            "skip-container-cap" => CensusNoteKind::SkipContainerCap,
            "skip-malformed" => CensusNoteKind::SkipMalformed,
            "unknown-stage" => CensusNoteKind::UnknownStage,
            _ => return None,
        };
        let (token, rest) = split_token(fields);
        let module = token
            .strip_prefix("module=")
            .filter(|name| !name.is_empty());
        let mut detail = if module.is_some() { rest } else { fields };
        let mut offset = None;
        if module.is_some() && kind != CensusNoteKind::SkipFileCap {
            let (token, rest) = split_token(detail);
            if let Some(value) = token
                .strip_prefix("offset=0x")
                .and_then(|hex| u64::from_str_radix(hex, 16).ok())
            {
                offset = Some(value);
                detail = rest;
            }
        }
        Some(Self {
            kind,
            module: module.map(str::to_owned),
            offset,
            detail: detail.to_owned(),
        })
    }
}

fn split_token(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(token, rest)| (token, rest.trim_start()))
}

/// The validated pipelines and scan notes of a census.
#[derive(Debug)]
pub struct Census {
    pipelines: Vec<PipelineInput>,
    notes: Vec<CensusNote>,
}

/// Why a census could not be parsed. Line numbers start at 1.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum CensusError {
    #[error("line {line}: malformed census line")]
    MalformedLine { line: usize },
    #[error("line {line}: unknown pipeline kind {kind:?}")]
    UnknownKind { line: usize, kind: String },
    #[error("line {line}: unknown stage {stage:?}")]
    UnknownStage { line: usize, stage: String },
    #[error(
        "line {line}: pipeline {id:?} kind {kind} cannot declare stage {}",
        stage_name(*stage)
    )]
    IncompatibleStage {
        line: usize,
        id: String,
        kind: PipelineKind,
        stage: Stage,
    },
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
    #[error("no pipelines")]
    NoPipelines,
}

impl Census {
    /// Parse a census. Each pipeline must declare at least one stage, and the
    /// census must declare at least one pipeline.
    pub fn parse(input: &str) -> Result<Self, CensusError> {
        let mut pipelines = Vec::new();
        let mut notes = Vec::new();
        let mut ids = BTreeSet::new();
        let mut current: Option<(usize, PipelineInput)> = None;
        for (index, text) in input.lines().enumerate() {
            let line = index + 1;
            let text = text.trim();
            if let Some(comment) = text.strip_prefix('#') {
                notes.extend(CensusNote::parse(comment));
                continue;
            }
            if text.is_empty() {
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
                    if !stage_matches_kind(pipeline.kind, stage) {
                        return Err(CensusError::IncompatibleStage {
                            line,
                            id: pipeline.id.clone(),
                            kind: pipeline.kind,
                            stage,
                        });
                    }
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
        if pipelines.is_empty() {
            return Err(CensusError::NoPipelines);
        }
        pipelines.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Self { pipelines, notes })
    }

    /// Return pipelines in ID order, with each pipeline's stages in wire order.
    pub fn pipelines(&self) -> &[PipelineInput] {
        &self.pipelines
    }

    /// Return scan notes in input order.
    pub fn notes(&self) -> &[CensusNote] {
        &self.notes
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

fn stage_matches_kind(kind: PipelineKind, stage: Stage) -> bool {
    match kind {
        PipelineKind::Graphics => {
            matches!(
                stage,
                Stage::Vs | Stage::Ps | Stage::Gs | Stage::Hs | Stage::Ds
            )
        }
        PipelineKind::Compute => stage == Stage::Cs,
        PipelineKind::Mesh => matches!(stage, Stage::Ms | Stage::As | Stage::Ps),
    }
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
