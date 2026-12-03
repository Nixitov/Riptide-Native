#![cfg(windows)]

use riptide_render::barrier::ResourceStates as State;
use std::ffi::c_void;
use std::mem::{MaybeUninit, transmute_copy};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::core::{GUID, HRESULT};

const SHADER: &[u8] = include_bytes!("../../riptide-verify/tests/fixtures/f16/half2-minmax.dxbc");
const BYTES: usize = 8;
const SEED: [u8; BYTES] = [0xa5; BYTES];
const SEED_READY: u64 = 1;
const PRODUCER_DONE: u64 = 2;
const CONSUMER_DONE: u64 = 1;
const PENDING_MS: u32 = 1_000;
const TIMEOUT_MS: u32 = 10_000;

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_two_queue_fence_handoff() {
    let Some(device) = real_device() else {
        return;
    };
    // For positive finite binary16 values, bit order is numeric order per lane.
    let a = [0x3c00_u16, 0x4200]; // (1, 3)
    let b = [0x4400_u16, 0x4000]; // (4, 2)
    let input = pack([a[0], a[1], b[0], b[1]]);
    let expected = pack([
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ]);
    assert_ne!(expected, SEED);
    let (root, pipeline) = compute_pipeline(&device);
    let producer = queue(&device);
    let consumer = queue(&device);
    assert_ne!(producer.0, consumer.0, "expected two command queues");
    println!("CPU expected bytes: {expected:02x?}");

    for wait in [false, true] {
        let label = if wait {
            "queue wait"
        } else {
            "no-wait control"
        };
        let upload = buffer(&device, 2, State::GENERIC_READ, 2 * BYTES, 0);
        with_mapping(&upload, 0, 2 * BYTES, |ptr| {
            // SAFETY: the upload allocation has room for the input and seed.
            unsafe {
                input.as_ptr().copy_to_nonoverlapping(ptr, BYTES);
                SEED.as_ptr().copy_to_nonoverlapping(ptr.add(BYTES), BYTES);
            }
        });
        let output = buffer(&device, 1, State::COMMON, BYTES, 4); // ALLOW_UNORDERED_ACCESS
        let readback = buffer(&device, 3, State::COPY_DEST, BYTES, 0);
        let produced = fence(&device);
        let consumed = fence(&device);
        let init = Commands::new(&device);
        let write = Commands::new(&device);
        let read = Commands::new(&device);
        // A buffer promotes from COMMON for a copy and decays at completion.
        init.copy(&output, &upload, BYTES);
        init.submit(&producer);
        signal(&producer, &produced, SEED_READY);
        assert!(Completion::new(&produced, SEED_READY).wait(TIMEOUT_MS));

        write.transition(&output, State::COMMON, State::UNORDERED_ACCESS);
        write.dispatch(&root, &pipeline, &upload, &output);
        write.transition(&output, State::UNORDERED_ACCESS, State::COMMON);
        read.copy(&readback, &output, 0);
        assert_eq!(completed(&produced), SEED_READY);
        if wait {
            queue_wait(&consumer, &produced, PRODUCER_DONE);
        }
        read.submit(&consumer);
        signal(&consumer, &consumed, CONSUMER_DONE);
        let done = Completion::new(&consumed, CONSUMER_DONE);

        // Neither variant has submitted the producer write yet. Without the
        // wait, require the consumer to finish before it can see that write.
        let early = done.wait(if wait { PENDING_MS } else { TIMEOUT_MS });
        assert!(
            wait || early,
            "no-wait consumer timed out before submission"
        );
        let observed = completed(&consumed);
        assert_eq!(completed(&produced), SEED_READY);
        assert_eq!(observed, if early { CONSUMER_DONE } else { 0 });
        println!(
            "{label}: producer fence {SEED_READY}, consumer fence {observed} before producer dispatch submission (consumer finished: {early})"
        );
        let before_dispatch = early.then(|| read_buffer(&readback));
        write.submit(&producer);
        signal(&producer, &produced, PRODUCER_DONE);
        if !early {
            assert!(done.wait(TIMEOUT_MS), "{label}: consumer timed out");
        }
        assert!(Completion::new(&produced, PRODUCER_DONE).wait(TIMEOUT_MS));
        assert_eq!(completed(&produced), PRODUCER_DONE);
        assert_eq!(completed(&consumed), CONSUMER_DONE);

        let actual = before_dispatch.unwrap_or_else(|| read_buffer(&readback));
        println!(
            "{label}: producer fence {PRODUCER_DONE}, consumer fence {CONSUMER_DONE}, readback {actual:02x?}"
        );
        if wait {
            assert_eq!(actual, expected, "consumer must see the producer's bytes");
            assert!(!early, "consumer finished before producer submission");
        } else {
            assert_eq!(actual, SEED, "control must see only the seed");
        }
    }
}

