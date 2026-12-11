//! The translated shader's host root signature and the per-list binding state.
//!
//! The root signature is built from [`HostShader`] alone: `b0` user data,
//! root descriptors in space 1, static samplers. The title's table and
//! constants are recorded here and mapped through
//! [`riptide_render::roots::map_user_data`]; a binding that cannot be
//! expressed fails by name, never as a zero.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};

use riptide_render::roots::{RootMapError, TitleRoot, map_user_data};
use riptide_shader::emit::HostShader;

/// `D3D12_ROOT_PARAMETER_TYPE_*` values, in D3D12's order.
pub const ROOT_PARAMETER_TYPE_32BIT_CONSTANTS: u32 = 1;
pub const ROOT_PARAMETER_TYPE_CBV: u32 = 2;
pub const ROOT_PARAMETER_TYPE_SRV: u32 = 3;
pub const ROOT_PARAMETER_TYPE_UAV: u32 = 4;
pub const SHADER_VISIBILITY_ALL: u32 = 0;
pub const ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED: u32 = 0x400;
pub const ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED: u32 = 0x800;
pub const ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT: u32 = 0x1;

const IID_ROOT_SIGNATURE: [u8; 16] = [
    0x66, 0x6b, 0x4a, 0xc5, 0xdf, 0x72, 0xe8, 0x4e, 0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14,
];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RootConstants {
    pub shader_register: u32,
    pub register_space: u32,
    pub num_32bit_values: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RootDescriptor {
    pub shader_register: u32,
    pub register_space: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DescriptorTable {
    pub num_ranges: u32,
    pub ranges: *const c_void,
}

#[repr(C)]
pub union RootParameterData {
    pub constants: RootConstants,
    pub descriptor: RootDescriptor,
    pub table: DescriptorTable,
}

#[repr(C)]
pub struct RootParameter1 {
    pub kind: u32,
    pub parameter: RootParameterData,
    pub visibility: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StaticSamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub border: u32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub shader_register: u32,
    pub register_space: u32,
    pub visibility: u32,
}

#[repr(C)]
pub struct RootSignatureDesc1 {
    pub num_parameters: u32,
    pub parameters: *const RootParameter1,
    pub num_static_samplers: u32,
    pub static_samplers: *const StaticSamplerDesc,
    pub flags: u32,
}

#[repr(C)]
pub struct VersionedDesc {
    pub version: u32,
    pub desc: RootSignatureDesc1,
}

/// The translated root signature's description, without a device.
pub fn description(host: &HostShader) -> (Vec<RootParameter1>, Vec<StaticSamplerDesc>) {
    let mut parameters = Vec::new();
    let dwords = host.user_data_dwords();
    if dwords > 0 {
        parameters.push(RootParameter1 {
            kind: ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            parameter: RootParameterData {
                constants: RootConstants {
                    shader_register: 0,
                    register_space: 0,
                    num_32bit_values: dwords,
                },
            },
            visibility: SHADER_VISIBILITY_ALL,
        });
    }
    for (slots, kind) in [
        (&host.root_cbvs, ROOT_PARAMETER_TYPE_CBV),
        (&host.root_srvs, ROOT_PARAMETER_TYPE_SRV),
        (&host.root_uavs, ROOT_PARAMETER_TYPE_UAV),
    ] {
        for &slot in slots {
            parameters.push(RootParameter1 {
                kind,
                parameter: RootParameterData {
                    descriptor: RootDescriptor {
                        shader_register: u32::from(slot),
                        register_space: 1,
                        flags: 0,
                    },
                },
                visibility: SHADER_VISIBILITY_ALL,
            });
        }
    }
    let samplers = host
        .static_samplers
        .iter()
        .enumerate()
        .map(|(index, sampler)| StaticSamplerDesc {
            filter: sampler.filter,
            address_u: sampler.address[0],
            address_v: sampler.address[1],
            address_w: sampler.address[2],
            mip_lod_bias: sampler.mip_lod_bias,
            max_anisotropy: sampler.max_anisotropy,
            comparison: sampler.comparison,
            border: sampler.border,
            min_lod: sampler.min_lod,
            max_lod: sampler.max_lod,
            shader_register: index as u32,
            register_space: 0,
            visibility: SHADER_VISIBILITY_ALL,
        })
        .collect();
    (parameters, samplers)
}

type BlobPointer = unsafe extern "system" fn(*mut c_void) -> *const c_void;
type BlobSize = unsafe extern "system" fn(*mut c_void) -> usize;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;
type CreateRoot = unsafe extern "system" fn(
    *mut c_void,
    u32,
    *const c_void,
    usize,
    *const [u8; 16],
    *mut *mut c_void,
) -> i32;

fn method<F: Copy>(object: *mut c_void, slot: usize) -> F {
    // SAFETY: a live COM object and the interface's known slot.
    unsafe {
        let table = *(object as *mut *const usize);
        std::mem::transmute_copy(&*table.add(slot))
    }
}

/// Serialize and create a root signature from an already-merged description.
fn create_from(
    host_device: *mut c_void,
    parameters: Vec<RootParameter1>,
    samplers: Vec<StaticSamplerDesc>,
) -> Option<*mut c_void> {
    if host_device.is_null() {
        eprintln!("NATIVE-ROOT no host device");
        return None;
    }
    let desc = VersionedDesc {
        version: 2,
        desc: RootSignatureDesc1 {
            num_parameters: parameters.len() as u32,
            parameters: parameters.as_ptr(),
            num_static_samplers: samplers.len() as u32,
            static_samplers: samplers.as_ptr(),
            flags: ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
                | ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED
                | ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        },
    };
    let Some(serialize) = crate::hle::d3d12_xs::host_serialize_versioned_root_signature() else {
        eprintln!("NATIVE-ROOT no host serializer");
        return None;
    };
    let mut blob = std::ptr::null_mut();
    let mut error = std::ptr::null_mut();
    // SAFETY: the description points at live arrays; the blob is owned below.
    let hr = unsafe {
        serialize(
            (&desc as *const VersionedDesc).cast(),
            &mut blob,
            &mut error,
        )
    };
    if hr < 0 || blob.is_null() {
        eprintln!("NATIVE-ROOT serialize failed hr={hr:#x}");
        return None;
    }
    // SAFETY: a live ID3DBlob.
    let (bytes, len) = unsafe {
        let pointer = method::<BlobPointer>(blob, 3)(blob);
        let len = method::<BlobSize>(blob, 4)(blob);
        (pointer, len)
    };
    if let Ok(dir) = std::env::var("RIPTIDE_ROOT_BLOB_DUMP") {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = std::fs::create_dir_all(&dir);
        let name = format!(
            "root-{}-p{}-s{}-{len}-{seq}.bin",
            std::process::id(),
            parameters.len(),
            samplers.len()
        );
        // SAFETY: the blob owns `len` bytes at `bytes`.
        let blob = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), len) };
        let _ = std::fs::write(std::path::Path::new(&dir).join(name), blob);
    }
    let create = method::<CreateRoot>(host_device, 16);
    let mut root = std::ptr::null_mut();
    // SAFETY: the device and blob are live through the call.
    let hr = unsafe { create(host_device, 0, bytes, len, &IID_ROOT_SIGNATURE, &mut root) };
    crate::hle::d3d12_xs::removal_trace_after(
        host_device,
        "Device.CreateRootSignature(translated)",
        concat!(file!(), ":", line!()),
        &[parameters.len() as u64, samplers.len() as u64],
    );
    // SAFETY: this call owns the blob reference.
    unsafe { method::<Release>(blob, 2)(blob) };
    if hr < 0 || root.is_null() {
        eprintln!("NATIVE-ROOT create failed hr={hr:#x}");
        return None;
    }
    eprintln!(
        "NATIVE-ROOT created root={root:p} params={} samplers={} flags=0x{:#x}",
        parameters.len(),
        samplers.len(),
        desc.desc.flags
    );
    Some(root)
}

