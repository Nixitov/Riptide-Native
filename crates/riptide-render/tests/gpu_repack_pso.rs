#![cfg(windows)]

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::ptr::{NonNull, null, null_mut};

use riptide_dxbc::{
    Container,
    psv0::{Psv0, RuntimeVersion},
};
use riptide_dxil_writer::{Md, Module, Target, Term};
use windows_sys::Win32::Foundation::LUID;
use windows_sys::core::{GUID, HRESULT};

const TEMPLATE: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/cs_6_0.dxbc");
const VALVER: [u32; 2] = [1, 0];
const THREADS: [u32; 3] = [1, 1, 1];
const ENTRY: &str = "main";

fn i32_metadata(module: &mut Module, n: u32) -> Md {
    let constant = module.i32(n);
    module.md_value(constant)
}

// The synthetic module from riptide-dxil-writer/examples/validate_control.rs.
fn control_bitcode() -> Vec<u8> {
    let mut module = Module::default();
    let void = module.void();
    let main_ty = module.func_ty(void, vec![]);
    module.ptr(main_ty); // Entry-point metadata references a function pointer.
    let main = module.function(ENTRY, main_ty, None, true);
    let block = module.new_block();
    module.terminate(block, Term::Ret);

    let [one, zero] = VALVER.map(|n| Some(i32_metadata(&mut module, n)));
    let version = module.md_node(vec![one, zero]);
    module.named_md("dx.version", vec![version]);
    module.named_md("dx.valver", vec![version]);

    let cs = module.md_str("cs");
    let six = i32_metadata(&mut module, 6);
    let model = module.md_node(vec![Some(cs), Some(six), zero]);
    module.named_md("dx.shaderModel", vec![model]);

    let threads = THREADS.map(|n| {
        if n == 1 {
            one
        } else {
            Some(i32_metadata(&mut module, n))
        }
    });
    let threads = module.md_node(threads.to_vec());
    let num_threads_tag = i32_metadata(&mut module, 4);
    let properties = module.md_node(vec![Some(num_threads_tag), Some(threads)]);
    let function = module.md_value(main);
    let name = module.md_str(ENTRY);
    let entry = module.md_node(vec![
        Some(function),
        Some(name),
        None,
        None,
        Some(properties),
    ]);
    module.named_md("dx.entryPoints", vec![entry]);
    module.write(Target::host())
}

fn repacked_containers() -> (Vec<u8>, Vec<u8>) {
    let template = Container::parse(TEMPLATE).expect("parse DXC fixture");
    let dxil = template
        .parts
        .iter()
        .find(|part| part.fourcc == *b"DXIL")
        .expect("DXC fixture has a DXIL part");
    let bitcode = control_bitcode();
    let mut program = TEMPLATE[dxil.data_range.start..template.bitcode_range.start].to_vec();
    // The PC fixture has a 24-byte program header, then bitcode and word padding.
    assert_eq!(program.len(), 24);
    assert_eq!(
        template.bitcode_range.end.next_multiple_of(4),
        dxil.data_range.end
    );
    let bitcode_size = u32::try_from(bitcode.len()).unwrap();
    let program_words = 6 + bitcode_size.div_ceil(4);
    program[4..8].copy_from_slice(&program_words.to_le_bytes());
    program[20..24].copy_from_slice(&bitcode_size.to_le_bytes());
    program.extend_from_slice(&bitcode);
    program.resize(program.len().next_multiple_of(4), 0);
    let stale = template
        .replace_part(*b"DXIL", &program)
        .expect("replace the DXIL program");

    let runtime_version = RuntimeVersion::for_validator(VALVER[0], VALVER[1]);
    let psv0 = Psv0::build_compute(THREADS, runtime_version, ENTRY).expect("build compute PSV0");
    let rebuilt = Container::parse(&stale)
        .expect("parse the repacked container")
        .replace_part(*b"PSV0", &psv0.to_bytes())
        .expect("replace the PSV0 part");
    (stale, rebuilt)
}

// Use the same adapter lookup and COM slots as gpu_pso.rs.
const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_ROOT_SIGNATURE: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const IID_PIPELINE_STATE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const IID_FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const IID_ADAPTER1: GUID = GUID::from_u128(0x29038f61_3839_4626_91fd_086879011a05);
const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
const D3D_ROOT_SIGNATURE_VERSION_1_0: u32 = 1;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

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

struct ComPtr(NonNull<c_void>);

