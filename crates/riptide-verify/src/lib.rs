//! Check a DXBC container against its DXIL module.

#![forbid(unsafe_code)]

mod call_sites;
pub mod intrinsics;

use std::fmt;

pub use call_sites::{ArgumentShape, CallClass, CallSite, calls, verify_with_calls};
use riptide_dxbc::{
    Container as Dxbc, ErrorKind,
    psv0::{Psv0, ResourceBinding, ResourceBindingInfo1, RuntimeVersion},
};
use riptide_dxil::{ConstKind, MdDef, Module, TyId, TypeDef};

const BITCODE_MAGIC: &[u8; 4] = b"BC\xc0\xde";
const PROGRAM_HEADER_SIZE: usize = 24;
const BITCODE_HEADER_OFFSET: usize = 8;
const SHADER_KINDS: &[&str] = &[
    "ps",
    "vs",
    "gs",
    "hs",
    "ds",
    "cs",
    "lib",
    "raygeneration",
    "intersection",
    "anyhit",
    "closesthit",
    "miss",
    "callable",
    "ms",
    "as",
    "node",
];

#[derive(Debug)]
pub struct Report {
    pub size: usize,
    /// Parts in table order, including secondary bitcode and non-compute parts.
    pub parts: Vec<PartReport>,
    pub module: ModuleSummary,
    /// Successful verification always means the retail checksum matched.
    pub checksum: [u8; 16],
}

#[derive(Debug)]
pub struct PartReport {
    pub fourcc: [u8; 4],
    pub offset: usize,
    pub size: usize,
    pub contains_bitcode: bool,
    pub standard_compute_part: bool,
}

#[derive(Debug)]
pub struct ModuleSummary {
    pub triple: Option<String>,
    pub dxil_version: Option<(u32, u32)>,
    pub validator_version: Option<(u32, u32)>,
    pub shader_model: Option<ShaderModel>,
    pub entry_points: Vec<String>,
    pub xbox_declarations: usize,
}

#[derive(Debug)]
pub struct ShaderModel {
    pub stage: String,
    pub major: u32,
    pub minor: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// A DXBC header or part-layout error from `riptide-dxbc`.
    Container(ErrorKind),
    PartTableBounds,
    ChecksumMismatch,
    ProgramHeaderTruncated,
    ProgramMagic,
    ProgramVersionMismatch,
    SizeInUint32Mismatch,
    BitcodeOffset,
    BitcodeSize,
    BitcodeMagic,
    ModuleParse,
    ShaderModelMetadata,
    ValidatorVersionMetadata,
    PsvRuntimeInfoSize,
    Psv0Missing,
    Psv0Malformed,
    PsvStageMismatch,
    PsvResourceCountMissing,
    PsvResourceMismatch,
    ResourceMetadata,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            DiagnosticKind::Container(kind) => write!(f, "{kind:?}")?,
            kind => write!(f, "{kind:?}")?,
        }
        write!(f, ": {}", self.message)
    }
}

/// Check one complete container, using DXC's retail checksum and PSV0 rules.
/// Independent problems are reported together. If a structure cannot be read
/// safely, checks that depend on it are skipped.
pub fn verify(bytes: &[u8]) -> Result<Report, Vec<Diagnostic>> {
    verify_module(bytes).map(|(report, _)| report)
}

/// Also check PSV0 structure and compare its bindings to `!dx.resources` for
/// compute and the Vs/Ps/Gs/Hs/Ds/Ms/As graphics stages.
pub fn verify_with_psv0(bytes: &[u8]) -> Result<Report, Vec<Diagnostic>> {
    verify_module_with_psv0(bytes, true).map(|(report, _)| report)
}

fn verify_module(bytes: &[u8]) -> Result<(Report, Module), Vec<Diagnostic>> {
    verify_module_with_psv0(bytes, false)
}

