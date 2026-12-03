#![cfg(windows)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use riptide_pack::{Pack, PackBuilder, Stage};
use riptide_render::barrier::{
    Barrier, Event, ResourceStates as State, StateTracker, TrackerMode, TransitionFlags,
};
use riptide_render::compare::{Image, compare};
use riptide_render::pso::{
    ComputePipelineDesc, Format, GraphicsPipelineDesc, GraphicsState, MAX_RENDER_TARGETS,
    PipelineDevice, PipelineKind, RootParameter, RootParameterKind, RootSignatureDesc,
    ShaderVisibility, StencilOpDesc, build_and_create,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::core::{GUID, HRESULT};

const SIDE: usize = 64;
const ROW_PITCH: usize = (SIDE * 4).next_multiple_of(256); // D3D12 texture data pitch alignment
const COPY_BYTES: usize = ROW_PITCH * SIDE;
const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
const RGBA8: Format = Format(28); // DXGI_FORMAT_R8G8B8A8_UNORM
const R16_UINT: u32 = 57; // DXGI_FORMAT_R16_UINT
const DRAW_COLOR: u32 = u32::from_le_bytes([35, 151, 225, 255]);
const CLEAR: [u8; 4] = [0; 4];
const INDICES: [u16; 3] = [1, 2, 3];
const TARGET: u64 = 0;
const INDEX: u64 = 1;
const READBACK: u64 = 2;

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_indexed_triangle_draw_and_readback() {
    let Some(mut device) = real_device("gpu_indexed_triangle_draw_and_readback") else {
        return;
    };

    let source = include_bytes!("fixtures/gpu_draw.hlsl");
    let vs = include_bytes!("fixtures/gpu_draw_vs.dxil");
    let ps = include_bytes!("fixtures/gpu_draw_ps.dxil");
    let mut builder = PackBuilder::default();
    let vs_key = builder
        .add(Stage::Vs, source, b"vs_6_0 vs_main", vs.to_vec())
        .unwrap();
    let ps_key = builder
        .add(Stage::Ps, source, b"ps_6_0 ps_main", ps.to_vec())
        .unwrap();
    let (bytes, _) = builder.build().unwrap();
    let root = RootSignatureDesc {
        parameters: &[RootParameter {
            parameter: RootParameterKind::Constants {
                shader_register: 0,
                register_space: 0,
                num_32_bit_values: 1,
            },
            shader_visibility: ShaderVisibility::Pixel,
        }],
        flags: 1, // ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
        ..Default::default()
    };
    let state = GraphicsState {
        rtv_formats: &[RGBA8],
        ..Default::default()
    };
    let pso = build_and_create(
        &mut device,
        &mut Pack::parse(&bytes).unwrap(),
        &[vs_key, ps_key],
        &root,
        PipelineKind::Graphics(&state),
    )
    .expect("create triangle PSO from the pack");
    println!(
        "PSO shader bytes: VS {}, PS {}; pack bytes: {}",
        vs.len(),
        ps.len(),
        bytes.len()
    );

    let color = DRAW_COLOR.to_le_bytes();
    let expected: Vec<u8> = (0..SIDE)
        .flat_map(|y| {
            (0..SIDE).flat_map(move |x| {
                // The fixture's three vertices map to (8,8), (40,8), (8,32).
                // Use doubled pixel centers. No center lies on an edge:
                // 3*(2x+1) + 4*(2y+1) is odd, but the edge threshold is even.
                let inside =
                    x >= 8 && y >= 8 && 3 * (2 * (x - 8) + 1) + 4 * (2 * (y - 8) + 1) < 192;
                if inside { color } else { CLEAR }
            })
        })
        .collect();
    let actual = draw_and_readback(&device.device, &pso.root_signature, &pso.pipeline);
    let image = |data, pitch| Image {
        width: SIDE,
        height: SIDE,
        pitch,
        data,
    };
    let result = compare(image(&expected, SIDE * 4), image(&actual, ROW_PITCH)).unwrap();
    println!(
        "result: differing_pixels={}, expected BLAKE3={}, readback BLAKE3={}",
        result.differing_pixels, result.hash_a, result.hash_b
    );
    for ((x, y), wanted) in [
        ((8, 8), color),
        ((24, 15), color),
        ((0, 0), CLEAR),
        ((40, 8), CLEAR),
    ] {
        let offset = y * ROW_PITCH + x * 4;
        let pixel = &actual[offset..offset + 4];
        println!("pixel ({x}, {y}): {pixel:?}");
        assert_eq!(pixel, wanted, "pixel ({x}, {y})");
    }
    assert_eq!(result.differing_pixels, 0, "{result:?}");
}

type Ptr = *mut c_void;
type Out = *mut Ptr;

const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_QUEUE: GUID = GUID::from_u128(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed);
const IID_ALLOCATOR: GUID = GUID::from_u128(0x6102dee4_af59_4b09_b999_b44d73f09b24);
const IID_LIST: GUID = GUID::from_u128(0x5b160d0f_ac1b_4185_8ba8_b3ae42a5a455);
const IID_FENCE: GUID = GUID::from_u128(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76);
const IID_RESOURCE: GUID = GUID::from_u128(0x696442be_a72e_4059_bc79_5b5c98040fad);
const IID_DESCRIPTOR_HEAP: GUID = GUID::from_u128(0x8efb471d_616c_4f49_90f7_127bb763fa51);
const IID_ROOT_SIGNATURE: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const IID_PIPELINE_STATE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const IID_FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const IID_ADAPTER1: GUID = GUID::from_u128(0x29038f61_3839_4626_91fd_086879011a05);

// Test-local subset of d3d12.h and dxgi1_4.h, as in the GPU PSO and barrier tests.
#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12CreateDevice(adapter: Ptr, level: u32, iid: *const GUID, out: Out) -> HRESULT;
    fn D3D12SerializeRootSignature(
        desc: *const NativeRootDesc,
        version: u32,
        blob: Out,
        errors: Out,
    ) -> HRESULT;
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const GUID, out: Out) -> HRESULT;
}