/// Serialize and create the translated root signature on the host device.
pub fn create_root_signature(host_device: *mut c_void, host: &HostShader) -> Option<*mut c_void> {
    let (parameters, samplers) = description(host);
    create_from(host_device, parameters, samplers)
}

/// Serialize and create one root signature from the union of several shaders
/// (the graphics VS and PS). The `b0` user-data block takes the largest count;
/// root descriptors and samplers are deduplicated by register.
pub fn create_root_signature_many(
    host_device: *mut c_void,
    hosts: &[&HostShader],
) -> Option<*mut c_void> {
    let mut parameters: Vec<RootParameter1> = Vec::new();
    let mut samplers: Vec<StaticSamplerDesc> = Vec::new();
    let mut user_data = 0u32;
    for host in hosts {
        let (host_parameters, host_samplers) = description(host);
        for parameter in host_parameters {
            if parameter.kind == ROOT_PARAMETER_TYPE_32BIT_CONSTANTS {
                // SAFETY: the kind selects the constants member.
                let dwords = unsafe { parameter.parameter.constants.num_32bit_values };
                user_data = user_data.max(dwords);
                continue;
            }
            // SAFETY: every other parameter here is a root descriptor.
            let descriptor = unsafe { parameter.parameter.descriptor };
            let duplicate = parameters.iter().any(|existing| {
                // SAFETY: the kind selects the descriptor member.
                existing.kind == parameter.kind
                    && unsafe {
                        existing.parameter.descriptor.shader_register == descriptor.shader_register
                            && existing.parameter.descriptor.register_space
                                == descriptor.register_space
                    }
            });
            if !duplicate {
                parameters.push(parameter);
            }
        }
        for sampler in host_samplers {
            let duplicate = samplers.iter().any(|existing| {
                existing.shader_register == sampler.shader_register
                    && existing.register_space == sampler.register_space
            });
            if !duplicate {
                samplers.push(sampler);
            }
        }
    }
    if user_data > 0 {
        parameters.insert(
            0,
            RootParameter1 {
                kind: ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                parameter: RootParameterData {
                    constants: RootConstants {
                        shader_register: 0,
                        register_space: 0,
                        num_32bit_values: user_data,
                    },
                },
                visibility: SHADER_VISIBILITY_ALL,
            },
        );
    }
    create_from(host_device, parameters, samplers)
}

