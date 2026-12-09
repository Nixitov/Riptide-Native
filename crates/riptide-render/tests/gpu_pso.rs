#![cfg(windows)]

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ptr::{NonNull, null, null_mut};

use riptide_pack::{Pack, PackBuilder, PackMiss, PipelineKey, Stage};
use riptide_render::pso::{
    ComputePipelineDesc, ComputeState, Format, GraphicsPipelineDesc, GraphicsState,
    MAX_RENDER_TARGETS, PipelineDevice, PipelineKind, PsoError, RootSignatureDesc, StencilOpDesc,
    build_and_create,
};
use windows_sys::Win32::Foundation::LUID;
use windows_sys::core::{GUID, HRESULT};

const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_ROOT_SIGNATURE: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const IID_PIPELINE_STATE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const IID_FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const IID_ADAPTER1: GUID = GUID::from_u128(0x29038f61_3839_4626_91fd_086879011a05);
const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
const D3D_ROOT_SIGNATURE_VERSION_1_0: u32 = 1;
const DXGI_FORMAT_R8G8B8A8_UNORM: Format = Format(28);
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

#[repr(C)]
struct NativeRootDesc {
    num_parameters: u32,
    parameters: *const c_void,
    num_static_samplers: u32,
    static_samplers: *const c_void,
    flags: u32,
}

#[repr(C)]
struct NativeComputeDesc {
    root_signature: *mut c_void,
    cs: *const u8,
    cs_len: usize,
    node_mask: u32,
    cached_pso: *const c_void,
    cached_pso_len: usize,
    flags: u32,
}

// Match the PC D3D12 descriptors in d3d12.h. In particular, BOOL is i32,
// and pointers and SIZE_T fields must have their native alignment.
#[repr(C)]
#[derive(Default)]
struct NativeShaderBytecode {
    bytes: *const u8,
    len: usize,
}

impl NativeShaderBytecode {
    fn from_slice(bytes: Option<&[u8]>) -> Self {
        bytes.map_or_else(Self::default, |bytes| Self {
            bytes: bytes.as_ptr(),
            len: bytes.len(),
        })
    }
}

#[repr(C)]
#[derive(Default)]
struct NativeStreamOutputDesc {
    declarations: *const c_void,
    num_entries: u32,
    buffer_strides: *const u32,
    num_strides: u32,
    rasterized_stream: u32,
}

#[repr(C)]
struct NativeRenderTargetBlendDesc {
    blend_enable: i32,
    logic_op_enable: i32,
    src_blend: u32,
    dest_blend: u32,
    blend_op: u32,
    src_blend_alpha: u32,
    dest_blend_alpha: u32,
    blend_op_alpha: u32,
    logic_op: u32,
    render_target_write_mask: u8,
}

#[repr(C)]
struct NativeBlendDesc {
    alpha_to_coverage_enable: i32,
    independent_blend_enable: i32,
    render_target: [NativeRenderTargetBlendDesc; MAX_RENDER_TARGETS],
}