#[derive(Debug, thiserror::Error)]
#[error("HRESULT {0:#010x}")]
struct ComError(HRESULT);

#[derive(Debug)]
struct Com(Ptr);

impl Com {
    fn receive(create: impl FnOnce(Out) -> HRESULT) -> Result<Self, ComError> {
        let mut ptr = null_mut();
        let hr = create(&mut ptr);
        if hr < 0 {
            return Err(ComError(hr));
        }
        assert!(!ptr.is_null(), "COM succeeded without an interface");
        Ok(Self(ptr))
    }

    fn create(operation: &str, create: impl FnOnce(Out) -> HRESULT) -> Self {
        Self::receive(create).unwrap_or_else(|err| panic!("{operation}: {err}"))
    }

    /// The caller supplies the slot and function signature for this interface.
    unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        // SAFETY: self owns a live interface and the caller knows its vtable.
        unsafe { std::mem::transmute_copy(&(*self.0.cast::<*const Ptr>()).add(slot).read()) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: this interface owns one reference; IUnknown::Release is slot 2.
        unsafe { self.method::<unsafe extern "system" fn(Ptr) -> u32>(2)(self.0) };
    }
}

fn check(hr: HRESULT, operation: &str) {
    assert!(hr >= 0, "{operation}: {}", ComError(hr));
}

#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    subsystem_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    luid: LUID,
    flags: u32,
}