fn pack(lanes: [u16; 4]) -> [u8; BYTES] {
    lanes
        .map(u16::to_le_bytes)
        .as_flattened()
        .try_into()
        .unwrap()
}

type Ptr = *mut c_void;
type Out = *mut Ptr;

const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_QUEUE: GUID = GUID::from_u128(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed);
const IID_ALLOCATOR: GUID = GUID::from_u128(0x6102dee4_af59_4b09_b999_b44d73f09b24);
const IID_LIST: GUID = GUID::from_u128(0x5b160d0f_ac1b_4185_8ba8_b3ae42a5a455);
const IID_FENCE: GUID = GUID::from_u128(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76);
const IID_RESOURCE: GUID = GUID::from_u128(0x696442be_a72e_4059_bc79_5b5c98040fad);
const IID_ROOT: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const IID_PIPELINE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const IID_FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const IID_ADAPTER1: GUID = GUID::from_u128(0x29038f61_3839_4626_91fd_086879011a05);
const DIRECT: u32 = 0;

// Test-local subset of d3d12.h and dxgi1_4.h, as in gpu_draw.rs.
#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12CreateDevice(adapter: Ptr, level: u32, iid: *const GUID, out: Out) -> HRESULT;
    fn D3D12SerializeRootSignature(
        desc: *const RootDesc,
        version: u32,
        blob: Out,
        errors: Out,
    ) -> HRESULT;
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const GUID, out: Out) -> HRESULT;
}

struct Com(Ptr);

impl Com {
    fn receive(create: impl FnOnce(Out) -> HRESULT) -> Result<Self, HRESULT> {
        let mut ptr = null_mut();
        let hr = create(&mut ptr);
        if hr < 0 {
            return Err(hr);
        }
        assert!(!ptr.is_null(), "COM succeeded without an interface");
        Ok(Self(ptr))
    }

    fn create(operation: &str, create: impl FnOnce(Out) -> HRESULT) -> Self {
        Self::receive(create).unwrap_or_else(|hr| panic!("{operation}: HRESULT {hr:#010x}"))
    }

    /// The caller supplies the exact slot and function signature.
    unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        // SAFETY: this pointer holds a live COM interface.
        unsafe { transmute_copy(&(*self.0.cast::<*const Ptr>()).add(slot).read()) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: this interface owns one reference; IUnknown::Release is slot 2.
        unsafe { self.method::<unsafe extern "system" fn(Ptr) -> u32>(2)(self.0) };
    }
}

fn check(hr: HRESULT, operation: &str) {
    assert!(hr >= 0, "{operation}: HRESULT {hr:#010x}");
}

#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    subsystem_id: u32,
    revision: u32,
    memory: [usize; 3],
    luid: LUID,
    flags: u32,
}