fn verify_module_with_psv0(
    bytes: &[u8],
    check_psv0: bool,
) -> Result<(Report, Module), Vec<Diagnostic>> {
    use DiagnosticKind::*;

    let mut errors = Vec::new();
    let declared_size = word(bytes, 24).map(|n| n as usize);
    let checksum = declared_size
        .and_then(|size| bytes.get(..size))
        .and_then(Dxbc::retail_checksum);
    if let Some(checksum) = checksum
        && bytes[4..20] != checksum
    {
        push(
            &mut errors,
            ChecksumMismatch,
            "The DXBC retail checksum does not match.",
        );
    }
    let layout = Dxbc::parse_parts(bytes);
    if let Some(size) = declared_size
        && size != bytes.len()
    {
        push(
            &mut errors,
            Container(ErrorKind::ContainerSize),
            format!(
                "The DXBC header declares {size} B, but the input contains {} B.",
                bytes.len()
            ),
        );
    }
    let parts = match layout {
        Ok(parts) => parts,
        Err(error) => {
            let kind = match error.kind {
                ErrorKind::PartCount if word(bytes, 28) != Some(0) => PartTableBounds,
                kind => Container(kind),
            };
            if !errors.iter().any(|diag| diag.kind == kind) {
                push(
                    &mut errors,
                    kind,
                    format!("Invalid DXBC layout at byte {:#x}.", error.offset),
                );
            }
            return Err(errors);
        }
    };

    let mut programs = parts.iter().filter(|p| p.fourcc == *b"DXIL");
    let module = match (programs.next(), programs.next()) {
        (Some(program), None) => read_program(&bytes[program.data_range.clone()], &mut errors),
        // Containers without DXIL are outside the PSV0-missing rule.
        (None, _) => {
            push(
                &mut errors,
                Container(ErrorKind::MissingDxil),
                "The DXIL part is missing.",
            );
            None
        }
        (_, Some(_)) => {
            push(
                &mut errors,
                Container(ErrorKind::DuplicateDxil),
                "The container has more than one DXIL part.",
            );
            None
        }
    };
    if let Some((module, _)) = &module
        && let Some(model) = &module.shader_model
        && model.stage == "cs"
        && !parts.iter().any(|part| part.fourcc == *b"PSV0")
    {
        let part_names = parts
            .iter()
            .map(|part| String::from_utf8_lossy(&part.fourcc).into_owned())
            .collect::<Vec<_>>()
            .join(", ");
        push(
            &mut errors,
            Psv0Missing,
            format!(
                "The compute stage {} has no PSV0 part; container parts: {part_names}.",
                model.stage
            ),
        );
    }
    for part in parts.iter().filter(|part| part.fourcc == *b"PSV0") {
        let payload = &bytes[part.data_range.clone()];
        let size = word(payload, 0);
        let expected = module
            .as_ref()
            .and_then(|(summary, _)| summary.validator_version)
            .map(|(major, minor)| ((major, minor), RuntimeVersion::for_validator(major, minor)));
        match (size, expected) {
            (None, _) => push(
                &mut errors,
                PsvRuntimeInfoSize,
                "The PSV0 runtime-info size word is missing.",
            ),
            (Some(size), Some(((major, minor), expected))) if size != expected.size() => push(
                &mut errors,
                PsvRuntimeInfoSize,
                format!(
                    "The PSV0 runtime-info size is {size} B, but the module's !dx.valver {major}.{minor} requires {} B.",
                    expected.size()
                ),
            ),
            (Some(size), _) if size as usize > payload.len() - 4 => push(
                &mut errors,
                PsvRuntimeInfoSize,
                format!("The PSV0 runtime-info size of {size} B exceeds the payload."),
            ),
            (_, None) if module.is_some() => push(
                &mut errors,
                ValidatorVersionMetadata,
                "PSV0 is present, but the module has no readable !dx.valver.",
            ),
            (_, Some((_, version)))
                if check_psv0
                    && let Some((summary, parsed)) = &module
                    && let Some(model) = &summary.shader_model
                    && let Some(stage) = psv_stage(&model.stage) =>
            {
                check_psv0_resources(payload, version, parsed, stage, &mut errors);
            }
            _ => {}
        }
    }

    // A good layout guarantees enough bytes for the checksum. A missing
    // module always produces a diagnostic in read_program or above.
    match (module, checksum) {
        (Some((module, parsed)), Some(checksum)) if errors.is_empty() => Ok((
            Report {
                size: bytes.len(),
                parts: parts
                    .into_iter()
                    .map(|part| PartReport {
                        fourcc: part.fourcc,
                        offset: part.header_offset,
                        size: part.data_range.len(),
                        contains_bitcode: bytes[part.data_range]
                            .windows(BITCODE_MAGIC.len())
                            .any(|window| window == BITCODE_MAGIC),
                        standard_compute_part: standard_compute_part(part.fourcc),
                    })
                    .collect(),
                module,
                checksum,
            },
            parsed,
        )),
        _ => Err(errors),
    }
}