fn real_device(test_name: &str) -> Option<GpuDevice> {
    // SAFETY: null selects the default adapter; the IID and output match ID3D12Device.
    let device = match Com::receive(|out| unsafe {
        D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
    }) {
        Ok(device) => device,
        Err(err) => {
            println!("skip {test_name}: D3D12CreateDevice failed: {err}");
            return None;
        }
    };
    type GetLuid = unsafe extern "system" fn(Ptr, *mut LUID) -> *mut LUID;
    type EnumByLuid = unsafe extern "system" fn(Ptr, LUID, *const GUID, Out) -> HRESULT;
    type GetDesc1 = unsafe extern "system" fn(Ptr, *mut AdapterDesc1) -> HRESULT;
    // SAFETY: GetAdapterLuid uses a hidden output pointer; GetDesc1 writes the
    // native description of the DXGI adapter identified by that LUID.
    let desc = unsafe {
        let mut luid = LUID::default();
        device.method::<GetLuid>(43)(device.0, &mut luid);
        let factory = Com::create("CreateDXGIFactory2", |out| {
            CreateDXGIFactory2(0, &IID_FACTORY4, out)
        });
        let adapter = Com::create("EnumAdapterByLuid", |out| {
            factory.method::<EnumByLuid>(26)(factory.0, luid, &IID_ADAPTER1, out)
        });
        let mut desc = std::mem::MaybeUninit::uninit();
        check(
            adapter.method::<GetDesc1>(10)(adapter.0, desc.as_mut_ptr()),
            "GetDesc1",
        );
        desc.assume_init()
    };
    let end = desc
        .description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.description.len());
    let name = String::from_utf16_lossy(&desc.description[..end]);
    if desc.flags & 2 != 0 {
        // DXGI_ADAPTER_FLAG_SOFTWARE
        println!("skip {test_name}: {name} is a software adapter");
        return None;
    }
    println!(
        "adapter: {name} ({:04x}:{:04x})",
        desc.vendor_id, desc.device_id
    );
    Some(GpuDevice { device })
}

#[repr(C)]
union NativeRootData {
    constants: [u32; 3],
    table_layout: [usize; 2], // Size and alignment of the descriptor-table arm.
}

#[repr(C)]
struct NativeRootParameter {
    kind: u32,
    data: NativeRootData,
    visibility: u32,
}

#[repr(C)]
struct NativeRootDesc {
    parameter_count: u32,
    parameters: *const NativeRootParameter,
    sampler_count: u32,
    samplers: *const c_void,
    flags: u32,
}

#[repr(C)]
#[derive(Default)]
struct NativeBytes(*const u8, usize);

#[repr(C)]
#[derive(Default)]
struct NativeStreamOutput {
    declarations: *const c_void,
    declaration_count: u32,
    strides: *const u32,
    stride_count: u32,
    rasterized_stream: u32,
}

#[repr(C)]
struct NativeBlendTarget {
    blend_enable: i32,
    logic_op_enable: i32,
    src_blend: u32,
    dest_blend: u32,
    blend_op: u32,
    src_blend_alpha: u32,
    dest_blend_alpha: u32,
    blend_op_alpha: u32,
    logic_op: u32,
    write_mask: u8,
}

#[repr(C)]
struct NativeBlend {
    alpha_to_coverage: i32,
    independent_blend: i32,
    targets: [NativeBlendTarget; MAX_RENDER_TARGETS],
}

#[repr(C)]
struct NativeRasterizer {
    fill_mode: u32,
    cull_mode: u32,
    front_counter_clockwise: i32,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_scaled_depth_bias: f32,
    depth_clip_enable: i32,
    multisample_enable: i32,
    antialiased_line_enable: i32,
    forced_sample_count: u32,
    conservative_raster: u32,
}

#[repr(C)]
struct NativeDepthStencil {
    depth_enable: i32,
    depth_write_mask: u32,
    depth_func: u32,
    stencil_enable: i32,
    stencil_read_mask: u8,
    stencil_write_mask: u8,
    front_face: [u32; 4],
    back_face: [u32; 4],
}

#[repr(C)]
#[derive(Default)]
struct NativeInputLayout {
    elements: *const c_void,
    count: u32,
}

#[repr(C)]
struct NativeGraphicsDesc {
    root: Ptr,
    vs: NativeBytes,
    ps: NativeBytes,
    ds: NativeBytes,
    hs: NativeBytes,
    gs: NativeBytes,
    stream_output: NativeStreamOutput,
    blend: NativeBlend,
    sample_mask: u32,
    rasterizer: NativeRasterizer,
    depth_stencil: NativeDepthStencil,
    input_layout: NativeInputLayout,
    strip_cut: u32,
    topology_type: u32,
    render_target_count: u32,
    rtv_formats: [u32; MAX_RENDER_TARGETS],
    dsv_format: u32,
    sample_desc: [u32; 2],
    node_mask: u32,
    cached_pso: NativeBytes,
    flags: u32,
}

struct GpuDevice {
    device: Com,
}

impl PipelineDevice for GpuDevice {
    type RootSignature = Com;
    type Pipeline = Com;
    type Error = ComError;