/// A translated PSO: the metadata and the root signature it was created with.
#[derive(Debug)]
pub struct TranslatedPipeline {
    /// The pipeline's primary shader: the PS for a graphics PSO, the CS for a
    /// compute PSO. `vs` or `ms` is the graphics first stage.
    pub host: HostShader,
    pub vs: Option<HostShader>,
    /// The mesh shader when the pipeline has no vertex stage.
    pub ms: Option<HostShader>,
    /// The translated root signature, as a host pointer (kept as an address so
    /// the registry is `Send`).
    pub root: usize,
    /// The graphics PSO's DSV format (0: no depth). A depth view may be bound
    /// only when the PSO names one; binding it for a depth-less PSO is an
    /// invalid call (the host removes the device).
    pub dsv_format: u32,
    /// The graphics PSO's first RTV format (0: none). The live RTV probe
    /// compares it with the bound view's format and the resource's format.
    pub rtv_format: u32,
    /// The graphics PSO's first render-target blend enable.
    pub blend_enable: bool,
    /// The graphics PSO's first render-target write mask (0: no writes).
    pub write_mask: u8,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub alpha_to_coverage: bool,
    /// The graphics PSO's depth enable.
    pub depth_enable: bool,
    /// The graphics PSO's depth write mask and compare function. They matter
    /// only when `depth_enable` is set; the live probe reports them anyway.
    pub depth_write_mask: u32,
    pub depth_func: u32,
    /// The graphics PSO's primitive topology type (0 undefined .. 4 patch).
    pub primitive: u32,
    /// The graphics PSO's rasterizer fill/cull/front-face and depth clip.
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_ccw: bool,
    pub depth_clip: bool,
    /// `(semantic, index, input slot, byte offset)` for each input element.
    pub input_layout: Vec<(String, u32, u32, u32)>,
    /// The title's first-stage container hash (VS or MS) the pack was hit for.
    pub first_container: [u8; 32],
}

