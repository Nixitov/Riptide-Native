use super::*;
use std::cell::Cell;
use std::mem::ManuallyDrop;
use windows_sys::Win32::Foundation::{
    CloseHandle, E_FAIL, E_OUTOFMEMORY, HANDLE, S_OK, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, IsWindowVisible, WS_OVERLAPPEDWINDOW,
};
use windows_sys::core::w;

const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const IID_QUEUE: GUID = GUID::from_u128(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed);
const IID_FENCE: GUID = GUID::from_u128(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76);

const CREATE_QUEUE: usize = 8; // ID3D12Device
const CREATE_FENCE: usize = 36; // ID3D12Device
const SIGNAL: usize = 14; // ID3D12CommandQueue
const GET_COMPLETED_VALUE: usize = 8; // ID3D12Fence
const SET_EVENT_ON_COMPLETION: usize = 9; // ID3D12Fence
const GET_PARENT: usize = 6; // IDXGIObject
const GET_DESC1: usize = 18; // IDXGISwapChain1
const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;

#[repr(C)]
struct FakeCom {
    vtable: *const usize,
    status: Cell<HRESULT>,
    reason_queries: Cell<u32>,
}

unsafe extern "system" fn fake_present(
    chain: *mut c_void,
    _sync_interval: u32,
    _flags: u32,
) -> HRESULT {
    // SAFETY: the test supplies a live FakeCom as the swapchain.
    unsafe { &*chain.cast::<FakeCom>() }.status.get()
}

unsafe extern "system" fn fake_get_device_removed_reason(device: *mut c_void) -> HRESULT {
    // SAFETY: the test supplies a live FakeCom as the device.
    let device = unsafe { &*device.cast::<FakeCom>() };
    device.reason_queries.set(device.reason_queries.get() + 1);
    device.status.get()
}

unsafe extern "system" fn fake_release(_object: *mut c_void) -> u32 {
    0 // The fixture owns the fake objects on the stack.
}

fn with_fake_swapchain(reason: HRESULT, test: impl FnOnce(&mut Swapchain, &FakeCom, &FakeCom)) {
    let mut chain_vtable = [0; 9];
    chain_vtable[2] = fake_release as *const () as usize;
    chain_vtable[8] = fake_present as *const () as usize;
    let chain = FakeCom {
        vtable: chain_vtable.as_ptr(),
        status: Cell::new(S_OK),
        reason_queries: Cell::new(0),
    };
    let mut device_vtable = [0; 38];
    device_vtable[37] = fake_get_device_removed_reason as *const () as usize;
    let device = FakeCom {
        vtable: device_vtable.as_ptr(),
        status: Cell::new(reason),
        reason_queries: Cell::new(0),
    };
    let mut swapchain = Swapchain {
        buffers: Vec::new(),
        chain: ComPtr(NonNull::from(&chain).cast()),
        device: NonNull::from(&device).cast().as_ptr(),
        pacing: FramePacing::default(),
    };
    test(&mut swapchain, &chain, &device);
}

fn assert_device_failure(present_hr: HRESULT, reason_hr: HRESULT) {
    with_fake_swapchain(reason_hr, |swapchain, chain, device| {
        let first = swapchain.present(1, 0).unwrap().frame.unwrap();
        assert_eq!(device.reason_queries.get(), 0);

        chain.status.set(present_hr);
        let error = swapchain.present(1, 0).unwrap_err();
        assert_eq!(
            error,
            PresentError::DeviceRemoved {
                present_hr,
                reason_hr
            }
        );
        assert_eq!(error.present_hr(), present_hr);
        assert_eq!(error.reason_hr(), Some(reason_hr));
        assert_eq!(device.reason_queries.get(), 1);

        chain.status.set(S_OK);
        let next = swapchain.present(1, 0).unwrap().frame.unwrap();
        assert_eq!(next.origin_token, first.origin_token + 1);
        assert_eq!(device.reason_queries.get(), 1);
    });
}

#[test]
fn removed_present_queries_device_once() {
    assert_device_failure(0x887a_0005_u32 as HRESULT, 0x887a_0006_u32 as HRESULT);
}

#[test]
fn reset_present_queries_device_once() {
    assert_device_failure(0x887a_0007_u32 as HRESULT, S_OK);
}

