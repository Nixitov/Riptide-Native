//! Native GFX10 programs that the console compiler stores in a `DXIL` part.
//!
//! An `XDAT` index after the program header lists blobs stored around the
//! bitcode; one or more of them hold native programs, zlib-packed (a vertex
//! shader can carry two: compiled for use with and without a geometry
//! shader). Layout as observed in shipped titles (index offsets are relative
//! to the part data):
//!
//! ```text
//! +0x18 "XDAT"  u32 entry count, u32 (0x24 seen), then per entry:
//!               u32 kind, u32 offset, u32 size
//! kind 0x0d     "XBCH" u32 version (3), u64 packed size, u64 unpacked size,
//!               zlib stream
//! unpacked      "FSSM" u32 version (0x101), u64 payload size, payload
//! payload +0x00 u64 graphics slot count (6)
//!         +0x08 u64 record offsets: LS HS ES GS VS PS (0x08..0x30),
//!               mesh 0x48, compute 0x60; unused ones are 0xDEADBEEF_DEADBEEF
//! record  +0x00 u64 code offset, +0x08 u64 code size (payload-relative),
//!         +0x14 u32 flags: bit 5 wave32 (else wave64)
//!         +0x28 u64 root layout table, +0x30 u64 used-resource table
//!               (payload-relative), +0x38 u32 and +0x3c u32 their counts
//!         +0x50 u32 bits 0-9 VGPRs used, bits 20-27 SGPRs used
//! layout  20 B: u32 root type, u32 table offset (dwords), u32 user SGPRs,
//!               u32 base register, u8 first user-data dword, u8 root slot,
//!               u16 0
//! used    20 B: u8 resource type, u8 root type, u16 0, u32 table offset
//!               (dwords), u32 lower bound, u32 stride, u8 descriptor
//!               dwords, u8 first user-data dword, u8 root slot, u8 0
//! ```
//!
//! Stage data follows the record; offsets from its end (E = record + 0x54):
//!
//! ```text
//! PS  E+0x24  32 inputs of 8 B: u8 usage, u8 signature row, u8 channel
//!             mask, u8 attribute (v_interp `attr`), u8 default, u8 second
//!             row (of a packed pair), u8 parameter slot, u8 flags (bit 0
//!             flat, 1 linear, 3 fp16, 4 fp16 packed); E+0x124 u32 count
//!     E+0x134 u32 SPI_PS_INPUT_ADDR, E+0x138 u32 DB_SHADER_CONTROL
//!     E+0x148 u32 export patch size (dwords), E+0x14c 8 patches, one per
//!             MRT: u32 code offset (dwords, -1 none), then the export code
//!             for each color format in 10 slots of 10 dwords (ZERO, 32_R,
//!             32_GR, 32_AR, FP16, UNORM16, SNORM16, UINT16, SINT16, 32_ABGR)
//! VS  E+0x24  32 inputs of 5 B: u8 usage, u8 row, u8 channel mask, u8 VGPR
//!             of channel 0 (channel k in VGPR + k), u8 highest channel;
//!             E+0xc4 u32 count
//!     E+0xc8  32 outputs of 6 B: u8 usage, u8 row, u8 parameter (`exp
//!             param<n>`), u8 row again, u8 slot, u8 flags (bit 0 fp16,
//!             bit 1 two fp16 values per dword); E+0x188 u32 count
//! CS  E+0x24  u32 COMPUTE_PGM_RSRC2, E+0x28 u32 x3 thread-group size
//! MS  E+0xc8  outputs as VS, E+0x188 count; the param byte's bit 7 marks a
//!             per-primitive output (`PSG1` row); the 3 bytes more are the
//!             second row of a packed pair, a slot, flags (bit 0 fp16, bit 1
//!             two fp16 elements packed)
//!     E+0x18c u32 SPI_VS_OUT_CONFIG, SPI_SHADER_POS_FORMAT,
//!             PA_CL_VS_OUT_CNTL, VGT_STRMOUT_CONFIG, SPI_SHADER_PGM_RSRC2_GS,
//!             VGT_GS_OUT_PRIM_TYPE, VGT_GS_INSTANCE_CNT, SPI_SHADER_IDX_FORMAT
//!     E+0x448 u16 thread-group size in lanes, u16 maximum vertices,
//!             u16 maximum primitives, u8 user SGPRs, u8 output topology
//!             (2 triangles); code follows at E+0x45c
//! record +0x4c u32 LDS bytes (`lds_byte_size`; mesh programs read it here)
//! ```
//!
//! Rows are registers of the container's signature parts (`ISG1`, `OSG1`).
//! Merged stages keep their stage data in another layout (not read).
//!
//! Other kinds seen: 0x07 program header + bitcode (or a stub when stripped),
//! 0x0a `xbop` (compiler options), 0x0e a table not decoded yet, 0x10 and
//! 0x12 16-byte blobs (0x10 is the shader hash).
//! Unknown versions are rejected so a format change shows up as an error.

use crate::ShaderError::{self, Malformed};
use crate::dxbc::{u32_at, u64_at};

const XDAT_OFFSET: usize = 0x18;
const MAX_XDAT_ENTRIES: usize = 64;
const KIND_NATIVE: u32 = 0x0d;
const XBCH_VERSION: u32 = 3;
const XBCH_HEADER: usize = 0x18;
const FSSM_VERSION: u32 = 0x101;
const FSSM_HEADER: usize = 0x10;
const GRAPHICS_SLOT_COUNT: u64 = 6;
/// Where each stage's record offset sits in the FSSM payload.
const SLOTS: [(HwStage, usize); 8] = [
    (HwStage::Ls, 0x08),
    (HwStage::Hs, 0x10),
    (HwStage::Es, 0x18),
    (HwStage::Gs, 0x20),
    (HwStage::Vs, 0x28),
    (HwStage::Ps, 0x30),
    (HwStage::Ms, 0x48),
    (HwStage::Cs, 0x60),
];
const ABSENT: u64 = 0xDEAD_BEEF_DEAD_BEEF;
const RECORD_SIZE: u64 = 0x54;
const RECORD_FLAGS: usize = 0x14;
const FLAG_WAVE32: u32 = 1 << 5;
const RECORD_REGS: usize = 0x50;
const RECORD_LAYOUT: usize = 0x28;
const RECORD_USED: usize = 0x30;
const RECORD_COUNTS: usize = 0x38;
const ENTRY_SIZE: u64 = 20;
const MAX_SEMANTICS: u32 = 32;
const PS_INPUTS: usize = 0x24;
const PS_INPUT_COUNT: usize = 0x124;
const PS_INPUT_ADDR: usize = 0x134;
const PS_DB_SHADER_CONTROL: usize = 0x138;
const PS_PATCH_SIZE: usize = 0x148;
const PS_PATCHES: usize = 0x14c;
const PATCH_SLOT_DWORDS: usize = 10;
/// The variant that exports every channel as a raw 32-bit value.
const PATCH_FULL: usize = 9;
const PATCH_BYTES: usize = 4 + 10 * PATCH_SLOT_DWORDS * 4;
const MRTS: usize = 8;
const VS_INPUTS: usize = 0x24;
const VS_INPUT_COUNT: usize = 0xc4;
const VS_OUTPUTS: usize = 0xc8;
const VS_OUTPUT_COUNT: usize = 0x188;
const CS_RSRC2: usize = 0x24;
const CS_THREADS: usize = 0x28;
const RECORD_LDS: usize = 0x4c;
const MS_CLIP_CNTL: usize = 0x194;
const MS_INFO: usize = 0x448;
const FSPX_VERSION: u32 = 1;
const FSPX_HEADER: usize = 0x10;
const FSPX_PACKET: u32 = 0;
const FSPX_CODE: u32 = 6;
const FSPX_METADATA: u32 = 7;
const PACKET_THREADS: usize = 0x0c;
const PACKET_FLAGS: usize = 0x12;
const PACKET_WAVE32: u16 = 1 << 4;
const PACKET_RSRC1: usize = 0x14;
const PACKET_RSRC2: usize = 0x18;
const FSPX_RECORDS: usize = 0x18;
const FSPX_RECORD: usize = 32;
/// Unpacked blobs are a few KiB; refuse to allocate for absurd sizes.
const MAX_UNPACKED: u64 = 16 << 20;

/// Hardware shader stage a native program runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HwStage {
    Ls,
    Hs,
    Es,
    Gs,
    Vs,
    Ps,
    /// Mesh shader.
    Ms,
    Cs,
}

impl HwStage {
    /// The SGPR holding user-data dword `index`: merged stages (and mesh
    /// shaders, which run as one) have 8 system SGPRs first.
    pub fn user_sgpr(self, index: u8) -> u8 {
        match self {
            HwStage::Ls | HwStage::Hs | HwStage::Es | HwStage::Gs | HwStage::Ms => index + 8,
            HwStage::Vs | HwStage::Ps | HwStage::Cs => index,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeProgram {
    pub stage: HwStage,
    /// Runs as 64 lanes per wave (else 32); sizes lane masks.
    pub wave64: bool,
    /// VGPRs the program uses (v0 up to this), the bound of indexed access.
    pub vgprs: u16,
    /// Where the root signature's parameters arrive (user SGPRs).
    pub layout: Vec<RootParam>,
    /// The descriptors the program reads, by root parameter.
    pub used: Vec<UsedResource>,
    pub io: StageIo,
    /// GFX10 machine code, as stored.
    pub code: Vec<u8>,
}

impl NativeProgram {
    /// The code with each render target's export patched for its full
    /// 32-bit format, so exports carry the shader's values unconverted (as
    /// the console does at pipeline creation for that format).
    pub fn patched_code(&self) -> Vec<u8> {
        let mut code = self.code.clone();
        if let StageIo::Ps { patches, .. } = &self.io {
            for p in patches {
                let at = p.offset as usize * 4;
                for (i, word) in p.code.iter().enumerate() {
                    code[at + 4 * i..at + 4 * i + 4].copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        code
    }
}

/// What a semantic is, as the stage data names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Usage {
    Generic,
    ClipDistance,
    Other(u8),
}

impl Usage {
    fn from_raw(raw: u8) -> Self {
        match raw {
            6 => Usage::Generic,
            7 => Usage::ClipDistance,
            n => Usage::Other(n),
        }
    }
}

/// A pixel shader input: what `v_interp` of attribute `attr` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PsInput {
    pub usage: Usage,
    /// Register in the input signature.
    pub row: u8,
    pub mask: u8,
    pub attr: u8,
    pub flat: bool,
    pub fp16: bool,
    /// Two 16-bit values per dword ([`VsOutput::pack2`]); `row2` is the
    /// second element's register.
    pub pack2: bool,
    pub row2: u8,
}

/// A vertex attribute the fetch shader loads: channel k into VGPR `vgpr + k`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VsInput {
    pub usage: Usage,
    pub row: u8,
    pub mask: u8,
    pub vgpr: u8,
}

/// What `exp param<param>` of a vertex shader writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VsOutput {
    pub usage: Usage,
    /// Register in the output signature.
    pub row: u8,
    pub param: u8,
    /// 16-bit values, one per dword (low half) unless `pack2`: then two per
    /// dword, channel c of this row in dword c / 2 (odd channels in the
    /// high half), then a second 16-bit row from the next whole dword (the
    /// next 16-bit row of the signature no entry names).
    pub fp16: bool,
    pub pack2: bool,
}

/// The export code of one render target for its full 32-bit format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPatch {
    pub mrt: u8,
    /// Where it goes in the code, in dwords.
    pub offset: u32,
    pub code: Vec<u32>,
}

/// Inputs and outputs, for the stages whose stage data is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StageIo {
    #[default]
    None,
    Vs {
        inputs: Vec<VsInput>,
        outputs: Vec<VsOutput>,
    },
    Ps {
        inputs: Vec<PsInput>,
        /// `SPI_PS_INPUT_ADDR`: which system values arrive in VGPRs.
        input_addr: u32,
        /// `DB_SHADER_CONTROL`: depth export, kill.
        db_shader_control: u32,
        patches: Vec<ExportPatch>,
    },
    Cs(ComputeIo),
    Ms(MeshIo),
}