impl ComPtr {
    fn receive(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<(Self, HRESULT), HRESULT> {
        let mut out = null_mut();
        let hr = call(&mut out);
        if hr < 0 {
            return Err(hr);
        }
        let ptr = NonNull::new(out).expect("COM returned success but no interface");
        Ok((Self(ptr), hr))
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
        let (factory, _) = ComPtr::receive(|out| CreateDXGIFactory2(0, &IID_FACTORY4, out))
            .unwrap_or_else(|hr| panic!("CreateDXGIFactory2: HRESULT {hr:#010x}"));
        let enumerate = factory.method::<EnumByLuid>(26);
        let (adapter, _) =
            ComPtr::receive(|out| enumerate(factory.raw(), luid, &IID_ADAPTER1, out))
                .unwrap_or_else(|hr| panic!("EnumAdapterByLuid: HRESULT {hr:#010x}"));
        let mut desc = MaybeUninit::uninit();
        let hr = adapter.method::<GetDesc1>(10)(adapter.raw(), desc.as_mut_ptr());
        assert!(hr >= 0, "GetDesc1: HRESULT {hr:#010x}");
        desc.assume_init()
    }
}

fn real_device(test_name: &str) -> Option<ComPtr> {
    // SAFETY: a null adapter requests the default adapter.
    let device = ComPtr::receive(|out| unsafe {
        D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
    });
    let device = match device {
        Ok((device, _)) => device,
        Err(hr) => {
            println!("skip {test_name}: D3D12CreateDevice failed: HRESULT {hr:#010x}");
            return None;
        }
    };
    let adapter = device_adapter(&device);
    let end = adapter
        .description
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(adapter.description.len());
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

fn create_root_signature(device: &ComPtr) -> ComPtr {
    let desc = NativeRootDesc {
        num_parameters: 0,
        parameters: null(),
        num_static_samplers: 0,
        static_samplers: null(),
        flags: 0,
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
    // SAFETY: the descriptor is valid for the serializer, and its output blob
    // stays live while the device creates the root signature.
    unsafe {
        let (blob, _) = ComPtr::receive(|out| {
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1_0, out, null_mut())
        })
        .unwrap_or_else(|hr| panic!("D3D12SerializeRootSignature: HRESULT {hr:#010x}"));
        let ptr = blob.method::<BufferPointer>(3)(blob.raw());
        let len = blob.method::<BufferSize>(4)(blob.raw());
        let create = device.method::<CreateRoot>(16);
        let (root, hr) =
            ComPtr::receive(|out| create(device.raw(), 0, ptr, len, &IID_ROOT_SIGNATURE, out))
                .unwrap_or_else(|hr| panic!("CreateRootSignature: HRESULT {hr:#010x}"));
        println!("CreateRootSignature: HRESULT {hr:#010x}");
        root
    }
}

fn compute_pso_result(device: &ComPtr, root: &ComPtr, label: &str, cs: &[u8]) -> HRESULT {
    let desc = NativeComputeDesc {
        root_signature: root.raw(),
        cs: cs.as_ptr(),
        cs_len: cs.len(),
        node_mask: 0,
        cached_pso: null(),
        cached_pso_len: 0,
        flags: 0,
    };
    type CreateCompute = unsafe extern "system" fn(
        *mut c_void,
        *const NativeComputeDesc,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: the device owns ID3D12Device, and the shader bytes and root
    // signature stay live through CreateComputePipelineState.
    let result = unsafe {
        let create = device.method::<CreateCompute>(11);
        ComPtr::receive(|out| create(device.raw(), &desc, &IID_PIPELINE_STATE, out))
    };
    let hr = match result {
        Ok((_, hr)) | Err(hr) => hr,
    };
    println!("{label} ({} bytes): HRESULT {hr:#010x}", cs.len());
    hr
}

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_compute_pso_from_repacked_container() {
    let Some(device) = real_device("gpu_compute_pso_from_repacked_container") else {
        return;
    };
    let (stale, rebuilt) = repacked_containers();
    if let Some(dir) = std::env::var_os("RIPTIDE_GPU_REPACK_DUMP_DIR") {
        let dir = PathBuf::from(dir);
        std::fs::write(dir.join("original.dxbc"), TEMPLATE)
            .expect("write the original DXC control");
        std::fs::write(dir.join("stale.dxbc"), &stale).expect("write the stale PSV0 control");
        std::fs::write(dir.join("rebuilt.dxbc"), &rebuilt).expect("write the rebuilt container");
    }

    let root = create_root_signature(&device);
    let baseline = compute_pso_result(&device, &root, "unmodified DXC cs_6_0", TEMPLATE);
    compute_pso_result(&device, &root, "repack with stale PSV0", &stale);
    let rebuilt = compute_pso_result(&device, &root, "repack with rebuilt PSV0", &rebuilt);
    assert!(
        baseline >= 0,
        "unmodified DXC control: HRESULT {baseline:#010x}"
    );
    assert!(
        rebuilt >= 0,
        "repack with rebuilt PSV0: HRESULT {rebuilt:#010x}"
    );
}