fn real_device() -> Option<Com> {
    // SAFETY: null selects the default adapter; the IID and output match ID3D12Device.
    let device = match Com::receive(|out| unsafe {
        D3D12CreateDevice(null_mut(), 0xc000, &IID_DEVICE, out) // feature level 12.0
    }) {
        Ok(device) => device,
        Err(hr) => {
            println!(
                "skip gpu_two_queue_fence_handoff: D3D12CreateDevice failed: HRESULT {hr:#010x}"
            );
            return None;
        }
    };
    type GetLuid = unsafe extern "system" fn(Ptr, *mut LUID) -> *mut LUID;
    type EnumByLuid = unsafe extern "system" fn(Ptr, LUID, *const GUID, Out) -> HRESULT;
    type GetDesc1 = unsafe extern "system" fn(Ptr, *mut AdapterDesc1) -> HRESULT;
    // SAFETY: GetAdapterLuid uses a hidden output pointer. GetDesc1 writes a
    // description of the DXGI adapter for that LUID.
    let desc = unsafe {
        let mut luid = LUID::default();
        device.method::<GetLuid>(43)(device.0, &mut luid);
        let factory = Com::create("CreateDXGIFactory2", |out| {
            CreateDXGIFactory2(0, &IID_FACTORY4, out)
        });
        let adapter = Com::create("EnumAdapterByLuid", |out| {
            factory.method::<EnumByLuid>(26)(factory.0, luid, &IID_ADAPTER1, out)
        });
        let mut desc = MaybeUninit::uninit();
        check(
            adapter.method::<GetDesc1>(10)(adapter.0, desc.as_mut_ptr()),
            "GetDesc1",
        );
        desc.assume_init()
    };
    let name = String::from_utf16_lossy(desc.description.split(|&c| c == 0).next().unwrap());
    if desc.flags & 2 != 0 {
        println!("skip gpu_two_queue_fence_handoff: {name} is a software adapter");
        return None;
    }
    println!(
        "adapter: {name} ({:04x}:{:04x})",
        desc.vendor_id, desc.device_id
    );
    Some(device)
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
    sample_count: u32,
    sample_quality: u32,
    layout: u32,
    flags: u32,
}

fn buffer(device: &Com, heap: u32, state: State, size: usize, flags: u32) -> Com {
    type CreateResource = unsafe extern "system" fn(
        Ptr,
        *const [u32; 5],
        u32,
        *const ResourceDesc,
        u32,
        Ptr,
        *const GUID,
        Out,
    ) -> HRESULT;
    let properties = [heap, 0, 0, 1, 1]; // type, CPU page, memory pool, creation/visible masks
    let desc = ResourceDesc {
        dimension: 1, // BUFFER
        alignment: 0,
        width: size as u64,
        height: 1,
        depth_or_array_size: 1,
        mip_levels: 1,
        format: 0, // UNKNOWN
        sample_count: 1,
        sample_quality: 0,
        layout: 1, // ROW_MAJOR
        flags,
    };
    // SAFETY: device is ID3D12Device; the native heap and resource descriptions are live.
    Com::create("CreateCommittedResource", |out| unsafe {
        device.method::<CreateResource>(27)(
            device.0,
            &properties,
            0,
            &desc,
            state.bits(),
            null_mut(),
            &IID_RESOURCE,
            out,
        )
    })
}

fn with_mapping(resource: &Com, read: usize, written: usize, access: impl FnOnce(*mut u8)) {
    type Map = unsafe extern "system" fn(Ptr, u32, *const [usize; 2], Out) -> HRESULT;
    type Unmap = unsafe extern "system" fn(Ptr, u32, *const [usize; 2]);
    let mut ptr = null_mut();
    // SAFETY: the caller passes a live CPU-visible buffer and valid ranges.
    unsafe {
        check(
            resource.method::<Map>(8)(resource.0, 0, &[0, read], &mut ptr),
            "Map",
        );
        assert!(!ptr.is_null(), "Map returned a null pointer");
        access(ptr.cast());
        resource.method::<Unmap>(9)(resource.0, 0, &[0, written]);
    }
}

fn read_buffer(readback: &Com) -> [u8; BYTES] {
    let mut actual = [0; BYTES];
    with_mapping(readback, BYTES, 0, |ptr| {
        // SAFETY: the completed copy initialized BYTES in the mapped buffer.
        unsafe { ptr.copy_to_nonoverlapping(actual.as_mut_ptr(), BYTES) };
    });
    actual
}

#[repr(C)]
union RootData {
    descriptor: [u32; 2],
    constants_layout: [u32; 3],
    table_layout: [usize; 2],
}

#[repr(C)]
struct RootParameter {
    kind: u32,
    data: RootData,
    visibility: u32,
}

#[repr(C)]
struct RootDesc {
    count: u32,
    parameters: *const RootParameter,
    sampler_count: u32,
    samplers: Ptr,
    flags: u32,
}

#[repr(C)]
struct ComputeDesc {
    root: Ptr,
    shader: *const u8,
    shader_len: usize,
    node_mask: u32,
    cached_pso: Ptr,
    cached_len: usize,
    flags: u32,
}