    fn create_root_signature(&mut self, desc: &RootSignatureDesc<'_>) -> Result<Com, ComError> {
        let [parameter] = desc.parameters else {
            panic!("expected one root parameter")
        };
        let RootParameterKind::Constants {
            shader_register,
            register_space,
            num_32_bit_values,
        } = parameter.parameter
        else {
            panic!("expected root constants")
        };
        assert!(desc.static_samplers.is_empty());
        let parameter = NativeRootParameter {
            kind: 1, // D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS
            data: NativeRootData {
                constants: [shader_register, register_space, num_32_bit_values],
            },
            visibility: parameter.shader_visibility as u32,
        };
        let native = NativeRootDesc {
            parameter_count: 1,
            parameters: &parameter,
            sampler_count: 0,
            samplers: null(),
            flags: desc.flags,
        };
        type BlobPointer = unsafe extern "system" fn(Ptr) -> *const c_void;
        type BlobSize = unsafe extern "system" fn(Ptr) -> usize;
        type CreateRoot =
            unsafe extern "system" fn(Ptr, u32, *const c_void, usize, *const GUID, Out) -> HRESULT;
        // SAFETY: the descriptor and its parameter are live for serialization;
        // the created blob remains live during CreateRootSignature.
        unsafe {
            let blob =
                Com::receive(|out| D3D12SerializeRootSignature(&native, 1, out, null_mut()))?;
            let ptr = blob.method::<BlobPointer>(3)(blob.0);
            let size = blob.method::<BlobSize>(4)(blob.0);
            let create = self.device.method::<CreateRoot>(16);
            Com::receive(|out| create(self.device.0, 0, ptr, size, &IID_ROOT_SIGNATURE, out))
        }
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Com>,
    ) -> Result<Com, ComError> {
        assert!(desc.ms.is_none() && desc.input_layout.is_empty());
        let shader = |bytes: &[u8]| NativeBytes(bytes.as_ptr(), bytes.len());
        let stencil = |op: StencilOpDesc| {
            [
                op.stencil_fail_op,
                op.stencil_depth_fail_op,
                op.stencil_pass_op,
                op.stencil_func,
            ]
        };
        let blend = desc.blend_state;
        let raster = desc.rasterizer_state;
        let depth = desc.depth_stencil_state;
        let native = NativeGraphicsDesc {
            root: desc.root_signature.0,
            vs: shader(desc.vs.expect("triangle VS")),
            ps: shader(desc.ps.expect("triangle PS")),
            ds: NativeBytes::default(),
            hs: NativeBytes::default(),
            gs: NativeBytes::default(),
            stream_output: NativeStreamOutput::default(),
            blend: NativeBlend {
                alpha_to_coverage: blend.alpha_to_coverage_enable.into(),
                independent_blend: blend.independent_blend_enable.into(),
                targets: blend.render_target.map(|target| NativeBlendTarget {
                    blend_enable: target.blend_enable.into(),
                    logic_op_enable: target.logic_op_enable.into(),
                    src_blend: target.src_blend,
                    dest_blend: target.dest_blend,
                    blend_op: target.blend_op,
                    src_blend_alpha: target.src_blend_alpha,
                    dest_blend_alpha: target.dest_blend_alpha,
                    blend_op_alpha: target.blend_op_alpha,
                    logic_op: target.logic_op,
                    write_mask: target.render_target_write_mask,
                }),
            },
            sample_mask: desc.sample_mask,
            rasterizer: NativeRasterizer {
                fill_mode: raster.fill_mode,
                cull_mode: raster.cull_mode,
                front_counter_clockwise: raster.front_counter_clockwise.into(),
                depth_bias: raster.depth_bias,
                depth_bias_clamp: raster.depth_bias_clamp,
                slope_scaled_depth_bias: raster.slope_scaled_depth_bias,
                depth_clip_enable: raster.depth_clip_enable.into(),
                multisample_enable: raster.multisample_enable.into(),
                antialiased_line_enable: raster.antialiased_line_enable.into(),
                forced_sample_count: raster.forced_sample_count,
                conservative_raster: raster.conservative_raster,
            },
            depth_stencil: NativeDepthStencil {
                depth_enable: depth.depth_enable.into(),
                depth_write_mask: depth.depth_write_mask,
                depth_func: depth.depth_func,
                stencil_enable: depth.stencil_enable.into(),
                stencil_read_mask: depth.stencil_read_mask,
                stencil_write_mask: depth.stencil_write_mask,
                front_face: stencil(depth.front_face),
                back_face: stencil(depth.back_face),
            },
            input_layout: NativeInputLayout::default(),
            strip_cut: 0,
            topology_type: desc.primitive_topology_type as u32,
            render_target_count: desc.num_render_targets,
            rtv_formats: desc.rtv_formats.map(|format| format.0),
            dsv_format: desc.dsv_format.0,
            sample_desc: [desc.sample_desc.count, desc.sample_desc.quality],
            node_mask: desc.node_mask,
            cached_pso: NativeBytes::default(),
            flags: desc.flags,
        };
        type CreateGraphics =
            unsafe extern "system" fn(Ptr, *const NativeGraphicsDesc, *const GUID, Out) -> HRESULT;
        // SAFETY: the root signature and shader slices remain live during creation.
        unsafe {
            let create = self.device.method::<CreateGraphics>(10);
            Com::receive(|out| create(self.device.0, &native, &IID_PIPELINE_STATE, out))
        }
    }