/// A mesh program's outputs and limits. It runs as one hardware NGG stage:
/// lane n of the group (`threads` lanes) exports vertex n (`exp pos`,
/// `exp param`) and primitive n (`exp prim`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshIo {
    /// `exp param<n>` targets; `param` bit 7 set: a per-primitive output,
    /// `row` then a row of the primitive signature (`PSG1`).
    pub outputs: Vec<VsOutput>,
    /// `PA_CL_VS_OUT_CNTL`: which clip and cull distances `pos1+` carry.
    pub clip_cntl: u32,
    /// Thread-group size in lanes (the HLSL group rounded up to waves).
    pub threads: u32,
    pub max_vertices: u32,
    pub max_primitives: u32,
    /// 1 lines, 2 triangles.
    pub topology: u8,
    pub lds_bytes: u32,
}

/// A compute program's dispatch settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputeIo {
    /// `COMPUTE_PGM_RSRC2`: user SGPRs, which system SGPRs and VGPRs
    /// follow them, LDS size.
    pub rsrc2: u32,
    /// Thread-group size (`numthreads`).
    pub threads: [u32; 3],
}

impl ComputeIo {
    /// User SGPRs before the system ones.
    pub fn user_sgprs(&self) -> u8 {
        (self.rsrc2 >> 1 & 0x1F) as u8
    }

    /// The SGPR of each enabled thread-group id component, in order after
    /// the user SGPRs, then the thread-group info SGPR if enabled.
    pub fn system_sgprs(&self) -> ([Option<u8>; 3], Option<u8>) {
        let mut next = self.user_sgprs();
        let mut take = |bit: u32| {
            (self.rsrc2 >> bit & 1 != 0).then(|| {
                next += 1;
                next - 1
            })
        };
        let ids = [take(7), take(8), take(9)];
        (ids, take(10))
    }

    /// SGPRs the hardware initializes: the user SGPRs, the enabled system
    /// ones, then the scratch wave offset when scratch is enabled (bit 0).
    /// The ones above hold whatever the previous wave left.
    pub fn initialized_sgprs(&self) -> u8 {
        let (ids, info) = self.system_sgprs();
        let end = ids.into_iter().chain([info]).flatten().map(|s| s + 1).max();
        end.unwrap_or(0).max(self.user_sgprs()) + (self.rsrc2 & 1) as u8
    }

    /// Thread id components in v0, v1, v2 (1 to 3).
    pub fn thread_id_vgprs(&self) -> u8 {
        (self.rsrc2 >> 11 & 3) as u8 + 1
    }

    /// LDS bytes per thread group (512-byte granules).
    pub fn lds_bytes(&self) -> u32 {
        (self.rsrc2 >> 15 & 0x1FF) * 512
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootType {
    Constants,
    /// A 64-bit buffer address.
    Descriptor,
    /// The 32-bit heap address of a descriptor table range.
    Table,
    /// A sampler the root signature fixes.
    ImmediateSampler,
    /// The 32-bit address of the CBV/SRV/UAV heap (SM 6.6 dynamic resources).
    ResourceHeap,
    /// The 32-bit address of the sampler heap.
    SamplerHeap,
    Other(u32),
}

impl RootType {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => RootType::Constants,
            1 => RootType::Descriptor,
            3 => RootType::Table,
            4 => RootType::ImmediateSampler,
            5 => RootType::ResourceHeap,
            6 => RootType::SamplerHeap,
            n => RootType::Other(n),
        }
    }
}

/// One root parameter (or table range) and the user SGPRs holding it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootParam {
    pub root: RootType,
    /// Of the range within its table.
    pub table_offset_dwords: u32,
    /// User SGPRs from `user_data` on.
    pub sgprs: u32,
    /// Shader register of the first descriptor (`b`/`t`/`u`/`s` number).
    pub base_register: u32,
    /// First user-data dword ([`HwStage::user_sgpr`]).
    pub user_data: u8,
    /// Index of the parameter in the root signature.
    pub slot: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceType {
    Srv,
    Sampler,
    Cbv,
    Uav,
    Other(u8),
}

/// A descriptor range the program reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsedResource {
    pub kind: ResourceType,
    pub root: RootType,
    pub table_offset_dwords: u32,
    /// Shader register of the first descriptor read.
    pub lower_bound: u32,
    pub stride: u32,
    /// Size of the descriptor (4 or 8).
    pub dwords: u8,
    pub user_data: u8,
    pub slot: u8,
}

/// The native programs in a `DXIL` part's data, or in an `ACCC` part's
/// ([`fspx_program`]); empty for the PC layout.
pub fn native_programs(part: &[u8]) -> Result<Vec<NativeProgram>, ShaderError> {
    if part.starts_with(b"FSPX") {
        return Ok(vec![fspx_program(part)?]);
    }
    if part.get(XDAT_OFFSET..XDAT_OFFSET + 4) != Some(b"XDAT") {
        return Ok(Vec::new());
    }
    let count = u32_at(part, XDAT_OFFSET + 4)? as usize;
    if count > MAX_XDAT_ENTRIES {
        return Err(Malformed("implausible XDAT entry count"));
    }
    let mut out = Vec::new();
    for i in 0..count {
        let at = XDAT_OFFSET + 12 + 12 * i;
        if u32_at(part, at)? != KIND_NATIVE {
            continue;
        }
        let offset = u32_at(part, at + 4)?.into();
        let size = u32_at(part, at + 8)?.into();
        let blob = bytes(part, offset, size).ok_or(Malformed("XDAT entry out of bounds"))?;
        out.extend(programs(&unpack(blob)?)?);
    }
    Ok(out)
}

/// The compute program of an `ACCC` part, which a container carries in place
/// of `DXIL` when another compiler made the native code (the AMD
/// FidelityFX upscaler's shaders). Layout as observed (offsets from "FSPX"):
///
/// ```text
/// +0x00 "FSPX" u32 version (1), u32 entry count, u32 size; entries of 16 B
///       from +0x10: u32 kind, u32 offset, u32 size, u32 0
/// kind 0  pipeline registers, 0x1c B: +0x0c u16 x3 thread-group size,
///         +0x12 u16 flags (bit 4 wave32), +0x14 COMPUTE_PGM_RSRC1,
///         +0x18 COMPUTE_PGM_RSRC2
/// kind 1  pipeline metadata (a hash); kind 6 the GFX10 code
/// kind 7  program metadata: u32 0x403, u32 size - 0x14, u32 code dwords,
///         u64 0, u8 0x40, u8 first user-data dword, u8 count of 0x41
///         records, u8 0; then 32-byte records from +0x18, each a u32 tag:
///   0x41  a resource the code reads: u8 resource type (as FSSM's used
///         entries), u8 root type, u16 0, u32 table offset (dwords), u32
///         register, u32 view dimension (1 buffer, 4 2D, 0 root view),
///         u8 descriptor dwords, u8 user-data dword, u8 root slot, u8 0,
///         u32 -1, u32 0
///   0x42  a view declaration: u32 0, u8 1, u8 class (0 SRV, 1 UAV),
///         u8 resource kind (DXIL's), u8 0, u32 register
///   0x43  the shader hash (16 B); the last record
/// ```
pub fn fspx_program(part: &[u8]) -> Result<NativeProgram, ShaderError> {
    if u32_at(part, 4)? != FSPX_VERSION {
        return Err(Malformed("unknown FSPX version"));
    }
    let count = u32_at(part, 8)? as usize;
    if count > MAX_XDAT_ENTRIES {
        return Err(Malformed("implausible FSPX entry count"));
    }
    let entry = |kind: u32| -> Result<&[u8], ShaderError> {
        for i in 0..count {
            let at = FSPX_HEADER + 16 * i;
            if u32_at(part, at)? == kind {
                let (offset, size) = (u32_at(part, at + 4)?, u32_at(part, at + 8)?);
                return bytes(part, offset.into(), size.into())
                    .ok_or(Malformed("FSPX entry out of bounds"));
            }
        }
        Err(Malformed("FSPX entry missing"))
    };
    let packet = entry(FSPX_PACKET)?;
    let code = entry(FSPX_CODE)?;
    let meta = entry(FSPX_METADATA)?;
    if u32_at(meta, 8)? as usize * 4 != code.len() {
        return Err(Malformed("FSPX code size disagrees"));
    }
    let wave64 = u16_at(packet, PACKET_FLAGS)? & PACKET_WAVE32 == 0;
    // VGPRs in granules of 4 (wave64) or 8 (wave32).
    let granules = (u32_at(packet, PACKET_RSRC1)? & 0x3F) + 1;
    let vgprs = (granules * if wave64 { 4 } else { 8 }).min(256) as u16;
    let threads = |i: usize| u16_at(packet, PACKET_THREADS + 2 * i).map(u32::from);
    let mut layout: Vec<RootParam> = Vec::new();
    let mut used = Vec::new();
    for e in meta
        .get(FSPX_RECORDS..)
        .unwrap_or(&[])
        .as_chunks::<FSPX_RECORD>()
        .0
    {
        match e[0] {
            0x41 => {}
            0x42 => continue,
            0x43 => break,
            _ => return Err(Malformed("unknown FSPX metadata record")),
        }
        let root = RootType::from_raw(e[5].into());
        let u = UsedResource {
            kind: match e[4] {
                0 => ResourceType::Srv,
                1 => ResourceType::Sampler,
                2 => ResourceType::Cbv,
                3 => ResourceType::Uav,
                n => ResourceType::Other(n),
            },
            root,
            table_offset_dwords: le32(e, 8),
            lower_bound: le32(e, 12),
            stride: 0,
            dwords: e[20],
            user_data: e[21],
            slot: e[22],
        };
        let sgprs = match root {
            // A table or heap parameter is one 32-bit address.
            RootType::Table | RootType::ResourceHeap | RootType::SamplerHeap => 1,
            RootType::Descriptor => 2,
            // Root constants occupy their dword count, as the graphics path's
            // `slot57_sgprs` defines.
            RootType::Constants => u32::from(e[20]),
            // The code holds its words; no user data.
            RootType::ImmediateSampler => 0,
            _ => return Err(Malformed("an FSPX resource of an unknown root type")),
        };
        if sgprs > 0 && !layout.iter().any(|p| p.slot == u.slot) {
            layout.push(RootParam {
                root,
                table_offset_dwords: 0,
                sgprs,
                base_register: u.lower_bound,
                user_data: u.user_data,
                slot: u.slot,
            });
        }
        used.push(u);
    }
    Ok(NativeProgram {
        stage: HwStage::Cs,
        wave64,
        vgprs,
        layout,
        used,
        io: StageIo::Cs(ComputeIo {
            rsrc2: u32_at(packet, PACKET_RSRC2)?,
            threads: [threads(0)?, threads(1)?, threads(2)?],
        }),
        code: code.to_vec(),
    })
}

/// Assemble the four console pipeline packets (kind 0 pipeline registers,
/// kind 1 hash, kind 6 GFX10 code, kind 7 metadata) into the `FSPX` form
/// [`fspx_program`] reads. The slot-67 `ConsolePipeline` description hands the
/// packets separately; this is the inverse of that split and is offline-only.
pub fn fspx_from_packets(packet: &[u8], hash: &[u8], code: &[u8], metadata: &[u8]) -> Vec<u8> {
    let parts: [(u32, &[u8]); 4] = [
        (FSPX_PACKET, packet),
        (1, hash),
        (FSPX_CODE, code),
        (FSPX_METADATA, metadata),
    ];
    let base = FSPX_HEADER + 16 * parts.len();
    let total = base + parts.iter().map(|(_, data)| data.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"FSPX");
    out.extend_from_slice(&FSPX_VERSION.to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    let mut offset = base;
    for (kind, data) in parts {
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        offset += data.len();
    }
    for (_, data) in parts {
        out.extend_from_slice(data);
    }
    out
}

/// One resource record of the version-2 graphics metadata (slot-57 pair3/pair5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsResource {
    pub kind: u8,
    pub root: u8,
    pub table_offset_dwords: u32,
    pub register: u32,
    pub dwords: u8,
    pub user_data: u8,
    pub slot: u8,
}