fn compute_pipeline(device: &Com) -> (Com, Com) {
    let parameters = [3, 4].map(|kind| RootParameter {
        kind, // SRV t0, UAV u0
        data: RootData { descriptor: [0, 0] },
        visibility: 0, // ALL
    });
    let desc = RootDesc {
        count: parameters.len() as u32,
        parameters: parameters.as_ptr(),
        sampler_count: 0,
        samplers: null_mut(),
        flags: 0,
    };
    type CreateRoot = unsafe extern "system" fn(Ptr, u32, Ptr, usize, *const GUID, Out) -> HRESULT;
    type CreatePipeline =
        unsafe extern "system" fn(Ptr, *const ComputeDesc, *const GUID, Out) -> HRESULT;
    // SAFETY: the descriptor, serialized blob, signature and shader are live
    // during their native calls; the slots match ID3DBlob and ID3D12Device.
    unsafe {
        let blob = Com::create("D3D12SerializeRootSignature", |out| {
            D3D12SerializeRootSignature(&desc, 1, out, null_mut())
        });
        let data = blob.method::<unsafe extern "system" fn(Ptr) -> Ptr>(3)(blob.0);
        let len = blob.method::<unsafe extern "system" fn(Ptr) -> usize>(4)(blob.0);
        let root = Com::create("CreateRootSignature", |out| {
            device.method::<CreateRoot>(16)(device.0, 0, data, len, &IID_ROOT, out)
        });
        let desc = ComputeDesc {
            root: root.0,
            shader: SHADER.as_ptr(),
            shader_len: SHADER.len(),
            node_mask: 0,
            cached_pso: null_mut(),
            cached_len: 0,
            flags: 0,
        };
        let pipeline = Com::create("CreateComputePipelineState", |out| {
            device.method::<CreatePipeline>(11)(device.0, &desc, &IID_PIPELINE, out)
        });
        (root, pipeline)
    }
}

struct Commands {
    list: Com,
    _allocator: Com,
}

impl Commands {
    fn new(device: &Com) -> Self {
        type CreateAllocator = unsafe extern "system" fn(Ptr, u32, *const GUID, Out) -> HRESULT;
        type CreateList =
            unsafe extern "system" fn(Ptr, u32, u32, Ptr, Ptr, *const GUID, Out) -> HRESULT;
        // SAFETY: device is ID3D12Device; the allocator and command list are both direct.
        unsafe {
            let allocator = Com::create("CreateCommandAllocator", |out| {
                device.method::<CreateAllocator>(9)(device.0, DIRECT, &IID_ALLOCATOR, out)
            });
            let list = Com::create("CreateCommandList", |out| {
                device.method::<CreateList>(12)(
                    device.0,
                    0,
                    DIRECT,
                    allocator.0,
                    null_mut(),
                    &IID_LIST,
                    out,
                )
            });
            Self {
                list,
                _allocator: allocator,
            }
        }
    }

    fn copy(&self, dest: &Com, src: &Com, offset: usize) {
        type CopyBuffer = unsafe extern "system" fn(Ptr, Ptr, u64, Ptr, u64, u64);
        // SAFETY: the open list records an in-bounds copy between live buffers.
        unsafe {
            self.list.method::<CopyBuffer>(15)(
                self.list.0,
                dest.0,
                0,
                src.0,
                offset as u64,
                BYTES as u64,
            );
        }
    }

    fn transition(&self, resource: &Com, before: State, after: State) {
        #[repr(C)]
        struct Transition {
            kind: u32,
            flags: u32,
            resource: Ptr,
            subresource: u32,
            before: u32,
            after: u32,
        }
        type Barrier = unsafe extern "system" fn(Ptr, u32, *const Transition);
        let barrier = Transition {
            kind: 0, // TRANSITION
            flags: 0,
            resource: resource.0,
            subresource: u32::MAX, // ALL_SUBRESOURCES
            before: before.bits(),
            after: after.bits(),
        };
        // SAFETY: the open list records a transition of a live buffer.
        unsafe { self.list.method::<Barrier>(26)(self.list.0, 1, &barrier) };
    }

