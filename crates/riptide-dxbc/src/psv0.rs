//! Read and write the `PSV0` payload, not the enclosing DXBC part header.
//!
//! Layout: DirectXShaderCompiler's `include/dxc/DxilContainer/DxilPipelineStateValidation.h`
//! at [b6a4228f](https://github.com/microsoft/DirectXShaderCompiler/blob/b6a4228f970e6900a4caaf54e8ba95bf0d22f939/include/dxc/DxilContainer/DxilPipelineStateValidation.h)
//! (University of Illinois/NCSA licence; see NOTICE). This is a structural
//! parser, not a shader validator; e.g. it does not check table references.

use std::fmt;

const COMPUTE: u8 = 5;
const GEOMETRY: u8 = 2;
const HULL: u8 = 3;
const DOMAIN: u8 = 4;
const MESH: u8 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeVersion {
    V0,
    V1,
    V2,
    V3,
    V4,
}

impl RuntimeVersion {
    pub const fn size(self) -> u32 {
        match self {
            Self::V0 => 24,
            Self::V1 => 36,
            Self::V2 => 48,
            Self::V3 => 52,
            Self::V4 => 60,
        }
    }

    /// DXC's `GetPSVVersion` mapping from the module's `dx.valver` metadata.
    /// Applies to DXC b6a4228f, which caps the version at V4.
    pub fn for_validator(major: u32, minor: u32) -> Self {
        match (major, minor) {
            (0, _) | (1, 0) => Self::V0,
            (1, 1..=5) => Self::V1,
            (1, 6..=7) => Self::V2,
            (1, 8..=9) => Self::V3,
            _ => Self::V4,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeInfo0 {
    /// The untagged stage union, including padding. V0 does not carry a
    /// shader kind: use the enclosing DXIL program's kind to interpret it.
    pub stage_data: [u8; 16],
    pub min_wave_lanes: u32,
    pub max_wave_lanes: u32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RuntimeInfo1 {
    /// DXIL shader kind, as encoded in the part.
    pub shader_stage: u8,
    /// Nonzero when the shader uses ViewID; retain the original byte.
    pub uses_view_id: u8,
    /// Geometry: max vertex count (little-endian u16). Hull/domain: patch
    /// constant vectors (first byte). Mesh: primitive vectors and topology.
    pub stage_data: [u8; 2],
    /// Input, output and patch constant/primitive element counts.
    pub signature_counts: [u8; 3],
    pub input_vectors: u8,
    pub output_vectors: [u8; 4],
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeInfo2 {
    pub thread_group_size: [u32; 3],
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeInfo3 {
    /// Byte offset into the string table.
    pub entry_name_offset: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeInfo4 {
    pub group_shared_bytes: u32,
    pub flags: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeInfo {
    pub version: RuntimeVersion,
    pub v0: RuntimeInfo0,
    pub v1: Option<RuntimeInfo1>,
    pub v2: Option<RuntimeInfo2>,
    pub v3: Option<RuntimeInfo3>,
    pub v4: Option<RuntimeInfo4>,
    /// Bytes beyond the last complete known runtime-info prefix.
    pub extension: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ResourceBinding {
    pub resource_type: u32,
    pub space: u32,
    pub lower_bound: u32,
    pub upper_bound: u32,
    pub info1: Option<ResourceBindingInfo1>,
    /// Bytes beyond the last complete known resource record prefix.
    pub extension: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ResourceBindingInfo1 {
    pub resource_kind: u32,
    pub flags: u32,
}

/// One declared compute resource. A single register has equal bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputeResourceBinding {
    pub kind: ComputeResourceKind,
    pub space: u32,
    pub first_register: u32,
    /// Inclusive. Use `u32::MAX` for an unbounded range.
    pub last_register: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ComputeResourceKind {
    ConstantBuffer,
    Sampler,
    Srv(ResourceViewKind),
    Uav {
        kind: ResourceViewKind,
        has_counter: bool,
        used_by_atomic64: bool,
    },
}

/// DXC's `PSVResourceKind` values for SRV and UAV shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[repr(u32)]
pub enum ResourceViewKind {
    Texture1D = 1,
    Texture2D = 2,
    Texture2DMs = 3,
    Texture3D = 4,
    TextureCube = 5,
    Texture1DArray = 6,
    Texture2DArray = 7,
    Texture2DMsArray = 8,
    TextureCubeArray = 9,
    TypedBuffer = 10,
    RawBuffer = 11,
    StructuredBuffer = 12,
    TBuffer = 15,
    RtAccelerationStructure = 16,
    FeedbackTexture2D = 17,
    FeedbackTexture2DArray = 18,
}

impl ComputeResourceKind {
    // DXC's assembler writes these classes in this order and preserves the
    // order of declarations in the module's table for each class.
    fn class_order(self) -> u8 {
        match self {
            Self::ConstantBuffer => 0,
            Self::Sampler => 1,
            Self::Srv(_) => 2,
            Self::Uav { .. } => 3,
        }
    }

    // DXC's InitPSVResourceBinding and PSVResourceType.
    fn fields(self) -> Result<(u32, u32, u32), BuildError> {
        use ResourceViewKind::*;

        Ok(match self {
            Self::ConstantBuffer => (2, 13, 0),
            Self::Sampler => (1, 14, 0),
            Self::Srv(kind) => {
                let ty = match kind {
                    FeedbackTexture2D | FeedbackTexture2DArray => {
                        return Err(BuildError::InvalidResourceKind);
                    }
                    RawBuffer | RtAccelerationStructure => 4,
                    StructuredBuffer => 5,
                    _ => 3,
                };
                (ty, kind as u32, 0)
            }
            Self::Uav {
                kind,
                has_counter,
                used_by_atomic64,
            } => {
                if has_counter && kind != StructuredBuffer {
                    return Err(BuildError::InvalidResourceKind);
                }
                let ty = match kind {
                    TextureCube | TextureCubeArray | TBuffer | RtAccelerationStructure => {
                        return Err(BuildError::InvalidResourceKind);
                    }
                    RawBuffer => 7,
                    StructuredBuffer if has_counter => 9,
                    StructuredBuffer => 8,
                    _ => 6,
                };
                (ty, kind as u32, u32::from(used_by_atomic64))
            }
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SignatureElement {
    pub semantic_name_offset: u32,
    pub semantic_index_offset: u32,
    pub rows: u8,
    pub start_row: u8,
    /// Low four bits: column count; bits 4–5: start column; bit 6: allocated.
    pub cols_and_start: u8,
    pub semantic_kind: u8,
    pub component_type: u8,
    pub interpolation_mode: u8,
    /// Low four bits: dynamic index mask; bits 4–5: output stream.
    pub dynamic_mask_and_stream: u8,
    pub reserved: u8,
    pub extension: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SignatureData {
    /// NUL-terminated byte strings, including padding to a four-byte boundary.
    pub string_table: Vec<u8>,
    pub semantic_indices: Vec<u32>,
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
    pub patch_or_primitive: Vec<SignatureElement>,
    /// A bit per output component, by output stream.
    pub view_id_output_masks: [Vec<u32>; 4],
    pub view_id_patch_or_primitive_mask: Vec<u32>,
    /// By output stream, one output mask per input component.
    pub input_to_output: [Vec<u32>; 4],
    pub input_to_patch: Vec<u32>,
    pub patch_to_output: Vec<u32>,
}

/// A parsed or built PSV0 payload. Read-only access keeps the encoded
/// sizes, counts and stage-dependent sections consistent.
#[derive(Debug, PartialEq, Eq)]
pub struct Psv0 {
    runtime: RuntimeInfo,
    resources: Vec<ResourceBinding>,
    signatures: Option<SignatureData>,
    trailing_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    Truncated,
    Capacity,
    RuntimeInfoSize,
    ResourceStride,
    SignatureStride,
    StringTableSize,
    StringTableTerminator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    /// Offset within the PSV0 payload.
    pub offset: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PSV0 {:?} at byte {:#x}", self.kind, self.offset)
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildError {
    ZeroThreadDimension,
    InvalidEntryName,
    InvalidResourceRange,
    InvalidResourceKind,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot build compute PSV0: {self:?}")
    }
}

impl std::error::Error for BuildError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceBindingMismatch;

impl fmt::Display for ResourceBindingMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PSV0 resource bindings do not match")
    }
}

impl std::error::Error for ResourceBindingMismatch {}

impl Psv0 {
    pub fn parse(payload: &[u8]) -> Result<Self, ParseError> {
        let mut reader = Reader {
            bytes: payload,
            offset: 0,
        };
        let size = reader.word()?;
        if size < RuntimeVersion::V0.size() {
            return Err(ParseError {
                kind: ErrorKind::RuntimeInfoSize,
                offset: 0,
            });
        }
        let mut info = reader.sub(size as usize)?;
        let v0 = RuntimeInfo0 {
            stage_data: info.field()?,
            min_wave_lanes: info.word()?,
            max_wave_lanes: info.word()?,
        };
        let v1 = (size >= RuntimeVersion::V1.size())
            .then(|| {
                Ok(RuntimeInfo1 {
                    shader_stage: info.byte()?,
                    uses_view_id: info.byte()?,
                    stage_data: info.field()?,
                    signature_counts: info.field()?,
                    input_vectors: info.byte()?,
                    output_vectors: info.field()?,
                })
            })
            .transpose()?;
        let v2 = (size >= RuntimeVersion::V2.size())
            .then(|| {
                Ok(RuntimeInfo2 {
                    thread_group_size: [info.word()?, info.word()?, info.word()?],
                })
            })
            .transpose()?;
        let v3 = (size >= RuntimeVersion::V3.size())
            .then(|| {
                Ok(RuntimeInfo3 {
                    entry_name_offset: info.word()?,
                })
            })
            .transpose()?;
        let v4 = (size >= RuntimeVersion::V4.size())
            .then(|| {
                Ok(RuntimeInfo4 {
                    group_shared_bytes: info.word()?,
                    flags: info.word()?,
                })
            })
            .transpose()?;
        let version = if v4.is_some() {
            RuntimeVersion::V4
        } else if v3.is_some() {
            RuntimeVersion::V3
        } else if v2.is_some() {
            RuntimeVersion::V2
        } else if v1.is_some() {
            RuntimeVersion::V1
        } else {
            RuntimeVersion::V0
        };
        let runtime = RuntimeInfo {
            version,
            v0,
            v1,
            v2,
            v3,
            v4,
            extension: info.rest()?,
        };

        let count = reader.word()? as usize;
        let resources = if count == 0 {
            Vec::new()
        } else {
            let stride = reader.stride(16, ErrorKind::ResourceStride)?;
            reader.records(count, stride, |mut record| {
                Ok(ResourceBinding {
                    resource_type: record.word()?,
                    space: record.word()?,
                    lower_bound: record.word()?,
                    upper_bound: record.word()?,
                    info1: if stride >= 24 {
                        Some(ResourceBindingInfo1 {
                            resource_kind: record.word()?,
                            flags: record.word()?,
                        })
                    } else {
                        None
                    },
                    extension: record.rest()?,
                })
            })?
        };
        let signatures = runtime
            .v1
            .as_ref()
            .map(|info| SignatureData::parse(&mut reader, info))
            .transpose()?;
        Ok(Self {
            runtime,
            resources,
            signatures,
            trailing_bytes: reader.rest()?,
        })
    }

    pub fn runtime(&self) -> &RuntimeInfo {
        &self.runtime
    }

    pub fn resources(&self) -> &[ResourceBinding] {
        &self.resources
    }

    /// Check that two payloads have identical ordered resource records.
    ///
    /// To check a rebuild, compare it with the PSV0 from a known-good
    /// container for the same DXIL module. This does not read or validate DXIL.
    pub fn check_resource_bindings(&self, expected: &Self) -> Result<(), ResourceBindingMismatch> {
        if self.resources != expected.resources {
            return Err(ResourceBindingMismatch);
        }
        Ok(())
    }

    pub fn signatures(&self) -> Option<&SignatureData> {
        self.signatures.as_ref()
    }

    /// Uninterpreted bytes after the signature dependencies. These include
    /// the optional V4 linear algebra data, when present.
    pub fn trailing_bytes(&self) -> &[u8] {
        &self.trailing_bytes
    }

    /// Build metadata for a compute shader with no resources, signatures,
    /// ViewID, wave-size requirement or group-shared memory. Supply the
    /// version from the module's `dx.valver`, not the template's part.
    /// V0 and V1 do not encode thread-group size. V3 and V4 need the
    /// module's entry name; earlier versions ignore it.
    pub fn build_compute(
        thread_group_size: [u32; 3],
        version: RuntimeVersion,
        entry_name: &str,
    ) -> Result<Self, BuildError> {
        use RuntimeVersion::*;

        if thread_group_size.contains(&0) {
            return Err(BuildError::ZeroThreadDimension);
        }
        let mut strings = vec![0; 4];
        let v3 = if matches!(version, V3 | V4) {
            if entry_name.is_empty()
                || entry_name.as_bytes().contains(&0)
                || entry_name.len() > (u32::MAX - 5) as usize
            {
                return Err(BuildError::InvalidEntryName);
            }
            strings.truncate(1);
            strings.extend_from_slice(entry_name.as_bytes());
            strings.resize((strings.len() + 1).next_multiple_of(4), 0);
            Some(RuntimeInfo3 {
                entry_name_offset: 1,
            })
        } else {
            None
        };
        Ok(Self {
            runtime: RuntimeInfo {
                version,
                v0: RuntimeInfo0 {
                    stage_data: [0; 16],
                    min_wave_lanes: 0,
                    max_wave_lanes: u32::MAX,
                },
                v1: (version != V0).then_some(RuntimeInfo1 {
                    shader_stage: COMPUTE,
                    ..Default::default()
                }),
                v2: matches!(version, V2 | V3 | V4).then_some(RuntimeInfo2 { thread_group_size }),
                v3,
                v4: (version == V4).then_some(RuntimeInfo4 {
                    group_shared_bytes: 0,
                    flags: 0,
                }),
                extension: Vec::new(),
            },
            resources: Vec::new(),
            signatures: (version != V0).then_some(SignatureData {
                string_table: strings,
                ..Default::default()
            }),
            trailing_bytes: Vec::new(),
        })
    }

    /// Build compute PSV0 with explicitly supplied bindings. Other metadata
    /// has the same restrictions as [`Self::build_compute`].
    ///
    /// Keep bindings in DXIL module order within each class. The builder
    /// groups them in DXC order: CBV, sampler, SRV, then UAV. V0 and V1 use
    /// 16-byte records; later versions add the kind and flags (24 bytes).
    pub fn build_compute_with_resources(
        thread_group_size: [u32; 3],
        version: RuntimeVersion,
        entry_name: &str,
        bindings: &[ComputeResourceBinding],
    ) -> Result<Self, BuildError> {
        let mut psv = Self::build_compute(thread_group_size, version, entry_name)?;
        let has_kind = !matches!(version, RuntimeVersion::V0 | RuntimeVersion::V1);
        let mut records = Vec::with_capacity(bindings.len());
        for binding in bindings {
            if binding.first_register > binding.last_register {
                return Err(BuildError::InvalidResourceRange);
            }
            let (resource_type, resource_kind, flags) = binding.kind.fields()?;
            records.push((
                binding.kind.class_order(),
                ResourceBinding {
                    resource_type,
                    space: binding.space,
                    lower_bound: binding.first_register,
                    upper_bound: binding.last_register,
                    info1: has_kind.then_some(ResourceBindingInfo1 {
                        resource_kind,
                        flags,
                    }),
                    extension: Vec::new(),
                },
            ));
        }
        records.sort_by_key(|(class, _)| *class);
        psv.resources = records.into_iter().map(|(_, record)| record).collect();
        Ok(psv)
    }

    /// Encode the complete part payload, including extensions and trailing bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let r = &self.runtime;
        let mut out = Vec::new();
        put_words(&mut out, [r.version.size() + r.extension.len() as u32]);
        out.extend_from_slice(&r.v0.stage_data);
        put_words(&mut out, [r.v0.min_wave_lanes, r.v0.max_wave_lanes]);
        if let Some(info) = &r.v1 {
            out.extend([info.shader_stage, info.uses_view_id]);
            out.extend(info.stage_data);
            out.extend(info.signature_counts);
            out.push(info.input_vectors);
            out.extend(info.output_vectors);
        }
        if let Some(info) = &r.v2 {
            put_words(&mut out, info.thread_group_size);
        }
        if let Some(info) = &r.v3 {
            put_words(&mut out, [info.entry_name_offset]);
        }
        if let Some(info) = &r.v4 {
            put_words(&mut out, [info.group_shared_bytes, info.flags]);
        }
        out.extend_from_slice(&r.extension);

        put_words(&mut out, [self.resources.len() as u32]);
        if let Some(first) = self.resources.first() {
            let base = if first.info1.is_some() { 24 } else { 16 };
            put_words(&mut out, [base + first.extension.len() as u32]);
        }
        for res in &self.resources {
            put_words(
                &mut out,
                [
                    res.resource_type,
                    res.space,
                    res.lower_bound,
                    res.upper_bound,
                ],
            );
            if let Some(info) = &res.info1 {
                put_words(&mut out, [info.resource_kind, info.flags]);
            }
            out.extend_from_slice(&res.extension);
        }
        if let Some(sig) = &self.signatures {
            sig.write(&mut out);
        }
        out.extend_from_slice(&self.trailing_bytes);
        out
    }
}

impl SignatureData {
    fn parse(reader: &mut Reader<'_>, info: &RuntimeInfo1) -> Result<Self, ParseError> {
        let at = reader.offset;
        let len = reader.word()? as usize;
        if !len.is_multiple_of(4) {
            return Err(ParseError {
                kind: ErrorKind::StringTableSize,
                offset: at,
            });
        }
        let strings = reader.sub(len)?;
        if strings.bytes.last().is_some_and(|&last| last != 0) {
            return Err(ParseError {
                kind: ErrorKind::StringTableTerminator,
                offset: reader.offset - 1,
            });
        }
        let string_table = strings.rest()?;
        let count = reader.word()? as usize;
        let mut sig = Self {
            string_table,
            semantic_indices: reader.words(count)?,
            ..Default::default()
        };
        if info.signature_counts != [0; 3] {
            let stride = reader.stride(16, ErrorKind::SignatureStride)?;
            for (count, elements) in info.signature_counts.into_iter().zip([
                &mut sig.input,
                &mut sig.output,
                &mut sig.patch_or_primitive,
            ]) {
                *elements = reader.records(usize::from(count), stride, |mut record| {
                    Ok(SignatureElement {
                        semantic_name_offset: record.word()?,
                        semantic_index_offset: record.word()?,
                        rows: record.byte()?,
                        start_row: record.byte()?,
                        cols_and_start: record.byte()?,
                        semantic_kind: record.byte()?,
                        component_type: record.byte()?,
                        interpolation_mode: record.byte()?,
                        dynamic_mask_and_stream: record.byte()?,
                        reserved: record.byte()?,
                        extension: record.rest()?,
                    })
                })?;
            }
        }

        let stage = info.shader_stage;
        let streams = if stage == GEOMETRY { 4 } else { 1 };
        let patch_vectors = info.stage_data[0];
        let mask_words = |vectors| usize::from(vectors).div_ceil(8);
        let table_words = |input, output| usize::from(input) * 4 * mask_words(output);
        if info.uses_view_id != 0 {
            for i in 0..streams {
                sig.view_id_output_masks[i] = reader.words(mask_words(info.output_vectors[i]))?;
            }
            if matches!(stage, HULL | MESH) {
                sig.view_id_patch_or_primitive_mask = reader.words(mask_words(patch_vectors))?;
            }
        }
        if stage != MESH {
            for i in 0..streams {
                sig.input_to_output[i] =
                    reader.words(table_words(info.input_vectors, info.output_vectors[i]))?;
            }
        }
        if stage == HULL {
            sig.input_to_patch = reader.words(table_words(info.input_vectors, patch_vectors))?;
        }
        if stage == DOMAIN {
            sig.patch_to_output =
                reader.words(table_words(patch_vectors, info.output_vectors[0]))?;
        }
        Ok(sig)
    }

    fn write(&self, out: &mut Vec<u8>) {
        put_words(out, [self.string_table.len() as u32]);
        out.extend_from_slice(&self.string_table);
        put_words(out, [self.semantic_indices.len() as u32]);
        put_words(out, self.semantic_indices.iter().copied());
        let mut elements = [&self.input, &self.output, &self.patch_or_primitive]
            .into_iter()
            .flatten()
            .peekable();
        if let Some(first) = elements.peek() {
            put_words(out, [16 + first.extension.len() as u32]);
        }
        for elem in elements {
            put_words(out, [elem.semantic_name_offset, elem.semantic_index_offset]);
            out.extend([
                elem.rows,
                elem.start_row,
                elem.cols_and_start,
                elem.semantic_kind,
                elem.component_type,
                elem.interpolation_mode,
                elem.dynamic_mask_and_stream,
                elem.reserved,
            ]);
            out.extend_from_slice(&elem.extension);
        }
        put_words(
            out,
            self.view_id_output_masks
                .iter()
                .flatten()
                .chain(&self.view_id_patch_or_primitive_mask)
                .copied(),
        );
        put_words(
            out,
            self.input_to_output
                .iter()
                .flatten()
                .chain(&self.input_to_patch)
                .chain(&self.patch_to_output)
                .copied(),
        );
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn sub(&mut self, len: usize) -> Result<Self, ParseError> {
        let (head, tail) = self.bytes.split_at_checked(len).ok_or(ParseError {
            kind: ErrorKind::Truncated,
            offset: self.offset + self.bytes.len(),
        })?;
        let reader = Self {
            bytes: head,
            offset: self.offset,
        };
        self.bytes = tail;
        self.offset += len;
        Ok(reader)
    }

    fn field<const N: usize>(&mut self) -> Result<[u8; N], ParseError> {
        let mut field = [0; N];
        field.copy_from_slice(self.sub(N)?.bytes);
        Ok(field)
    }

    fn byte(&mut self) -> Result<u8, ParseError> {
        Ok(self.field::<1>()?[0])
    }

    fn word(&mut self) -> Result<u32, ParseError> {
        Ok(u32::from_le_bytes(self.field()?))
    }

    fn stride(&mut self, minimum: usize, kind: ErrorKind) -> Result<usize, ParseError> {
        let offset = self.offset;
        let stride = self.word()? as usize;
        if stride < minimum {
            return Err(ParseError { kind, offset });
        }
        Ok(stride)
    }

    fn words(&mut self, count: usize) -> Result<Vec<u32>, ParseError> {
        self.records(count, 4, |mut field| field.word())
    }

    fn records<T>(
        &mut self,
        count: usize,
        stride: usize,
        mut read: impl FnMut(Self) -> Result<T, ParseError>,
    ) -> Result<Vec<T>, ParseError> {
        let len = count.checked_mul(stride).ok_or(ParseError {
            kind: ErrorKind::Truncated,
            offset: self.offset + self.bytes.len(),
        })?;
        let mut table = self.sub(len)?;
        let mut result = table.reserve(count)?;
        for _ in 0..count {
            result.push(read(table.sub(stride)?)?);
        }
        Ok(result)
    }

    fn reserve<T>(&self, count: usize) -> Result<Vec<T>, ParseError> {
        let mut result = Vec::new();
        result.try_reserve_exact(count).map_err(|_| ParseError {
            kind: ErrorKind::Capacity,
            offset: self.offset,
        })?;
        Ok(result)
    }

    fn rest(self) -> Result<Vec<u8>, ParseError> {
        let mut result = self.reserve(self.bytes.len())?;
        result.extend_from_slice(self.bytes);
        Ok(result)
    }
}

fn put_words(out: &mut Vec<u8>, words: impl IntoIterator<Item = u32>) {
    out.extend(words.into_iter().flat_map(u32::to_le_bytes));
}