#[test]
fn success_occlusion_and_other_failure_do_not_query_device() {
    const DXGI_STATUS_OCCLUDED: HRESULT = 0x087a_0001;
    with_fake_swapchain(E_FAIL, |swapchain, chain, device| {
        let first = swapchain.present(1, 0).unwrap();
        assert_eq!(first.status, S_OK);
        let first = first.frame.unwrap();
        assert_eq!(device.reason_queries.get(), 0);

        chain.status.set(DXGI_STATUS_OCCLUDED);
        let occluded = swapchain.present(1, 0).unwrap();
        assert_eq!(occluded.status, DXGI_STATUS_OCCLUDED);
        assert_eq!(occluded.frame, None);
        assert_eq!(device.reason_queries.get(), 0);

        chain.status.set(E_FAIL);
        let error = swapchain.present(1, 0).unwrap_err();
        assert_eq!(error, PresentError::Other(E_FAIL));
        assert_eq!(error.present_hr(), E_FAIL);
        assert_eq!(error.reason_hr(), None);
        assert_eq!(device.reason_queries.get(), 0);

        chain.status.set(S_OK);
        let next = swapchain.present(1, 0).unwrap().frame.unwrap();
        assert_eq!(next.origin_token, first.origin_token + 1);
        assert_eq!(device.reason_queries.get(), 0);
    });
}

#[test]
fn present_result_table_pins_error_variants_and_reason_queries() {
    const DXGI_STATUS_OCCLUDED: HRESULT = 0x087a_0001;
    // swapchain.rs:300-317 queries only removal/reset, then checks other
    // failures; DXGI Present documents S_OK and OCCLUDED as non-errors.
    let cases = [
        (S_OK, Ok(S_OK), 0),
        (DXGI_STATUS_OCCLUDED, Ok(DXGI_STATUS_OCCLUDED), 0),
        (
            0x887a_0005_u32 as HRESULT,
            Err(PresentError::DeviceRemoved {
                present_hr: 0x887a_0005_u32 as HRESULT,
                reason_hr: E_FAIL,
            }),
            1,
        ),
        (
            0x887a_0007_u32 as HRESULT,
            Err(PresentError::DeviceRemoved {
                present_hr: 0x887a_0007_u32 as HRESULT,
                reason_hr: E_FAIL,
            }),
            1,
        ),
        (E_FAIL, Err(PresentError::Other(E_FAIL)), 0),
        (E_OUTOFMEMORY, Err(PresentError::Other(E_OUTOFMEMORY)), 0),
    ];
    for (status, expected, expected_queries) in cases {
        with_fake_swapchain(E_FAIL, |swapchain, chain, device| {
            chain.status.set(status);
            assert_eq!(
                swapchain.present(1, 0).map(|result| result.status),
                expected
            );
            assert_eq!(device.reason_queries.get(), expected_queries);
        });
    }
}

#[test]
fn failed_present_does_not_record_pacing_or_stats_sample() {
    use crate::pacing::FramePacing;
    use crate::present_stats::PresentStats;
    use std::time::Instant;

    let timestamp = Instant::now();
    let mut pacing = FramePacing::default();
    let mut stats = PresentStats::default();
    stats.record(7).unwrap();
    let before = stats.timestamps_ns().to_vec();
    // pacing.rs:25-27 rejects non-S_OK results; swapchain.rs:314-317
    // records only returned frames. The explicit timestamp is deterministic.
    let frame = pacing.record(E_FAIL, 1, 0, timestamp);
    assert!(frame.is_none());
    assert_eq!(stats.timestamps_ns(), before);

    let frame = pacing.record(S_OK, 1, 0, timestamp).unwrap();
    assert_eq!(frame.submitted_at, timestamp);
    stats.record(123).unwrap();
    assert_eq!(stats.timestamps_ns(), &[7, 123]);
}