/// One view-declaration record of the version-2 graphics metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsView {
    pub class: u8,
    pub kind: u8,
    pub register: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsMetadata {
    pub resources: Vec<GraphicsResource>,
    pub views: Vec<GraphicsView>,
    pub hash: [u8; 16],
}

/// Decode the version-2 graphics metadata of a slot-57 pair3/pair5: a 16-byte
/// header (version 2, `len - 0x0c`, `0x76`, `0x40 | first_user | count | 0`)
/// and `count` 32-byte `0x41` (resource) / `0x42` (view) / `0x43` (hash)
/// records from `+0x10`. The record fields match the FSPX metadata.
pub fn graphics_metadata_v2(part: &[u8]) -> Result<GraphicsMetadata, ShaderError> {
    if u32_at(part, 0)? != 2 {
        return Err(Malformed("unknown graphics metadata version"));
    }
    if u32_at(part, 4)? as usize != part.len().saturating_sub(0x0c) {
        return Err(Malformed("graphics metadata size disagrees"));
    }
    // +0x08 is not a constant: the Run 492 corpus has 0x36, 0x46, 0x66,
    // 0x76, 0x86, ... (every observed value has low nibble 6). Its meaning is
    // unknown; nothing below reads it. Run 437 read 0x76 as a tag.
    u32_at(part, 8)?;
    let header = part
        .get(0x0c..0x10)
        .ok_or(Malformed("graphics metadata header"))?;
    if header[0] != 0x40 {
        return Err(Malformed("graphics metadata marker"));
    }
    let first_user = header[1];
    let count = header[2] as usize;
    if count > MAX_XDAT_ENTRIES {
        return Err(Malformed("implausible graphics metadata count"));
    }
    let records = part
        .len()
        .saturating_sub(FSPX_HEADER)
        .checked_div(FSPX_RECORD)
        .ok_or(Malformed("graphics metadata size"))?;
    let mut resources = Vec::new();
    let mut views = Vec::new();
    let mut hash = None;
    for index in 0..records {
        let at = FSPX_HEADER + FSPX_RECORD * index;
        let e = part
            .get(at..at + FSPX_RECORD)
            .ok_or(Malformed("graphics metadata record"))?;
        match e[0] {
            0x41 => resources.push(GraphicsResource {
                kind: e[4],
                root: e[5],
                table_offset_dwords: le32(e, 8),
                register: le32(e, 12),
                dwords: e[20],
                user_data: e[21],
                slot: e[22],
            }),
            0x42 => views.push(GraphicsView {
                class: e[9],
                kind: e[10],
                register: le32(e, 12),
            }),
            0x43 => {
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(&e[4..20]);
                hash = Some(bytes);
                break;
            }
            _ => return Err(Malformed("unknown graphics metadata record")),
        }
    }
    let _ = first_user;
    Ok(GraphicsMetadata {
        resources,
        views,
        hash: hash.ok_or(Malformed("graphics metadata hash missing"))?,
    })
}

/// The descriptor offsets of the six slot-57 packets (Run 435/436 map).
/// Only the two metadata offsets and the code slots are used here; pair0
/// (state) and pair1 (input layout) are recorded in the plan doc, not decoded.
const SLOT57_PS_META: usize = 0x38;
const SLOT57_VS_META: usize = 0x58;

/// An option the six packets do not carry. Every field is an assumption the
/// caller states, not a decoded field; `docs/plans` lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot57AssembleOptions {
    /// FSSM record flag bit 5 for the vertex stage (wave32 when set).
    pub vs_wave32: bool,
    /// FSSM record flag bit 5 for the pixel stage.
    pub ps_wave32: bool,
    /// FSSM record +0x50 bits 0-9: VGPRs the program uses.
    pub vgprs: u16,
    /// The pixel output's bound RTV formats, console enums from the PSO.
    pub rtv_formats: [u32; 8],
    /// Bound render targets; 0 leaves the pixel output signature absent.
    pub num_render_targets: u32,
}

impl Default for Slot57AssembleOptions {
    fn default() -> Self {
        Self {
            vs_wave32: false,
            ps_wave32: true,
            vgprs: 28,
            rtv_formats: [0; 8],
            num_render_targets: 0,
        }
    }
}

/// A field the six packets do not decode, named with the descriptor offset it
/// would have and the record hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot57Unknown {
    /// The six-packet record's hash (blake3 prefix, the unique-dump name).
    pub record: String,
    pub field: String,
    /// Byte offset of the packet in the 0x68-byte descriptor.
    pub offset: usize,
    /// Packet size, 0 when the packet is absent.
    pub size: usize,
    /// Byte offset of the field inside the packet at `offset`.
    pub in_packet: usize,
}

impl std::fmt::Display for Slot57Unknown {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "slot57 record {}: {} at +0x{:02x}+0x{:02x} ({} B) is not decoded",
            self.record, self.field, self.offset, self.in_packet, self.size
        )
    }
}

impl std::error::Error for Slot57Unknown {}

/// The export indices the console code names: vertex parameter slots
/// (`exp param<n>`), pixel attribute indices (`v_interp ... attr<n>`) and the
/// VGPRs the interpolations read. The six packets carry no semantics, only
/// the indices; the console links the two stages by index.
#[derive(Debug, Default)]
struct Slot57Exports {
    params: Vec<u8>,
    attrs: Vec<u8>,
    colors: Vec<(u8, u8)>,
    bary_vgprs: Vec<u16>,
}

fn slot57_exports(code: &[u8]) -> Slot57Exports {
    let mut exports = Slot57Exports::default();
    let Ok(instructions) = crate::gfx10::decode(code) else {
        return exports;
    };
    for instruction in instructions {
        match instruction.fields(true) {
            crate::gfx10::Fields::Exp { target, src, .. } => {
                if (32..=63).contains(&target) {
                    exports.params.push(target - 32);
                } else {
                    let mask = src.iter().enumerate().fold(0u8, |mask, (ch, op)| {
                        if op.is_some() { mask | 1 << ch } else { mask }
                    });
                    exports.colors.push((target, mask));
                }
            }
            crate::gfx10::Fields::Vintrp { src, attr, .. } => {
                if let crate::gfx10::Operand::Attr { index, .. } = attr {
                    exports.attrs.push(index);
                }
                if let crate::gfx10::Operand::Vector { reg, .. } = src {
                    exports.bary_vgprs.push(reg);
                }
            }
            // The fp16 interpolation forms are VALU, not VINTRP: the attr is
            // the first source (`v_interp_p1ll_f16 s, v, attr`) and the
            // barycentric VGPR the second. The 32-bit VINTRP forms above do
            // not collect them, so their attributes were missing from the
            // synthesised pixel inputs (Run 504: all 3,808 interp refusals).
            crate::gfx10::Fields::Valu(v)
                if matches!(
                    instruction.name(),
                    Some("v_interp_p1ll_f16" | "v_interp_p2_f16")
                ) =>
            {
                if let Some(crate::gfx10::Operand::Attr { index, .. }) = v.src.first() {
                    exports.attrs.push(*index);
                }
                if let Some(crate::gfx10::Operand::Vector { reg, .. }) = v.src.get(1) {
                    exports.bary_vgprs.push(*reg);
                }
            }
            _ => {}
        }
    }
    exports.params.sort_unstable();
    exports.params.dedup();
    exports.attrs.sort_unstable();
    exports.attrs.dedup();
    exports
}

/// The first pixel attribute with no vertex output at the same index. The
/// console links the two stages by index; a mismatch cannot be assembled.
fn slot57_missing_output(attrs: &[u8], params: &[u8]) -> Option<u8> {
    attrs.iter().copied().find(|attr| !params.contains(attr))
}