#[derive(Clone, Copy)]
struct PsvStage {
    kind: u8,
    name: &'static str,
}

/// The PSV0 stage tag is `DXIL::ShaderKind`/`PSVShaderKind`. The check maps the
/// compute and graphics stages it verifies; other PSV0-bearing kinds stay
/// unchecked.
fn psv_stage(stage: &str) -> Option<PsvStage> {
    let (kind, name) = match stage {
        "ps" => (0, "pixel"),
        "vs" => (1, "vertex"),
        "gs" => (2, "geometry"),
        "hs" => (3, "hull"),
        "ds" => (4, "domain"),
        "cs" => (5, "compute"),
        "ms" => (13, "mesh"),
        "as" => (14, "amplification"),
        _ => return None,
    };
    Some(PsvStage { kind, name })
}

fn check_psv0_resources(
    payload: &[u8],
    version: RuntimeVersion,
    module: &Module,
    stage: PsvStage,
    errors: &mut Vec<Diagnostic>,
) {
    use DiagnosticKind::*;

    let count_offset = 4 + version.size() as usize;
    let Some(count) = word(payload, count_offset) else {
        push(
            errors,
            PsvResourceCountMissing,
            format!(
                "The {} PSV0 resource-count word is missing or truncated.",
                stage.name
            ),
        );
        return;
    };
    // V0 has no stage tag. In V1+ it is the first byte after the V0 prefix.
    if version != RuntimeVersion::V0 {
        let tag = payload[4 + RuntimeVersion::V0.size() as usize];
        if tag != stage.kind {
            push(
                errors,
                PsvStageMismatch,
                format!(
                    "PSV0 declares shader kind {tag}, but the module declares {} ({}).",
                    stage.name, stage.kind
                ),
            );
            return;
        }
    }
    let has_kind = !matches!(version, RuntimeVersion::V0 | RuntimeVersion::V1);
    let expected_stride = if has_kind { 24 } else { 16 };
    if count != 0
        && let Some(stride) = word(payload, count_offset + 4)
        && stride != expected_stride
    {
        push(
            errors,
            PsvResourceMismatch,
            format!("The PSV0 resource record stride is {stride} B; expected {expected_stride} B."),
        );
        return;
    }
    let psv = match Psv0::parse(payload) {
        Ok(psv) => psv,
        Err(error) => {
            push(errors, Psv0Malformed, format!("Cannot read {error}."));
            return;
        }
    };
    let Some(declarations) = resource_bindings(module, has_kind) else {
        push(
            errors,
            ResourceMetadata,
            format!(
                "The {} module has unreadable !dx.resources binding metadata.",
                stage.name
            ),
        );
        return;
    };
    if psv.resources().len() != declarations.len() {
        push(
            errors,
            PsvResourceMismatch,
            format!(
                "The PSV0 resource count is {count}, but !dx.resources declares {}.",
                declarations.len()
            ),
        );
    } else if let Some((index, (actual, expected))) = psv
        .resources()
        .iter()
        .zip(&declarations)
        .enumerate()
        .find(|(_, (actual, expected))| actual != expected)
    {
        push(
            errors,
            PsvResourceMismatch,
            format!(
                "PSV0 resource record {index} is {actual:?}; !dx.resources requires {expected:?}."
            ),
        );
    }
}