    fn dispatch(&self, root: &Com, pipeline: &Com, input: &Com, output: &Com) {
        type Address = unsafe extern "system" fn(Ptr) -> u64;
        type SetObject = unsafe extern "system" fn(Ptr, Ptr);
        type BindAddress = unsafe extern "system" fn(Ptr, u32, u64);
        type Dispatch = unsafe extern "system" fn(Ptr, u32, u32, u32);
        // SAFETY: the list is open, the root descriptors match the shader, and
        // both buffer addresses cover the shader's 8-byte accesses.
        unsafe {
            let list = &self.list;
            list.method::<SetObject>(25)(list.0, pipeline.0); // SetPipelineState
            list.method::<SetObject>(29)(list.0, root.0); // SetComputeRootSignature
            list.method::<BindAddress>(39)(list.0, 0, input.method::<Address>(11)(input.0));
            list.method::<BindAddress>(41)(list.0, 1, output.method::<Address>(11)(output.0));
            list.method::<Dispatch>(14)(list.0, 1, 1, 1);
        }
    }

    fn submit(&self, queue: &Com) {
        type Close = unsafe extern "system" fn(Ptr) -> HRESULT;
        type Execute = unsafe extern "system" fn(Ptr, u32, *const Ptr);
        // SAFETY: close the direct list before submission; the list, allocator
        // and referenced objects stay live through queue completion.
        unsafe {
            check(self.list.method::<Close>(9)(self.list.0), "Close");
            queue.method::<Execute>(10)(queue.0, 1, &self.list.0);
        }
    }
}

fn queue(device: &Com) -> Com {
    type CreateQueue = unsafe extern "system" fn(Ptr, *const [u32; 4], *const GUID, Out) -> HRESULT;
    // SAFETY: the native queue description uses direct type, normal priority, no flags.
    Com::create("CreateCommandQueue", |out| unsafe {
        device.method::<CreateQueue>(8)(device.0, &[DIRECT, 0, 0, 0], &IID_QUEUE, out)
    })
}

fn fence(device: &Com) -> Com {
    type CreateFence = unsafe extern "system" fn(Ptr, u64, u32, *const GUID, Out) -> HRESULT;
    // SAFETY: device is ID3D12Device; the caller owns the returned fence.
    Com::create("CreateFence", |out| unsafe {
        device.method::<CreateFence>(36)(device.0, 0, 0, &IID_FENCE, out)
    })
}

fn signal(queue: &Com, fence: &Com, value: u64) {
    type Signal = unsafe extern "system" fn(Ptr, Ptr, u64) -> HRESULT;
    // SAFETY: the queue and fence are live, and both belong to the same device.
    check(
        unsafe { queue.method::<Signal>(14)(queue.0, fence.0, value) },
        "Queue::Signal",
    );
}

fn queue_wait(queue: &Com, fence: &Com, value: u64) {
    type Wait = unsafe extern "system" fn(Ptr, Ptr, u64) -> HRESULT;
    // SAFETY: the queue and fence are live, and both belong to the same device.
    // ID3D12CommandQueue::Wait orders later GPU work without blocking the CPU.
    check(
        unsafe { queue.method::<Wait>(15)(queue.0, fence.0, value) },
        "Queue::Wait",
    );
}

fn completed(fence: &Com) -> u64 {
    // SAFETY: fence is a live ID3D12Fence.
    unsafe { fence.method::<unsafe extern "system" fn(Ptr) -> u64>(8)(fence.0) }
}

struct Completion(HANDLE);

impl Completion {
    fn new(fence: &Com, value: u64) -> Self {
        type SetEvent = unsafe extern "system" fn(Ptr, u64, HANDLE) -> HRESULT;
        // SAFETY: the event takes no custom security descriptor or name.
        let event = Self(unsafe { CreateEventW(null(), 0, 0, null()) });
        assert!(
            !event.0.is_null(),
            "CreateEventW: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: the fence and event stay live through completion.
        check(
            unsafe { fence.method::<SetEvent>(9)(fence.0, value, event.0) },
            "SetEventOnCompletion",
        );
        event
    }

    fn wait(&self, timeout_ms: u32) -> bool {
        // SAFETY: this object owns a live Win32 event.
        match unsafe { WaitForSingleObject(self.0, timeout_ms) } {
            WAIT_OBJECT_0 => true,
            WAIT_TIMEOUT => false,
            status => panic!("WaitForSingleObject: {status:#010x}"),
        }
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: this object owns the Win32 event.
            unsafe { CloseHandle(self.0) };
        }
    }
}