/// An FSSM stage data. The six packets carry no signature tables, so the
/// export indices are *synthesised* into them (Run 499): a vertex output per
/// `exp param<n>` (`TEXCOORD<n>`, row n), a pixel input per interpolated
/// attribute (`TEXCOORD<n>`, row n, so the index correspondence holds), and
/// the pixel's barycentric VGPR mask covering the VGPRs the code reads. The
/// names are not in any packet; the console links the stages by index.
fn slot57_stage_data(stage: HwStage, exports: &Slot57Exports) -> Vec<u8> {
    let mut data = vec![0; PS_PATCHES + MRTS * PATCH_BYTES];
    for mrt in 0..MRTS {
        let at = PS_PATCHES + mrt * PATCH_BYTES;
        data[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    match stage {
        HwStage::Vs => {
            for (index, &param) in exports.params.iter().enumerate() {
                let at = VS_OUTPUTS + 6 * index;
                data[at] = 0;
                data[at + 1] = param;
                data[at + 2] = param;
                data[at + 3] = param;
                data[at + 4] = 0;
                data[at + 5] = 0;
            }
            data[VS_OUTPUT_COUNT..VS_OUTPUT_COUNT + 4]
                .copy_from_slice(&(exports.params.len() as u32).to_le_bytes());
        }
        HwStage::Ps => {
            for (index, &attr) in exports.attrs.iter().enumerate() {
                let at = PS_INPUTS + 8 * index;
                data[at] = 0;
                data[at + 1] = attr;
                data[at + 2] = 0xF;
                data[at + 3] = attr;
                data[at + 6] = attr;
            }
            data[PS_INPUT_COUNT..PS_INPUT_COUNT + 4]
                .copy_from_slice(&(exports.attrs.len() as u32).to_le_bytes());
            let max = exports.bary_vgprs.iter().copied().max().unwrap_or(0);
            data[PS_INPUT_ADDR..PS_INPUT_ADDR + 4]
                .copy_from_slice(&crate::io::barycentric_mask(max).to_le_bytes());
        }
        _ => {}
    }
    data
}

/// The user SGPRs a root parameter occupies, from the root type's width:
/// a table or heap is the 32-bit heap address (1), a descriptor the 64-bit
/// address (2), root constants one per dword, an immediate sampler none
/// (it lives in the root signature). `None` for a root type with no known
/// width: the assembler then names the record and the field.
fn slot57_sgprs(root: u8, dwords: u8) -> Option<u32> {
    Some(match root {
        3 | 5 | 6 => 1,
        1 => 2,
        0 => u32::from(dwords),
        4 => 0,
        _ => return None,
    })
}

fn slot57_slot(stage: HwStage) -> usize {
    SLOTS
        .iter()
        .find(|(slot_stage, _)| *slot_stage == stage)
        .map(|(_, at)| *at)
        .expect("vertex and pixel have FSSM slots")
}

fn slot57_xbch(unpacked: &[u8]) -> Vec<u8> {
    let mut buffer = vec![0u8; zlib_rs::compress_bound(unpacked.len())];
    let (stream, _) =
        zlib_rs::compress_slice(&mut buffer, unpacked, zlib_rs::DeflateConfig::new(6));
    let mut out = b"XBCH".to_vec();
    out.extend_from_slice(&XBCH_VERSION.to_le_bytes());
    out.extend_from_slice(&(stream.len() as u64).to_le_bytes());
    out.extend_from_slice(&(unpacked.len() as u64).to_le_bytes());
    out.extend_from_slice(stream);
    out
}

/// A `DXIL` part: program header, a one-entry XDAT index, then the XBCH blob.
fn slot57_part(blob: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; XDAT_OFFSET];
    out.extend_from_slice(b"XDAT");
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0x24u32.to_le_bytes());
    let offset = (XDAT_OFFSET + 4 + 4 + 4 + 12) as u32;
    for value in [KIND_NATIVE, offset, blob.len() as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(blob);
    out
}

/// A `DXBC` with the given parts (the test helper's framing, production here
/// because the assembler needs it offline).
fn slot57_container(parts: &[(crate::dxbc::FourCC, &[u8])]) -> Vec<u8> {
    let table = 0x20 + 4 * parts.len();
    let total = table + parts.iter().map(|(_, data)| 8 + data.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let mut offset = table;
    for (_, data) in parts {
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += 8 + data.len();
    }
    for (fourcc, data) in parts {
        out.extend_from_slice(&fourcc.0);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

/// Which program of the record to assemble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot57Stage {
    /// pair4 code with pair5 metadata (`exp pos0/param*`).
    Vertex,
    /// pair2 code with pair3 metadata (`exp mrt*`).
    Pixel,
}

impl Slot57Stage {
    fn hw(self) -> HwStage {
        match self {
            Self::Vertex => HwStage::Vs,
            Self::Pixel => HwStage::Ps,
        }
    }

    fn code_offset(self) -> usize {
        match self {
            Self::Vertex => 0x48,
            Self::Pixel => 0x28,
        }
    }
}

/// Assemble one slot-57 six-packet record into the container the offline
/// translator accepts: a `DXBC` with a `DXIL` part (`XDAT` + `XBCH` zlib of an
/// `FSSM` payload), the stage metadata's `HASH`, and the version-2 metadata
/// verbatim in an `SP57` part. Offline only; the runtime keeps its own path.
pub fn assemble_slot57(
    pairs: &[&[u8]; 6],
    stage: Slot57Stage,
    options: Slot57AssembleOptions,
) -> Result<Vec<u8>, Slot57Unknown> {
    assemble_slot57_with_signature(pairs, stage, options, None)
}

/// The flags word of a serialized root signature: the `RTS0` part's data
/// `+0x14`. Verified against D3D12's own deserializer in Run 496 (the same
/// blob reports `flags=0x801`).
fn slot57_rts0_flags(blob: &[u8]) -> Option<(u32, usize)> {
    let at = blob.windows(4).position(|window| window == b"RTS0")?;
    let flags_at = at + 8 + 0x14;
    let bytes = blob.get(flags_at..flags_at + 4)?;
    Some((u32::from_le_bytes(bytes.try_into().ok()?), flags_at))
}

/// [`assemble_slot57`] with the pipeline's root signature, when the caller
/// has it. The signature's flags decide whether the directly indexed
/// CBV/SRV/UAV heap occupies user SGPR 0: the six packets do not carry it,
/// and `D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` (0x800)
/// is what makes a program read `s[0:1]` as the heap base.
pub fn assemble_slot57_with_signature(
    pairs: &[&[u8]; 6],
    stage: Slot57Stage,
    options: Slot57AssembleOptions,
    signature: Option<&[u8]>,
) -> Result<Vec<u8>, Slot57Unknown> {
    let mut hasher = blake3::Hasher::new();
    for pair in pairs {
        hasher.update(&(pair.len() as u64).to_le_bytes());
        hasher.update(pair);
    }
    let record = hasher.finalize().to_hex()[..16].to_string();

    let (code_index, meta_index, meta_offset, wave32) = match stage {
        Slot57Stage::Vertex => (4usize, 5usize, SLOT57_VS_META, options.vs_wave32),
        Slot57Stage::Pixel => (2, 3, SLOT57_PS_META, options.ps_wave32),
    };
    let code = pairs[code_index];
    if code.is_empty() {
        return Err(Slot57Unknown {
            record,
            field: "program code (pair2/pair4)".to_owned(),
            offset: stage.code_offset(),
            size: 0,
            in_packet: 0,
        });
    }
    let metadata = pairs[meta_index];
    if metadata.is_empty() {
        return Err(Slot57Unknown {
            record,
            field: "stage metadata (kind-2 blob, pair3/pair5)".to_owned(),
            offset: meta_offset,
            size: 0,
            in_packet: 0,
        });
    }
    let meta = graphics_metadata_v2(metadata).map_err(|_| Slot57Unknown {
        record: record.clone(),
        field: "version-2 graphics metadata".to_owned(),
        offset: meta_offset,
        size: metadata.len(),
        in_packet: 0,
    })?;

    let heap_indexed = if let Some(blob) = signature {
        match slot57_rts0_flags(blob) {
            Some((flags, _)) => flags & 0x800 != 0,
            None => {
                let in_packet = blob
                    .windows(4)
                    .position(|window| window == b"RTS0")
                    .unwrap_or(0);
                return Err(Slot57Unknown {
                    record,
                    field: "root signature RTS0 flags".to_owned(),
                    offset: 0,
                    size: blob.len(),
                    in_packet,
                });
            }
        }
    } else {
        false
    };

    let exports = slot57_exports(code);
    if stage == Slot57Stage::Pixel && !pairs[4].is_empty() {
        // A pixel input with no vertex output at that index cannot be linked.
        let vertex = slot57_exports(pairs[4]);
        if let Some(attr) = slot57_missing_output(&exports.attrs, &vertex.params) {
            return Err(Slot57Unknown {
                record,
                field: "pixel input attribute with no vertex output at that index".to_owned(),
                offset: 0x28,
                size: code.len(),
                in_packet: usize::from(attr),
            });
        }
    }

    let mut layout = Vec::with_capacity(meta.resources.len() + 1);
    for (index, resource) in meta.resources.iter().enumerate() {
        let Some(sgprs) = slot57_sgprs(resource.root, resource.dwords) else {
            return Err(Slot57Unknown {
                record,
                field: format!(
                    "root parameter SGPR count (0x41 root type {})",
                    resource.root
                ),
                offset: meta_offset,
                size: metadata.len(),
                in_packet: FSPX_HEADER + FSPX_RECORD * index + 5,
            });
        };
        let mut entry = [0u8; ENTRY_SIZE as usize];
        entry[0..4].copy_from_slice(&u32::from(resource.root).to_le_bytes());
        entry[4..8].copy_from_slice(&resource.table_offset_dwords.to_le_bytes());
        entry[8..12].copy_from_slice(&sgprs.to_le_bytes());
        entry[12..16].copy_from_slice(&resource.register.to_le_bytes());
        entry[16] = resource.user_data;
        entry[17] = resource.slot;
        layout.extend_from_slice(&entry);
    }
    if heap_indexed {
        // The directly indexed CBV/SRV/UAV heap is the 32-bit heap address in
        // user SGPR 0 (the code reads `s[0:1]`; the tracer needs no high half
        // for a heap). Root type 5 is `RootType::ResourceHeap`.
        let mut entry = [0u8; ENTRY_SIZE as usize];
        entry[0..4].copy_from_slice(&5u32.to_le_bytes());
        entry[8..12].copy_from_slice(&2u32.to_le_bytes());
        layout.extend_from_slice(&entry);
    }

    let mut payload = GRAPHICS_SLOT_COUNT.to_le_bytes().to_vec();
    payload.resize(slot57_slot(HwStage::Cs) + 8, 0);
    for (_, at) in SLOTS {
        payload[at..at + 8].copy_from_slice(&ABSENT.to_le_bytes());
    }
    let record_at = payload.len() as u64;
    payload.resize(payload.len() + RECORD_SIZE as usize, 0);
    payload.extend_from_slice(&slot57_stage_data(stage.hw(), &exports));
    let layout_at = payload.len() as u64;
    payload.extend_from_slice(&layout);
    let code_at = payload.len() as u64;
    payload.extend_from_slice(code);
    let at = record_at as usize;
    payload[at..at + 8].copy_from_slice(&code_at.to_le_bytes());
    payload[at + 8..at + 16].copy_from_slice(&(code.len() as u64).to_le_bytes());
    let flags = if wave32 { FLAG_WAVE32 } else { 0 };
    payload[at + RECORD_FLAGS..at + RECORD_FLAGS + 4].copy_from_slice(&flags.to_le_bytes());
    // The root layout comes from the 0x41 records' root type: the count of
    // user SGPRs follows the root type's width (see `slot57_sgprs`). The used
    // table has no FSSM mapping (the v2 0x41 fields after the table offset are
    // register/view dimension, not lower bound/stride), so it stays empty and
    // the raw metadata rides in the `SP57` part.
    payload[at + RECORD_LAYOUT..at + RECORD_LAYOUT + 8].copy_from_slice(&layout_at.to_le_bytes());
    payload[at + RECORD_USED..at + RECORD_USED + 8].copy_from_slice(&0u64.to_le_bytes());
    payload[at + RECORD_COUNTS..at + RECORD_COUNTS + 4]
        .copy_from_slice(&((layout.len() / ENTRY_SIZE as usize) as u32).to_le_bytes());
    payload[at + RECORD_COUNTS + 4..at + RECORD_COUNTS + 8].copy_from_slice(&0u32.to_le_bytes());
    payload[at + RECORD_REGS..at + RECORD_REGS + 4]
        .copy_from_slice(&u32::from(options.vgprs).to_le_bytes());
    let slot = slot57_slot(stage.hw());
    payload[slot..slot + 8].copy_from_slice(&record_at.to_le_bytes());

    let mut fssm = b"FSSM".to_vec();
    fssm.extend_from_slice(&FSSM_VERSION.to_le_bytes());
    fssm.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    fssm.extend_from_slice(&payload);
    let blob = slot57_xbch(&fssm);
    let part = slot57_part(&blob);
    let isg1 = if stage == Slot57Stage::Pixel {
        crate::emit::ps_input_signature(&exports.attrs)
    } else {
        Vec::new()
    };
    let osg1 = if stage == Slot57Stage::Pixel && options.num_render_targets > 0 {
        let count = (options.num_render_targets as usize).min(options.rtv_formats.len());
        crate::emit::pixel_output_signature(&options.rtv_formats[..count], &exports.colors)
            .map_err(|(format, target)| Slot57Unknown {
                record: record.clone(),
                field: format!("pixel output RTV format {format} at target {target}"),
                offset: 0,
                size: 0,
                in_packet: 0,
            })?
    } else {
        Vec::new()
    };
    let mut parts: Vec<(crate::dxbc::FourCC, &[u8])> = vec![
        (crate::dxbc::FourCC::DXIL, &part),
        (crate::dxbc::FourCC::HASH, &meta.hash[..]),
        (crate::dxbc::FourCC(*b"SP57"), metadata),
    ];
    if !isg1.is_empty() {
        parts.push((crate::dxbc::FourCC(*b"ISG1"), &isg1));
    }
    if !osg1.is_empty() {
        parts.push((crate::dxbc::FourCC(*b"OSG1"), &osg1));
    }
    Ok(slot57_container(&parts))
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, ShaderError> {
    data.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or(Malformed("FSPX data out of bounds"))
}

fn unpack(blob: &[u8]) -> Result<Vec<u8>, ShaderError> {
    if blob.get(0..4) != Some(b"XBCH") {
        return Err(Malformed("native blob lacks XBCH magic"));
    }
    if u32_at(blob, 4)? != XBCH_VERSION {
        return Err(Malformed("unknown XBCH version"));
    }
    let packed = u64_at(blob, 8)?;
    let unpacked = u64_at(blob, 16)?;
    if unpacked > MAX_UNPACKED {
        return Err(Malformed("implausible XBCH unpacked size"));
    }
    let stream =
        bytes(blob, XBCH_HEADER as u64, packed).ok_or(Malformed("XBCH stream out of bounds"))?;
    let out = inflate_zlib_exact(stream, unpacked as usize)
        .ok_or(Malformed("XBCH stream does not inflate to its stated size"))?;
    Ok(out)
}

/// Inflates a zlib stream incrementally up to `expected` bytes, rejecting
/// truncated, corrupt, under-filled, or oversized streams without eagerly
/// allocating the full declared size up front.
fn inflate_zlib_exact(source: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut state = zlib_rs::Inflate::new(true, 15);
    let mut out = Vec::new();
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    loop {
        if out_pos == expected {
            let mut extra = [0u8; 1];
            let status = state
                .decompress(
                    &source[in_pos..],
                    &mut extra,
                    zlib_rs::InflateFlush::NoFlush,
                )
                .ok()?;
            return (status == zlib_rs::Status::StreamEnd
                && state.total_out() as usize == expected)
                .then_some(out);
        }
        if out_pos == out.len() {
            let next_len = if out.is_empty() {
                expected.min(source.len().saturating_mul(4).max(4096))
            } else {
                out.len().saturating_mul(2).min(expected)
            };
            out.resize(next_len, 0);
        }
        let status = state
            .decompress(
                &source[in_pos..],
                &mut out[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            )
            .ok()?;
        let next_in = state.total_in() as usize;
        let next_out = state.total_out() as usize;
        match status {
            zlib_rs::Status::StreamEnd => {
                out.truncate(next_out);
                return (next_out == expected).then_some(out);
            }
            zlib_rs::Status::Ok if next_in != in_pos || next_out != out_pos => {
                in_pos = next_in;
                out_pos = next_out;
            }
            zlib_rs::Status::Ok | zlib_rs::Status::BufError => return None,
        }
    }
}

fn programs(fssm: &[u8]) -> Result<Vec<NativeProgram>, ShaderError> {
    if fssm.get(0..4) != Some(b"FSSM") {
        return Err(Malformed("native blob lacks FSSM magic"));
    }
    if u32_at(fssm, 4)? != FSSM_VERSION {
        return Err(Malformed("unknown FSSM version"));
    }
    let payload = &fssm[FSSM_HEADER.min(fssm.len())..];
    if u64_at(fssm, 8)? != payload.len() as u64 {
        return Err(Malformed("FSSM payload size disagrees"));
    }
    if u64_at(payload, 0)? != GRAPHICS_SLOT_COUNT {
        return Err(Malformed("unexpected FSSM slot count"));
    }
    let mut out = Vec::new();
    for (stage, at) in SLOTS {
        let start = u64_at(payload, at)?;
        if start == ABSENT {
            continue;
        }
        let record =
            bytes(payload, start, RECORD_SIZE).ok_or(Malformed("FSSM record out of bounds"))?;
        let code = bytes(payload, u64_at(record, 0)?, u64_at(record, 8)?)
            .ok_or(Malformed("native code out of bounds"))?;
        let vgprs = (u32_at(record, RECORD_REGS)? & 0x3FF) as u16;
        if vgprs > 256 {
            return Err(Malformed("implausible VGPR count"));
        }
        let table = |at: usize, count_at: usize| -> Result<&[u8], ShaderError> {
            let len = ENTRY_SIZE * u64::from(u32_at(record, count_at)?);
            if len == 0 {
                return Ok(&[]);
            }
            bytes(payload, u64_at(record, at)?, len)
                .ok_or(Malformed("FSSM root table out of bounds"))
        };
        let layout = table(RECORD_LAYOUT, RECORD_COUNTS)?
            .as_chunks::<{ ENTRY_SIZE as usize }>()
            .0
            .iter()
            .map(|e| RootParam {
                root: RootType::from_raw(le32(e, 0)),
                table_offset_dwords: le32(e, 4),
                sgprs: le32(e, 8),
                base_register: le32(e, 12),
                user_data: e[16],
                slot: e[17],
            })
            .collect();
        let used = table(RECORD_USED, RECORD_COUNTS + 4)?
            .as_chunks::<{ ENTRY_SIZE as usize }>()
            .0
            .iter()
            .map(|e| UsedResource {
                kind: match e[0] {
                    0 => ResourceType::Srv,
                    1 => ResourceType::Sampler,
                    2 => ResourceType::Cbv,
                    3 => ResourceType::Uav,
                    n => ResourceType::Other(n),
                },
                root: RootType::from_raw(e[1].into()),
                table_offset_dwords: le32(e, 4),
                lower_bound: le32(e, 8),
                stride: le32(e, 12),
                dwords: e[16],
                user_data: e[17],
                slot: e[18],
            })
            .collect();
        // The record is in bounds, so its end is too.
        let stage_data = &payload[(start + RECORD_SIZE) as usize..];
        let io = match stage {
            HwStage::Ps => ps_io(stage_data, code.len())?,
            HwStage::Vs => vs_io(stage_data)?,
            HwStage::Cs => StageIo::Cs(ComputeIo {
                rsrc2: u32_at(stage_data, CS_RSRC2)?,
                threads: [
                    u32_at(stage_data, CS_THREADS)?,
                    u32_at(stage_data, CS_THREADS + 4)?,
                    u32_at(stage_data, CS_THREADS + 8)?,
                ],
            }),
            HwStage::Ms => ms_io(stage_data, u32_at(record, RECORD_LDS)?)?,
            _ => StageIo::None,
        };
        out.push(NativeProgram {
            stage,
            wave64: u32_at(record, RECORD_FLAGS)? & FLAG_WAVE32 == 0,
            vgprs,
            layout,
            used,
            io,
            code: code.to_vec(),
        });
    }
    Ok(out)
}

/// The entries of `size` bytes from `at`, with their count at `count_at`.
fn semantics(data: &[u8], at: usize, size: usize, count_at: usize) -> Result<&[u8], ShaderError> {
    let count = u32_at(data, count_at)?;
    if count > MAX_SEMANTICS {
        return Err(Malformed("implausible semantic count"));
    }
    data.get(at..at + size * count as usize)
        .ok_or(Malformed("stage data out of bounds"))
}

fn ps_io(data: &[u8], code_len: usize) -> Result<StageIo, ShaderError> {
    let inputs = semantics(data, PS_INPUTS, 8, PS_INPUT_COUNT)?
        .as_chunks::<8>()
        .0
        .iter()
        .map(|e| PsInput {
            usage: Usage::from_raw(e[0]),
            row: e[1],
            mask: e[2] & 0xf,
            attr: e[3],
            flat: e[7] & 1 != 0,
            fp16: e[7] & 8 != 0,
            pack2: e[7] & 0x10 != 0,
            row2: e[5],
        })
        .collect();
    let size = u32_at(data, PS_PATCH_SIZE)? as usize;
    if size > PATCH_SLOT_DWORDS {
        return Err(Malformed("implausible export patch size"));
    }
    let mut patches = Vec::new();
    for mrt in 0..MRTS {
        let at = PS_PATCHES + mrt * PATCH_BYTES;
        let offset = u32_at(data, at)?;
        if offset == u32::MAX {
            continue;
        }
        if (offset as usize + size) * 4 > code_len {
            return Err(Malformed("export patch outside the code"));
        }
        let full = at + 4 + PATCH_FULL * PATCH_SLOT_DWORDS * 4;
        let code = (0..size)
            .map(|i| u32_at(data, full + 4 * i))
            .collect::<Result<_, _>>()?;
        patches.push(ExportPatch {
            mrt: mrt as u8,
            offset,
            code,
        });
    }
    Ok(StageIo::Ps {
        inputs,
        input_addr: u32_at(data, PS_INPUT_ADDR)?,
        db_shader_control: u32_at(data, PS_DB_SHADER_CONTROL)?,
        patches,
    })
}

fn vs_outputs(data: &[u8]) -> Result<Vec<VsOutput>, ShaderError> {
    Ok(semantics(data, VS_OUTPUTS, 6, VS_OUTPUT_COUNT)?
        .as_chunks::<6>()
        .0
        .iter()
        .map(|e| VsOutput {
            usage: Usage::from_raw(e[0]),
            row: e[1],
            param: e[2],
            fp16: e[5] & 1 != 0,
            pack2: e[5] & 2 != 0,
        })
        .collect())
}

fn vs_io(data: &[u8]) -> Result<StageIo, ShaderError> {
    let inputs = semantics(data, VS_INPUTS, 5, VS_INPUT_COUNT)?
        .as_chunks::<5>()
        .0
        .iter()
        .map(|e| VsInput {
            usage: Usage::from_raw(e[0]),
            row: e[1],
            mask: e[2] & 0xf,
            vgpr: e[3],
        })
        .collect();
    let outputs = vs_outputs(data)?;
    Ok(StageIo::Vs { inputs, outputs })
}

fn ms_io(data: &[u8], lds_bytes: u32) -> Result<StageIo, ShaderError> {
    let outputs = vs_outputs(data)?;
    let info = data
        .get(MS_INFO..MS_INFO + 8)
        .ok_or(Malformed("stage data out of bounds"))?;
    let half = |at: usize| u32::from(u16::from_le_bytes([info[at], info[at + 1]]));
    Ok(StageIo::Ms(MeshIo {
        outputs,
        clip_cntl: u32_at(data, MS_CLIP_CNTL)?,
        threads: half(0),
        max_vertices: half(2),
        max_primitives: half(4),
        topology: info[7],
        lds_bytes,
    }))
}

/// For entries already sized by `as_chunks`.
fn le32(entry: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(entry[at..at + 4].try_into().unwrap())
}

/// `data[offset..offset + len]` with untrusted 64-bit bounds.
fn bytes(data: &[u8], offset: u64, len: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    data.get(start..start.checked_add(usize::try_from(len).ok()?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VS_CODE: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const PS_CODE: [u8; 4] = [9, 10, 11, 12];
    const VGPRS: u32 = 28;

    fn slot(stage: HwStage) -> usize {
        SLOTS.iter().find(|s| s.0 == stage).unwrap().1
    }

    /// Stage data: no semantics, and every export patch absent.
    const STAGE_DATA: usize = PS_PATCHES + MRTS * PATCH_BYTES;

    fn empty_stage_data() -> Vec<u8> {
        let mut data = vec![0; STAGE_DATA];
        for mrt in 0..MRTS {
            let at = PS_PATCHES + mrt * PATCH_BYTES;
            data[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        data
    }

    /// Where a one-program blob's stage data starts.
    fn stage_data_at(blob: &[u8], stage: HwStage) -> usize {
        FSSM_HEADER
            + u64_at(blob, FSSM_HEADER + slot(stage)).unwrap() as usize
            + RECORD_SIZE as usize
    }

    /// FSSM blob with `programs` as (stage, code) pairs.
    fn fssm(programs: &[(HwStage, &[u8])]) -> Vec<u8> {
        let mut payload = GRAPHICS_SLOT_COUNT.to_le_bytes().to_vec();
        payload.resize(slot(HwStage::Cs) + 8, 0);
        for (_, at) in SLOTS {
            payload[at..at + 8].copy_from_slice(&ABSENT.to_le_bytes());
        }
        for &(stage, code) in programs {
            let slot = slot(stage);
            let record = payload.len() as u64;
            payload[slot..slot + 8].copy_from_slice(&record.to_le_bytes());
            let code_at = record + RECORD_SIZE + STAGE_DATA as u64;
            payload.extend_from_slice(&code_at.to_le_bytes());
            payload.extend_from_slice(&(code.len() as u64).to_le_bytes());
            let flags = if stage == HwStage::Ps { FLAG_WAVE32 } else { 0 };
            payload.extend_from_slice(&[0; 4]);
            payload.extend_from_slice(&flags.to_le_bytes());
            payload.resize(record as usize + RECORD_REGS, 0);
            payload.extend_from_slice(&(VGPRS | 31 << 20).to_le_bytes());
            payload.extend_from_slice(&empty_stage_data());
            payload.extend_from_slice(code);
        }
        let mut out = b"FSSM".to_vec();
        out.extend_from_slice(&FSSM_VERSION.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    fn xbch(unpacked: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; zlib_rs::compress_bound(unpacked.len())];
        let (stream, rc) =
            zlib_rs::compress_slice(&mut buf, unpacked, zlib_rs::DeflateConfig::new(6));
        assert_eq!(rc, zlib_rs::ReturnCode::Ok);
        let mut out = b"XBCH".to_vec();
        out.extend_from_slice(&XBCH_VERSION.to_le_bytes());
        out.extend_from_slice(&(stream.len() as u64).to_le_bytes());
        out.extend_from_slice(&(unpacked.len() as u64).to_le_bytes());
        out.extend_from_slice(stream);
        out
    }

    /// `DXIL` part data: program header, XDAT index, then the blobs.
    fn part(blobs: &[(u32, &[u8])]) -> Vec<u8> {
        let mut out = vec![0u8; XDAT_OFFSET];
        out.extend_from_slice(b"XDAT");
        out.extend_from_slice(&(blobs.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x24u32.to_le_bytes());
        let mut offset = out.len() + 12 * blobs.len();
        for (kind, blob) in blobs {
            for v in [*kind, offset as u32, blob.len() as u32] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            offset += blob.len();
        }
        for (_, blob) in blobs {
            out.extend_from_slice(blob);
        }
        out
    }

    #[test]
    fn an_undecodable_slot57_metadata_names_its_offset_and_record() {
        let code = [1u8, 2, 3, 4];
        let metadata = [0u8; 8];
        let empty: &[u8] = &[];
        let pairs: [&[u8]; 6] = [empty, empty, &code, &metadata, empty, empty];
        let error = assemble_slot57(&pairs, Slot57Stage::Pixel, Slot57AssembleOptions::default())
            .unwrap_err();
        assert_eq!(error.field, "version-2 graphics metadata");
        assert_eq!(error.offset, SLOT57_PS_META);
        assert_eq!(error.size, 8);
        assert_eq!(error.record.len(), 16);
    }

    fn slot57_record_from_env(name: &str) -> Option<[Vec<u8>; 6]> {
        let path = std::env::var_os(name)?;
        let bytes = std::fs::read(path).expect("slot-57 record");
        let count = u32::from_le_bytes(bytes[0..4].try_into().expect("count")) as usize;
        assert_eq!(count, 6, "six pairs");
        let mut lengths = Vec::new();
        for index in 0..count {
            let at = 4 + 8 * index;
            lengths
                .push(u64::from_le_bytes(bytes[at..at + 8].try_into().expect("length")) as usize);
        }
        let mut pairs = Vec::new();
        let mut at = 4 + 8 * count;
        for length in lengths {
            pairs.push(bytes[at..at + length].to_vec());
            at += length;
        }
        Some(pairs.try_into().expect("six pairs"))
    }

    fn slot57_parts(pairs: &[Vec<u8>; 6]) -> [&[u8]; 6] {
        [
            &pairs[0], &pairs[1], &pairs[2], &pairs[3], &pairs[4], &pairs[5],
        ]
    }

    #[test]
    #[ignore = "reads a slot-57 record from RIPTIDE_SLOT57_VS_RECORD"]
    fn assembling_a_slot57_record_preserves_its_code_and_metadata() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_PS_RECORD") else {
            return;
        };
        assert!(!pairs[2].is_empty(), "a real PS code pair");
        let metadata = graphics_metadata_v2(&pairs[3]).expect("v2 metadata");
        let parts = slot57_parts(&pairs);
        let container =
            assemble_slot57(&parts, Slot57Stage::Pixel, Slot57AssembleOptions::default())
                .expect("assemble");
        let parsed = crate::dxbc::Container::parse(&container).expect("container");
        let dxil = parsed.part(crate::dxbc::FourCC::DXIL).expect("DXIL");
        let programs = native_programs(dxil.data).expect("programs");
        let vs = programs
            .iter()
            .find(|program| program.stage == HwStage::Ps)
            .expect("the PS program");
        assert_eq!(blake3::hash(&vs.code), blake3::hash(&pairs[2]));
        assert!(vs.used.is_empty(), "the v2 used table is not decoded");
        assert_eq!(vs.layout.len(), metadata.resources.len());
        for (got, want) in vs.layout.iter().zip(&metadata.resources) {
            assert_eq!(got.root, RootType::from_raw(want.root.into()));
            assert_eq!(got.table_offset_dwords, want.table_offset_dwords);
            assert_eq!(got.base_register, want.register);
            assert_eq!(got.user_data, want.user_data);
            assert_eq!(got.slot, want.slot);
            assert_eq!(got.sgprs, slot57_sgprs(want.root, want.dwords).unwrap());
        }
        let hash = parsed.part(crate::dxbc::FourCC::HASH).expect("HASH");
        assert_eq!(hash.data, metadata.hash.as_slice());
        let carried = parsed
            .part(crate::dxbc::FourCC(*b"SP57"))
            .expect("SP57 metadata");
        assert_eq!(
            graphics_metadata_v2(carried.data).expect("carried metadata"),
            metadata
        );
    }

    #[test]
    #[ignore = "reads a slot-57 record from RIPTIDE_SLOT57_VS_RECORD"]
    fn the_assembled_slot57_vs_translates_as_a_vertex_shader() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_VS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_VS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Vertex,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        let host = crate::emit::translate(&container).expect("translate");
        assert_eq!(host.stage, HwStage::Vs);
    }

    #[test]
    #[ignore = "reads a slot-57 record from RIPTIDE_SLOT57_PS_RECORD"]
    fn the_assembled_slot57_ps_translates_as_a_pixel_shader() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_PS_RECORD") else {
            return;
        };
        let parts = slot57_parts(&pairs);
        let container =
            assemble_slot57(&parts, Slot57Stage::Pixel, Slot57AssembleOptions::default())
                .expect("assemble");
        let host = crate::emit::translate(&container).expect("translate");
        assert_eq!(host.stage, HwStage::Ps);
    }

    #[test]
    fn graphics_metadata_v2_accepts_a_header_word_other_than_0x76() {
        // 2 records: one resource, then the hash.
        let mut metadata = Vec::new();
        metadata.extend_from_slice(&2u32.to_le_bytes());
        metadata.extend_from_slice(&(0x50u32 - 0x0c).to_le_bytes());
        metadata.extend_from_slice(&0x36u32.to_le_bytes());
        metadata.extend_from_slice(&[0x40, 0, 2, 0]);
        let mut resource = [0u8; 32];
        resource[0] = 0x41;
        resource[4] = 1;
        resource[5] = 4;
        resource[8..12].copy_from_slice(&2u32.to_le_bytes());
        resource[12..16].copy_from_slice(&14u32.to_le_bytes());
        resource[20] = 4;
        resource[21] = 2;
        resource[22] = 1;
        metadata.extend_from_slice(&resource);
        let mut hash = [0u8; 32];
        hash[0] = 0x43;
        hash[4..20].copy_from_slice(&[9u8; 16]);
        metadata.extend_from_slice(&hash);
        let decoded = graphics_metadata_v2(&metadata).expect("decodes");
        assert_eq!(decoded.resources.len(), 1);
        assert_eq!(decoded.resources[0].kind, 1);
        assert_eq!(decoded.resources[0].root, 4);
        assert_eq!(decoded.hash, [9u8; 16]);
    }

    fn v2_metadata(resources: &[(u8, u8, u8, u32, u8)]) -> Vec<u8> {
        // (root, user, dwords, register, slot)
        let count = resources.len() + 1;
        let len = 0x10 + 32 * count;
        let mut metadata = Vec::new();
        metadata.extend_from_slice(&2u32.to_le_bytes());
        metadata.extend_from_slice(&((len - 0x0c) as u32).to_le_bytes());
        metadata.extend_from_slice(&0x36u32.to_le_bytes());
        metadata.extend_from_slice(&[0x40, 0, count as u8, 0]);
        for &(root, user, dwords, register, slot) in resources {
            let mut record = [0u8; 32];
            record[0] = 0x41;
            record[5] = root;
            record[12..16].copy_from_slice(&register.to_le_bytes());
            record[20] = dwords;
            record[21] = user;
            record[22] = slot;
            metadata.extend_from_slice(&record);
        }
        let mut hash = [0u8; 32];
        hash[0] = 0x43;
        hash[4..20].copy_from_slice(&[9u8; 16]);
        metadata.extend_from_slice(&hash);
        metadata
    }

    #[test]
    fn the_root_layout_sgpr_count_follows_the_root_type() {
        let metadata = v2_metadata(&[
            (3, 8, 4, 1, 0),   // table: the 32-bit heap address, one SGPR
            (1, 0, 2, 3, 2),   // descriptor: the 64-bit address, two SGPRs
            (0, 9, 4, 500, 1), // root constants: one user SGPR per dword
            (4, 12, 1, 0, 3),  // immediate sampler: in the root signature
        ]);
        let code = [1u8, 2, 3, 4];
        let empty: &[u8] = &[];
        let pairs: [&[u8]; 6] = [empty, empty, &code, &metadata, empty, empty];
        let container =
            assemble_slot57(&pairs, Slot57Stage::Pixel, Slot57AssembleOptions::default())
                .expect("assemble");
        let parsed = crate::dxbc::Container::parse(&container).expect("container");
        let dxil = parsed.part(crate::dxbc::FourCC::DXIL).expect("DXIL");
        let program = native_programs(dxil.data).expect("programs").remove(0);
        let counts: Vec<u32> = program.layout.iter().map(|param| param.sgprs).collect();
        assert_eq!(counts, [1, 2, 4, 0]);
        assert_eq!(program.layout[0].root, RootType::Table);
        assert_eq!(program.layout[0].base_register, 1);
        assert_eq!(program.layout[0].user_data, 8);
        assert_eq!(program.layout[0].slot, 0);
        assert_eq!(program.layout[1].root, RootType::Descriptor);
        assert_eq!(program.layout[2].root, RootType::Constants);
        assert_eq!(program.layout[3].root, RootType::ImmediateSampler);
        assert!(program.used.is_empty(), "the v2 used table is not decoded");
    }

    #[test]
    fn an_unknown_root_type_names_the_packet_offset() {
        let metadata = v2_metadata(&[(7, 8, 4, 0, 0)]);
        let code = [1u8, 2, 3, 4];
        let empty: &[u8] = &[];
        let pairs: [&[u8]; 6] = [empty, empty, &code, &metadata, empty, empty];
        let error = assemble_slot57(&pairs, Slot57Stage::Pixel, Slot57AssembleOptions::default())
            .unwrap_err();
        assert_eq!(error.field, "root parameter SGPR count (0x41 root type 7)");
        assert_eq!(error.offset, SLOT57_PS_META);
        assert_eq!(error.in_packet, 0x10 + 0x05);
        assert_eq!(error.size, metadata.len());
        assert_eq!(error.record.len(), 16);
    }

    #[test]
    fn a_heap_indexed_signature_adds_the_resource_heap_layout() {
        let metadata = v2_metadata(&[(3, 8, 4, 1, 0)]);
        let mut rts0 = vec![0u8; 0x20];
        rts0[0..4].copy_from_slice(&2u32.to_le_bytes());
        rts0[0x14..0x18].copy_from_slice(&0x801u32.to_le_bytes());
        let signature = crate::dxbc::build(&[(crate::dxbc::FourCC(*b"RTS0"), &rts0)]);
        let code = [1u8, 2, 3, 4];
        let empty: &[u8] = &[];
        let pairs: [&[u8]; 6] = [empty, empty, &code, &metadata, empty, empty];
        let container = assemble_slot57_with_signature(
            &pairs,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        let parsed = crate::dxbc::Container::parse(&container).expect("container");
        let dxil = parsed.part(crate::dxbc::FourCC::DXIL).expect("DXIL");
        let program = native_programs(dxil.data).expect("programs").remove(0);
        let heap = program
            .layout
            .iter()
            .find(|param| param.root == RootType::ResourceHeap)
            .expect("the directly indexed heap");
        assert_eq!(heap.user_data, 0);
        assert_eq!(heap.sgprs, 2);
        assert_eq!(heap.slot, 0);
        // Without the flag, no heap entry is added.
        let mut plain = vec![0u8; 0x20];
        plain[0..4].copy_from_slice(&2u32.to_le_bytes());
        let plain = crate::dxbc::build(&[(crate::dxbc::FourCC(*b"RTS0"), &plain)]);
        let container = assemble_slot57_with_signature(
            &pairs,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&plain),
        )
        .expect("assemble");
        let parsed = crate::dxbc::Container::parse(&container).expect("container");
        let dxil = parsed.part(crate::dxbc::FourCC::DXIL).expect("DXIL");
        let program = native_programs(dxil.data).expect("programs").remove(0);
        assert!(
            !program
                .layout
                .iter()
                .any(|param| param.root == RootType::ResourceHeap)
        );
    }

    #[test]
    #[ignore = "reads a slot-57 record and its root signature from the env"]
    fn the_heap_indexed_vs_translates_with_its_signature() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_HEAP_VS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_HEAP_VS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Vertex,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        // The signature's 0x800 flag puts the directly indexed heap at user 0;
        // the code copies `s[0:1]` and derives the high half with
        // `s_bfe_u32 s13, s13` (0x34). The pair is one address.
        let host = crate::emit::translate(&container).expect("translate");
        assert_eq!(host.stage, HwStage::Vs);
    }

    fn program_of(container: &[u8]) -> NativeProgram {
        let parsed = crate::dxbc::Container::parse(container).expect("container");
        let dxil = parsed.part(crate::dxbc::FourCC::DXIL).expect("DXIL");
        native_programs(dxil.data).expect("programs").remove(0)
    }

    #[test]
    fn a_pixel_attribute_without_a_vertex_output_is_named() {
        assert_eq!(slot57_missing_output(&[0, 2], &[0, 1]), Some(2));
        assert_eq!(slot57_missing_output(&[0, 1], &[0, 1, 2]), None);
        assert_eq!(slot57_missing_output(&[], &[]), None);
    }

    #[test]
    fn the_stage_pairing_is_pixel_a_and_vertex_b() {
        let ps_code = [1u8, 1, 1, 1];
        let vs_code = [2u8, 2, 2, 2];
        let ps_metadata = v2_metadata(&[(3, 8, 4, 1, 0)]);
        let vs_metadata = v2_metadata(&[(0, 9, 4, 500, 1)]);
        let empty: &[u8] = &[];
        let pairs: [&[u8]; 6] = [empty, empty, &ps_code, &ps_metadata, &vs_code, &vs_metadata];
        let vertex = assemble_slot57(
            &pairs,
            Slot57Stage::Vertex,
            Slot57AssembleOptions::default(),
        )
        .expect("assemble vertex");
        let program = program_of(&vertex);
        assert_eq!(program.stage, HwStage::Vs);
        assert_eq!(program.code, vs_code.to_vec());
        assert_eq!(program.layout[0].root, RootType::Constants);
        let pixel = assemble_slot57(&pairs, Slot57Stage::Pixel, Slot57AssembleOptions::default())
            .expect("assemble pixel");
        let program = program_of(&pixel);
        assert_eq!(program.stage, HwStage::Ps);
        assert_eq!(program.code, ps_code.to_vec());
        assert_eq!(program.layout[0].root, RootType::Table);
    }

    #[test]
    #[ignore = "reads a two-term pixel record and its signature from the env"]
    fn the_two_term_ps_is_tracked_past_the_constants_base() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_2TERM_PS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_2TERM_PS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        // Both register terms are tracked and the root-constants base is now
        // the table base (Run 501), so the record gets past 0x3c and stops at
        // the next named class: the compressed export at the pixel end.
        let error = crate::emit::translate(&container).expect_err("still refused");
        let text = format!("{error}");
        assert!(
            text.contains("a compressed export is not supported"),
            "unexpected: {text}"
        );
    }

    #[test]
    #[ignore = "reads a captured record and its signature from the env"]
    fn a_record_whose_base_is_an_undeclared_user_data_dword_gets_past_the_class() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_BASE_PS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_BASE_PS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        // Ps `2df7972b9d4c7924`: the base is `s10`, a user-data SGPR the FSSM
        // resource table does not list. As a root-constants dword the record
        // gets past the address and stops at the next class; that class is a
        // later build.
        let error = crate::emit::translate(&container).expect_err("still refused");
        let text = format!("{error}");
        assert!(text.contains("an opaque lane mask"), "unexpected: {text}");
    }

    #[test]
    #[ignore = "reads a captured record and its signature from the env"]
    fn a_record_with_a_bit_mask_sampler_word_gets_past_the_class() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_BFM_PS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_BFM_PS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        // Ps `5b57ba1b153299c1`: the sampler word is `s_bfm_b64 ..., 2, 54`.
        // Folded to a constant the sampler is a `Source::Constant` and the
        // record stops at the next class, not at the address.
        let error = crate::emit::translate(&container).expect_err("still refused");
        let text = format!("{error}");
        assert!(
            text.contains("an interpolated attribute the stage data does not list"),
            "unexpected: {text}"
        );
    }

    #[test]
    #[ignore = "reads a captured record and its signature from the env"]
    fn a_record_with_a_fp16_interpolation_gets_past_the_class() {
        let Some(pairs) = slot57_record_from_env("RIPTIDE_SLOT57_F16_PS_RECORD") else {
            return;
        };
        let Some(path) = std::env::var_os("RIPTIDE_SLOT57_F16_PS_SIGNATURE") else {
            return;
        };
        let signature = std::fs::read(path).expect("signature blob");
        let parts = slot57_parts(&pairs);
        let container = assemble_slot57_with_signature(
            &parts,
            Slot57Stage::Pixel,
            Slot57AssembleOptions::default(),
            Some(&signature),
        )
        .expect("assemble");
        // Ps `693fa5462b096123`: `v_interp_p1ll_f16` at attribute 3, an fp16
        // form. The fp16 forms are VALU, so the synthesis missed their
        // attributes; collected, the record stops at the next class (an opaque
        // lane mask), not at the interpolated attribute.
        let error = crate::emit::translate(&container).expect_err("still refused");
        let text = format!("{error}");
        assert!(text.contains("an opaque lane mask"), "unexpected: {text}");
    }

    #[test]
    fn finds_graphics_programs() {
        let native = xbch(&fssm(&[(HwStage::Vs, &VS_CODE), (HwStage::Ps, &PS_CODE)]));
        let data = part(&[(0x0a, b"xbop"), (KIND_NATIVE, &native)]);
        let found = native_programs(&data).unwrap();
        assert_eq!(
            found,
            [
                NativeProgram {
                    stage: HwStage::Vs,
                    wave64: true,
                    vgprs: 28,
                    layout: vec![],
                    used: vec![],
                    io: StageIo::Vs {
                        inputs: vec![],
                        outputs: vec![],
                    },
                    code: VS_CODE.to_vec()
                },
                NativeProgram {
                    stage: HwStage::Ps,
                    wave64: false,
                    vgprs: 28,
                    layout: vec![],
                    used: vec![],
                    io: StageIo::Ps {
                        inputs: vec![],
                        input_addr: 0,
                        db_shader_control: 0,
                        patches: vec![],
                    },
                    code: PS_CODE.to_vec()
                },
            ]
        );
    }

    #[test]
    fn reads_root_tables() {
        let mut blob = fssm(&[(HwStage::Ps, &PS_CODE)]);
        let record = FSSM_HEADER + u64_at(&blob, FSSM_HEADER + slot(HwStage::Ps)).unwrap() as usize;
        let tables = (blob.len() - FSSM_HEADER) as u64;
        // A table range in s9 (root slot 1), and an SRV read from it.
        for v in [3u32, 2, 1, 5] {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        blob.extend_from_slice(&[9, 1, 0, 0, 0, 3, 0, 0]);
        for v in [2u32, 5, 4] {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        blob.extend_from_slice(&[8, 9, 1, 0]);
        let payload = (blob.len() - FSSM_HEADER) as u64;
        blob[8..16].copy_from_slice(&payload.to_le_bytes());
        blob[record + RECORD_LAYOUT..][..8].copy_from_slice(&tables.to_le_bytes());
        blob[record + RECORD_USED..][..8].copy_from_slice(&(tables + ENTRY_SIZE).to_le_bytes());
        blob[record + RECORD_COUNTS..][..8].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);

        let p = &native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).unwrap()[0];
        assert_eq!(
            p.layout,
            [RootParam {
                root: RootType::Table,
                table_offset_dwords: 2,
                sgprs: 1,
                base_register: 5,
                user_data: 9,
                slot: 1
            }]
        );
        assert_eq!(
            p.used,
            [UsedResource {
                kind: ResourceType::Srv,
                root: RootType::Table,
                table_offset_dwords: 2,
                lower_bound: 5,
                stride: 4,
                dwords: 8,
                user_data: 9,
                slot: 1
            }]
        );

        blob[record + RECORD_COUNTS] = 9;
        assert!(native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).is_err());
    }

    #[test]
    fn reads_pixel_io_and_applies_the_full_export_patch() {
        let code = [0xBF80_0000u32; 4]; // s_nop
        let bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut blob = fssm(&[(HwStage::Ps, &bytes)]);
        let e = stage_data_at(&blob, HwStage::Ps);
        // TEXCOORD in row 1 (xy), read as attr0, flat.
        blob[e + PS_INPUTS..][..8].copy_from_slice(&[6, 1, 3, 0, 0, 0, 1, 1]);
        blob[e + PS_INPUT_COUNT..][..4].copy_from_slice(&1u32.to_le_bytes());
        blob[e + PS_INPUT_ADDR..][..4].copy_from_slice(&2u32.to_le_bytes());
        blob[e + PS_PATCH_SIZE..][..4].copy_from_slice(&2u32.to_le_bytes());
        // MRT1 at dword 1: the 32_ABGR variant is `exp mrt1 v0-v3 done`.
        let patch = e + PS_PATCHES + PATCH_BYTES;
        blob[patch..][..4].copy_from_slice(&1u32.to_le_bytes());
        let full = patch + 4 + PATCH_FULL * PATCH_SLOT_DWORDS * 4;
        blob[full..][..8].copy_from_slice(&[0x1f, 0x18, 0, 0xf8, 0, 1, 2, 3]);

        let p = &native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).unwrap()[0];
        let StageIo::Ps {
            inputs,
            input_addr,
            patches,
            ..
        } = &p.io
        else {
            panic!("{:?}", p.io)
        };
        let input = PsInput {
            usage: Usage::Generic,
            row: 1,
            mask: 3,
            attr: 0,
            flat: true,
            fp16: false,
            pack2: false,
            row2: 0,
        };
        assert_eq!((&inputs[..], *input_addr), (&[input][..], 2));
        assert_eq!(patches.len(), 1);
        assert_eq!((patches[0].mrt, patches[0].offset), (1, 1));
        let patched = p.patched_code();
        assert_eq!(patched[..4], p.code[..4]);
        assert_eq!(patched[4..12], [0x1f, 0x18, 0, 0xf8, 0, 1, 2, 3]);
        assert_eq!(patched[12..], p.code[12..]);

        blob[patch..][..4].copy_from_slice(&3u32.to_le_bytes());
        assert!(native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).is_err());
    }

    #[test]
    fn finds_mesh_and_compute_programs() {
        for stage in [HwStage::Ms, HwStage::Cs] {
            let data = part(&[(KIND_NATIVE, &xbch(&fssm(&[(stage, &VS_CODE)])))]);
            let found = native_programs(&data).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].stage, stage);
        }
    }

    #[test]
    fn reads_mesh_outputs_and_limits() {
        let mut blob = fssm(&[(HwStage::Ms, &VS_CODE)]);
        let e = stage_data_at(&blob, HwStage::Ms);
        // param0 is row 1 per vertex, param2 row 0 of the primitive signature.
        blob[e + VS_OUTPUTS..][..12].copy_from_slice(&[6, 1, 0, 0, 0, 0, 6, 0, 0x82, 0, 0, 0]);
        blob[e + VS_OUTPUT_COUNT..][..4].copy_from_slice(&2u32.to_le_bytes());
        blob[e + MS_CLIP_CNTL..][..4].copy_from_slice(&0x0040_000Fu32.to_le_bytes());
        // 128 lanes, 128 vertices, 64 primitives, 13 user SGPRs, triangles.
        blob[e + MS_INFO..][..8].copy_from_slice(&[0x80, 0, 0x80, 0, 0x40, 0, 13, 2]);
        let record = e - RECORD_SIZE as usize;
        blob[record + RECORD_LDS..][..4].copy_from_slice(&16u32.to_le_bytes());
        let p = &native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).unwrap()[0];
        let out = |row, param| VsOutput {
            usage: Usage::Generic,
            row,
            param,
            fp16: false,
            pack2: false,
        };
        assert_eq!(
            p.io,
            StageIo::Ms(MeshIo {
                outputs: vec![out(1, 0), out(0, 0x82)],
                clip_cntl: 0x0040_000F,
                threads: 128,
                max_vertices: 128,
                max_primitives: 64,
                topology: 2,
                lds_bytes: 16,
            })
        );
    }

    #[test]
    fn mesh_stage_io_ignores_unused_vs_input_count() {
        let mut blob = fssm(&[(HwStage::Ms, &VS_CODE)]);
        let e = stage_data_at(&blob, HwStage::Ms);
        // Mesh stage data has no vertex inputs; E+0xc4 is unused by MS.
        blob[e + VS_INPUT_COUNT..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        let p = &native_programs(&part(&[(KIND_NATIVE, &xbch(&blob))])).unwrap()[0];
        assert!(matches!(p.io, StageIo::Ms(_)));
    }

    #[test]
    fn compute_dispatch_settings() {
        // 5 user SGPRs, group id x and y, thread ids in v0-v1, 1 KiB LDS.
        let cs = ComputeIo {
            rsrc2: 0x1098A,
            threads: [16, 16, 1],
        };
        assert_eq!(cs.user_sgprs(), 5);
        assert_eq!(cs.system_sgprs(), ([Some(5), Some(6), None], None));
        assert_eq!((cs.thread_id_vgprs(), cs.lds_bytes()), (2, 1024));
        // 6 user SGPRs, all three group ids, v0-v2, no LDS.
        let cs = ComputeIo {
            rsrc2: 0x138C,
            threads: [8, 8, 1],
        };
        assert_eq!(cs.system_sgprs(), ([Some(6), Some(7), Some(8)], None));
        assert_eq!((cs.thread_id_vgprs(), cs.lds_bytes()), (3, 0));
    }

    #[test]
    fn initialized_sgprs_covers_user_system_and_scratch() {
        // 5 user SGPRs, group ids x and y (s5, s6), no scratch: s0..=s6.
        let cs = ComputeIo {
            rsrc2: 0x1098A,
            threads: [16, 16, 1],
        };
        assert_eq!(cs.initialized_sgprs(), 7);
        // All three group ids after 6 user SGPRs, plus the info SGPR: s0..=s9.
        let cs = ComputeIo {
            rsrc2: 0x78C,
            threads: [8, 8, 1],
        };
        assert_eq!(cs.initialized_sgprs(), 10);
        // The same with scratch enabled adds the wave offset: s0..=s10.
        let cs = ComputeIo {
            rsrc2: 0x78D,
            threads: [8, 8, 1],
        };
        assert_eq!(cs.initialized_sgprs(), 11);
    }

    #[test]
    fn reads_every_native_blob() {
        let es = xbch(&fssm(&[(HwStage::Es, &VS_CODE)]));
        let vs = xbch(&fssm(&[(HwStage::Vs, &VS_CODE)]));
        let data = part(&[(0x12, &[0; 16]), (KIND_NATIVE, &es), (KIND_NATIVE, &vs)]);
        let stages: Vec<_> = native_programs(&data)
            .unwrap()
            .iter()
            .map(|p| p.stage)
            .collect();
        assert_eq!(stages, [HwStage::Es, HwStage::Vs]);
    }

    #[test]
    fn pc_layout_has_none() {
        assert!(native_programs(&[0u8; 64]).unwrap().is_empty());
        assert!(
            native_programs(&part(&[(0x0a, b"xbop")]))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rejects_corrupt_blobs() {
        let good = xbch(&fssm(&[(HwStage::Ls, &VS_CODE)]));
        let corrupt = |at: usize, byte: u8| {
            let mut blob = good.clone();
            blob[at] = byte;
            native_programs(&part(&[(KIND_NATIVE, &blob)]))
        };
        assert!(corrupt(4, 9).is_err(), "unknown version");
        assert!(corrupt(16, 0xFF).is_err(), "stated size");
        assert!(corrupt(XBCH_HEADER + 2, 0xFF).is_err(), "zlib stream");
        assert!(native_programs(&part(&[(KIND_NATIVE, &good[..20])])).is_err());

        let mut bad_record = fssm(&[(HwStage::Ls, &VS_CODE)]);
        let at = FSSM_HEADER + slot(HwStage::Ls);
        bad_record[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(native_programs(&part(&[(KIND_NATIVE, &xbch(&bad_record))])).is_err());
    }

    #[test]
    fn rejects_truncated_oversized_and_bad_checksum_xbch_streams() {
        let plain = fssm(&[(HwStage::Vs, &VS_CODE)]);
        let good = xbch(&plain);
        assert_eq!(unpack(&good).unwrap(), plain);

        // Truncated zlib stream (drop last byte, update packed length).
        let mut truncated = good[..good.len() - 1].to_vec();
        let new_packed = (truncated.len() - XBCH_HEADER) as u64;
        truncated[8..16].copy_from_slice(&new_packed.to_le_bytes());
        assert!(unpack(&truncated).is_err());

        // Stated unpacked size smaller than the inflated output.
        let mut oversized = good.clone();
        oversized[16..24].copy_from_slice(&((plain.len() - 1) as u64).to_le_bytes());
        assert!(unpack(&oversized).is_err());

        // Stated unpacked size larger than the inflated output.
        let mut underfilled = good.clone();
        underfilled[16..24].copy_from_slice(&((plain.len() + 1) as u64).to_le_bytes());
        assert!(unpack(&underfilled).is_err());

        // Corrupt Adler-32 trailer.
        let mut bad_adler = good.clone();
        *bad_adler.last_mut().unwrap() ^= 1;
        assert!(unpack(&bad_adler).is_err());
    }

    #[test]
    fn an_fspx_assembled_from_packets_parses_back() {
        let mut packet = [0u8; 0x1c];
        packet[0x0c..0x0e].copy_from_slice(&8u16.to_le_bytes());
        packet[0x0e..0x10].copy_from_slice(&8u16.to_le_bytes());
        packet[0x10..0x12].copy_from_slice(&1u16.to_le_bytes());
        // Bit 4 clear: wave64.
        packet[0x12..0x14].copy_from_slice(&0u16.to_le_bytes());
        packet[0x14..0x18].copy_from_slice(&3u32.to_le_bytes());
        packet[0x18..0x1c].copy_from_slice(&0x18a_u32.to_le_bytes());
        let code: Vec<u8> = [0xBF81_0000u32]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let mut metadata = vec![0u8; FSPX_RECORDS + FSPX_RECORD];
        let metadata_size = metadata.len() as u32;
        metadata[0..4].copy_from_slice(&0x403u32.to_le_bytes());
        metadata[4..8].copy_from_slice(&(metadata_size - 0x14).to_le_bytes());
        metadata[8..12].copy_from_slice(&(code.len() as u32 / 4).to_le_bytes());
        metadata[20] = 0x40;
        metadata[FSPX_RECORDS] = 0x43;

        let fspx = fspx_from_packets(&packet, &[0u8; 16], &code, &metadata);
        assert_eq!(&fspx[..4], b"FSPX");
        let program = fspx_program(&fspx).expect("assembled FSPX parses");
        assert_eq!(program.stage, HwStage::Cs);
        assert!(program.wave64);
        assert_eq!(program.code, code);
        let StageIo::Cs(io) = program.io else {
            panic!("compute stage expected");
        };
        assert_eq!(io.rsrc2, 0x18a);
        assert_eq!(io.threads, [8, 8, 1]);

        let entry = |index: usize| {
            let at = FSPX_HEADER + 16 * index;
            (
                u32::from_le_bytes(fspx[at..at + 4].try_into().expect("4 bytes")),
                u32::from_le_bytes(fspx[at + 4..at + 8].try_into().expect("4 bytes")) as usize,
                u32::from_le_bytes(fspx[at + 8..at + 12].try_into().expect("4 bytes")) as usize,
            )
        };
        assert_eq!(entry(0), (FSPX_PACKET, FSPX_HEADER + 64, packet.len()));
        assert_eq!(entry(1).0, 1);
        assert_eq!(entry(2).0, FSPX_CODE);
        assert_eq!(entry(3).0, FSPX_METADATA);
        assert_eq!(entry(3).1 + metadata.len(), fspx.len());
    }

    #[test]
    fn a_root_constants_resource_is_a_real_root_type() {
        // The capture's failing records: kind 2 (Cbv) bound through root
        // constants (root type 0), four descriptor dwords. The graphics path's
        // `slot57_sgprs` already treats 0 as `dwords`; the FSPX path omitted it.
        let mut packet = [0u8; 0x1c];
        packet[0x0c..0x0e].copy_from_slice(&8u16.to_le_bytes());
        packet[0x0e..0x10].copy_from_slice(&8u16.to_le_bytes());
        packet[0x10..0x12].copy_from_slice(&1u16.to_le_bytes());
        packet[0x14..0x18].copy_from_slice(&3u32.to_le_bytes());
        packet[0x18..0x1c].copy_from_slice(&0x18a_u32.to_le_bytes());
        let code: Vec<u8> = [0xBF81_0000u32]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let mut metadata = vec![0u8; FSPX_RECORDS + 2 * FSPX_RECORD];
        let metadata_size = metadata.len() as u32;
        metadata[0..4].copy_from_slice(&0x403u32.to_le_bytes());
        metadata[4..8].copy_from_slice(&(metadata_size - 0x14).to_le_bytes());
        metadata[8..12].copy_from_slice(&(code.len() as u32 / 4).to_le_bytes());
        metadata[20] = 0x40;
        let record = &mut metadata[FSPX_RECORDS..FSPX_RECORDS + FSPX_RECORD];
        record[0] = 0x41;
        record[4] = 2; // resource kind: Cbv
        record[5] = 0; // root type: Constants
        record[20] = 4; // descriptor dwords
        record[22] = 2; // root slot
        metadata[FSPX_RECORDS + FSPX_RECORD] = 0x43;

        let fspx = fspx_from_packets(&packet, &[0u8; 16], &code, &metadata);
        let program = fspx_program(&fspx).expect("root constants is a real root type");
        assert!(
            program
                .layout
                .iter()
                .any(|p| p.root == RootType::Constants && p.sgprs == 4)
        );
        assert!(
            program
                .used
                .iter()
                .any(|u| u.root == RootType::Constants && u.kind == ResourceType::Cbv)
        );
    }

    #[test]
    fn the_v2_graphics_metadata_records_decode() {
        let mut part = vec![0u8; FSPX_HEADER + 6 * FSPX_RECORD];
        part[0..4].copy_from_slice(&2u32.to_le_bytes());
        let size = (part.len() - 0x0c) as u32;
        part[4..8].copy_from_slice(&size.to_le_bytes());
        part[8..12].copy_from_slice(&0x76u32.to_le_bytes());
        part[12] = 0x40;
        part[13] = 4;
        part[14] = 3;
        for (index, tag) in [0x41u8, 0x41, 0x41, 0x42, 0x42, 0x43].iter().enumerate() {
            part[FSPX_HEADER + FSPX_RECORD * index] = *tag;
        }
        let at = FSPX_HEADER;
        part[at + 4] = 1;
        part[at + 5] = 4;
        part[at + 12..at + 16].copy_from_slice(&14u32.to_le_bytes());
        part[at + 20] = 4;
        part[at + 21] = 0;
        part[at + 22] = 2;
        let at = FSPX_HEADER + FSPX_RECORD * 3;
        part[at + 9] = 0;
        part[at + 10] = 0x0c;
        part[at + 12..at + 16].copy_from_slice(&13u32.to_le_bytes());
        let at = FSPX_HEADER + FSPX_RECORD * 5;
        for index in 0..16 {
            part[at + 4 + index] = index as u8 + 1;
        }

        let meta = graphics_metadata_v2(&part).expect("metadata");
        assert_eq!(meta.resources.len(), 3);
        assert_eq!(meta.views.len(), 2);
        assert_eq!(
            meta.resources[0],
            GraphicsResource {
                kind: 1,
                root: 4,
                table_offset_dwords: 0,
                register: 14,
                dwords: 4,
                user_data: 0,
                slot: 2,
            }
        );
        assert_eq!(
            meta.views[0],
            GraphicsView {
                class: 0,
                kind: 0x0c,
                register: 13,
            }
        );
        assert_eq!(meta.hash[0], 1);
        assert_eq!(meta.hash[15], 16);

        part[4] ^= 1;
        assert!(graphics_metadata_v2(&part).is_err());
    }
}