fn resource_bindings(module: &Module, has_kind: bool) -> Option<Vec<ResourceBinding>> {
    let (srv, uav, cbv, sampler) = match named(module, "dx.resources") {
        [] => return Some(Vec::new()),
        [id] => match *md_node(module, *id)? {
            [srv, uav, cbv, sampler] => (srv, uav, cbv, sampler),
            _ => return None,
        },
        _ => return None,
    };
    // DXC assembles CBVs, samplers, SRVs, then UAVs, preserving order within each list.
    let mut bindings = Vec::new();
    for (list, fixed_fields, is_uav) in [
        (cbv, Some((2, 13)), false),
        (sampler, Some((1, 14)), false),
        (srv, None, false),
        (uav, None, true),
    ] {
        let Some(list) = list else { continue };
        for &id in md_node(module, list)? {
            let entry = md_node(module, id?)?;
            // Resource metadata common prefix: ID, variable, name, space,
            // lower bound and range size. UINT_MAX marks an unbounded range.
            let word = |index: usize| resource_integer(module, *entry.get(index)?);
            let space = word(3)?;
            let lower_bound = word(4)?;
            let upper_bound = match word(5)? {
                u32::MAX => u32::MAX,
                size => lower_bound.checked_add(size.checked_sub(1)?)?,
            };
            let (resource_type, resource_kind, flags) = if let Some((ty, kind)) = fixed_fields {
                (ty, kind, 0)
            } else {
                let kind = word(6)?;
                // DXIL resource kind IDs are also the PSV0 kind IDs.
                // The older PSV0 type field encodes the class and coarse shape.
                if !is_uav {
                    let ty = match kind {
                        11 | 16 => 4, // RawBuffer or RTAccelerationStructure
                        12 => 5,      // StructuredBuffer
                        1..=10 | 15 => 3,
                        _ => return None,
                    };
                    (ty, kind, 0)
                } else {
                    let ty = match kind {
                        11 => 7,
                        12 if md_int(module, *entry.get(8)?, 1)? != 0 => 9,
                        12 => 8,
                        1..=10 | 17..=18 => 6,
                        _ => return None,
                    };
                    let flags = if has_kind {
                        uav_flags(module, *entry.get(10)?)?
                    } else {
                        0
                    };
                    (ty, kind, flags)
                }
            };
            bindings.push(ResourceBinding {
                resource_type,
                space,
                lower_bound,
                upper_bound,
                info1: has_kind.then_some(ResourceBindingInfo1 {
                    resource_kind,
                    flags,
                }),
                extension: Vec::new(),
            });
        }
    }
    Some(bindings)
}

fn uav_flags(module: &Module, props: Option<u32>) -> Option<u32> {
    let Some(id) = props else { return Some(0) };
    let pairs = md_node(module, id)?;
    let (pairs, rest) = pairs.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    // DXIL UAV property tag 3 maps to PSV0 UsedByAtomic64 (bit 0).
    let mut flags = 0;
    for &[tag, value] in pairs {
        if resource_integer(module, tag)? == 3 {
            flags = u32::from(resource_integer(module, value)? != 0);
        }
    }
    Some(flags)
}