impl TranslatedPipeline {
    fn stages(&self) -> impl Iterator<Item = &HostShader> {
        // The combined root signature is built from `[&first, &ps]`, where the
        // first stage is the mesh or the vertex shader.
        self.ms
            .iter()
            .chain(self.vs.iter())
            .chain(std::iter::once(&self.host))
    }

    /// The translated root signature has one b0 parameter (when any stage
    /// declares user data), then the unique CBV/SRV/UAV root descriptors.
    pub fn translated_root_descriptors(&self) -> usize {
        let mut seen: Vec<(u8, u8, u8)> = Vec::new();
        for stage in self.stages() {
            for (kind, slots) in [
                (0u8, &stage.root_cbvs),
                (1, &stage.root_srvs),
                (2, &stage.root_uavs),
            ] {
                for &slot in slots.iter() {
                    if !seen.contains(&(kind, slot, 1)) {
                        seen.push((kind, slot, 1));
                    }
                }
            }
        }
        seen.len()
    }

    pub fn has_user_data(&self) -> bool {
        self.stages().any(|stage| stage.user_data_dwords() > 0)
    }

    /// Every buffer kind the bound stages declare for one root slot, by byte
    /// offset within the table.
    pub fn buffer_kinds_for_slot(&self, slot: u8) -> Vec<(u32, riptide_shader::emit::BufferKind)> {
        let mut out = Vec::new();
        for stage in self.stages() {
            for entry in &stage.buffer_kinds {
                if entry.slot == slot && !out.iter().any(|(offset, _)| *offset == entry.byte_offset)
                {
                    out.push((entry.byte_offset, entry.kind));
                }
            }
        }
        out
    }
}

static PIPELINES: OnceLock<Mutex<HashMap<usize, Arc<TranslatedPipeline>>>> = OnceLock::new();

fn pipelines() -> &'static Mutex<HashMap<usize, Arc<TranslatedPipeline>>> {
    PIPELINES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[allow(clippy::too_many_arguments)] // the pipeline's state is one record
pub fn register_pso(
    pso: *mut c_void,
    host: HostShader,
    vs: Option<HostShader>,
    ms: Option<HostShader>,
    root: *mut c_void,
    dsv_format: u32,
    rtv_format: u32,
    blend_enable: bool,
    write_mask: u8,
    src_blend: u32,
    dest_blend: u32,
    blend_op: u32,
    src_blend_alpha: u32,
    dest_blend_alpha: u32,
    blend_op_alpha: u32,
    alpha_to_coverage: bool,
    depth_enable: bool,
    depth_write_mask: u32,
    depth_func: u32,
    primitive: u32,
    fill_mode: u32,
    cull_mode: u32,
    front_ccw: bool,
    depth_clip: bool,
    input_layout: Vec<(String, u32, u32, u32)>,
    first_container: [u8; 32],
) {
    pipelines()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            pso as usize,
            Arc::new(TranslatedPipeline {
                host,
                vs,
                ms,
                root: root as usize,
                dsv_format,
                rtv_format,
                blend_enable,
                write_mask,
                src_blend,
                dest_blend,
                blend_op,
                src_blend_alpha,
                dest_blend_alpha,
                blend_op_alpha,
                alpha_to_coverage,
                depth_enable,
                depth_write_mask,
                depth_func,
                primitive,
                fill_mode,
                cull_mode,
                front_ccw,
                depth_clip,
                input_layout,
                first_container,
            }),
        );
}

pub fn pipeline(pso: *mut c_void) -> Option<Arc<TranslatedPipeline>> {
    pipelines()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&(pso as usize))
        .cloned()
}