#[test]
fn occluded_swapchain_present_is_not_a_stats_interval_sample() {
    use crate::present_stats::PresentStats;

    const DXGI_STATUS_OCCLUDED: HRESULT = 0x087a_0001;
    with_fake_swapchain(E_FAIL, |swapchain, chain, _device| {
        let mut stats = PresentStats::default();
        stats.record(10).unwrap();
        chain.status.set(DXGI_STATUS_OCCLUDED);
        let result = swapchain.present(1, 0).unwrap();
        // swapchain.rs:314-317 and pacing.rs:19-21: occlusion is a status,
        // not an accepted frame, so it must not become an interval sample.
        if let Some(frame) = result.frame {
            stats
                .record(frame.submitted_at.elapsed().as_nanos() as u64)
                .unwrap();
        }
        assert_eq!(stats.timestamps_ns(), &[10]);
        assert!(stats.intervals_ns().is_empty());
    });
}

#[repr(C)]
struct QueueDesc {
    kind: u32,
    priority: i32,
    flags: u32,
    node_mask: u32,
}

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12CreateDevice(
        adapter: *mut c_void,
        feature_level: u32,
        iid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT;
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this test owns the window and runs on its creating thread.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: this test owns a valid event handle.
        unsafe { CloseHandle(self.0) };
    }
}

fn must<T>(result: Result<T, HRESULT>, operation: &str) -> T {
    result.unwrap_or_else(|status| panic!("{operation} failed: HRESULT {status:#010x}"))
}

fn release_last(object: ComPtr, name: &str) {
    let count = release(ManuallyDrop::new(object).0);
    println!("{name}: Release -> {count}");
    assert_eq!(count, 0, "{name} still has a COM reference");
}

fn wait_for_frame(queue: &ComPtr, fence: &ComPtr, event: &Event, value: u64) {
    type Signal = unsafe extern "system" fn(*mut c_void, *mut c_void, u64) -> HRESULT;
    type SetEvent = unsafe extern "system" fn(*mut c_void, u64, HANDLE) -> HRESULT;
    type GetCompleted = unsafe extern "system" fn(*mut c_void) -> u64;
    let queue = queue.as_raw();
    let fence = fence.as_raw();
    // SAFETY: the test created the queue, fence and event with these interfaces.
    unsafe {
        let signal = host_method::<Signal>(queue, SIGNAL);
        let set_event = host_method::<SetEvent>(fence, SET_EVENT_ON_COMPLETION);
        let get_completed = host_method::<GetCompleted>(fence, GET_COMPLETED_VALUE);
        must(check(signal(queue, fence, value)), "queue Signal");
        must(
            check(set_event(fence, value, event.0)),
            "fence SetEventOnCompletion",
        );
        assert_eq!(WaitForSingleObject(event.0, 10_000), WAIT_OBJECT_0);
        assert_eq!(get_completed(fence), value); // u64::MAX would mean device removal.
    }
}

fn assert_desc(swapchain: &Swapchain, width: u32, height: u32, buffers: u32) {
    type GetDesc = unsafe extern "system" fn(*mut c_void, *mut DxgiSwapchainDesc) -> HRESULT;
    let chain = swapchain.chain.as_raw();
    let mut out = std::mem::MaybeUninit::<DxgiSwapchainDesc>::uninit();
    // SAFETY: IDXGISwapChain3 includes IDXGISwapChain1::GetDesc1, which writes the desc.
    let desc = unsafe {
        let get = host_method::<GetDesc>(chain, GET_DESC1);
        assert_eq!(get(chain, out.as_mut_ptr()), S_OK);
        out.assume_init()
    };
    assert_eq!((desc.width, desc.height), (width, height));
    assert_eq!(desc.buffer_count, buffers);
    assert_eq!(desc.format, DXGI_FORMAT_R8G8B8A8_UNORM);
    assert_eq!(desc.swap_effect, 4); // DXGI_SWAP_EFFECT_FLIP_DISCARD
}