    fn create_compute_pipeline(
        &mut self,
        _: &ComputePipelineDesc<'_, Com>,
    ) -> Result<Com, ComError> {
        unreachable!("graphics-only test adapter")
    }
}

#[repr(C)]
struct ResourceDesc {
    dimension: u32,
    alignment: u64,
    width: u64,
    height: u32,
    depth_or_array_size: u16,
    mip_levels: u16,
    format: u32,
    sample_desc: [u32; 2],
    layout: u32,
    flags: u32,
}

const TARGET_DESC: ResourceDesc = ResourceDesc {
    dimension: 3, // TEXTURE2D
    alignment: 0,
    width: SIDE as u64,
    height: SIDE as u32,
    depth_or_array_size: 1,
    mip_levels: 1,
    format: RGBA8.0,
    sample_desc: [1, 0],
    layout: 0, // UNKNOWN
    flags: 1,  // ALLOW_RENDER_TARGET
};

fn buffer_desc(size: usize) -> ResourceDesc {
    ResourceDesc {
        dimension: 1, // BUFFER
        width: size as u64,
        height: 1,
        format: 0, // UNKNOWN
        layout: 1, // ROW_MAJOR
        flags: 0,
        ..TARGET_DESC
    }
}

fn resource(device: &Com, heap_kind: u32, desc: &ResourceDesc, state: State) -> Com {
    // D3D12_HEAP_PROPERTIES has five consecutive 32-bit fields.
    let heap = [heap_kind, 0, 0, 1, 1];
    type CreateResource = unsafe extern "system" fn(
        Ptr,
        *const u32,
        u32,
        *const ResourceDesc,
        u32,
        *const c_void,
        *const GUID,
        Out,
    ) -> HRESULT;
    // SAFETY: the device is live and the native descriptors last through creation.
    unsafe {
        let create = device.method::<CreateResource>(27);
        Com::create("CreateCommittedResource", |out| {
            create(
                device.0,
                heap.as_ptr(),
                0,
                desc,
                state.bits(),
                null(),
                &IID_RESOURCE,
                out,
            )
        })
    }
}

fn with_mapping(
    resource: &Com,
    read_bytes: usize,
    written_bytes: usize,
    access: impl FnOnce(*mut u8),
) {
    // A D3D12_RANGE is two SIZE_T fields; all accesses start at offset zero.
    type Map = unsafe extern "system" fn(Ptr, u32, *const usize, Out) -> HRESULT;
    type Unmap = unsafe extern "system" fn(Ptr, u32, *const usize);
    let mut data = null_mut();
    // SAFETY: callers pass a CPU-visible buffer and limit access to its mapped range.
    unsafe {
        check(
            resource.method::<Map>(8)(resource.0, 0, [0, read_bytes].as_ptr(), &mut data),
            "Map",
        );
        assert!(!data.is_null(), "Map returned a null pointer");
        access(data.cast());
        resource.method::<Unmap>(9)(resource.0, 0, [0, written_bytes].as_ptr());
    }
}