/// A host pipeline state created at most once, on the first bind.
///
/// Under `RIPTIDE_LAZY_PSO` the title's create call returns the loader's object
/// immediately and the host call is deferred to [`Self::get_or_create`]. The
/// result, including a failure, is cached: a pipeline whose host creation
/// failed is not retried on every later bind of the same object.
#[derive(Debug, Default)]
pub struct OnceHostPso {
    slot: OnceLock<Result<usize, i32>>,
}

impl OnceHostPso {
    pub const fn new() -> Self {
        Self {
            slot: OnceLock::new(),
        }
    }

    /// Run `create` once; every caller, including concurrent first binders,
    /// receives that one result.
    pub fn get_or_create<F>(&self, create: F) -> Result<usize, i32>
    where
        F: FnOnce() -> Result<usize, i32>,
    {
        *self.slot.get_or_init(create)
    }
}

/// One list's title bindings for the current translated pipeline.
#[derive(Debug)]
pub struct ListNative {
    pub binding: BindingState,
    /// The host PSO the current pipeline was bound as, for the diagnostic
    /// override that restores it after a single draw.
    pub host_pso: usize,
    /// The title PSO handle; deferred PSO input formats are keyed by it.
    pub title_pso: usize,
}

impl ListNative {
    pub fn new(pipeline: Arc<TranslatedPipeline>) -> Self {
        Self {
            binding: BindingState::new(pipeline),
            host_pso: 0,
            title_pso: 0,
        }
    }
}

/// One list's title bindings for the current translated pipeline.
#[derive(Debug)]
pub struct BindingState {
    pub pipeline: Arc<TranslatedPipeline>,
    roots: Vec<Option<TitleRoot>>,
    heap_start: Option<u64>,
}

impl BindingState {
    pub fn new(pipeline: Arc<TranslatedPipeline>) -> Self {
        Self {
            pipeline,
            roots: Vec::new(),
            heap_start: None,
        }
    }

    pub fn set_heap_start(&mut self, start: u64) {
        self.heap_start = Some(start);
    }

    fn slot(&mut self, slot: u8) -> &mut Option<TitleRoot> {
        let index = usize::from(slot);
        if self.roots.len() <= index {
            self.roots.resize(index + 1, None);
        }
        &mut self.roots[index]
    }

    /// Record a title descriptor table. `handle` is the GPU descriptor handle;
    /// the translated shader reads the byte offset in the bound heap.
    pub fn record_table(&mut self, slot: u8, handle: u64) -> Result<(), String> {
        let start = self.heap_start.ok_or_else(|| {
            format!("title table at root {slot} before any shader-visible heap was bound")
        })?;
        let offset = handle.checked_sub(start).ok_or_else(|| {
            format!(
                "title table at root {slot} handle {handle:#x} is before the heap start {start:#x}"
            )
        })?;
        if std::env::var_os("RIPTIDE_BIND_OFFSETS").is_some() {
            static LOGGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 32 {
                eprintln!(
                    "BIND-TABLE slot={slot} handle={handle:#x} heap_start={start:#x} offset={offset:#x}"
                );
            }
        }
        *self.slot(slot) = Some(TitleRoot::Table { offset });
        Ok(())
    }

    /// Rebase a table root to a host window the caller has copied its cells
    /// into (the title's offset lies past the host heap).
    pub fn set_table_offset(&mut self, slot: u8, offset: u64) {
        *self.slot(slot) = Some(TitleRoot::Table { offset });
    }

    /// Record title root constants, growing the slot to `dest + values.len()`.
    pub fn record_constants(&mut self, slot: u8, dest: u32, values: &[u32]) {
        let end = dest as usize + values.len();
        let entry = self
            .slot(slot)
            .get_or_insert_with(|| TitleRoot::Constants(Vec::new()));
        let constants = match entry {
            TitleRoot::Constants(constants) => constants,
            other => {
                *other = TitleRoot::Constants(Vec::new());
                match other {
                    TitleRoot::Constants(constants) => constants,
                    _ => unreachable!(),
                }
            }
        };
        if constants.len() < end {
            constants.resize(end, 0);
        }
        constants[dest as usize..end].copy_from_slice(values);
    }