#[test]
#[ignore = "requires a window system and a real D3D12 GPU"]
fn gpu_swapchain_present_resize_and_release() {
    const BUFFERS: u32 = 3;
    // SAFETY: STATIC is a system window class. This is a hidden top-level window.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC"),
            w!("Riptide swapchain test"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            256,
            256,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(
        !hwnd.is_null(),
        "CreateWindowExW: {}",
        std::io::Error::last_os_error()
    );
    let window = Window(hwnd);
    assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);

    type CreateQueue = unsafe extern "system" fn(
        *mut c_void,
        *const QueueDesc,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    type CreateFence =
        unsafe extern "system" fn(*mut c_void, u64, u32, *const GUID, *mut *mut c_void) -> HRESULT;
    let device = must(
        ComPtr::receive(|out| unsafe {
            D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
        }),
        "D3D12CreateDevice",
    );
    let device_ptr = device.as_raw();
    // SAFETY: D3D12CreateDevice returned an ID3D12Device.
    let create_queue = unsafe { host_method::<CreateQueue>(device_ptr, CREATE_QUEUE) };
    let create_fence = unsafe { host_method::<CreateFence>(device_ptr, CREATE_FENCE) };
    let queue_desc = QueueDesc {
        kind: 0, // D3D12_COMMAND_LIST_TYPE_DIRECT
        priority: 0,
        flags: 0,
        node_mask: 0,
    };
    let queue = must(
        ComPtr::receive(|out| unsafe { create_queue(device_ptr, &queue_desc, &IID_QUEUE, out) }),
        "CreateCommandQueue",
    );
    let fence = must(
        ComPtr::receive(|out| unsafe { create_fence(device_ptr, 0, 0, &IID_FENCE, out) }),
        "CreateFence",
    );
    let event = unsafe { CreateEventW(null(), 0, 0, null()) };
    assert!(
        !event.is_null(),
        "CreateEventW: {}",
        std::io::Error::last_os_error()
    );
    let event = Event(event);
    let mut swapchain = must(
        // SAFETY: the window, device and its direct queue outlive the swapchain.
        unsafe {
            Swapchain::new(
                window.0,
                device_ptr,
                queue.as_raw(),
                SwapchainDesc {
                    width: 160,
                    height: 120,
                    format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    buffer_count: BUFFERS,
                },
            )
        },
        "create swapchain",
    );
    assert_desc(&swapchain, 160, 120, BUFFERS);
    for index in 0..BUFFERS {
        assert!(
            !must(swapchain.back_buffer(index), "GetBuffer")
                .as_raw()
                .is_null()
        );
    }
    assert_eq!(swapchain.back_buffer(BUFFERS).err(), Some(E_INVALIDARG));

    for frame in 1..=u64::from(BUFFERS) + 1 {
        if frame > u64::from(BUFFERS) {
            // SAFETY: every previous frame has passed its queue fence. The test
            // holds no back-buffer references apart from those in the swapchain.
            must(unsafe { swapchain.resize(224, 168) }, "ResizeBuffers");
            assert_desc(&swapchain, 224, 168, BUFFERS);
            println!("resized swapchain to 224x168");
        }
        let index = swapchain.current_back_buffer_index();
        assert!(
            !must(swapchain.back_buffer(index), "GetBuffer")
                .as_raw()
                .is_null()
        );
        let present = swapchain.present(1, 0).unwrap();
        assert_eq!(present.status, S_OK);
        let sample = present.frame.expect("missing accepted present");
        assert_eq!(sample.origin_token, frame);
        assert_eq!(sample.sync_interval, 1);
        wait_for_frame(&queue, &fence, &event, frame);
        println!("present {frame}: buffer {index}, interval 1, queue fence passed");
    }

    // Keep one probe reference to the factory, chain and each cached buffer.
    // Drop the public owner, then check that releasing each probe reaches zero.
    let chain_probe = must(
        swapchain.chain.query(&IID_IDXGI_SWAPCHAIN3),
        "query swapchain",
    );
    let chain = chain_probe.as_raw();
    // SAFETY: IDXGISwapChain3 includes IDXGIObject::GetParent.
    let get_parent = unsafe { host_method::<InterfaceQuery>(chain, GET_PARENT) };
    let factory_probe = must(
        ComPtr::receive(|out| unsafe { get_parent(chain, &IID_IDXGI_FACTORY2, out) }),
        "get parent factory",
    );
    let buffer_probes: Vec<_> = (0..BUFFERS)
        .map(|index| {
            let buffer = must(swapchain.back_buffer(index), "GetBuffer for release check");
            must(buffer.0.query(&IID_ID3D12_RESOURCE), "query back buffer")
        })
        .collect();
    drop(swapchain);
    release_last(chain_probe, "swapchain");
    for (index, buffer) in buffer_probes.into_iter().enumerate() {
        release_last(buffer, &format!("back buffer {index}"));
    }
    release_last(factory_probe, "factory");
    release_last(fence, "fence");
    release_last(queue, "queue");
    release_last(device, "device");
}