#[repr(C)]
struct NativeRasterizerDesc {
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
struct NativeStencilOpDesc {
    stencil_fail_op: u32,
    stencil_depth_fail_op: u32,
    stencil_pass_op: u32,
    stencil_func: u32,
}

impl From<StencilOpDesc> for NativeStencilOpDesc {
    fn from(desc: StencilOpDesc) -> Self {
        Self {
            stencil_fail_op: desc.stencil_fail_op,
            stencil_depth_fail_op: desc.stencil_depth_fail_op,
            stencil_pass_op: desc.stencil_pass_op,
            stencil_func: desc.stencil_func,
        }
    }
}

#[repr(C)]
struct NativeDepthStencilDesc {
    depth_enable: i32,
    depth_write_mask: u32,
    depth_func: u32,
    stencil_enable: i32,
    stencil_read_mask: u8,
    stencil_write_mask: u8,
    front_face: NativeStencilOpDesc,
    back_face: NativeStencilOpDesc,
}

#[repr(C)]
#[derive(Default)]
struct NativeInputLayoutDesc {
    elements: *const c_void,
    num_elements: u32,
}

#[repr(C)]
struct NativeSampleDesc {
    count: u32,
    quality: u32,
}

#[repr(C)]
#[derive(Default)]
struct NativeCachedPipelineState {
    blob: *const c_void,
    len: usize,
}

#[repr(C)]
struct NativeGraphicsDesc {
    root_signature: *mut c_void,
    vs: NativeShaderBytecode,
    ps: NativeShaderBytecode,
    ds: NativeShaderBytecode,
    hs: NativeShaderBytecode,
    gs: NativeShaderBytecode,
    stream_output: NativeStreamOutputDesc,
    blend_state: NativeBlendDesc,
    sample_mask: u32,
    rasterizer_state: NativeRasterizerDesc,
    depth_stencil_state: NativeDepthStencilDesc,
    input_layout: NativeInputLayoutDesc,
    ib_strip_cut_value: u32,
    primitive_topology_type: u32,
    num_render_targets: u32,
    rtv_formats: [u32; MAX_RENDER_TARGETS],
    dsv_format: u32,
    sample_desc: NativeSampleDesc,
    node_mask: u32,
    cached_pso: NativeCachedPipelineState,
    flags: u32,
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

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12CreateDevice(
        adapter: *mut c_void,
        feature_level: u32,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT;
    fn D3D12SerializeRootSignature(
        desc: *const NativeRootDesc,
        version: u32,
        blob: *mut *mut c_void,
        errors: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

#[derive(Debug, thiserror::Error)]
#[error("HRESULT {0:#010x}")]
struct ComError(HRESULT);

#[derive(Debug)]
struct ComPtr(NonNull<c_void>);

impl ComPtr {
    fn receive(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Self, ComError> {
        let mut out = null_mut();
        let hr = call(&mut out);
        if hr < 0 {
            return Err(ComError(hr));
        }
        Ok(Self(
            NonNull::new(out).expect("COM returned success but no interface"),
        ))
    }

    fn raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    /// The slot and F must match the COM interface that this reference owns.
    unsafe fn method<F>(&self, slot: usize) -> F {
        // SAFETY: the pointer is a live COM reference and the caller knows its method layout.
        unsafe {
            let table = *self.raw().cast::<*const usize>();
            std::mem::transmute_copy(&*table.add(slot))
        }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: IUnknown::Release is slot 2 for every owned COM interface.
        unsafe { self.method::<Release>(2)(self.raw()) };
    }
}

/// Test adapter for an empty root signature, compute, and graphics with no input layout.
struct GpuDevice(ComPtr);

impl GpuDevice {
    fn create_root_from_blob(&mut self, blob: &[u8]) -> Result<ComPtr, ComError> {
        type CreateRoot = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const c_void,
            usize,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        // SAFETY: the serialized blob is live through the call and is a valid
        // D3D12 root signature description.
        unsafe {
            let create = self.0.method::<CreateRoot>(16);
            ComPtr::receive(|out| {
                create(
                    self.0.raw(),
                    0,
                    blob.as_ptr().cast(),
                    blob.len(),
                    &IID_ROOT_SIGNATURE,
                    out,
                )
            })
        }
    }
}

impl PipelineDevice for GpuDevice {
    type RootSignature = ComPtr;
    type Pipeline = ComPtr;
    type Error = ComError;

    fn create_root_signature(&mut self, desc: &RootSignatureDesc<'_>) -> Result<ComPtr, ComError> {
        assert!(desc.parameters.is_empty() && desc.static_samplers.is_empty());
        let native = NativeRootDesc {
            num_parameters: 0,
            parameters: null(),
            num_static_samplers: 0,
            static_samplers: null(),
            flags: desc.flags,
        };
        type BufferPointer = unsafe extern "system" fn(*mut c_void) -> *const c_void;
        type BufferSize = unsafe extern "system" fn(*mut c_void) -> usize;
        type CreateRoot = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const c_void,
            usize,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        // SAFETY: the descriptor is valid for the serializer, which returns a live
        // ID3DBlob. Its bytes remain live through ID3D12Device::CreateRootSignature.
        unsafe {
            let blob = ComPtr::receive(|out| {
                D3D12SerializeRootSignature(
                    &native,
                    D3D_ROOT_SIGNATURE_VERSION_1_0,
                    out,
                    null_mut(),
                )
            })
            .expect("D3D12SerializeRootSignature");
            let ptr = blob.method::<BufferPointer>(3)(blob.raw());
            let len = blob.method::<BufferSize>(4)(blob.raw());
            let create = self.0.method::<CreateRoot>(16);
            ComPtr::receive(|out| create(self.0.raw(), 0, ptr, len, &IID_ROOT_SIGNATURE, out))
        }
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, ComPtr>,
    ) -> Result<ComPtr, ComError> {
        assert!(desc.ms.is_none() && desc.input_layout.is_empty());
        let blend = desc.blend_state;
        let raster = desc.rasterizer_state;
        let depth = desc.depth_stencil_state;
        let native = NativeGraphicsDesc {
            root_signature: desc.root_signature.raw(),
            vs: NativeShaderBytecode::from_slice(desc.vs),
            ps: NativeShaderBytecode::from_slice(desc.ps),
            ds: NativeShaderBytecode::default(),
            hs: NativeShaderBytecode::default(),
            gs: NativeShaderBytecode::default(),
            stream_output: NativeStreamOutputDesc::default(),
            blend_state: NativeBlendDesc {
                alpha_to_coverage_enable: blend.alpha_to_coverage_enable.into(),
                independent_blend_enable: blend.independent_blend_enable.into(),
                render_target: blend
                    .render_target
                    .map(|target| NativeRenderTargetBlendDesc {
                        blend_enable: target.blend_enable.into(),
                        logic_op_enable: target.logic_op_enable.into(),
                        src_blend: target.src_blend,
                        dest_blend: target.dest_blend,
                        blend_op: target.blend_op,
                        src_blend_alpha: target.src_blend_alpha,
                        dest_blend_alpha: target.dest_blend_alpha,
                        blend_op_alpha: target.blend_op_alpha,
                        logic_op: target.logic_op,
                        render_target_write_mask: target.render_target_write_mask,
                    }),
            },
            sample_mask: desc.sample_mask,
            rasterizer_state: NativeRasterizerDesc {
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
            depth_stencil_state: NativeDepthStencilDesc {
                depth_enable: depth.depth_enable.into(),
                depth_write_mask: depth.depth_write_mask,
                depth_func: depth.depth_func,
                stencil_enable: depth.stencil_enable.into(),
                stencil_read_mask: depth.stencil_read_mask,
                stencil_write_mask: depth.stencil_write_mask,
                front_face: depth.front_face.into(),
                back_face: depth.back_face.into(),
            },
            input_layout: NativeInputLayoutDesc::default(),
            ib_strip_cut_value: 0, // D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED
            primitive_topology_type: desc.primitive_topology_type as u32,
            num_render_targets: desc.num_render_targets,
            rtv_formats: desc.rtv_formats.map(|format| format.0),
            dsv_format: desc.dsv_format.0,
            sample_desc: NativeSampleDesc {
                count: desc.sample_desc.count,
                quality: desc.sample_desc.quality,
            },
            node_mask: desc.node_mask,
            cached_pso: NativeCachedPipelineState::default(),
            flags: desc.flags,
        };
        type CreateGraphics = unsafe extern "system" fn(
            *mut c_void,
            *const NativeGraphicsDesc,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        // SAFETY: MinGW d3d12.h puts CreateGraphicsPipelineState at slot 10 of
        // ID3D12DeviceVtbl. The device owns that interface, and the shader
        // slices and root signature stay live through the call.
        unsafe {
            let create = self.0.method::<CreateGraphics>(10);
            ComPtr::receive(|out| create(self.0.raw(), &native, &IID_PIPELINE_STATE, out))
        }
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc<'_, ComPtr>,
    ) -> Result<ComPtr, ComError> {
        let native = NativeComputeDesc {
            root_signature: desc.root_signature.raw(),
            cs: desc.cs.as_ptr(),
            cs_len: desc.cs.len(),
            node_mask: desc.node_mask,
            cached_pso: null(),
            cached_pso_len: 0,
            flags: desc.flags,
        };
        type CreateCompute = unsafe extern "system" fn(
            *mut c_void,
            *const NativeComputeDesc,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT;
        // SAFETY: self owns the device; the shader bytes and the root signature
        // in the descriptor stay live through ID3D12Device::CreateComputePipelineState.
        unsafe {
            let create = self.0.method::<CreateCompute>(11);
            ComPtr::receive(|out| create(self.0.raw(), &native, &IID_PIPELINE_STATE, out))
        }
    }
}

fn device_adapter(device: &ComPtr) -> AdapterDesc1 {
    // Windows COM returns this struct through a hidden out pointer.
    type GetLuid = unsafe extern "system" fn(*mut c_void, *mut LUID);
    type EnumByLuid =
        unsafe extern "system" fn(*mut c_void, LUID, *const GUID, *mut *mut c_void) -> HRESULT;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> HRESULT;
    // SAFETY: each pointer is a live interface of the requested type. GetDesc1
    // initializes the entire description on success.
    unsafe {
        let mut luid = LUID::default();
        device.method::<GetLuid>(43)(device.raw(), &mut luid);
        let factory = ComPtr::receive(|out| CreateDXGIFactory2(0, &IID_FACTORY4, out))
            .expect("CreateDXGIFactory2");
        let enumerate = factory.method::<EnumByLuid>(26);
        let adapter = ComPtr::receive(|out| enumerate(factory.raw(), luid, &IID_ADAPTER1, out))
            .expect("EnumAdapterByLuid for the D3D12 device");
        let mut desc = MaybeUninit::uninit();
        let hr = adapter.method::<GetDesc1>(10)(adapter.raw(), desc.as_mut_ptr());
        assert!(hr >= 0, "GetDesc1 failed: HRESULT {hr:#010x}");
        desc.assume_init()
    }
}

fn real_device(test_name: &str) -> Option<GpuDevice> {
    // SAFETY: a null adapter requests the default adapter, as in the swapchain test.
    let device = ComPtr::receive(|out| unsafe {
        D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
    });
    let device = match device {
        Ok(device) => GpuDevice(device),
        Err(error) => {
            println!("skip {test_name}: D3D12CreateDevice failed: {error}");
            return None;
        }
    };
    let adapter = device_adapter(&device.0);
    let end = adapter
        .description
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(128);
    let name = String::from_utf16_lossy(&adapter.description[..end]);
    if adapter.flags & DXGI_ADAPTER_FLAG_SOFTWARE != 0 {
        println!("skip {test_name}: {name} is a software adapter");
        return None;
    }
    println!(
        "adapter: {name} ({:04x}:{:04x})",
        adapter.vendor_id, adapter.device_id
    );
    Some(device)
}

/// Select an adapter by PCI vendor (0x10de NVIDIA, 0x1002 AMD) instead of the
/// default adapter, so the same PSO can be tested on a second driver.
fn real_device_vendor(test_name: &str, vendor: u32) -> Option<GpuDevice> {
    type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> HRESULT;
    let factory =
        ComPtr::receive(|out| unsafe { CreateDXGIFactory2(0, &IID_FACTORY4, out) }).ok()?;
    for index in 0..8u32 {
        // SAFETY: the factory is live and the slot is IDXGIFactory1::EnumAdapters1.
        let adapter = (unsafe {
            let enumerate = factory.method::<EnumAdapters1>(12);
            ComPtr::receive(|out| enumerate(factory.raw(), index, out))
        })
        .ok()?;
        let mut desc = MaybeUninit::<AdapterDesc1>::uninit();
        // SAFETY: a live adapter and the slot is IDXGIAdapter1::GetDesc1.
        let hr = unsafe { adapter.method::<GetDesc1>(10)(adapter.raw(), desc.as_mut_ptr()) };
        if hr < 0 {
            continue;
        }
        // SAFETY: GetDesc1 succeeded and initialized the description.
        let desc = unsafe { desc.assume_init() };
        if desc.vendor_id != vendor || desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE != 0 {
            continue;
        }
        // SAFETY: the adapter is live for the call and the device IID is valid.
        let device = ComPtr::receive(|out| unsafe {
            D3D12CreateDevice(adapter.raw(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
        });
        match device {
            Ok(device) => {
                let end = desc
                    .description
                    .iter()
                    .position(|&ch| ch == 0)
                    .unwrap_or(128);
                let name = String::from_utf16_lossy(&desc.description[..end]);
                println!(
                    "adapter: {name} ({:04x}:{:04x}) [vendor {vendor:#06x}]",
                    desc.vendor_id, desc.device_id
                );
                return Some(GpuDevice(device));
            }
            Err(error) => {
                println!(
                    "skip {test_name}: vendor {vendor:#06x} D3D12CreateDevice failed: {error}"
                );
                return None;
            }
        }
    }
    println!("skip {test_name}: no adapter with vendor {vendor:#06x}");
    None
}

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_compute_pso_from_pack() {
    let Some(mut device) = real_device("gpu_compute_pso_from_pack") else {
        return;
    };
    let source = include_bytes!("fixtures/gpu_pso_cs.hlsl");
    let dxil = include_bytes!("fixtures/gpu_pso_cs.dxil");
    let mut builder = PackBuilder::default();
    let key = builder
        .add(Stage::Cs, source, b"cs_6_0 main", dxil.to_vec())
        .unwrap();
    let (bytes, _) = builder.build().unwrap();
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc::default();
    let kind = PipelineKind::Compute(ComputeState::default());

    // The adapter returns Ok only if both COM outputs are non-null.
    let _created = build_and_create(&mut device, &mut pack, &[key], &root, kind)
        .expect("create a root signature and compute PSO from the pack");
    println!(
        "created a root signature and compute PSO from {} pack bytes",
        dxil.len()
    );

    let missing = PipelineKey::derive(Stage::Cs, source, b"missing");
    let error = build_and_create(&mut device, &mut pack, &[missing], &root, kind).unwrap_err();
    match &error {
        PsoError::PackMiss(miss) => assert_eq!(
            *miss,
            PackMiss {
                key: missing.hash,
                stage: Stage::Cs,
            },
        ),
        other => panic!("expected a named pack miss, got {other:?}"),
    }
    println!("pack miss: {error}");
}

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_graphics_pso_from_pack() {
    let Some(mut device) = real_device("gpu_graphics_pso_from_pack") else {
        return;
    };
    let vs_source = include_bytes!("fixtures/gpu_pso_vs.hlsl");
    let vs_dxil = include_bytes!("fixtures/gpu_pso_vs.dxil");
    let ps_source = include_bytes!("fixtures/gpu_pso_ps.hlsl");
    let ps_dxil = include_bytes!("fixtures/gpu_pso_ps.dxil");
    let mut builder = PackBuilder::default();
    let vs = builder
        .add(Stage::Vs, vs_source, b"vs_6_0 main", vs_dxil.to_vec())
        .unwrap();
    let ps = builder
        .add(Stage::Ps, ps_source, b"ps_6_0 main", ps_dxil.to_vec())
        .unwrap();
    // Use a nonempty, invalid blob so it reaches the device.
    let corrupt_vs = builder
        .add(Stage::Vs, vs_source, b"corrupt", b"invalid DXIL".to_vec())
        .unwrap();
    let (bytes, _) = builder.build().unwrap();
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc::default();
    let state = GraphicsState {
        rtv_formats: &[DXGI_FORMAT_R8G8B8A8_UNORM],
        ..GraphicsState::default()
    };
    let kind = PipelineKind::Graphics(&state);

    // The adapter returns Ok only if both COM outputs are non-null.
    let _created = build_and_create(&mut device, &mut pack, &[vs, ps], &root, kind)
        .expect("create a root signature and graphics PSO from the pack");
    println!(
        "created a root signature and graphics PSO from {} VS + {} PS pack bytes",
        vs_dxil.len(),
        ps_dxil.len()
    );

    let missing = PipelineKey::derive(Stage::Vs, vs_source, b"missing");
    let error = build_and_create(&mut device, &mut pack, &[missing, ps], &root, kind).unwrap_err();
    match &error {
        PsoError::PackMiss(miss) => assert_eq!(
            *miss,
            PackMiss {
                key: missing.hash,
                stage: Stage::Vs,
            },
        ),
        other => panic!("expected a named pack miss, got {other:?}"),
    }
    println!("pack miss: {error}");

    let error =
        build_and_create(&mut device, &mut pack, &[corrupt_vs, ps], &root, kind).unwrap_err();
    let PsoError::Pipeline(error) = error else {
        panic!("expected CreateGraphicsPipelineState to reject the corrupt VS, got {error:?}");
    };
    println!("CreateGraphicsPipelineState rejected the corrupt VS: {error}");
}

/// The composite red PS (our offline dxc asset) is accepted by the device with
/// the repo VS and an empty input layout: the no-title reproduction of the
/// COMPOSITE-RED PSO. The loader's failure was the input-layout format lookup
/// (deferred PSOs key formats by the title handle), not this blob.
#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_solid_red_ps_is_accepted() {
    let Some(mut device) = real_device("gpu_solid_red_ps_is_accepted") else {
        return;
    };
    let vs_source = include_bytes!("fixtures/gpu_pso_vs.hlsl");
    let vs_dxil = include_bytes!("fixtures/gpu_pso_vs.dxil");
    let red = include_bytes!("../../riptide-loader/assets/plane-pass/solid_red.dxil");
    let mut builder = PackBuilder::default();
    let vs = builder
        .add(Stage::Vs, vs_source, b"vs_6_0 main", vs_dxil.to_vec())
        .unwrap();
    let ps = builder
        .add(
            Stage::Ps,
            b"float4 main() : SV_Target",
            b"ps_6_0 main",
            red.to_vec(),
        )
        .unwrap();
    let (bytes, _) = builder.build().unwrap();
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc::default();
    let state = GraphicsState {
        rtv_formats: &[DXGI_FORMAT_R8G8B8A8_UNORM],
        ..GraphicsState::default()
    };
    let kind = PipelineKind::Graphics(&state);
    build_and_create(&mut device, &mut pack, &[vs, ps], &root, kind)
        .expect("the device accepts the solid-red PS");
    println!(
        "created a graphics PSO with the solid-red PS ({} bytes)",
        red.len()
    );
}

/// #526: create the failing Game Init compute PSO on a fresh device, with a
/// root signature matching the translated DXIL (one root CBV b0 + heap-direct
/// indexing). Reads `RIPTIDE_PSO526_DXIL`; prints the HRESULT and the process
/// commit before/after.
#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_pso_526() {
    let device = match std::env::var("RIPTIDE_PSO526_VENDOR").ok().as_deref() {
        Some("amd") => real_device_vendor("gpu_pso_526", 0x1002),
        Some("nvidia") => real_device_vendor("gpu_pso_526", 0x10de),
        _ => real_device("gpu_pso_526"),
    };
    let Some(mut device) = device else {
        return;
    };
    let path = std::env::var("RIPTIDE_PSO526_DXIL").expect("RIPTIDE_PSO526_DXIL");
    let dxil = std::fs::read(&path).expect("read the translated DXIL");
    let root_path = std::env::var("RIPTIDE_PSO526_ROOT").expect("RIPTIDE_PSO526_ROOT");
    let root_blob = std::fs::read(&root_path).expect("read the translated root signature");
    let digest = {
        // A cheap identity for the blob so runs can be told apart.
        let mut hash = 0x811c_9dc5u32;
        for &byte in &root_blob {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        hash
    };
    println!(
        "gpu_pso_526: dxil={} bytes root={} bytes root_fnv={digest:#010x}",
        dxil.len(),
        root_blob.len()
    );
    let root = device
        .create_root_from_blob(&root_blob)
        .expect("create the root signature from the captured blob");
    let before = commit();
    let desc = ComputePipelineDesc {
        root_signature: &root,
        cs: &dxil,
        node_mask: 1,
        flags: 0,
    };
    match device.create_compute_pipeline(&desc) {
        Ok(_) => println!(
            "gpu_pso_526: OK bytes={} commit_before={} commit_after={}",
            dxil.len(),
            before,
            commit()
        ),
        Err(error) => println!(
            "gpu_pso_526: ERR {error} commit_before={} commit_after={}",
            before,
            commit()
        ),
    }
}

fn commit() -> u64 {
    #[repr(C)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut counters = Counters {
        cb: std::mem::size_of::<Counters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    // SAFETY: a live process handle and a counters buffer of the declared size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        counters.pagefile_usage as u64
    } else {
        0
    }
}