    /// The title root state recorded so far, for the live bind dump.
    pub fn roots(&self) -> &[Option<TitleRoot>] {
        &self.roots
    }

    /// The `b0` dwords for the current bindings: the union of the VS and PS
    /// declarations (the combined root signature has one b0 block).
    pub fn dwords(&self) -> Result<Vec<u32>, RootMapError> {
        let mut merged: Vec<u32> = Vec::new();
        for stage in self.pipeline.stages() {
            let values = map_user_data(stage, &self.roots)?;
            if merged.len() < values.len() {
                merged.resize(values.len(), 0);
            }
            merged[..values.len()].copy_from_slice(&values);
        }
        Ok(merged)
    }

    /// The `b0` upload decision for one bind.
    ///
    /// The title binds root parameters in separate calls (a descriptor table at
    /// slot 0, then another at slot 1). A declaration may name a parameter that
    /// a later call binds. `dwords` stays strict for callers that need a
    /// complete set; the bind path waits for the call that completes it.
    pub fn dwords_for_bind(&self) -> Result<BindDwords, RootMapError> {
        match self.dwords() {
            Ok(dwords) => Ok(BindDwords::Ready(dwords)),
            Err(RootMapError::MissingTitle { .. }) => Ok(BindDwords::Deferred),
            Err(error) => Err(error),
        }
    }
}

/// What a bind can do with the current `b0` state.
#[derive(Debug, PartialEq, Eq)]
pub enum BindDwords {
    /// Every declaration resolves; upload these dwords.
    Ready(Vec<u32>),
    /// A declaration names a root parameter this call has not bound yet.
    Deferred,
}

#[cfg(test)]
mod tests {
    use super::*;
    use riptide_shader::RootType;
    use riptide_shader::emit::{StaticSampler, UserData};
    use riptide_shader::native::HwStage;