fn render_target_view(device: &Com, target: &Com) -> (Com, usize) {
    // D3D12_DESCRIPTOR_HEAP_DESC: RTV type, one descriptor, no flags, default node.
    let desc = [2_u32, 1, 0, 0];
    type CreateHeap = unsafe extern "system" fn(Ptr, *const u32, *const GUID, Out) -> HRESULT;
    type GetCpuHandle = unsafe extern "system" fn(Ptr, *mut usize) -> *mut usize;
    type CreateRtv = unsafe extern "system" fn(Ptr, Ptr, *const c_void, usize);
    // SAFETY: the output handle uses the native hidden-return convention. The
    // resulting one-descriptor heap stays live during draw submission and wait.
    unsafe {
        let heap = Com::create("CreateDescriptorHeap", |out| {
            device.method::<CreateHeap>(14)(device.0, desc.as_ptr(), &IID_DESCRIPTOR_HEAP, out)
        });
        let mut handle = 0;
        heap.method::<GetCpuHandle>(9)(heap.0, &mut handle);
        assert_ne!(handle, 0);
        device.method::<CreateRtv>(20)(device.0, target.0, null(), handle);
        (heap, handle)
    }
}

#[repr(C)]
struct NativeTransition {
    kind: u32,
    flags: u32,
    resource: Ptr,
    subresource: u32,
    before: u32,
    after: u32,
}

fn transition(list: &Com, tracker: &mut StateTracker, target: &Com, before: State, after: State) {
    let barriers = tracker
        .process(Event::Barrier(Barrier::Transition {
            resource: TARGET,
            subresource: 0,
            before,
            after,
            flags: TransitionFlags::None,
        }))
        .unwrap();
    let [
        Barrier::Transition {
            resource,
            subresource,
            before,
            after,
            flags,
        },
    ] = barriers.as_slice()
    else {
        panic!("expected one target transition");
    };
    assert_eq!(*resource, TARGET);
    let native = NativeTransition {
        kind: 0, // D3D12_RESOURCE_BARRIER_TYPE_TRANSITION
        flags: *flags as u32,
        resource: target.0,
        subresource: *subresource,
        before: before.bits(),
        after: after.bits(),
    };
    type ResourceBarrier = unsafe extern "system" fn(Ptr, u32, *const NativeTransition);
    // SAFETY: the command list is open and the native barrier refers to its live target.
    unsafe { list.method::<ResourceBarrier>(26)(list.0, 1, &native) };
    println!(
        "barrier target (resource {resource}) subresource {subresource}: {:#05x} -> {:#05x}, flags {flags:?}",
        before.bits(),
        after.bits()
    );
}

fn track_use(tracker: &mut StateTracker, resource: u64, required_state: State) {
    assert!(
        tracker
            .process(Event::Use {
                resource,
                subresource: 0,
                required_state
            })
            .unwrap()
            .is_empty()
    );
}

#[repr(C)]
struct IndexView {
    gpu_address: u64,
    size: u32,
    format: u32,
}

