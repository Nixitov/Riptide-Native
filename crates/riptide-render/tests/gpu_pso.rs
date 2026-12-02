#![cfg(windows)]

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ptr::{NonNull, null, null_mut};

use riptide_pack::{Pack, PackBuilder, PackMiss, PipelineKey, Stage};
use riptide_render::pso::{
    ComputePipelineDesc, ComputeState, GraphicsPipelineDesc, PipelineDevice, PipelineKind,
    PsoError, RootSignatureDesc, build_and_create,
};
use windows_sys::Win32::Foundation::{E_NOTIMPL, LUID};
use windows_sys::core::{GUID, HRESULT};

const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_ROOT_SIGNATURE: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const IID_PIPELINE_STATE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const IID_FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const IID_ADAPTER1: GUID = GUID::from_u128(0x29038f61_3839_4626_91fd_086879011a05);
const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
const D3D_ROOT_SIGNATURE_VERSION_1_0: u32 = 1;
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

/// Test adapter for an empty root signature and a compute pipeline only.
struct GpuDevice(ComPtr);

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
        _desc: &GraphicsPipelineDesc<'_, ComPtr>,
    ) -> Result<ComPtr, ComError> {
        Err(ComError(E_NOTIMPL))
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

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_compute_pso_from_pack() {
    // SAFETY: a null adapter requests the default adapter, as in the swapchain test.
    let device = ComPtr::receive(|out| unsafe {
        D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
    });
    let mut device = match device {
        Ok(device) => GpuDevice(device),
        Err(error) => {
            println!("skip gpu_compute_pso_from_pack: D3D12CreateDevice failed: {error}");
            return;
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
        println!("skip gpu_compute_pso_from_pack: {name} is a software adapter");
        return;
    }
    println!(
        "adapter: {name} ({:04x}:{:04x})",
        adapter.vendor_id, adapter.device_id
    );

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