    fn host() -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: vec![
                UserData {
                    index: 4,
                    slot: 0,
                    root: RootType::Table,
                    dword: 0,
                },
                UserData {
                    index: 0,
                    slot: 1,
                    root: RootType::Constants,
                    dword: 2,
                },
            ],
            samplers: Vec::new(),
            static_samplers: vec![StaticSampler {
                filter: 0x14,
                address: [3, 3, 3],
                mip_lod_bias: 0.0,
                max_anisotropy: 1,
                comparison: 1,
                border: 0,
                min_lod: 0.0,
                max_lod: 12.0,
            }],
            root_cbvs: vec![0],
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            buffer_kinds: Vec::new(),
        }
    }

    fn binding_state() -> BindingState {
        BindingState::new(Arc::new(TranslatedPipeline {
            host: host(),
            vs: None,
            ms: None,
            root: 0,
            dsv_format: 0,
            rtv_format: 0,
            blend_enable: false,
            write_mask: 0,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            alpha_to_coverage: false,
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 0,
            primitive: 0,
            fill_mode: 0,
            cull_mode: 0,
            front_ccw: false,
            depth_clip: false,
            input_layout: Vec::new(),
            first_container: [0; 32],
        }))
    }

    /// A table rebased to a host window (its title offset lay past the host
    /// heap) reaches b0 as the window offset, not the title offset.
    #[test]
    fn a_rebased_table_offset_reaches_b0() {
        let mut state = binding_state();
        state.set_heap_start(0x1000);
        state.record_table(0, 0x1000 + 0x0219_a0a0).unwrap();
        state.record_constants(1, 0, &[7, 8, 9]);
        state.set_table_offset(0, 0x01e8_0000);
        let dwords = state.dwords().unwrap();
        assert_eq!(dwords[4], 0x01e8_0000, "the window offset");
    }

    #[test]
    fn title_table_and_constants_land_in_b0_and_space_1() {
        let mut state = binding_state();
        state.set_heap_start(0x1000);
        state.record_table(0, 0x1060).unwrap();
        state.record_constants(1, 0, &[7, 8, 9]);
        let dwords = state.dwords().unwrap();
        assert_eq!(dwords.len(), 8);
        assert_eq!(dwords[4], 0x60, "the title table offset, not a guess");
        assert_eq!(dwords[0], 9, "the declared constants dword");
        assert_eq!(&dwords[1..4], &[0, 0, 0]);

        let (parameters, samplers) = description(&state.pipeline.host);
        assert_eq!(std::mem::size_of::<RootParameter1>(), 32);
        assert_eq!(std::mem::size_of::<StaticSamplerDesc>(), 52);
        assert_eq!(std::mem::size_of::<RootSignatureDesc1>(), 40);
        assert_eq!(std::mem::size_of::<VersionedDesc>(), 48);
        assert_eq!(parameters[0].kind, ROOT_PARAMETER_TYPE_32BIT_CONSTANTS);
        // SAFETY: the first parameter is the constants arm set above.
        let constants = unsafe { parameters[0].parameter.constants };
        assert_eq!(
            (constants.shader_register, constants.register_space),
            (0, 0)
        );
        assert_eq!(constants.num_32bit_values, 8);
        assert_eq!(parameters[1].kind, ROOT_PARAMETER_TYPE_CBV);
        // SAFETY: the second parameter is the root CBV arm.
        let descriptor = unsafe { parameters[1].parameter.descriptor };
        assert_eq!(
            (descriptor.shader_register, descriptor.register_space),
            (0, 1)
        );
        assert_eq!(samplers[0].register_space, 0);
        assert_eq!(samplers[0].shader_register, 0);
    }

    fn state_for(host: HostShader) -> BindingState {
        BindingState::new(Arc::new(TranslatedPipeline {
            host,
            vs: None,
            ms: None,
            root: 0,
            dsv_format: 0,
            rtv_format: 0,
            blend_enable: false,
            write_mask: 0,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            alpha_to_coverage: false,
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 0,
            primitive: 0,
            fill_mode: 0,
            cull_mode: 0,
            front_ccw: false,
            depth_clip: false,
            input_layout: Vec::new(),
            first_container: [0; 32],
        }))
    }

    #[test]
    fn a_bind_before_a_declared_table_defers_until_the_table_is_bound() {
        // The title binds root tables in separate calls (slot 0, then slot 1).
        // The declaration at index 5 reads the slot 1 table; the first bind
        // cannot build b0 yet and must not fail the bind.
        let mut host = host();
        host.user_data = vec![UserData {
            index: 5,
            slot: 1,
            root: RootType::Table,
            dword: 0,
        }];
        let mut state = state_for(host);
        state.set_heap_start(0x1000);
        state.record_table(0, 0x1000).unwrap();

        assert_eq!(
            state.dwords_for_bind(),
            Ok(BindDwords::Deferred),
            "the declared slot 1 table is not bound yet"
        );

        state.record_table(1, 0x1060).unwrap();
        let BindDwords::Ready(dwords) = state.dwords_for_bind().unwrap() else {
            panic!("slot 1 is bound, so b0 must be ready");
        };
        assert_eq!(dwords[5], 0x60, "the slot 1 table offset");
    }

    #[test]
    fn a_graphics_table_maps_into_b0() {
        let mut host = host();
        host.stage = HwStage::Vs;
        host.user_data = vec![UserData {
            index: 0,
            slot: 0,
            root: RootType::Table,
            dword: 0,
        }];
        let mut state = BindingState::new(Arc::new(TranslatedPipeline {
            host,
            vs: None,
            ms: None,
            root: 0,
            dsv_format: 0,
            rtv_format: 0,
            blend_enable: false,
            write_mask: 0,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            alpha_to_coverage: false,
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 0,
            primitive: 0,
            fill_mode: 0,
            cull_mode: 0,
            front_ccw: false,
            depth_clip: false,
            input_layout: Vec::new(),
            first_container: [0; 32],
        }));
        state.set_heap_start(0x1000);
        state.record_table(0, 0x1060).unwrap();
        let dwords = state.dwords().unwrap();
        assert_eq!(dwords[0], 0x60, "the graphics table offset");
        let (parameters, _) = description(&state.pipeline.host);
        assert_eq!(parameters[0].kind, ROOT_PARAMETER_TYPE_32BIT_CONSTANTS);
        // SAFETY: the first parameter is the constants arm set above.
        assert_eq!(
            unsafe { parameters[0].parameter.constants }.num_32bit_values,
            4
        );
    }

    #[test]
    fn a_missing_or_unexpressible_binding_fails_by_name() {
        let mut state = binding_state();
        let error = state.dwords().unwrap_err();
        assert!(error.to_string().contains("has not set"));

        state.set_heap_start(0);
        state.record_table(0, 0).unwrap();
        assert!(
            state.dwords().is_err(),
            "the constants declaration is still unset"
        );

        let mut state = binding_state();
        state.set_heap_start(0x1000);
        let error = state.record_table(0, 0x100).unwrap_err();
        assert!(error.contains("before the heap start"));

        let mut host = host();
        host.user_data = vec![UserData {
            index: 0,
            slot: 0,
            root: RootType::Descriptor,
            dword: 0,
        }];
        let mut state = BindingState::new(Arc::new(TranslatedPipeline {
            host,
            vs: None,
            ms: None,
            root: 0,
            dsv_format: 0,
            rtv_format: 0,
            blend_enable: false,
            write_mask: 0,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            alpha_to_coverage: false,
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 0,
            primitive: 0,
            fill_mode: 0,
            cull_mode: 0,
            front_ccw: false,
            depth_clip: false,
            input_layout: Vec::new(),
            first_container: [0; 32],
        }));
        state.set_heap_start(0);
        let error = state.dwords().unwrap_err();
        assert!(error.to_string().contains("cannot be expressed"));
    }

    #[test]
    fn a_gpu_table_handle_maps_to_the_host_heap() {
        let mut state = BindingState::new(Arc::new(TranslatedPipeline {
            host: host(),
            vs: None,
            ms: None,
            root: 0,
            dsv_format: 0,
            rtv_format: 0,
            blend_enable: false,
            write_mask: 0,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            alpha_to_coverage: false,
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 0,
            primitive: 0,
            fill_mode: 0,
            cull_mode: 0,
            front_ccw: false,
            depth_clip: false,
            input_layout: Vec::new(),
            first_container: [0; 32],
        }));
        state.set_heap_start(0x1_0000_0000);
        state.record_table(0, 0x1_0000_0000 + 0x60).unwrap();
        assert_eq!(state.roots()[0], Some(TitleRoot::Table { offset: 0x60 }));
    }

    #[test]
    fn a_deferred_pipeline_is_created_on_the_first_call_only() {
        let once = OnceHostPso::new();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let create = || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(0x1000)
        };
        assert_eq!(once.get_or_create(create), Ok(0x1000));
        // A later bind sees the cached object and does not call the creator.
        assert_eq!(once.get_or_create(|| Ok(0x2000)), Ok(0x1000));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn concurrent_first_binds_create_the_host_pipeline_once() {
        let once = Arc::new(OnceHostPso::new());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let once = Arc::clone(&once);
            let calls = Arc::clone(&calls);
            threads.push(std::thread::spawn(move || {
                once.get_or_create(|| {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(0xabc0)
                })
            }));
        }
        for thread in threads {
            assert_eq!(thread.join().unwrap(), Ok(0xabc0));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_host_creation_is_not_retried() {
        let once = OnceHostPso::new();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let fail = || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(0x8000_4005_u32 as i32)
        };
        assert_eq!(once.get_or_create(fail), Err(0x8000_4005_u32 as i32));
        // The failure is the cached answer: the host is not asked again.
        assert_eq!(
            once.get_or_create(|| Ok(0x3000)),
            Err(0x8000_4005_u32 as i32)
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