fn read_program(program: &[u8], errors: &mut Vec<Diagnostic>) -> Option<(ModuleSummary, Module)> {
    use DiagnosticKind::*;

    let Some(header) = program.first_chunk::<PROGRAM_HEADER_SIZE>() else {
        push(
            errors,
            ProgramHeaderTruncated,
            "The DXIL program header is shorter than 24 B.",
        );
        return None;
    };
    let [version, size_words, magic, dxil_version, offset, length] =
        std::array::from_fn(|i| u32::from_le_bytes(header.as_chunks::<4>().0[i]));
    if magic != u32::from_le_bytes(*b"DXIL") {
        push(
            errors,
            ProgramMagic,
            "The program header must contain the DXIL tag.",
        );
    }
    let expected_words = (PROGRAM_HEADER_SIZE as u64 + u64::from(length)) / 4;
    if u64::from(size_words) != expected_words {
        push(
            errors,
            SizeInUint32Mismatch,
            format!(
                "The DXIL header SizeInUint32 is {size_words}, but a {length} B bitcode requires {expected_words} words."
            ),
        );
    }
    let start = BITCODE_HEADER_OFFSET as u64 + u64::from(offset);
    if start < PROGRAM_HEADER_SIZE as u64 || start > program.len() as u64 {
        push(
            errors,
            BitcodeOffset,
            format!("The DXIL bitcode begins at part byte {start}, outside the program payload."),
        );
        return None;
    }
    let start = start as usize;
    let length = length as usize;
    if length > program.len() - start {
        push(
            errors,
            BitcodeSize,
            format!("The declared {length} B bitcode extends past the DXIL part."),
        );
        return None;
    }
    let bitcode = &program[start..start + length];
    if !bitcode.starts_with(BITCODE_MAGIC) {
        push(
            errors,
            BitcodeMagic,
            "The DXIL bitcode must start with 42 43 C0 DE.",
        );
        return None;
    }
    let module = match Module::parse(bitcode) {
        Ok(module) => module,
        Err(error) => {
            push(
                errors,
                ModuleParse,
                format!("Cannot parse the DXIL module: {error}."),
            );
            return None;
        }
    };
    let dxil = metadata_version(&module, "dx.version");
    let shader_model = metadata_model(&module);
    if let Some(model) = &shader_model {
        let stage = SHADER_KINDS
            .get((version >> 16) as usize)
            .copied()
            .unwrap_or("unknown stage");
        let sm = ((version >> 4) & 0xf, version & 0xf);
        let header_dxil = (dxil_version >> 8, dxil_version & 0xff);
        if (stage, sm) != (model.stage.as_str(), (model.major, model.minor))
            || dxil.is_some_and(|dxil| dxil != header_dxil)
        {
            let (major, minor) = sm;
            let (dx_major, dx_minor) = header_dxil;
            let dxil = dxil.map_or_else(|| "not available".into(), show_version);
            push(
                errors,
                ProgramVersionMismatch,
                format!(
                    "The DXIL part header declares {stage} {major}.{minor} and DXIL {dx_major}.{dx_minor}, but the module declares {} and DXIL {dxil}.",
                    show_model(model)
                ),
            );
        }
    } else {
        push(
            errors,
            ShaderModelMetadata,
            "The module has no readable !dx.shaderModel.",
        );
    }
    let validator_version = metadata_version(&module, "dx.valver");
    let entry_points = named(&module, "dx.entryPoints")
        .iter()
        .filter_map(|&id| {
            let node = md_node(&module, id)?;
            md_string(&module, *node.get(1)?)
        })
        .map(str::to_owned)
        .collect();
    let xbox_declarations = module
        .functions
        .iter()
        .filter(|f| f.declaration && f.name.starts_with("xbox."))
        .count();
    let summary = ModuleSummary {
        triple: (!module.triple.is_empty()).then(|| module.triple.clone()),
        dxil_version: dxil,
        validator_version,
        shader_model,
        entry_points,
        xbox_declarations,
    };
    Some((summary, module))
}

fn named<'a>(module: &'a Module, name: &str) -> &'a [u32] {
    module
        .metadata
        .named
        .iter()
        .find(|(key, _)| key == name)
        .map_or(&[], |(_, ids)| ids)
}

fn md_node(module: &Module, id: u32) -> Option<&[Option<u32>]> {
    match module.metadata.defs.get(id as usize)? {
        MdDef::Node(operands) | MdDef::DistinctNode(operands) => Some(operands),
        _ => None,
    }
}

fn md_string(module: &Module, id: Option<u32>) -> Option<&str> {
    match module.metadata.defs.get(id? as usize)? {
        MdDef::String(value) => Some(value),
        _ => None,
    }
}

fn md_integer(module: &Module, id: Option<u32>) -> Option<u32> {
    u32::try_from(md_int(module, id, 32)?).ok()
}