fn record_draw(list: &Com, root: &Com, index: &Com, rtv: usize) {
    type GpuAddress = unsafe extern "system" fn(Ptr) -> u64;
    type SetTopology = unsafe extern "system" fn(Ptr, u32);
    type SetViewport = unsafe extern "system" fn(Ptr, u32, *const f32);
    type SetScissor = unsafe extern "system" fn(Ptr, u32, *const i32);
    type SetRoot = unsafe extern "system" fn(Ptr, Ptr);
    type SetConstant = unsafe extern "system" fn(Ptr, u32, u32, u32);
    type SetIndex = unsafe extern "system" fn(Ptr, *const IndexView);
    type SetTargets = unsafe extern "system" fn(Ptr, u32, *const usize, i32, *const usize);
    type ClearTarget = unsafe extern "system" fn(Ptr, usize, *const f32, u32, *const i32);
    type DrawIndexed = unsafe extern "system" fn(Ptr, u32, u32, u32, i32, u32);
    let viewport = [0.0, 0.0, SIDE as f32, SIDE as f32, 0.0, 1.0];
    let scissor = [0, 0, SIDE as i32, SIDE as i32];
    let clear = CLEAR.map(|channel| f32::from(channel) / 255.0);
    let index_count = INDICES.len() as u32;
    // SAFETY: the open list owns the initial PSO, and index, root and RTV stay
    // live until the fence completes. These methods read the arrays synchronously.
    unsafe {
        let index_view = IndexView {
            gpu_address: index.method::<GpuAddress>(11)(index.0),
            size: size_of_val(&INDICES) as u32,
            format: R16_UINT,
        };
        assert_ne!(index_view.gpu_address, 0);
        list.method::<SetTargets>(46)(list.0, 1, &rtv, 0, null());
        list.method::<ClearTarget>(48)(list.0, rtv, clear.as_ptr(), 0, null());
        list.method::<SetViewport>(21)(list.0, 1, viewport.as_ptr());
        list.method::<SetScissor>(22)(list.0, 1, scissor.as_ptr());
        list.method::<SetTopology>(20)(list.0, 4); // TRIANGLELIST
        list.method::<SetIndex>(43)(list.0, &index_view);
        list.method::<SetRoot>(30)(list.0, root.0);
        list.method::<SetConstant>(34)(list.0, 0, DRAW_COLOR, 0);
        list.method::<DrawIndexed>(13)(list.0, index_count, 1, 0, 0, 0);
    }
    println!("draw calls: 1 (DrawIndexedInstanced({index_count}, 1, 0, 0, 0))");
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PlacedFootprint {
    offset: u64,
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    row_pitch: u32,
}

#[repr(C)]
union CopyLocationData {
    footprint: PlacedFootprint,
    subresource: u32,
}

#[repr(C)]
struct CopyLocation {
    resource: Ptr,
    kind: u32,
    data: CopyLocationData,
}

fn copy_target(list: &Com, target: &Com, readback: &Com) {
    let src = CopyLocation {
        resource: target.0,
        kind: 0, // SUBRESOURCE_INDEX
        data: CopyLocationData { subresource: 0 },
    };
    let dst = CopyLocation {
        resource: readback.0,
        kind: 1, // PLACED_FOOTPRINT
        data: CopyLocationData {
            footprint: PlacedFootprint {
                offset: 0,
                format: RGBA8.0,
                width: SIDE as u32,
                height: SIDE as u32,
                depth: 1,
                row_pitch: ROW_PITCH as u32,
            },
        },
    };
    type CopyTexture = unsafe extern "system" fn(
        Ptr,
        *const CopyLocation,
        u32,
        u32,
        u32,
        *const CopyLocation,
        *const c_void,
    );
    // SAFETY: the resources and footprints match, and the list is open.
    unsafe { list.method::<CopyTexture>(16)(list.0, &dst, 0, 0, 0, &src, null()) };
}

fn draw_and_readback(device: &Com, root: &Com, pso: &Com) -> Vec<u8> {
    let target = resource(device, 1, &TARGET_DESC, State::COMMON); // DEFAULT heap
    let index_size = size_of_val(&INDICES);
    let index = resource(device, 2, &buffer_desc(index_size), State::GENERIC_READ); // UPLOAD heap
    let readback = resource(device, 3, &buffer_desc(COPY_BYTES), State::COPY_DEST); // READBACK heap
    let (_rtv_heap, rtv) = render_target_view(device, &target);
    with_mapping(&index, 0, index_size, |data| {
        // SAFETY: both allocations hold index_size bytes and do not overlap.
        unsafe {
            INDICES
                .as_ptr()
                .cast::<u8>()
                .copy_to_nonoverlapping(data, index_size)
        };
    });

    const DIRECT: u32 = 0;
    let mut tracker = StateTracker::new(TrackerMode::Strict);
    tracker.register(TARGET, 1, State::COMMON).unwrap();
    tracker.register(INDEX, 1, State::GENERIC_READ).unwrap();
    tracker.register(READBACK, 1, State::COPY_DEST).unwrap();
    type CreateQueue = unsafe extern "system" fn(Ptr, *const u32, *const GUID, Out) -> HRESULT;
    type CreateAllocator = unsafe extern "system" fn(Ptr, u32, *const GUID, Out) -> HRESULT;
    type CreateList =
        unsafe extern "system" fn(Ptr, u32, u32, Ptr, Ptr, *const GUID, Out) -> HRESULT;
    type CreateFence = unsafe extern "system" fn(Ptr, u64, u32, *const GUID, Out) -> HRESULT;
    // SAFETY: this is a live D3D12 device. The queue, allocator and list all use
    // the direct type. The queue descriptor has four 32-bit fields.
    let (queue, _allocator, list, fence) = unsafe {
        let queue = Com::create("CreateCommandQueue", |out| {
            device.method::<CreateQueue>(8)(device.0, [DIRECT, 0, 0, 0].as_ptr(), &IID_QUEUE, out)
        });
        let allocator = Com::create("CreateCommandAllocator", |out| {
            device.method::<CreateAllocator>(9)(device.0, DIRECT, &IID_ALLOCATOR, out)
        });
        let list = Com::create("CreateCommandList", |out| {
            device.method::<CreateList>(12)(device.0, 0, DIRECT, allocator.0, pso.0, &IID_LIST, out)
        });
        let fence = Com::create("CreateFence", |out| {
            device.method::<CreateFence>(36)(device.0, 0, 0, &IID_FENCE, out)
        });
        (queue, allocator, list, fence)
    };
    transition(
        &list,
        &mut tracker,
        &target,
        State::COMMON,
        State::RENDER_TARGET,
    );
    track_use(&mut tracker, TARGET, State::RENDER_TARGET);
    track_use(&mut tracker, INDEX, State::INDEX_BUFFER);
    record_draw(&list, root, &index, rtv);
    transition(
        &list,
        &mut tracker,
        &target,
        State::RENDER_TARGET,
        State::COPY_SOURCE,
    );
    track_use(&mut tracker, TARGET, State::COPY_SOURCE);
    track_use(&mut tracker, READBACK, State::COPY_DEST);
    copy_target(&list, &target, &readback);
    assert_eq!(tracker.counters().emitted, 2);
    assert_eq!(tracker.counters().missing, 0);
    submit_and_wait(&list, &queue, &fence);
    println!("fence 1 passed; copied bytes: {COPY_BYTES} ({SIDE}x{SIDE} RGBA8, pitch {ROW_PITCH})");

    let mut pixels = vec![0; COPY_BYTES];
    with_mapping(&readback, COPY_BYTES, 0, |data| {
        // SAFETY: the completed copy initialized COPY_BYTES, including every pixel row.
        unsafe { data.copy_to_nonoverlapping(pixels.as_mut_ptr(), COPY_BYTES) };
    });
    pixels
}

struct FenceEvent(HANDLE);

impl Drop for FenceEvent {
    fn drop(&mut self) {
        // SAFETY: this object owns a non-null event handle.
        unsafe { CloseHandle(self.0) };
    }
}

fn submit_and_wait(list: &Com, queue: &Com, fence: &Com) {
    type Close = unsafe extern "system" fn(Ptr) -> HRESULT;
    type Execute = unsafe extern "system" fn(Ptr, u32, *const Ptr);
    type Signal = unsafe extern "system" fn(Ptr, Ptr, u64) -> HRESULT;
    type SetEvent = unsafe extern "system" fn(Ptr, u64, HANDLE) -> HRESULT;
    type GetCompleted = unsafe extern "system" fn(Ptr) -> u64;
    // SAFETY: the list is open and its allocator and resources remain live until
    // the queue reaches fence 1. The event has no custom security or name.
    unsafe {
        check(list.method::<Close>(9)(list.0), "Close");
        let event = CreateEventW(null(), 0, 0, null());
        assert!(
            !event.is_null(),
            "CreateEventW: {}",
            std::io::Error::last_os_error()
        );
        let event = FenceEvent(event);
        check(
            fence.method::<SetEvent>(9)(fence.0, 1, event.0),
            "SetEventOnCompletion",
        );
        queue.method::<Execute>(10)(queue.0, 1, &list.0);
        check(queue.method::<Signal>(14)(queue.0, fence.0, 1), "Signal");
        assert_eq!(
            WaitForSingleObject(event.0, 10_000),
            WAIT_OBJECT_0,
            "fence wait"
        );
        assert_eq!(fence.method::<GetCompleted>(8)(fence.0), 1);
    }
}