fn resource_integer(module: &Module, id: Option<u32>) -> Option<u32> {
    let value = md_int(module, id, 32)?;
    u32::try_from(value)
        .or_else(|_| i32::try_from(value).map(|v| v as u32))
        .ok()
}

fn md_int(module: &Module, id: Option<u32>, width: u32) -> Option<i64> {
    let MdDef::Value { ty, value } = *module.metadata.defs.get(id? as usize)? else {
        return None;
    };
    let constant = module
        .constants
        .defs
        .get(value.checked_sub(module.constants_base())? as usize)?;
    if ty != constant.ty || module.types.get(TyId(ty)) != Some(&TypeDef::Integer(width)) {
        return None;
    }
    match constant.kind {
        ConstKind::Integer(value) => Some(value),
        ConstKind::Null => Some(0),
        _ => None,
    }
}

fn metadata_version(module: &Module, name: &str) -> Option<(u32, u32)> {
    let &[id] = named(module, name) else {
        return None;
    };
    let &[major, minor] = md_node(module, id)? else {
        return None;
    };
    Some((md_integer(module, major)?, md_integer(module, minor)?))
}

fn metadata_model(module: &Module) -> Option<ShaderModel> {
    let &[id] = named(module, "dx.shaderModel") else {
        return None;
    };
    let &[stage, major, minor] = md_node(module, id)? else {
        return None;
    };
    Some(ShaderModel {
        stage: md_string(module, stage)?.to_owned(),
        major: md_integer(module, major)?,
        minor: md_integer(module, minor)?,
    })
}

fn standard_compute_part(fourcc: [u8; 4]) -> bool {
    matches!(
        &fourcc,
        b"SFI0"
            | b"ISG1"
            | b"OSG1"
            | b"PSV0"
            | b"STAT"
            | b"HASH"
            | b"DXIL"
            | b"RTS0"
            | b"ILDB"
            | b"ILDN"
            | b"PRIV"
            | b"RDEF"
    )
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn push(errors: &mut Vec<Diagnostic>, kind: DiagnosticKind, message: impl Into<String>) {
    errors.push(Diagnostic {
        kind,
        message: message.into(),
    });
}

fn show_version((major, minor): (u32, u32)) -> String {
    format!("{major}.{minor}")
}

fn show_model(model: &ShaderModel) -> String {
    format!("{} {}.{}", model.stage, model.major, model.minor)
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "checksum: ok (DXC retail ")?;
        for byte in self.checksum {
            write!(f, "{byte:02x}")?;
        }
        writeln!(f, ")")?;
        writeln!(f, "parts (payload sizes):")?;
        for part in &self.parts {
            write!(
                f,
                "  {} offset={:#x} size={} B",
                part.fourcc.escape_ascii(),
                part.offset,
                part.size,
            )?;
            if part.contains_bitcode {
                write!(f, " [bitcode magic]")?;
            }
            if !part.standard_compute_part {
                write!(f, " [nonstandard for compute]")?;
            }
            writeln!(f)?;
        }
        let version = |value: Option<_>| value.map_or_else(|| "not available".into(), show_version);
        let module = &self.module;
        let triple = module.triple.as_deref().unwrap_or("not available");
        let model = module
            .shader_model
            .as_ref()
            .map_or_else(|| "not available".into(), show_model);
        let entries = if module.entry_points.is_empty() {
            "not available".into()
        } else {
            module.entry_points.join(", ")
        };
        writeln!(f, "module:")?;
        writeln!(f, "  triple: {triple}")?;
        writeln!(f, "  !dx.version: {}", version(module.dxil_version))?;
        writeln!(f, "  !dx.valver: {}", version(module.validator_version))?;
        writeln!(f, "  !dx.shaderModel: {model}")?;
        writeln!(f, "  !dx.entryPoints: {entries}")?;
        writeln!(f, "  xbox.* declarations: {}", module.xbox_declarations)?;
        write!(
            f,
            "ok: {} B, {} parts, {triple}, {model}",
            self.size,
            self.parts.len()
        )
    }
}
