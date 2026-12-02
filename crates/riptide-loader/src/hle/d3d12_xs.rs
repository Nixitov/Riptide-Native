//! `d3d12_xs.dll`: the console graphics entry points.
//!
//! The title asks for graphics virtual memory, then a device, then a queue. This
//! module serves those three calls in one of two modes:
//!
//! - **instrument** (default): a console-shaped device whose methods are real
//!   `IUnknown` entries and whose unimplemented methods fail by name. It records
//!   what the title asks for and fabricates no GPU object.
//! - **real** (`RIPTIDE_D3D12_REAL=1`): a host `ID3D12Device` created with
//!   `D3D12CreateDevice` on the adapter the host picks. The same console-shaped
//!   slot table forwards the methods that are real and keeps naming every method
//!   that is not. The boot instrument stays available for comparison.
//!
//! The first real methods are `GetCustomHeapProperties` (a query, answered with
//! documented host defaults) and `CreateCommandQueue` (a real host
//! `ID3D12CommandQueue` behind the console queue shape). No resource, heap or
//! swapchain is created until the title asks for one by name.
//!
//! Behavioural reference: `victory-gpu/src/device.rs`, `queue.rs:491-580` and
//! `resource.rs:3859-3889` in the translator checkout.

use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

use super::{HleExport, HleModule};

pub const S_OK: i32 = 0;
pub const S_FALSE: i32 = 1;
pub const E_FAIL: i32 = 0x8000_4005_u32 as i32;
pub const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
pub const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;

/// The configuration the title passes to `D3D12ConfigureVirtualMemoryX`.
///
/// Inputs: `flags`, `page_table_pages` (4 MiB pages) and `preserved_bytes`.
/// Outputs: `lowest` and `highest`, the range graphics addresses fall in.
#[repr(C)]
#[derive(Debug, Default)]
pub struct VirtualMemory {
    flags: u32,
    page_table_pages: u32,
    preserved_bytes: u32,
    lowest: u64,
    highest: u64,
}

const _: () = assert!(std::mem::size_of::<VirtualMemory>() == 0x20);

fn user_space() -> (u64, u64) {
    // SAFETY: plain data, filled in by the call.
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer.
    unsafe { GetSystemInfo(&mut info) };
    (
        info.lpMinimumApplicationAddress as u64,
        info.lpMaximumApplicationAddress as u64,
    )
}

extern "system" fn configure_virtual_memory(config: *mut VirtualMemory) -> i32 {
    if config.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: the title passes room for the whole structure; checked non-null.
    let Some(config) = (unsafe { config.as_mut() }) else {
        return E_INVALIDARG;
    };
    tracing::info!(
        flags = config.flags,
        page_table_pages = config.page_table_pages,
        preserved_bytes = config.preserved_bytes,
        "graphics virtual memory"
    );
    let (lowest, highest) = user_space();
    if lowest == 0 || highest == 0 || highest <= lowest {
        tracing::error!(lowest, highest, "graphics virtual memory range is invalid");
        return E_INVALIDARG;
    }
    config.lowest = lowest;
    config.highest = highest;
    S_OK
}

/// A Windows GUID with its natural alignment. The host D3D12 calls take
/// pointers to it, so it must not be a byte array.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `ID3D12Device` and `ID3D12CommandQueue`. The title passes console IIDs; the
/// host is asked for its own interfaces and the console-shaped wrapper is what
/// the title receives.
const IID_ID3D12_DEVICE: Guid = Guid {
    data1: 0x1898_19f1,
    data2: 0x1db6,
    data3: 0x4b57,
    data4: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
};
const IID_ID3D12_COMMAND_QUEUE: Guid = Guid {
    data1: 0x0ec8_70a6,
    data2: 0x5d7e,
    data3: 0x4c22,
    data4: [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed],
};
const IID_ID3D12_FENCE: Guid = Guid {
    data1: 0x0a75_3dcf,
    data2: 0xc4d8,
    data3: 0x4b91,
    data4: [0xad, 0xf6, 0xbe, 0x5a, 0x60, 0xd9, 0x5a, 0x76],
};
const IID_ID3D12_COMMAND_ALLOCATOR: Guid = Guid {
    data1: 0x6102_dee4,
    data2: 0xaf59,
    data3: 0x4b09,
    data4: [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
};
const IID_ID3D12_COMMAND_SIGNATURE: Guid = Guid {
    data1: 0xc36a_797c,
    data2: 0xec80,
    data3: 0x4f0a,
    data4: [0x89, 0x85, 0xa7, 0xb2, 0x47, 0x50, 0x82, 0xd1],
};
const IID_ID3D12_GRAPHICS_COMMAND_LIST: Guid = Guid {
    data1: 0x5b16_0d0f,
    data2: 0xac1b,
    data3: 0x4185,
    data4: [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
};
const IID_ID3D12_DESCRIPTOR_HEAP: Guid = Guid {
    data1: 0x8efb_471d,
    data2: 0x616c,
    data3: 0x4f49,
    data4: [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51],
};
const IID_ID3D12_RESOURCE: Guid = Guid {
    data1: 0x6964_42be,
    data2: 0xa72e,
    data3: 0x4059,
    data4: [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
};
const IID_ID3D12_HEAP: Guid = Guid {
    data1: 0x6b3b_2502,
    data2: 0x6e51,
    data3: 0x45b3,
    data4: [0x90, 0xee, 0x98, 0x84, 0x26, 0x5e, 0x8d, 0xf3],
};
const IID_ID3D12_DEVICE3: Guid = Guid {
    data1: 0x81da_dc15,
    data2: 0x2bad,
    data3: 0x4392,
    data4: [0x93, 0xc5, 0x10, 0x13, 0x45, 0xc4, 0xaa, 0x98],
};
const IID_ID3D12_DEVICE13: Guid = Guid {
    data1: 0x14ee_cffc,
    data2: 0x4df8,
    data3: 0x40f7,
    data4: [0xa1, 0x18, 0x5c, 0x81, 0x6f, 0x45, 0x69, 0x5e],
};
const IID_IDXGI_DEVICE: Guid = Guid {
    data1: 0x54ec_77fa,
    data2: 0x1377,
    data3: 0x44e6,
    data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
};
const IID_ID3D12_DEVICE10: Guid = Guid {
    data1: 0x517f_8718,
    data2: 0xaa66,
    data3: 0x49f9,
    data4: [0xb0, 0x2b, 0xa7, 0xab, 0x89, 0xc0, 0x60, 0x31],
};

const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;

/// The console device object. `out_of_line[0]` at `+0x18` is non-zero: the title
/// tests that byte before inlining a device call. `host` is outside the console
/// prefix and is null in instrument mode.
#[repr(C)]
struct DeviceObject {
    vtable: *const usize,
    _reserved: u64,
    _null_constant_buffer: u64,
    out_of_line: [u32; 16],
    host: *mut c_void,
    refs: AtomicUsize,
}

const _: () = assert!(std::mem::offset_of!(DeviceObject, out_of_line) == 0x18);
const _: () = assert!(std::mem::offset_of!(DeviceObject, host) == 0x58);

// SAFETY: the table is static and the count is atomic.
unsafe impl Send for DeviceObject {}
// SAFETY: as above.
unsafe impl Sync for DeviceObject {}

struct DeviceVTable([usize; 160]);
// SAFETY: function addresses only.
unsafe impl Sync for DeviceVTable {}

static DEVICE: OnceLock<DeviceObject> = OnceLock::new();
static DEVICE_VTABLE: OnceLock<DeviceVTable> = OnceLock::new();
static DEVICE_MISSING: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();

fn note_missing(method: &'static str) {
    note_missing_hr(method, E_NOTIMPL);
}

fn note_missing_hr(method: &'static str, hr: i32) {
    let first = DEVICE_MISSING
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(method);
    if first {
        let caller = crate::thunks::caller();
        let from = if crate::boot::describe(caller).starts_with("0x") {
            "unknown".to_string()
        } else {
            crate::boot::describe(caller)
        };
        if hr == E_NOTIMPL {
            eprintln!("MISSING-D3D12 {method} from {from} -> E_NOTIMPL");
        } else {
            eprintln!("MISSING-D3D12 {method} from {from} -> {:#010x}", hr as u32);
        }
        record_call(method, hr as i64, String::new());
        tracing::error!(method, from = %from, hr, "MISSING-D3D12");
    }
}

/// The last few D3D12 calls, successes included, so a generic assert can be
/// read against the calls that preceded it. The ring is bounded; the first
/// line of a breakpoint report is the tail.
struct CallRecord {
    label: &'static str,
    hr: i64,
    detail: String,
}

static CALL_HISTORY: OnceLock<Mutex<VecDeque<CallRecord>>> = OnceLock::new();
const CALL_HISTORY_LEN: usize = 32;

fn call_history() -> &'static Mutex<VecDeque<CallRecord>> {
    CALL_HISTORY.get_or_init(|| Mutex::new(VecDeque::with_capacity(CALL_HISTORY_LEN)))
}

fn record_call(label: &'static str, hr: i64, detail: impl Into<String>) {
    let mut history = call_history()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if history.len() == CALL_HISTORY_LEN {
        history.pop_front();
    }
    history.push_back(CallRecord {
        label,
        hr,
        detail: detail.into(),
    });
}

#[derive(Clone, Copy)]
struct LastView {
    label: &'static str,
    handle: u64,
    host_handle: u64,
    record: HeapRecord,
}

static LAST_VIEW: Mutex<Option<LastView>> = Mutex::new(None);
static NULL_DESCRIPTORS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct LastPlaced {
    label: &'static str,
    address: u64,
    resource: u64,
    resource_host: u64,
    handle: u64,
    host_handle: u64,
    record: HeapRecord,
    resource_words: [u32; 14],
    view_words: [u32; 16],
}

static LAST_PLACED: Mutex<Option<LastPlaced>> = Mutex::new(None);

#[allow(clippy::too_many_arguments)]
fn note_placed(
    label: &'static str,
    address: u64,
    resource: u64,
    resource_host: u64,
    handle: u64,
    host_handle: u64,
    record: HeapRecord,
    resource_words: [u32; 14],
    view_words: [u32; 16],
) {
    *LAST_PLACED
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(LastPlaced {
        label,
        address,
        resource,
        resource_host,
        handle,
        host_handle,
        record,
        resource_words,
        view_words,
    });
}

fn note_view(label: &'static str, handle: u64, host_handle: u64, record: HeapRecord) {
    *LAST_VIEW.lock().unwrap_or_else(|error| error.into_inner()) = Some(LastView {
        label,
        handle,
        host_handle,
        record,
    });
}

fn dump_32(address: u64) -> String {
    if address == 0 {
        return "unavailable".to_string();
    }
    let mut text = String::with_capacity(64);
    for offset in 0..32u64 {
        // SAFETY: the caller names a live descriptor slot (shadow or host heap).
        let byte = unsafe { ((address + offset) as *const u8).read_volatile() };
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Called from the breakpoint VEH. It reads only live slots and the bounded
/// ring; it never changes title state.
pub fn dump_behavior() {
    eprintln!(
        "BEHAVIOR null_descriptors={}",
        NULL_DESCRIPTORS.load(Ordering::Relaxed)
    );
    eprintln!(
        "BEHAVIOR vtable device={:p} heap={:p} resource={:p} list={:p} queue={:p} fence={:p} allocator={:p}",
        device_vtable().0.as_ptr(),
        heap_vtable().0.as_ptr(),
        resource_vtable().0.as_ptr(),
        list_vtable().0.as_ptr(),
        queue_vtable().0.as_ptr(),
        fence_vtable().0.as_ptr(),
        allocator_vtable().0.as_ptr()
    );
    if let Ok(view) = LAST_VIEW.try_lock() {
        if let Some(view) = *view {
            let record = view.record;
            let shadow_bytes = u64::from(record.shadow_count) * u64::from(record.stride);
            let logical_bytes = u64::from(record.logical_count) * u64::from(record.stride);
            eprintln!(
                "BEHAVIOR last_view label={} handle={:#x} host_handle={:#x} shadow_start={:#x} shadow_bytes={shadow_bytes} shadow_slots={} logical_bytes={logical_bytes} logical_slots={} host_start={:#x} host_slots={} stride={}",
                view.label,
                view.handle,
                view.host_handle,
                record.start,
                record.shadow_count,
                record.logical_count,
                record.host_start,
                record.host_count,
                record.stride
            );
            eprintln!("BEHAVIOR last_view shadow_bytes32={}", dump_32(view.handle));
            if record.start != record.host_start {
                eprintln!(
                    "BEHAVIOR last_view host_bytes32={}",
                    dump_32(view.host_handle)
                );
            }
        } else {
            eprintln!("BEHAVIOR last_view none");
        }
    }
    if let Ok(placed) = LAST_PLACED.try_lock() {
        if let Some(placed) = *placed {
            let record = placed.record;
            eprintln!(
                "BEHAVIOR last_placed label={} address={:#x} resource={:#x} resource_host={:#x} handle={:#x} host_handle={:#x} shadow_start={:#x} host_start={:#x} shadow_slots={} host_slots={} stride={} view0={:#x} view1={:#x} view2={:#x} view10={:#x} view11={:#x} res0={:#x} res4={:#x} res5={:#x} res12={:#x}",
                placed.label,
                placed.address,
                placed.resource,
                placed.resource_host,
                placed.handle,
                placed.host_handle,
                record.start,
                record.host_start,
                record.shadow_count,
                record.host_count,
                record.stride,
                placed.view_words[0],
                placed.view_words[1],
                placed.view_words[2],
                placed.view_words[10],
                placed.view_words[11],
                placed.resource_words[0],
                placed.resource_words[4],
                placed.resource_words[5],
                placed.resource_words[12],
            );
            if placed.resource != 0 {
                let resource = placed.resource as *const ResourceObject;
                // SAFETY: the registry-owned resource was live when the view was recorded.
                let object = unsafe { &*resource };
                eprintln!(
                    "BEHAVIOR last_placed object title_address={:#x} host={:#x} dimension={} width={} flags={:#x}",
                    object.title_address,
                    object.host as usize,
                    object.desc.dimension,
                    object.desc.width,
                    object.desc.flags,
                );
            }
        } else {
            eprintln!("BEHAVIOR last_placed none");
        }
    }
    if let Ok(registry) = HEAP_REGISTRY
        .get_or_init(|| Mutex::new(Vec::new()))
        .try_lock()
    {
        for record in registry.iter() {
            eprintln!(
                "BEHAVIOR heap start={:#x} host_start={:#x} shadow_slots={} logical_slots={} host_slots={} stride={}",
                record.start,
                record.host_start,
                record.shadow_count,
                record.logical_count,
                record.host_count,
                record.stride
            );
        }
    }
    if let Ok(history) = call_history().try_lock() {
        eprintln!("BEHAVIOR calls={}", history.len());
        let skip = history.len().saturating_sub(16);
        for (index, call) in history.iter().skip(skip).enumerate() {
            eprintln!(
                "BEHAVIOR call #{} {} hr={:#x} {}",
                index, call.label, call.hr, call.detail
            );
        }
        let last4 = history.len().saturating_sub(4);
        for (index, call) in history.iter().skip(last4).enumerate() {
            eprintln!(
                "BEHAVIOR last4 #{} {} hr={:#x} {}",
                index, call.label, call.hr, call.detail
            );
        }
    }
}

// ---- host COM calls -------------------------------------------------------

/// PC `ID3D12*` vtable slots, in SDK order (`d3d12.h`, 10.0.26100.0).
///
/// The header's `#if defined(_MSC_VER)` / `#else` pairs are one slot, not two:
/// they are alternative source spellings of the same virtual function. The
/// device table continues into `ID3D12Device1..13`; the two extensions the HLE
/// uses are named here. Console slots that look like PC slots (for example
/// console slot 48 `CreateCommandQueueX`) are **not** in this module.
pub mod pc {
    pub mod object {
        pub const QUERY_INTERFACE: usize = 0;
        pub const ADD_REF: usize = 1;
        pub const RELEASE: usize = 2;
    }

    pub mod device {
        pub const QUERY_INTERFACE: usize = 0;
        pub const ADD_REF: usize = 1;
        pub const RELEASE: usize = 2;
        pub const GET_NODE_COUNT: usize = 7;
        pub const CREATE_COMMAND_QUEUE: usize = 8;
        pub const CREATE_COMMAND_ALLOCATOR: usize = 9;
        pub const CREATE_GRAPHICS_PIPELINE_STATE: usize = 10;
        pub const CREATE_COMPUTE_PIPELINE_STATE: usize = 11;
        pub const CREATE_COMMAND_LIST: usize = 12;
        pub const CHECK_FEATURE_SUPPORT: usize = 13;
        pub const CREATE_DESCRIPTOR_HEAP: usize = 14;
        pub const GET_DESCRIPTOR_HANDLE_INCREMENT_SIZE: usize = 15;
        pub const CREATE_ROOT_SIGNATURE: usize = 16;
        pub const CREATE_CONSTANT_BUFFER_VIEW: usize = 17;
        pub const CREATE_SHADER_RESOURCE_VIEW: usize = 18;
        pub const CREATE_UNORDERED_ACCESS_VIEW: usize = 19;
        pub const CREATE_RENDER_TARGET_VIEW: usize = 20;
        pub const CREATE_DEPTH_STENCIL_VIEW: usize = 21;
        pub const CREATE_SAMPLER: usize = 22;
        pub const COPY_DESCRIPTORS: usize = 23;
        pub const COPY_DESCRIPTORS_SIMPLE: usize = 24;
        pub const GET_RESOURCE_ALLOCATION_INFO: usize = 25;
        pub const GET_CUSTOM_HEAP_PROPERTIES: usize = 26;
        pub const CREATE_COMMITTED_RESOURCE: usize = 27;
        pub const CREATE_HEAP: usize = 28;
        pub const CREATE_PLACED_RESOURCE: usize = 29;
        pub const CREATE_RESERVED_RESOURCE: usize = 30;
        pub const CREATE_SHARED_HANDLE: usize = 31;
        pub const OPEN_SHARED_HANDLE: usize = 32;
        pub const OPEN_SHARED_HANDLE_BY_NAME: usize = 33;
        pub const MAKE_RESIDENT: usize = 34;
        pub const EVICT: usize = 35;
        pub const CREATE_FENCE: usize = 36;
        pub const GET_DEVICE_REMOVED_REASON: usize = 37;
        pub const GET_COPYABLE_FOOTPRINTS: usize = 38;
        pub const CREATE_QUERY_HEAP: usize = 39;
        pub const SET_STABLE_POWER_STATE: usize = 40;
        pub const CREATE_COMMAND_SIGNATURE: usize = 41;
        pub const GET_RESOURCE_TILING: usize = 42;
        pub const GET_ADAPTER_LUID: usize = 43;
        /// `ID3D12Device3`.
        pub const OPEN_EXISTING_HEAP_FROM_ADDRESS: usize = 48;
        /// `ID3D12Device8`.
        pub const CREATE_COMMITTED_RESOURCE_2: usize = 69;
        /// `ID3D12Device8`.
        pub const CREATE_PLACED_RESOURCE_1: usize = 70;
        /// `ID3D12Device10`.
        pub const CREATE_COMMITTED_RESOURCE_3: usize = 76;
        /// `ID3D12Device13`.
        pub const OPEN_EXISTING_HEAP_FROM_ADDRESS_1: usize = 81;
    }

    pub mod queue {
        pub const UPDATE_TILE_MAPPINGS: usize = 8;
        pub const COPY_TILE_MAPPINGS: usize = 9;
        pub const EXECUTE_COMMAND_LISTS: usize = 10;
        pub const SIGNAL: usize = 14;
        pub const WAIT: usize = 15;
        pub const GET_TIMESTAMP_FREQUENCY: usize = 16;
        pub const GET_CLOCK_CALIBRATION: usize = 17;
        pub const GET_DESC: usize = 18;
    }

    pub mod fence {
        pub const GET_COMPLETED_VALUE: usize = 8;
        pub const SET_EVENT_ON_COMPLETION: usize = 9;
        pub const SIGNAL: usize = 10;
    }

    pub mod allocator {
        pub const RESET: usize = 8;
    }

    pub mod list {
        pub const CLOSE: usize = 9;
        pub const RESET: usize = 10;
    }

    pub mod heap {
        pub const GET_DESC: usize = 8;
        pub const GET_CPU_DESCRIPTOR_HANDLE_FOR_HEAP_START: usize = 9;
        pub const GET_GPU_DESCRIPTOR_HANDLE_FOR_HEAP_START: usize = 10;
    }

    pub mod resource {
        pub const MAP: usize = 8;
        pub const UNMAP: usize = 9;
        pub const GET_DESC: usize = 10;
        pub const GET_GPU_VIRTUAL_ADDRESS: usize = 11;
        pub const GET_HEAP_PROPERTIES: usize = 14;
    }
}

type HostRelease = unsafe extern "system" fn(*mut c_void) -> u32;

unsafe fn host_vtable(object: *mut c_void, slot: usize) -> usize {
    // SAFETY: a live COM object; its first word is the table.
    let vtable = unsafe { *(object as *mut *const usize) };
    // SAFETY: every D3D12 interface has at least this slot.
    unsafe { *vtable.add(slot) }
}

unsafe fn host_method<F>(object: *mut c_void, slot: usize) -> F {
    let address = unsafe { host_vtable(object, slot) };
    // SAFETY: the caller names the interface method (slot) and its signature.
    unsafe { std::mem::transmute_copy(&address) }
}

unsafe fn host_release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    // SAFETY: IUnknown::Release is slot 2 on every host interface.
    let release = unsafe { host_method::<HostRelease>(object, pc::object::RELEASE) };
    unsafe { release(object) };
}

type HostD3D12CreateDevice =
    unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;

fn host_d3d12_create_device() -> Option<HostD3D12CreateDevice> {
    static ADDRESS: OnceLock<Option<usize>> = OnceLock::new();
    let address = *ADDRESS.get_or_init(|| {
        let name: Vec<u16> = "d3d12.dll\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated wide name.
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module.is_null() {
            tracing::error!("d3d12.dll did not load");
            return None;
        }
        // SAFETY: a NUL-terminated export name.
        unsafe { GetProcAddress(module, c"D3D12CreateDevice".as_ptr().cast()) }
            .map(|function| function as usize)
    });
    // SAFETY: the export has the documented D3D12CreateDevice signature.
    address.map(|address| unsafe { std::mem::transmute::<usize, HostD3D12CreateDevice>(address) })
}

fn real_device_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("RIPTIDE_D3D12_REAL")
            .and_then(|value| value.to_str().map(str::to_owned))
            .is_some_and(|value| value == "1")
    })
}

// ---- the console device table ---------------------------------------------

fn iid_text(iid: &[u8; 16]) -> String {
    let data1 = u32::from_le_bytes([iid[0], iid[1], iid[2], iid[3]]);
    let data2 = u16::from_le_bytes([iid[4], iid[5]]);
    let data3 = u16::from_le_bytes([iid[6], iid[7]]);
    format!(
        "{data1:08x}-{data2:04x}-{data3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        iid[8], iid[9], iid[10], iid[11], iid[12], iid[13], iid[14], iid[15]
    )
}

extern "system" fn device_query(
    this: *const DeviceObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if iid.is_null() {
        return E_NOINTERFACE;
    }
    // SAFETY: the title passes a 16-byte IID.
    let bytes = unsafe { *iid };
    let text = iid_text(&bytes);
    eprintln!("D3D12-DEVICE QueryInterface iid={text}");
    // SAFETY: Guid is a C-layout 16-byte value with no padding.
    let dxgi_device = unsafe { *std::ptr::from_ref(&IID_IDXGI_DEVICE).cast::<[u8; 16]>() };
    if bytes == dxgi_device {
        if this.is_null() {
            return E_NOINTERFACE;
        }
        // SAFETY: checked non-null; the device lives for the call.
        let device = unsafe { &*this };
        if !device.host.is_null() && !out.is_null() {
            let query = unsafe {
                host_method::<HostQueryInterface>(device.host, pc::device::QUERY_INTERFACE)
            };
            let mut host_interface: *mut c_void = std::ptr::null_mut();
            // SAFETY: the host device, the standard IID and our out pointer.
            let hr = unsafe { query(device.host, &IID_IDXGI_DEVICE, &mut host_interface) };
            if hr >= 0 && !host_interface.is_null() {
                // SAFETY: checked non-null; the title receives the host interface.
                unsafe { out.write(host_interface) };
                record_call(
                    "Device.QueryInterface",
                    hr as i64,
                    format!("IDXGIDevice {text} host"),
                );
                return hr;
            }
            let hr = if hr < 0 { hr } else { E_NOINTERFACE };
            note_missing_hr("Device.QueryInterface IDXGIDevice", hr);
            record_call(
                "Device.QueryInterface",
                hr as i64,
                format!("IDXGIDevice {text} host-failed"),
            );
            return hr;
        }
    }
    record_call("Device.QueryInterface", E_NOINTERFACE as i64, text);
    note_missing("Device.QueryInterface");
    E_NOINTERFACE
}

extern "system" fn device_add_ref(this: *mut DeviceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        return 1;
    }
    device.refs.fetch_add(1, Ordering::Relaxed) as u32 + 1
}

extern "system" fn device_release(this: *mut DeviceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return 0;
    }
    // SAFETY: as above.
    let left = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) } - 1;
    if left == 0 {
        // SAFETY: the last reference releases the host and the wrapper.
        unsafe {
            host_release(host);
            drop(Box::from_raw(this));
        }
    }
    left as u32
}

extern "system" fn device_node_count(_this: *const DeviceObject) -> u32 {
    1
}

macro_rules! missing_device {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            _this: *const DeviceObject,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> u64 {
            note_missing($label);
            E_NOTIMPL as u32 as u64
        }
    };
}

missing_device!(create_command_list, "Device.CreateCommandList");
missing_device!(check_feature_support, "Device.CheckFeatureSupport");
missing_device!(create_root_signature, "Device.CreateRootSignature");
missing_device!(create_committed_resource, "Device.CreateCommittedResource");
missing_device!(create_heap, "Device.CreateHeap");
missing_device!(create_query_heap, "Device.CreateQueryHeap");

type HostCreateView = unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, u64);
type HostCreateCbv = unsafe extern "system" fn(*mut c_void, *const c_void, u64);
type HostCreateUav =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void, u64);
static VIEWS_CREATED: AtomicU64 = AtomicU64::new(0);
static VIEW_LOGGED: AtomicU64 = AtomicU64::new(0);

fn log_view_function(fp: usize, slot: usize, device: *mut c_void) {
    static VIEW_FP: AtomicU64 = AtomicU64::new(0);
    let fp = fp as u64;
    if VIEW_FP.swap(fp, Ordering::Relaxed) != fp {
        eprintln!("D3D12-VIEW host fp={fp:#x} slot={slot} device={device:p}");
    }
}

static VIEW_CALLS_LOGGED: AtomicU64 = AtomicU64::new(0);

fn log_view_call(label: &'static str, handle: u64, host_handle: u64, host_desc: *const c_void) {
    let n = VIEW_CALLS_LOGGED.fetch_add(1, Ordering::Relaxed);
    if n < 8 {
        eprintln!(
            "D3D12-VIEW {label} call handle={handle:#x} host_handle={host_handle:#x} host_desc={host_desc:p}"
        );
    }
}

fn host_view_resource(label: &'static str, resource: *mut ResourceObject) -> Option<*mut c_void> {
    if resource.is_null() {
        return Some(std::ptr::null_mut());
    }
    // SAFETY: the title owns the wrapper for the call.
    let object = unsafe { &*resource };
    let expected = resource_vtable().0.as_ptr();
    if object.vtable != expected || object.host.is_null() {
        eprintln!(
            "D3D12-VIEW {label} reject resource={resource:p} vtable={:p} expected={expected:p} host={:#x}",
            object.vtable, object.host as usize
        );
        return None;
    }
    Some(object.host)
}

/// Translate a title CPU handle to the host heap and enforce the **shadow**
/// bounds. The shadow is what the title owns; the logical heap can be much
/// larger, and its next committed region can be an unrelated resource. A
/// handle outside the shadow therefore fails by name instead of reading or
/// writing the neighbour.
fn view_handle(label: &'static str, handle: u64) -> Option<(u64, HeapRecord)> {
    let Some(record) = heap_for_handle(handle) else {
        eprintln!("D3D12-VIEW {label} reject handle={handle:#x} (no descriptor heap owns it)");
        return None;
    };
    let stride = u64::from(record.stride.max(1));
    let offset = handle - record.start;
    if !offset.is_multiple_of(stride) {
        eprintln!(
            "DESC-SHADOW-BOUNDS {label} handle={handle:#x} offset={offset:#x} stride={stride} (unaligned)"
        );
        return None;
    }
    let index = offset / stride;
    if index >= u64::from(record.shadow_count) {
        eprintln!(
            "DESC-SHADOW-BOUNDS {label} handle={handle:#x} index={index} shadow_slots={} logical_slots={} host_slots={} stride={stride}",
            record.shadow_count, record.logical_count, record.host_count
        );
        return None;
    }
    if index >= u64::from(record.host_count) {
        eprintln!(
            "D3D12-VIEW {label} reject handle={handle:#x} index={index} host_slots={} (past the host heap)",
            record.host_count
        );
        return None;
    }
    let host_handle = if record.start == record.host_start {
        handle
    } else {
        record.host_start + offset
    };
    Some((host_handle, record))
}

/// A null view is a zeroed descriptor slot: no resource, no host call. The
/// title's heap initialisation creates many of these; calling D3D12Core for
/// each one was unnecessary and was the source of the run-45/46 write AV.
fn write_null_view(label: &'static str, record: HeapRecord, host_handle: u64, handle: u64) {
    let count = NULL_DESCRIPTORS.fetch_add(1, Ordering::Relaxed) + 1;
    if count <= 4 || count.is_multiple_of(4096) {
        eprintln!("DESC-NULL-WRITTEN count={count} label={label} handle={handle:#x}");
    }
    let stride = record.stride as usize;
    // SAFETY: the host heap slot and the title's shadow are committed CPU
    // memory, `stride` bytes each.
    unsafe {
        std::ptr::write_bytes(host_handle as *mut u8, 0, stride);
        if record.start != record.host_start {
            std::ptr::write_bytes(handle as *mut u8, 0, stride);
        }
    }
}

fn copy_view_to_shadow(record: HeapRecord, host_handle: u64, handle: u64) {
    if record.start == record.host_start {
        return;
    }
    // SAFETY: the host heap slot and the title's shadow are both committed
    // CPU memory, `stride` bytes each.
    unsafe {
        std::ptr::copy_nonoverlapping(
            host_handle as *const u8,
            handle as *mut u8,
            record.stride as usize,
        )
    };
}

/// Opt-in (`RIPTIDE_VIEW_EQUALITY=1`) check that the wrapper's descriptor is
/// the one the host itself writes for the same arguments. The wrapper's bytes
/// are compared from the title's shadow; the reference bytes come from a direct
/// call at the named PC slot. On a mismatch the wrapper's bytes are restored to
/// the host slot, so the title's path is unchanged and the mismatch is the only
/// difference.
struct ViewEquality {
    label: &'static str,
    is_uav: bool,
    host: *mut c_void,
    resource: *mut c_void,
    counter: *mut c_void,
    desc: *const c_void,
    host_handle: u64,
    shadow_handle: u64,
}

fn verify_view_equality(view: &ViewEquality) {
    let ViewEquality {
        label,
        is_uav,
        host,
        resource,
        counter,
        desc,
        host_handle,
        shadow_handle,
    } = *view;
    if std::env::var_os("RIPTIDE_VIEW_EQUALITY").is_none_or(|value| value != "1") {
        return;
    }
    static CHECKED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let first = CHECKED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(label);
    if !first {
        return;
    }
    let mut shadow = [0u8; 32];
    // SAFETY: a CBV/SRV/UAV slot is 32 bytes at both handles.
    unsafe { std::ptr::copy_nonoverlapping(shadow_handle as *const u8, shadow.as_mut_ptr(), 32) };
    if is_uav {
        let create =
            unsafe { host_method::<HostCreateUav>(host, pc::device::CREATE_UNORDERED_ACCESS_VIEW) };
        // SAFETY: the same host resource, counter, description and handle the
        // wrapper just used.
        unsafe { create(host, resource, counter, desc, host_handle) };
    } else {
        let create =
            unsafe { host_method::<HostCreateView>(host, pc::device::CREATE_SHADER_RESOURCE_VIEW) };
        // SAFETY: as above.
        unsafe { create(host, resource, desc, host_handle) };
    }
    let mut direct = [0u8; 32];
    // SAFETY: the same 32-byte host slot.
    unsafe { std::ptr::copy_nonoverlapping(host_handle as *const u8, direct.as_mut_ptr(), 32) };
    let equal = shadow == direct;
    if !equal {
        // SAFETY: restore the wrapper's bytes; the host slot is writable.
        unsafe { std::ptr::copy_nonoverlapping(shadow.as_ptr(), host_handle as *mut u8, 32) };
    }
    let hex = |bytes: &[u8; 32]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    eprintln!(
        "DESC-EQUALITY label={label} placed={} equal={equal} shadow={} direct={}",
        shadow_handle != host_handle,
        hex(&shadow),
        hex(&direct)
    );
}

fn log_view(
    label: &'static str,
    total: u64,
    resource: *mut ResourceObject,
    desc: *const c_void,
    host_resource: *mut c_void,
    handle: u64,
    host_handle: u64,
) {
    let seen = VIEW_LOGGED.fetch_add(1, Ordering::Relaxed);
    if seen >= 4 && !total.is_multiple_of(1024) {
        return;
    }
    let dwords = if desc.is_null() {
        [0u32; 4]
    } else {
        // SAFETY: the title passes at least the standard view description.
        unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 4]>()) }
    };
    eprintln!(
        "D3D12-VIEW {label} n={total} resource={resource:p} host={host_resource:p} desc={desc:p} handle={handle:#x} host_handle={host_handle:#x} d0={:#x} d1={:#x} d2={:#x} d3={:#x}",
        dwords[0], dwords[1], dwords[2], dwords[3]
    );
}

/// A console device view method with the standard `(resource, desc, handle)`
/// shape (`SRV`, `RTV`, `DSV`). The console table and the host `ID3D12Device`
/// table are the same PC order, so the host call uses the same slot.
fn create_view_impl(
    this: *mut DeviceObject,
    resource: *mut ResourceObject,
    desc: *const c_void,
    handle: u64,
    host_slot: usize,
    label: &'static str,
) -> u64 {
    if this.is_null() || handle == 0 {
        eprintln!(
            "D3D12-VIEW {label} reject this={this:p} resource={resource:p} handle={handle:#x} (null argument)"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the title owns the wrapper for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing(label);
        return E_INVALIDARG as u32 as u64;
    }
    let Some(host_resource) = host_view_resource(label, resource) else {
        return E_INVALIDARG as u32 as u64;
    };
    let Some((host_handle, record)) = view_handle(label, handle) else {
        return E_INVALIDARG as u32 as u64;
    };
    note_view(label, handle, host_handle, record);
    // A null resource is a null descriptor; write zeroes, not a host call.
    if host_resource.is_null() {
        write_null_view(label, record, host_handle, handle);
        let detail = format!("null handle={handle:#x} host={host_handle:#x}");
        record_call(label, 0, detail);
        note_view(label, handle, host_handle, record);
        let total = VIEWS_CREATED.fetch_add(1, Ordering::Relaxed) + 1;
        log_view(
            label,
            total,
            resource,
            desc,
            host_resource,
            handle,
            host_handle,
        );
        return 0;
    }
    log_view_call(label, handle, host_handle, desc);
    let create = unsafe { host_method::<HostCreateView>(device.host, host_slot) };
    log_view_function(create as usize, host_slot, device.host);
    // SAFETY: a host device, a host resource, the title's description and a
    // host descriptor handle. The host method returns void.
    unsafe { create(device.host, host_resource, desc, host_handle) };
    copy_view_to_shadow(record, host_handle, handle);
    if label == "Device.CreateShaderResourceView" {
        verify_view_equality(&ViewEquality {
            label,
            is_uav: false,
            host: device.host,
            resource: host_resource,
            counter: std::ptr::null_mut(),
            desc,
            host_handle,
            shadow_handle: handle,
        });
    }
    let detail = format!("handle={handle:#x} host={host_handle:#x}");
    record_call(label, 0, detail);
    note_view(label, handle, host_handle, record);
    let total = VIEWS_CREATED.fetch_add(1, Ordering::Relaxed) + 1;
    log_view(
        label,
        total,
        resource,
        desc,
        host_resource,
        handle,
        host_handle,
    );
    0
}

/// Console slot 17 = standard `CreateConstantBufferView`. The standard method
/// has **no resource argument**: the GPU address is inside the description.
extern "system" fn create_constant_buffer_view(
    this: *mut DeviceObject,
    desc: *const c_void,
    handle: u64,
) -> u64 {
    if this.is_null() || handle == 0 {
        eprintln!(
            "D3D12-VIEW Device.CreateConstantBufferView reject this={this:p} desc={desc:p} handle={handle:#x} (null argument)"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the title owns the wrapper for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreateConstantBufferView");
        return E_INVALIDARG as u32 as u64;
    }
    let Some((host_handle, record)) = view_handle("Device.CreateConstantBufferView", handle) else {
        return E_INVALIDARG as u32 as u64;
    };
    log_view_call("Device.CreateConstantBufferView", handle, host_handle, desc);
    let create = unsafe {
        host_method::<HostCreateCbv>(device.host, pc::device::CREATE_CONSTANT_BUFFER_VIEW)
    };
    log_view_function(create as usize, 17, device.host);
    // SAFETY: a host device, the title's CBV description and a host descriptor
    // handle. The host method returns void.
    unsafe { create(device.host, desc, host_handle) };
    copy_view_to_shadow(record, host_handle, handle);
    let detail = format!("handle={handle:#x} host={host_handle:#x}");
    record_call("Device.CreateConstantBufferView", 0, detail);
    note_view(
        "Device.CreateConstantBufferView",
        handle,
        host_handle,
        record,
    );
    let total = VIEWS_CREATED.fetch_add(1, Ordering::Relaxed) + 1;
    log_view(
        "Device.CreateConstantBufferView",
        total,
        std::ptr::null_mut(),
        desc,
        std::ptr::null_mut(),
        handle,
        host_handle,
    );
    0
}

/// Console slot 18 = standard `CreateShaderResourceView`.
extern "system" fn create_shader_resource_view(
    this: *mut DeviceObject,
    resource: *mut ResourceObject,
    desc: *const c_void,
    handle: u64,
) -> u64 {
    create_view_impl(
        this,
        resource,
        desc,
        handle,
        pc::device::CREATE_SHADER_RESOURCE_VIEW,
        "Device.CreateShaderResourceView",
    )
}

/// Console slot 19 = standard `CreateUnorderedAccessView`. The standard method
/// is `(resource, counter, desc, handle)`, so the handle is the fifth argument
/// and arrives on the stack; the console wrapper at `+0x16475f0` sets the
/// counter to null and passes the title's handle in that slot.
extern "system" fn create_unordered_access_view(
    this: *mut DeviceObject,
    resource: *mut ResourceObject,
    counter: *mut ResourceObject,
    desc: *const c_void,
    handle: u64,
) -> u64 {
    if this.is_null() || handle == 0 {
        eprintln!(
            "D3D12-VIEW Device.CreateUnorderedAccessView reject this={this:p} resource={resource:p} counter={counter:p} desc={desc:p} handle={handle:#x} (null argument)"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the title owns the wrapper for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreateUnorderedAccessView");
        return E_INVALIDARG as u32 as u64;
    }
    let Some(host_resource) = host_view_resource("Device.CreateUnorderedAccessView", resource)
    else {
        return E_INVALIDARG as u32 as u64;
    };
    let Some(host_counter) = host_view_resource("Device.CreateUnorderedAccessView", counter) else {
        return E_INVALIDARG as u32 as u64;
    };
    let Some((host_handle, record)) = view_handle("Device.CreateUnorderedAccessView", handle)
    else {
        return E_INVALIDARG as u32 as u64;
    };
    note_view(
        "Device.CreateUnorderedAccessView",
        handle,
        host_handle,
        record,
    );
    if host_resource.is_null() {
        write_null_view(
            "Device.CreateUnorderedAccessView",
            record,
            host_handle,
            handle,
        );
        let detail = format!("null handle={handle:#x} host={host_handle:#x}");
        record_call("Device.CreateUnorderedAccessView", 0, detail);
        note_view(
            "Device.CreateUnorderedAccessView",
            handle,
            host_handle,
            record,
        );
        let total = VIEWS_CREATED.fetch_add(1, Ordering::Relaxed) + 1;
        log_view(
            "Device.CreateUnorderedAccessView",
            total,
            resource,
            desc,
            host_resource,
            handle,
            host_handle,
        );
        return 0;
    }
    log_view_call(
        "Device.CreateUnorderedAccessView",
        handle,
        host_handle,
        desc,
    );
    let create = unsafe {
        host_method::<HostCreateUav>(device.host, pc::device::CREATE_UNORDERED_ACCESS_VIEW)
    };
    log_view_function(create as usize, 19, device.host);
    // SAFETY: a host device, a host resource and counter, the title's
    // description and a host descriptor handle. The host method returns void.
    unsafe { create(device.host, host_resource, host_counter, desc, host_handle) };
    copy_view_to_shadow(record, host_handle, handle);
    verify_view_equality(&ViewEquality {
        label: "Device.CreateUnorderedAccessView",
        is_uav: true,
        host: device.host,
        resource: host_resource,
        counter: host_counter,
        desc,
        host_handle,
        shadow_handle: handle,
    });
    let detail = format!("handle={handle:#x} host={host_handle:#x}");
    record_call("Device.CreateUnorderedAccessView", 0, detail);
    note_view(
        "Device.CreateUnorderedAccessView",
        handle,
        host_handle,
        record,
    );
    let total = VIEWS_CREATED.fetch_add(1, Ordering::Relaxed) + 1;
    log_view(
        "Device.CreateUnorderedAccessView",
        total,
        resource,
        desc,
        host_resource,
        handle,
        host_handle,
    );
    0
}

/// Console slot 20 = standard `CreateRenderTargetView`.
extern "system" fn create_render_target_view(
    this: *mut DeviceObject,
    resource: *mut ResourceObject,
    desc: *const c_void,
    handle: u64,
) -> u64 {
    create_view_impl(
        this,
        resource,
        desc,
        handle,
        pc::device::CREATE_RENDER_TARGET_VIEW,
        "Device.CreateRenderTargetView",
    )
}

/// Console slot 21 = standard `CreateDepthStencilView`.
extern "system" fn create_depth_stencil_view(
    this: *mut DeviceObject,
    resource: *mut ResourceObject,
    desc: *const c_void,
    handle: u64,
) -> u64 {
    create_view_impl(
        this,
        resource,
        desc,
        handle,
        pc::device::CREATE_DEPTH_STENCIL_VIEW,
        "Device.CreateDepthStencilView",
    )
}

static PLACED_VIEWS: AtomicU64 = AtomicU64::new(0);
static PLACED_LOGGED: AtomicU64 = AtomicU64::new(0);

/// Console slots 70/71: a view of memory the title placed by description and
/// address, without a resource object (`CreatePlacedSRVX`/`CreatePlacedUAVX`).
/// The 14-word resource description carries the resource shape; the 16-word
/// view description carries the standard 10-word view followed by the title
/// address in words 10/11. The host resource is the one already created for
/// that title address.
fn create_placed_view_impl(
    this: *mut DeviceObject,
    resource_desc: *const [u32; 14],
    view_desc: *const [u32; 16],
    handle: u64,
    unordered: bool,
    label: &'static str,
) -> u64 {
    if this.is_null() || resource_desc.is_null() || view_desc.is_null() || handle == 0 {
        eprintln!(
            "D3D12-VIEW {label} reject this={this:p} resource={resource_desc:p} view={view_desc:p} handle={handle:#x} (null argument)"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: the title passes both descriptions; they are copied out.
    let resource_words = unsafe { resource_desc.read_unaligned() };
    let view_words = unsafe { view_desc.read_unaligned() };
    let address = u64::from(view_words[10]) | (u64::from(view_words[11]) << 32);
    let seen = PLACED_LOGGED.fetch_add(1, Ordering::Relaxed);
    if seen < 4 {
        eprintln!(
            "D3D12-VIEW {label} placed resource={resource_desc:p} view={view_desc:p} address={address:#x} handle={handle:#x} dim={} width={} flags={:#x} view0={:#x} view1={:#x} view2={:#x}",
            resource_words[0],
            u64::from(resource_words[4]) | (u64::from(resource_words[5]) << 32),
            resource_words[12],
            view_words[0],
            view_words[1],
            view_words[2]
        );
    }
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing(label);
        return E_INVALIDARG as u32 as u64;
    }
    let Some(resource) = resource_at(address) else {
        eprintln!(
            "DESC-PLACED-RESOURCE unavailable address={address:#x} dimension={} width={} flags={:#x} handle={handle:#x} reason=no host resource at this title address",
            resource_words[0],
            u64::from(resource_words[4]) | (u64::from(resource_words[5]) << 32),
            resource_words[12]
        );
        return E_INVALIDARG as u32 as u64;
    };
    // SAFETY: the registry holds live resource objects.
    let object = unsafe { &*resource };
    if object.host.is_null() {
        eprintln!(
            "DESC-PLACED-RESOURCE unavailable address={address:#x} reason=resource has no host resource"
        );
        return E_INVALIDARG as u32 as u64;
    }
    let Some((host_handle, record)) = view_handle(label, handle) else {
        return E_INVALIDARG as u32 as u64;
    };
    note_view(label, handle, host_handle, record);
    note_placed(
        label,
        address,
        resource as usize as u64,
        object.host as usize as u64,
        handle,
        host_handle,
        record,
        resource_words,
        view_words,
    );
    if std::env::var_os("RIPTIDE_VIEW_LOG").is_none_or(|value| value != "0") {
        eprintln!(
            "D3D12-VIEW {label} call address={address:#x} handle={handle:#x} host_handle={host_handle:#x} host_start={:#x} shadow_start={:#x} host_slots={} resource={resource:p} resource_host={:#x}",
            record.host_start, record.start, record.host_count, object.host as usize
        );
    }
    record_call(
        label,
        i64::MAX,
        format!(
            "start address={address:#x} handle={handle:#x} host_handle={host_handle:#x} resource={:#x} resource_host={:#x}",
            resource as usize, object.host as usize
        ),
    );
    let host_desc = view_words.as_ptr() as *const c_void;
    if unordered {
        let create = unsafe {
            host_method::<HostCreateUav>(device.host, pc::device::CREATE_UNORDERED_ACCESS_VIEW)
        };
        log_view_function(create as usize, 19, device.host);
        // SAFETY: a host device, the host resource, no counter, the title's
        // view description and a host descriptor handle.
        unsafe {
            create(
                device.host,
                object.host,
                std::ptr::null_mut(),
                host_desc,
                host_handle,
            )
        };
    } else {
        let create = unsafe {
            host_method::<HostCreateView>(device.host, pc::device::CREATE_SHADER_RESOURCE_VIEW)
        };
        log_view_function(create as usize, 18, device.host);
        // SAFETY: a host device, the host resource, the title's view
        // description and a host descriptor handle.
        unsafe { create(device.host, object.host, host_desc, host_handle) };
    }
    copy_view_to_shadow(record, host_handle, handle);
    verify_view_equality(&ViewEquality {
        label,
        is_uav: unordered,
        host: device.host,
        resource: object.host,
        counter: std::ptr::null_mut(),
        desc: host_desc,
        host_handle,
        shadow_handle: handle,
    });
    let detail = format!("address={address:#x} handle={handle:#x} host={host_handle:#x}");
    record_call(label, 0, detail);
    note_view(label, handle, host_handle, record);
    let total = PLACED_VIEWS.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_multiple_of(1024) {
        eprintln!(
            "D3D12-VIEW {label} n={total} address={address:#x} resource_host={:#x} handle={handle:#x} host_handle={host_handle:#x}",
            object.host as usize
        );
    }
    0
}

/// Console slot 70 = placed shader resource view.
extern "system" fn create_placed_srv(
    this: *mut DeviceObject,
    resource_desc: *const [u32; 14],
    view_desc: *const [u32; 16],
    handle: u64,
) -> u64 {
    create_placed_view_impl(
        this,
        resource_desc,
        view_desc,
        handle,
        false,
        "Device.CreatePlacedSRVX",
    )
}

/// Console slot 71 = placed unordered access view.
extern "system" fn create_placed_uav(
    this: *mut DeviceObject,
    resource_desc: *const [u32; 14],
    view_desc: *const [u32; 16],
    handle: u64,
) -> u64 {
    create_placed_view_impl(
        this,
        resource_desc,
        view_desc,
        handle,
        true,
        "Device.CreatePlacedUAVX",
    )
}

extern "system" fn device_missing_unknown(
    _this: *const DeviceObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Device.Unknown");
    E_NOTIMPL as u32 as u64
}

/// The console `GetCustomHeapProperties` result: 20 bytes, returned through
/// the hidden first argument as the title's caller expects.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CustomHeapProperties {
    kind: u32,
    cpu_pages: u32,
    pool: u32,
    creation_nodes: u32,
    visible_nodes: u32,
}

const _: () = assert!(std::mem::size_of::<CustomHeapProperties>() == 20);

const D3D12_HEAP_TYPE_CUSTOM: u32 = 4;
const D3D12_CPU_PAGE_PROPERTY_WRITE_BACK: u32 = 3;

/// Answer the heap query with host defaults rather than a placeholder. The
/// memory is CPU-visible and has no L0 preference; heap alignment (the 64 KiB
/// `riptide-mem` page) is chosen when a heap is actually created, not here.
extern "system" fn get_custom_heap_properties(
    out: *mut CustomHeapProperties,
    _this: *mut DeviceObject,
    nodes: u32,
    kind: u32,
) -> *mut CustomHeapProperties {
    let nodes = nodes.max(1);
    let properties = CustomHeapProperties {
        kind: D3D12_HEAP_TYPE_CUSTOM,
        cpu_pages: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
        pool: 0,
        creation_nodes: nodes,
        visible_nodes: nodes,
    };
    eprintln!(
        "D3D12-HEAP nodes={nodes} kind={kind} -> kind={} cpu_pages={} pool={} creation_nodes={} visible_nodes={}",
        properties.kind,
        properties.cpu_pages,
        properties.pool,
        properties.creation_nodes,
        properties.visible_nodes
    );
    if !out.is_null() {
        // SAFETY: the title passes room for the result.
        unsafe { out.write(properties) };
    }
    out
}

/// Console slot 25 (`+0xc8`): `GetResourceAllocationInfo`, confirmed against
/// the translator's console table (`f[25] = resource::allocation_info`) and its
/// implementation: `(out, this, visible, count, descs) -> out`. The host method
/// is the same PC slot, but its argument order is `(this, out, visible, count,
/// descs)`; the two orders are not interchangeable.
extern "system" fn get_resource_allocation_info(
    out: *mut ResourceAllocationInfo,
    this: *mut DeviceObject,
    visible: u32,
    count: u32,
    descs: *const ResourceDesc,
) -> *mut ResourceAllocationInfo {
    if out.is_null() {
        return out;
    }
    // SAFETY: the caller passes room for the 16-byte result.
    unsafe { out.write(ResourceAllocationInfo::default()) };
    if this.is_null() {
        return out;
    }
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.GetResourceAllocationInfo");
        return out;
    }
    let count = count as usize;
    let host_descs: Vec<ResourceDesc> = if descs.is_null() || count == 0 {
        Vec::new()
    } else {
        // SAFETY: the title passes `count` console descriptions.
        unsafe { std::slice::from_raw_parts(descs, count) }
            .iter()
            .map(host_resource_desc)
            .collect()
    };
    let (host_descs_ptr, host_count) = if host_descs.is_empty() {
        (std::ptr::null(), 0)
    } else {
        (host_descs.as_ptr(), host_descs.len() as u32)
    };
    let allocation = unsafe {
        host_method::<HostAllocationInfo>(device.host, pc::device::GET_RESOURCE_ALLOCATION_INFO)
    };
    let mut info = ResourceAllocationInfo::default();
    // SAFETY: the host device, its out struct, the visible mask, the count and
    // the translated host descriptions.
    unsafe { allocation(device.host, &mut info, visible, host_count, host_descs_ptr) };
    // SAFETY: checked non-null at the top.
    unsafe { out.write(info) };
    let caller = crate::thunks::caller();
    eprintln!(
        "D3D12-ALLOC size={} alignment={} visible={visible} count={host_count} from={}",
        info.size,
        info.alignment,
        crate::boot::describe(caller)
    );
    record_call(
        "Device.GetResourceAllocationInfo",
        0,
        format!(
            "size={} alignment={} count={host_count}",
            info.size, info.alignment
        ),
    );
    out
}

/// The console queue description at device slot 8: a list type, priority,
/// flags and node mask, the same 16 bytes as the host descriptor.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommandQueueDesc {
    kind: u32,
    priority: i32,
    flags: u32,
    node_mask: u32,
}

const _: () = assert!(std::mem::size_of::<CommandQueueDesc>() == 16);

/// The console `CreateCommandQueueX` description: a list kind, flags and the
/// console engine/pipe and queue. The host has no engine/queue concept; the
/// kind is the part that maps to `D3D12_COMMAND_QUEUE_DESC`, and the other two
/// are logged so the table exists before a copy queue needs it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommandQueueDescX {
    kind: u32,
    flags: u32,
    engine_or_pipe: u32,
    queue: u32,
}

const _: () = assert!(std::mem::size_of::<CommandQueueDescX>() == 16);

fn queue_kind_name(kind: u32) -> &'static str {
    match kind {
        0 => "DIRECT",
        1 => "BUNDLE",
        2 => "COMPUTE",
        3 => "COPY",
        _ => "UNKNOWN",
    }
}

/// Console list kind to host list type. The values are the same
/// `D3D12_COMMAND_LIST_TYPE` today; the table is explicit so an unknown console
/// kind fails before it reaches the host as a wrong queue.
fn host_queue_type(kind: u32) -> Option<u32> {
    match kind {
        0..=3 => Some(kind),
        _ => None,
    }
}

type QueueMapping = (&'static str, u32, u32, u32);
static QUEUE_MAPPINGS: OnceLock<Mutex<HashSet<QueueMapping>>> = OnceLock::new();

fn log_queue_mapping(
    source: &'static str,
    kind: u32,
    engine: Option<u32>,
    queue: Option<u32>,
    priority: i32,
    flags: u32,
    host: u32,
) {
    let key = (
        source,
        kind,
        engine.unwrap_or(u32::MAX),
        queue.unwrap_or(u32::MAX),
    );
    let first = QUEUE_MAPPINGS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key);
    if !first {
        return;
    }
    let console = match (engine, queue) {
        (Some(engine), Some(queue)) => format!("engine={engine} queue={queue}"),
        _ => "priority/flags/node_mask".to_string(),
    };
    eprintln!(
        "D3D12-QUEUE map source={source} console kind={kind} ({}) {console} -> host type={host} ({}) priority={priority} flags={flags:#x} node_mask=1",
        queue_kind_name(kind),
        queue_kind_name(host),
    );
}

/// The console queue object header: table, bits, references; the title reads
/// the list type at `+0x10`.
#[repr(C)]
struct QueueObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    kind: u32,
    _pad: u32,
    desc: CommandQueueDesc,
    /// The console `CreateCommandQueueX` description (kind, flags, engine/pipe,
    /// queue). GetDesc returns this for an X queue; the standard queue returns
    /// the host description.
    console: CommandQueueDescX,
    is_x: u32,
    _console_pad: u32,
    host: *mut c_void,
    device: *mut DeviceObject,
}

const _: () = assert!(std::mem::offset_of!(QueueObject, kind) == 0x10);
const _: () = assert!(std::mem::offset_of!(QueueObject, desc) == 0x18);

struct QueueVTable([usize; 64]);
// SAFETY: function addresses only.
unsafe impl Sync for QueueVTable {}

static QUEUE_VTABLE: OnceLock<QueueVTable> = OnceLock::new();

type HostCreateCommandQueue = unsafe extern "system" fn(
    *mut c_void,
    *const CommandQueueDesc,
    *const Guid,
    *mut *mut c_void,
) -> i32;
type HostTimestampFrequency = unsafe extern "system" fn(*mut c_void, *mut u64) -> i32;
type HostQueueSignal = unsafe extern "system" fn(*mut c_void, *mut c_void, u64) -> i32;

extern "system" fn queue_query(
    _this: *mut QueueObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("Queue.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn queue_add_ref(this: *mut QueueObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn queue_release(this: *mut QueueObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        // SAFETY: the last reference releases the host queue and the wrapper.
        let host = unsafe { (*this).host };
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn queue_parent_device(this: *mut QueueObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

/// No console command list is a host list yet: `Device.CreateCommandList` still
/// fails by name, so forwarding a console pointer to the host queue would crash.
/// Name the gap instead of pretending a submission ran.
extern "system" fn queue_execute(_this: *mut QueueObject, count: u32, lists: *const *mut c_void) {
    if count == 0 || lists.is_null() {
        return;
    }
    note_missing("Queue.ExecuteCommandLists");
}

/// A queue may signal a fence that is ours. The host queue takes the host fence
/// and the value; the console wrapper's mirrored value is updated so a direct
/// memory read sees it. Anything that is not one of our fences keeps failing by
/// name rather than being passed to the host.
extern "system" fn queue_signal(this: *mut QueueObject, fence: *mut c_void, value: u64) -> i32 {
    if this.is_null() || fence.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let host = unsafe { (*this).host };
    if host.is_null() || !is_fence_object(fence) {
        note_missing("Queue.Signal");
        return E_NOTIMPL;
    }
    // SAFETY: the registry says this is one of our fence objects.
    let host_fence = unsafe { (*(fence as *mut FenceObject)).host };
    if host_fence.is_null() {
        note_missing("Queue.Signal");
        return E_NOTIMPL;
    }
    let signal = unsafe { host_method::<HostQueueSignal>(host, pc::queue::SIGNAL) };
    // SAFETY: the host queue and a host fence of ours.
    let hr = unsafe { signal(host, host_fence, value) };
    if hr == S_OK {
        // SAFETY: the registry says this is one of our fence objects.
        unsafe {
            (*(fence as *mut FenceObject))
                .value
                .store(value, Ordering::Release)
        };
    }
    eprintln!("D3D12-FENCE queue signal value={value} hr={hr:#x}");
    hr
}

/// Waits stay named until there is a host command list to submit: a queue wait
/// whose fence/timeline has no real submission behind it would hang later, not
/// here.
extern "system" fn queue_wait(_this: *mut QueueObject, fence: *mut c_void, _value: u64) -> i32 {
    if fence.is_null() {
        return E_INVALIDARG;
    }
    note_missing("Queue.Wait");
    E_NOTIMPL
}

extern "system" fn queue_timestamp_frequency(this: *mut QueueObject, out: *mut u64) -> i32 {
    if this.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Queue.GetTimestampFrequency");
        return E_NOTIMPL;
    }
    let frequency =
        unsafe { host_method::<HostTimestampFrequency>(host, pc::queue::GET_TIMESTAMP_FREQUENCY) };
    unsafe { frequency(host, out) }
}

extern "system" fn queue_desc(this: *mut QueueObject, out: *mut CommandQueueDesc) {
    if this.is_null() || out.is_null() {
        return;
    }
    // SAFETY: checked non-null; the description is copied out.
    let (desc, console, is_x) = unsafe { ((*this).desc, (*this).console, (*this).is_x) };
    static LOGGED: AtomicU64 = AtomicU64::new(0);
    let n = LOGGED.fetch_add(1, Ordering::Relaxed);
    if n < 8 || n.is_multiple_of(1024) {
        if is_x != 0 {
            eprintln!(
                "D3D12-QUEUE GetDesc kind={} ({}) flags={:#x} engine={} queue={} source=CreateCommandQueueX",
                console.kind,
                queue_kind_name(console.kind),
                console.flags,
                console.engine_or_pipe,
                console.queue
            );
        } else {
            eprintln!(
                "D3D12-QUEUE GetDesc kind={} ({}) priority={} flags={:#x} node_mask={} source=CreateCommandQueue",
                desc.priority,
                queue_kind_name(desc.kind),
                desc.flags,
                desc.node_mask,
                desc.kind
            );
        }
    }
    if is_x != 0 {
        // The console X description has the same 16-byte size; copy its bytes.
        // SAFETY: the out pointer has room for the console description.
        unsafe {
            std::ptr::copy_nonoverlapping(
                &console as *const CommandQueueDescX as *const u8,
                out as *mut u8,
                std::mem::size_of::<CommandQueueDescX>(),
            )
        };
    } else {
        // SAFETY: checked non-null; the description is copied out.
        unsafe { out.write(desc) };
    }
}

extern "system" fn queue_suspend(_this: *mut QueueObject, _flags: u32) -> i32 {
    note_missing_hr("Queue.Suspend", E_NOTIMPL);
    E_NOTIMPL
}

extern "system" fn queue_resume(_this: *mut QueueObject) -> i32 {
    note_missing_hr("Queue.Resume", E_NOTIMPL);
    E_NOTIMPL
}

extern "system" fn queue_copy_page_mappings_batch_x(
    _this: *mut QueueObject,
    _count: u32,
    _batches: *const c_void,
    _pool: u64,
    _pool_pages: u32,
    _flags: u32,
) -> i32 {
    note_missing_hr("Queue.CopyPageMappingsBatchX", E_NOTIMPL);
    E_NOTIMPL
}

extern "system" fn queue_present_x(
    _this: *mut QueueObject,
    _count: u32,
    _planes: *const c_void,
    _parameters: *const c_void,
) -> i32 {
    note_missing_hr("Queue.PresentX", E_NOTIMPL);
    E_NOTIMPL
}

extern "system" fn queue_execute_x(
    _this: *mut QueueObject,
    _count: u32,
    _lists: *const *mut c_void,
    _token: u64,
    _flags: u32,
) {
    note_missing_hr("Queue.ExecuteCommandListsX", E_NOTIMPL);
}

extern "system" fn queue_missing_unknown(
    _this: *mut QueueObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Queue.Unknown");
    E_NOTIMPL as u32 as u64
}

fn queue_vtable() -> &'static QueueVTable {
    QUEUE_VTABLE.get_or_init(|| {
        let mut table = [queue_missing_unknown as *const () as usize; 64];
        table[0] = queue_query as *const () as usize;
        table[1] = queue_add_ref as *const () as usize;
        table[2] = queue_release as *const () as usize;
        table[7] = queue_parent_device as *const () as usize;
        table[10] = queue_execute as *const () as usize;
        // The title calls Signal at +0x2482608 and GetTimestampFrequency at
        // +0x24841a6. These are console slots, not the host's pc::queue slots.
        table[15] = queue_wait as *const () as usize;
        table[16] = queue_signal as *const () as usize;
        table[17] = queue_wait as *const () as usize;
        table[18] = queue_timestamp_frequency as *const () as usize;
        table[23] = queue_suspend as *const () as usize;
        table[24] = queue_resume as *const () as usize;
        // Keep Wait at 15 and GetDesc at 26 as well as 17 and 28: the
        // reference translator (queue.rs:1482-1517) indicates the shift, but
        // no title call site was found for either method.
        table[26] = queue_desc as *const () as usize;
        table[28] = queue_desc as *const () as usize;
        table[31] = queue_copy_page_mappings_batch_x as *const () as usize;
        table[32] = queue_present_x as *const () as usize;
        table[35] = queue_execute_x as *const () as usize;
        QueueVTable(table)
    })
}

// ---- the console fence ----------------------------------------------------

/// The console fence object. `value` sits at `+0x10` because the title reads it
/// straight from memory; slot 12 returns its address in the console's
/// unified-memory convention. `flags` and `initial` are the console description
/// kept alongside the host fence.
#[repr(C)]
struct FenceObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    value: AtomicU64,
    flags: u32,
    _pad: u32,
    initial: u64,
    host: *mut c_void,
    device: *mut DeviceObject,
}

const _: () = assert!(std::mem::offset_of!(FenceObject, value) == 0x10);
const _: () = assert!(std::mem::offset_of!(FenceObject, flags) == 0x18);

struct FenceVTable([usize; 24]);
// SAFETY: function addresses only.
unsafe impl Sync for FenceVTable {}

static FENCE_VTABLE: OnceLock<FenceVTable> = OnceLock::new();
static FENCE_OBJECTS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

fn fence_registry() -> &'static Mutex<HashSet<usize>> {
    FENCE_OBJECTS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Whether `pointer` is one of our live fence wrappers. Only those may be
/// passed to a host queue.
fn is_fence_object(pointer: *mut c_void) -> bool {
    !pointer.is_null()
        && fence_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&(pointer as usize))
}

type HostCreateFence =
    unsafe extern "system" fn(*mut c_void, u64, u32, *const Guid, *mut *mut c_void) -> i32;
type HostGetCompletedValue = unsafe extern "system" fn(*mut c_void) -> u64;
type HostSetEventOnCompletion = unsafe extern "system" fn(*mut c_void, u64, *mut c_void) -> i32;
type HostFenceSignal = unsafe extern "system" fn(*mut c_void, u64) -> i32;

extern "system" fn fence_query(
    _this: *mut FenceObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("Fence.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn fence_add_ref(this: *mut FenceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn fence_release(this: *mut FenceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        fence_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(this as usize));
        // SAFETY: the last reference releases the host fence and the wrapper.
        let host = unsafe { (*this).host };
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn fence_parent_device(this: *mut FenceObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

extern "system" fn fence_completed(this: *mut FenceObject) -> u64 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Fence.GetCompletedValue");
        // SAFETY: checked non-null.
        return unsafe { (*this).value.load(Ordering::Acquire) };
    }
    let get = unsafe { host_method::<HostGetCompletedValue>(host, pc::fence::GET_COMPLETED_VALUE) };
    // SAFETY: a host fence and no arguments.
    let value = unsafe { get(host) };
    // SAFETY: checked non-null; mirror the host value for direct reads.
    unsafe { (*this).value.store(value, Ordering::Release) };
    value
}

extern "system" fn fence_set_event(this: *mut FenceObject, value: u64, event: *mut c_void) -> i32 {
    if this.is_null() || event.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Fence.SetEventOnCompletion");
        return E_NOTIMPL;
    }
    let set = unsafe {
        host_method::<HostSetEventOnCompletion>(host, pc::fence::SET_EVENT_ON_COMPLETION)
    };
    // SAFETY: a host fence; the event belongs to the title.
    unsafe { set(host, value, event) }
}

extern "system" fn fence_signal(this: *mut FenceObject, value: u64) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Fence.Signal");
        return E_NOTIMPL;
    }
    let signal = unsafe { host_method::<HostFenceSignal>(host, pc::fence::SIGNAL) };
    // SAFETY: a host fence and a value.
    let hr = unsafe { signal(host, value) };
    if hr == S_OK {
        // SAFETY: checked non-null; mirror the value for direct reads.
        unsafe { (*this).value.store(value, Ordering::Release) };
    }
    eprintln!("D3D12-FENCE signal value={value} hr={hr:#x}");
    hr
}

extern "system" fn fence_creation_flags(this: *mut FenceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    unsafe { (*this).flags }
}

/// The console reads/writes the fence value through this address. It is a host
/// user-space address in this port, the same convention as the console's
/// unified memory; no GPU VA is claimed.
extern "system" fn fence_gpu_address(this: *mut FenceObject) -> u64 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the field lives with the object.
    unsafe { std::ptr::addr_of!((*this).value) as u64 }
}

extern "system" fn fence_missing_unknown(
    _this: *mut FenceObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Fence.Unknown");
    E_NOTIMPL as u32 as u64
}

fn fence_vtable() -> &'static FenceVTable {
    FENCE_VTABLE.get_or_init(|| {
        let mut table = [fence_missing_unknown as *const () as usize; 24];
        table[0] = fence_query as *const () as usize;
        table[1] = fence_add_ref as *const () as usize;
        table[2] = fence_release as *const () as usize;
        table[7] = fence_parent_device as *const () as usize;
        table[8] = fence_completed as *const () as usize;
        table[9] = fence_set_event as *const () as usize;
        table[10] = fence_signal as *const () as usize;
        table[11] = fence_creation_flags as *const () as usize;
        table[12] = fence_gpu_address as *const () as usize;
        FenceVTable(table)
    })
}

extern "system" fn create_fence(
    this: *mut DeviceObject,
    initial: u64,
    flags: u32,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    eprintln!("D3D12-FENCE request initial={initial} flags={flags:#x}");
    if device.host.is_null() {
        note_missing("Device.CreateFence");
        return E_NOTIMPL;
    }
    let create = unsafe { host_method::<HostCreateFence>(device.host, pc::device::CREATE_FENCE) };
    let mut host: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device and its own fence interface.
    let hr = unsafe { create(device.host, initial, flags, &IID_ID3D12_FENCE, &mut host) };
    if hr < 0 || host.is_null() {
        eprintln!("D3D12-FENCE host create failed hr={:#x}", hr as u32);
        return if hr < 0 { hr } else { E_FAIL };
    }
    let fence = Box::new(FenceObject {
        vtable: fence_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        value: AtomicU64::new(initial),
        flags,
        _pad: 0,
        initial,
        host,
        device: this,
    });
    let pointer = Box::into_raw(fence);
    fence_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(pointer as usize);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!("D3D12-FENCE created host={host:p} initial={initial} flags={flags:#x}");
    S_OK
}

// ---- the console command allocator ----------------------------------------

/// The console allocator object: table, bits, references, then the console list
/// kind at `+0x10` (the title reads it there) and the host type next to it.
#[repr(C)]
struct AllocatorObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    kind: u32,
    host_kind: u32,
    host: *mut c_void,
    device: *mut DeviceObject,
}

const _: () = assert!(std::mem::offset_of!(AllocatorObject, kind) == 0x10);
const _: () = assert!(std::mem::offset_of!(AllocatorObject, host_kind) == 0x14);

struct AllocatorVTable([usize; 24]);
// SAFETY: function addresses only.
unsafe impl Sync for AllocatorVTable {}

static ALLOCATOR_VTABLE: OnceLock<AllocatorVTable> = OnceLock::new();
static ALLOCATOR_MAPPINGS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
static ALLOCATOR_OBJECTS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

fn allocator_registry() -> &'static Mutex<HashSet<usize>> {
    ALLOCATOR_OBJECTS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The console kind, host kind and host allocator of one of our allocator
/// wrappers, or `None` for a pointer that is not ours.
fn allocator_info(pointer: *mut c_void) -> Option<(u32, u32, *mut c_void)> {
    if pointer.is_null()
        || !allocator_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&(pointer as usize))
    {
        return None;
    }
    // SAFETY: the registry says this is one of our allocator objects.
    let allocator = unsafe { &*(pointer as *mut AllocatorObject) };
    Some((allocator.kind, allocator.host_kind, allocator.host))
}

type HostCreateCommandAllocator =
    unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;
type HostAllocatorReset = unsafe extern "system" fn(*mut c_void) -> i32;
type HostDeviceRemovedReason = unsafe extern "system" fn(*mut c_void) -> i32;

fn log_allocator_mapping(kind: u32, host: u32) {
    let first = ALLOCATOR_MAPPINGS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(kind);
    if !first {
        return;
    }
    eprintln!(
        "D3D12-ALLOCATOR map console kind={kind} ({}) -> host type={host} ({})",
        queue_kind_name(kind),
        queue_kind_name(host)
    );
}

extern "system" fn allocator_query(
    _this: *mut AllocatorObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("Allocator.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn allocator_add_ref(this: *mut AllocatorObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn allocator_release(this: *mut AllocatorObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        allocator_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(this as usize));
        // SAFETY: the last reference releases the host allocator and the wrapper.
        let host = unsafe { (*this).host };
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn allocator_parent_device(this: *mut AllocatorObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

extern "system" fn allocator_reset(this: *mut AllocatorObject) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Allocator.Reset");
        return E_NOTIMPL;
    }
    let reset = unsafe { host_method::<HostAllocatorReset>(host, pc::allocator::RESET) };
    // SAFETY: a host allocator and no arguments.
    let hr = unsafe { reset(host) };
    if hr < 0 {
        // SAFETY: checked non-null.
        let kind = unsafe { (*this).kind };
        eprintln!("D3D12-ALLOCATOR reset failed kind={kind} hr={hr:#x}");
    }
    hr
}

/// The console's extra allocation-callback method is not a host D3D12 method.
/// Name it rather than inventing a callback.
extern "system" fn allocator_allocation_callback(
    _this: *mut AllocatorObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Allocator.AllocationCallback");
    E_NOTIMPL as u32 as u64
}

extern "system" fn allocator_missing_unknown(
    _this: *mut AllocatorObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Allocator.Unknown");
    E_NOTIMPL as u32 as u64
}

fn allocator_vtable() -> &'static AllocatorVTable {
    ALLOCATOR_VTABLE.get_or_init(|| {
        let mut table = [allocator_missing_unknown as *const () as usize; 24];
        table[0] = allocator_query as *const () as usize;
        table[1] = allocator_add_ref as *const () as usize;
        table[2] = allocator_release as *const () as usize;
        table[7] = allocator_parent_device as *const () as usize;
        table[8] = allocator_reset as *const () as usize;
        table[9] = allocator_allocation_callback as *const () as usize;
        AllocatorVTable(table)
    })
}

extern "system" fn create_command_allocator(
    this: *mut DeviceObject,
    kind: u32,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    let Some(host_type) = host_queue_type(kind) else {
        eprintln!("D3D12-ALLOCATOR unsupported console kind={kind} source=CreateCommandAllocator");
        return E_INVALIDARG;
    };
    log_allocator_mapping(kind, host_type);
    let caller = crate::thunks::caller();
    let from = crate::boot::describe(caller);
    let thread = std::thread::current().id();
    eprintln!(
        "D3D12-ALLOCATOR request kind={kind} ({}) source=CreateCommandAllocator from={from} thread={thread:?}",
        queue_kind_name(kind)
    );
    if device.host.is_null() {
        note_missing("Device.CreateCommandAllocator");
        return E_NOTIMPL;
    }
    let create = unsafe {
        host_method::<HostCreateCommandAllocator>(device.host, pc::device::CREATE_COMMAND_ALLOCATOR)
    };
    let mut host: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device and its own allocator interface.
    let hr = unsafe {
        create(
            device.host,
            host_type,
            &IID_ID3D12_COMMAND_ALLOCATOR,
            &mut host,
        )
    };
    if hr < 0 || host.is_null() {
        let reason = if device.host.is_null() {
            E_FAIL
        } else {
            let removed = unsafe {
                host_method::<HostDeviceRemovedReason>(
                    device.host,
                    pc::device::GET_DEVICE_REMOVED_REASON,
                )
            };
            // SAFETY: the host device and its own removed-reason method.
            unsafe { removed(device.host) }
        };
        eprintln!(
            "D3D12-ALLOCATOR host create failed kind={kind} hr={:#x} reason={:#x} from={from} thread={thread:?}",
            hr as u32, reason as u32
        );
        record_call(
            "Device.CreateCommandAllocator",
            hr as i64,
            format!("kind={kind} from={from} reason={:#x}", reason as u32),
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let allocator = Box::new(AllocatorObject {
        vtable: allocator_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        kind,
        host_kind: host_type,
        host,
        device: this,
    });
    let pointer = Box::into_raw(allocator);
    allocator_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(pointer as usize);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!(
        "D3D12-ALLOCATOR created host={host:p} kind={kind} ({}) host_type={host_type} ({})",
        queue_kind_name(kind),
        queue_kind_name(host_type)
    );
    S_OK
}

/// The console and PC descriptors have the same shape, but type 0x69 is
/// console-only. Reference translator `signature.rs:22-29`; `d3d12.h:8144-8171`.
///
/// Both are `0x18` bytes on x64: stride `+0x00`, count `+0x04`, argument
/// pointer `+0x08`, node mask `+0x10`, then 4 bytes of tail padding. The host
/// reads the node mask at `+0x10` too; it is not an extra console field.
#[repr(C)]
#[derive(Clone, Copy)]
struct CommandSignatureDesc {
    byte_stride: u32,
    count: u32,
    arguments: *const [u32; 4],
    node_mask: u32,
}

const _: () = {
    assert!(std::mem::size_of::<CommandSignatureDesc>() == 0x18);
    assert!(std::mem::offset_of!(CommandSignatureDesc, arguments) == 0x08);
    assert!(std::mem::offset_of!(CommandSignatureDesc, node_mask) == 0x10);
};

struct HostCommandSignature {
    byte_stride: u32,
    node_mask: u32,
    console_kind: u32,
    argument: [u32; 4],
}

/// Read the console descriptor and translate the five root-free, single-argument
/// shapes used by the initializer. Does not access the host device.
///
/// SAFETY: Non-null inputs must point to readable ABI fields. The decoder only
/// reads the selected type word, not the possibly uninitialized argument union.
unsafe fn decode_command_signature(
    desc: *const CommandSignatureDesc,
) -> Result<HostCommandSignature, String> {
    if desc.is_null() {
        return Err("null description".into());
    }
    // SAFETY: checked non-null; the caller supplies the descriptor.
    let desc = unsafe { desc.read_unaligned() };
    if desc.count != 1 {
        return Err(format!("argument count={} (expected 1)", desc.count));
    }
    if desc.arguments.is_null() {
        return Err("null argument description".into());
    }
    // SAFETY: checked non-null, and the caller supplies one argument.
    let console_kind = unsafe { desc.arguments.cast::<u32>().read_unaligned() };
    // Reference translator `list.rs:2143-2149,2168-2180`, `indirect.rs:424-431`; PC
    // `d3d12.h:8131-8143`. The observed single-pass dispatch uses plain group
    // counts and no flags; keep its record layout and translate just the type.
    let (host_kind, expected_stride) = match console_kind {
        0 => (0, 16),        // DRAW
        1 => (1, 20),        // DRAW_INDEXED
        2 | 0x69 => (2, 12), // DISPATCH, including console single-pass
        0xa => (0xa, 12),    // DISPATCH_MESH
        _ => return Err(format!("unsupported argument type={console_kind:#x}")),
    };
    if desc.byte_stride != expected_stride {
        return Err(format!(
            "argument type={console_kind:#x} stride={} (expected {expected_stride})",
            desc.byte_stride
        ));
    }
    Ok(HostCommandSignature {
        byte_stride: desc.byte_stride,
        node_mask: desc.node_mask,
        console_kind,
        argument: [host_kind, 0, 0, 0],
    })
}

/// Console device slot 41 (`+0x148`); same position as the PC method.
const CREATE_COMMAND_SIGNATURE_SLOT: usize = 41;
const CREATE_COMMAND_SIGNATURE_LABEL: &str = "Device.CreateCommandSignature";

type HostCreateCommandSignature = extern "system" fn(
    *mut c_void,
    *const c_void,
    *mut c_void,
    *const Guid,
    *mut *mut c_void,
) -> i32;

fn refuse_command_signature(reason: impl Into<String>, hr: i32) -> i32 {
    let reason = reason.into();
    eprintln!(
        "D3D12-COMMAND-SIGNATURE REFUSED {CREATE_COMMAND_SIGNATURE_LABEL} slot=41 {reason} -> {:#010x}",
        hr as u32
    );
    record_call(CREATE_COMMAND_SIGNATURE_LABEL, hr as i64, reason);
    hr
}

extern "system" fn create_command_signature(
    this: *mut DeviceObject,
    desc: *const c_void,
    root: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return refuse_command_signature("null output", E_INVALIDARG);
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() || iid.is_null() {
        return refuse_command_signature("null device or IID", E_INVALIDARG);
    }
    // SAFETY: the title supplies the ABI descriptor and its referenced argument.
    let signature = match unsafe { decode_command_signature(desc.cast()) } {
        Ok(signature) => signature,
        Err(reason) => return refuse_command_signature(reason, E_INVALIDARG),
    };
    if !root.is_null() {
        return refuse_command_signature("root signatures are not supported", E_INVALIDARG);
    }
    // SAFETY: checked non-null; the title supplies the IID and live device.
    let (iid, device) = unsafe { (iid.read_unaligned(), &*this) };
    if iid != IID_ID3D12_COMMAND_SIGNATURE {
        return refuse_command_signature("unsupported interface", E_NOINTERFACE);
    }
    if device.host.is_null() {
        note_missing(CREATE_COMMAND_SIGNATURE_LABEL);
        return E_NOTIMPL;
    }
    let host_desc = CommandSignatureDesc {
        byte_stride: signature.byte_stride,
        count: 1,
        arguments: &signature.argument,
        node_mask: signature.node_mask,
    };
    // ID3D12DeviceVtbl in d3d12.h: after SetStablePowerState, before GetResourceTiling.
    // SAFETY: the device is a live host ID3D12Device with this method at slot 41.
    let create = unsafe {
        host_method::<HostCreateCommandSignature>(device.host, pc::device::CREATE_COMMAND_SIGNATURE)
    };
    let mut host = std::ptr::null_mut();
    let hr = create(
        device.host,
        std::ptr::from_ref(&host_desc).cast(),
        root,
        &iid,
        &mut host,
    );
    let detail = format!(
        "console_type={:#x} host_type={:#x} stride={} node_mask={:#x}",
        signature.console_kind, signature.argument[0], signature.byte_stride, signature.node_mask,
    );
    if hr < 0 || host.is_null() {
        return refuse_command_signature(detail, if hr < 0 { hr } else { E_FAIL });
    }
    // ID3D12CommandSignature adds no methods to ID3D12Pageable. The translated
    // record uses the same stride and payload, so host ExecuteIndirect can use
    // this interface directly once that command is implemented.
    // SAFETY: checked non-null; transfer the host's returned COM reference.
    unsafe { out.write(host) };
    let status = if hr == S_OK { " S_OK" } else { "" };
    eprintln!(
        "D3D12-COMMAND-SIGNATURE slot=41 {detail} -> {:#010x}{status}",
        hr as u32
    );
    record_call(CREATE_COMMAND_SIGNATURE_LABEL, hr as i64, detail);
    hr
}

/// The shared queue construction: both device entry points produce the same
/// console-headed object around a real host queue. The host gets the mapped
/// `D3D12_COMMAND_QUEUE_DESC`; the console IID is not forwarded.
fn create_queue_object(
    this: *mut DeviceObject,
    host_desc: &CommandQueueDesc,
    console: Option<CommandQueueDescX>,
    missing_label: &'static str,
    source: &'static str,
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing(missing_label);
        return E_NOTIMPL;
    }
    let create = unsafe {
        host_method::<HostCreateCommandQueue>(device.host, pc::device::CREATE_COMMAND_QUEUE)
    };
    let mut host_queue: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device and a host descriptor; the console IID is not
    // passed to the host because the host creates its own interface.
    let hr = unsafe {
        create(
            device.host,
            host_desc,
            &IID_ID3D12_COMMAND_QUEUE,
            &mut host_queue,
        )
    };
    if hr < 0 || host_queue.is_null() {
        eprintln!(
            "D3D12-QUEUE host create failed source={source} hr={:#x}",
            hr as u32
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let queue = Box::new(QueueObject {
        vtable: queue_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        kind: host_desc.kind,
        _pad: 0,
        desc: *host_desc,
        console: console.unwrap_or(CommandQueueDescX {
            kind: host_desc.kind,
            flags: host_desc.flags,
            engine_or_pipe: 0,
            queue: 0,
        }),
        is_x: console.is_some() as u32,
        _console_pad: 0,
        host: host_queue,
        device: this,
    });
    let pointer = Box::into_raw(queue);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    if let Some(console) = console {
        eprintln!(
            "D3D12-QUEUEX out={pointer:p} kind={} ({}) flags={:#x} engine={} queue={} host={host_queue:p}",
            console.kind,
            queue_kind_name(console.kind),
            console.flags,
            console.engine_or_pipe,
            console.queue
        );
    }
    eprintln!(
        "D3D12-QUEUE created source={source} host={host_queue:p} kind={} ({}) priority={} flags={:#x} node_mask={}",
        host_desc.kind,
        queue_kind_name(host_desc.kind),
        host_desc.priority,
        host_desc.flags,
        host_desc.node_mask
    );
    S_OK
}

extern "system" fn create_command_queue(
    this: *mut DeviceObject,
    desc: *const CommandQueueDesc,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    let Some(host_type) = host_queue_type(requested.kind) else {
        eprintln!(
            "D3D12-QUEUE unsupported console kind={} source=CreateCommandQueue",
            requested.kind
        );
        return E_INVALIDARG;
    };
    log_queue_mapping(
        "CreateCommandQueue",
        requested.kind,
        None,
        None,
        requested.priority,
        requested.flags,
        host_type,
    );
    let host_desc = CommandQueueDesc {
        kind: host_type,
        priority: requested.priority,
        flags: requested.flags,
        node_mask: requested.node_mask,
    };
    create_queue_object(
        this,
        &host_desc,
        None,
        "Device.CreateCommandQueue",
        "CreateCommandQueue",
        out,
    )
}

extern "system" fn create_command_queue_x(
    this: *mut DeviceObject,
    desc: *const CommandQueueDescX,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    let Some(host_type) = host_queue_type(requested.kind) else {
        eprintln!(
            "D3D12-QUEUE unsupported console kind={} engine={} queue={} source=CreateCommandQueueX",
            requested.kind, requested.engine_or_pipe, requested.queue
        );
        return E_INVALIDARG;
    };
    log_queue_mapping(
        "CreateCommandQueueX",
        requested.kind,
        Some(requested.engine_or_pipe),
        Some(requested.queue),
        0,
        requested.flags,
        host_type,
    );
    // The host has no engine/pipe or queue index; the list kind is the mapping.
    // The console description is kept on the object at slot 26.
    let host_desc = CommandQueueDesc {
        kind: host_type,
        priority: 0,
        flags: requested.flags,
        node_mask: 1,
    };
    let hr = create_queue_object(
        this,
        &host_desc,
        Some(requested),
        "Device.CreateCommandQueueX",
        "CreateCommandQueueX",
        out,
    );
    let handle = if out.is_null() {
        0
    } else {
        // SAFETY: create_queue_object wrote the out pointer.
        unsafe { *out as usize }
    };
    record_call(
        "Device.CreateCommandQueueX",
        hr as i64,
        format!(
            "engine={} queue={} out={handle:#x} kind={}",
            requested.engine_or_pipe, requested.queue, requested.kind
        ),
    );
    hr
}

// ---- the console command list ---------------------------------------------

/// The console `CreateCommandListX` description: list kind, flags, node count
/// and the console barrier-batch size. Only the kind maps to the host call; the
/// others are decoded and logged.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommandListDesc {
    kind: u32,
    flags: u32,
    nodes: u32,
    barrier_batch: u32,
}

const _: () = assert!(std::mem::size_of::<CommandListDesc>() == 16);

/// The console list prefix. The title's inline writers check the put pointer and
/// limits at `+0x18..+0x40`; all zero sends every command through the table.
/// The console layout runs to `+0x560`; `newer` keeps our fields clear of the
/// title's writes at `+0x544..+0x564`.
#[repr(C)]
struct ListObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    kind: u32,
    flags: u32,
    put: [u64; 5],
    reserved: [u32; 64],
    graphics_root_headers: [u32; 128],
    compute_root_headers: [u32; 128],
    pipeline_shadow: [u32; 8],
    newer: [u32; 256],
    desc: CommandListDesc,
    host: *mut c_void,
    device: *mut DeviceObject,
    allocator: *mut c_void,
    allocator_kind: u32,
    _pad: u32,
    calls: AtomicU64,
}

const _: () = assert!(std::mem::offset_of!(ListObject, kind) == 0x10);
const _: () = assert!(std::mem::offset_of!(ListObject, put) == 0x18);
const _: () = assert!(std::mem::offset_of!(ListObject, desc) == 0x960);
const _: () = assert!(std::mem::offset_of!(ListObject, calls) == 0x990);

struct ListVTable([usize; 160]);
// SAFETY: function addresses only.
unsafe impl Sync for ListVTable {}

static LIST_VTABLE: OnceLock<ListVTable> = OnceLock::new();
static LIST_FLAGS_LOGGED: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();

static LIST_COUNT: AtomicU64 = AtomicU64::new(0);
static LIST_CALL_TOTAL: AtomicU64 = AtomicU64::new(0);
static DRAW_CALLS: AtomicU64 = AtomicU64::new(0);
static DISPATCH_CALLS: AtomicU64 = AtomicU64::new(0);
static COPY_CALLS: AtomicU64 = AtomicU64::new(0);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static FIRST_LIST: AtomicUsize = AtomicUsize::new(0);

type HostCreateCommandList = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    *mut c_void,
    *mut c_void,
    *const Guid,
    *mut *mut c_void,
) -> i32;
type HostListClose = unsafe extern "system" fn(*mut c_void) -> i32;
type HostListReset = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

fn describe_caller() -> String {
    crate::boot::describe(crate::thunks::caller())
}

/// The stream counts the "no per-draw rebuild" design rests on: calls per list,
/// lists and frames, draws, dispatches and copies. A frame marker does not exist
/// until `PresentX` is implemented, so `frames` stays 0 and `lists_per_frame` is
/// reported as unavailable rather than divided by zero.
fn log_stream_totals(context: &str) {
    let lists = LIST_COUNT.load(Ordering::Relaxed);
    let calls = LIST_CALL_TOTAL.load(Ordering::Relaxed);
    let draws = DRAW_CALLS.load(Ordering::Relaxed);
    let dispatches = DISPATCH_CALLS.load(Ordering::Relaxed);
    let copies = COPY_CALLS.load(Ordering::Relaxed);
    let frames = FRAMES.load(Ordering::Relaxed);
    let per_frame = if frames == 0 {
        "n/a (no frame marker yet)".to_string()
    } else {
        format!("{:.2}", lists as f64 / frames as f64)
    };
    eprintln!(
        "D3D12-STREAM {context}: lists={lists} lists_per_frame={per_frame} frames={frames} calls={calls} draws={draws} dispatches={dispatches} copies={copies}"
    );
}

/// Decode the console list flags instead of forwarding them: the host
/// `CreateCommandList` has no flags argument. The recovered console enum is
/// `NONE = 0`, `ENABLE_IB_CHAINING = 1`; other bits are console-only recording
/// hints and are recorded as unrecovered, not passed anywhere.
fn console_list_flags_note(flags: u32) -> String {
    match flags {
        0 => "flags=0x0 (D3D12CONS_COMMAND_LIST_FLAG_NONE)".to_string(),
        1 => "flags=0x1 (D3D12CONS_COMMAND_LIST_FLAG_ENABLE_IB_CHAINING)".to_string(),
        other => {
            let chaining = if other & 0x1 != 0 { "set" } else { "clear" };
            format!(
                "flags=0x{other:x}: known bit 0x1 (ENABLE_IB_CHAINING) is {chaining}; the other set bits are unrecovered console-only recording hints, not passed to host CreateCommandList"
            )
        }
    }
}

fn log_list_flags_once(flags: u32) {
    let first = LIST_FLAGS_LOGGED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(flags);
    if first {
        eprintln!("D3D12-LIST {}", console_list_flags_note(flags));
    }
}

fn list_call(this: *mut ListObject, name: &'static str) {
    if this.is_null() {
        return;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let calls = unsafe { (*this).calls.fetch_add(1, Ordering::Relaxed) } + 1;
    LIST_CALL_TOTAL.fetch_add(1, Ordering::Relaxed);
    if FIRST_LIST.load(Ordering::Relaxed) == this as usize && calls <= 20 {
        let from = describe_caller();
        eprintln!("D3D12-LIST first-list call {calls} {name} from {from}");
    }
}

extern "system" fn list_query(
    _this: *mut ListObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("List.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn list_add_ref(this: *mut ListObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn list_release(this: *mut ListObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        // SAFETY: the last reference releases the host list and the wrapper.
        let host = unsafe { (*this).host };
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn list_parent_device(this: *mut ListObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

extern "system" fn list_get_type(this: *mut ListObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    unsafe { (*this).kind }
}

extern "system" fn list_close(this: *mut ListObject) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    list_call(this, "Close");
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("List.Close");
        return E_NOTIMPL;
    }
    let close = unsafe { host_method::<HostListClose>(host, pc::list::CLOSE) };
    // SAFETY: a host command list.
    let hr = unsafe { close(host) };
    // SAFETY: checked non-null.
    let kind = unsafe { (*this).kind };
    eprintln!(
        "D3D12-LIST close kind={kind} ({}) hr={hr:#x}",
        queue_kind_name(kind)
    );
    log_stream_totals("after close");
    hr
}

/// The console reset at slot 139 (and the older slot 10). The list kind and the
/// allocator kind must agree before the host sees the call: a COMPUTE list
/// reset against a DIRECT allocator is a pairing error that would otherwise
/// surface as a host failure or a hang much later.
extern "system" fn list_reset(
    this: *mut ListObject,
    allocator: *mut c_void,
    pipeline: *mut c_void,
) -> i32 {
    if this.is_null() || allocator.is_null() {
        return E_INVALIDARG;
    }
    list_call(this, "Reset");
    let Some((allocator_kind, _, host_allocator)) = allocator_info(allocator) else {
        let from = describe_caller();
        eprintln!("D3D12-LIST reset allocator is not a real allocator from {from} -> E_INVALIDARG");
        return E_INVALIDARG;
    };
    // SAFETY: checked non-null.
    let list_kind = unsafe { (*this).kind };
    if list_kind != allocator_kind {
        let from = describe_caller();
        eprintln!(
            "D3D12-LIST kind mismatch list={list_kind} ({}) allocator={allocator_kind} ({}) from {from} -> E_INVALIDARG",
            queue_kind_name(list_kind),
            queue_kind_name(allocator_kind)
        );
        tracing::error!(
            list_kind,
            allocator_kind,
            from = %from,
            "D3D12-LIST kind mismatch"
        );
        return E_INVALIDARG;
    }
    if !pipeline.is_null() {
        note_missing("List.Reset initial pipeline");
        return E_NOTIMPL;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("List.Reset");
        return E_NOTIMPL;
    }
    let reset = unsafe { host_method::<HostListReset>(host, pc::list::RESET) };
    // SAFETY: a host command list, the host allocator and a null pipeline.
    let hr = unsafe { reset(host, host_allocator, std::ptr::null_mut()) };
    if hr < 0 {
        eprintln!("D3D12-LIST reset failed kind={list_kind} hr={hr:#x}");
    } else {
        // SAFETY: checked non-null; keep the allocator the list now uses.
        unsafe {
            (*this).allocator = allocator;
            (*this).allocator_kind = allocator_kind;
        }
    }
    hr
}

extern "system" fn list_draw(
    this: *mut ListObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "DrawInstanced");
    DRAW_CALLS.fetch_add(1, Ordering::Relaxed);
    note_missing("List.DrawInstanced");
    E_NOTIMPL as u32 as u64
}

extern "system" fn list_draw_indexed(
    this: *mut ListObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "DrawIndexedInstanced");
    DRAW_CALLS.fetch_add(1, Ordering::Relaxed);
    note_missing("List.DrawIndexedInstanced");
    E_NOTIMPL as u32 as u64
}

extern "system" fn list_dispatch(
    this: *mut ListObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "Dispatch");
    DISPATCH_CALLS.fetch_add(1, Ordering::Relaxed);
    note_missing("List.Dispatch");
    E_NOTIMPL as u32 as u64
}

extern "system" fn list_copy(
    this: *mut ListObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "Copy");
    COPY_CALLS.fetch_add(1, Ordering::Relaxed);
    note_missing("List.Copy");
    E_NOTIMPL as u32 as u64
}

macro_rules! missing_list {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            this: *mut ListObject,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> u64 {
            list_call(this, $label);
            note_missing($label);
            E_NOTIMPL as u32 as u64
        }
    };
}

missing_list!(list_resolve, "List.ResolveSubresource");
missing_list!(list_topology, "List.IASetPrimitiveTopology");
missing_list!(list_viewports, "List.RSSetViewports");
missing_list!(list_scissors, "List.RSSetScissorRects");
missing_list!(list_blend, "List.OMSetBlendFactor");
missing_list!(list_stencil, "List.OMSetStencilRef");
missing_list!(list_pipeline, "List.SetPipelineState");
missing_list!(list_barrier, "List.ResourceBarrier");
missing_list!(list_begin_query, "List.BeginQuery");
missing_list!(list_end_query, "List.EndQuery");
missing_list!(list_resolve_query, "List.ResolveQueryData");
missing_list!(list_heaps, "List.SetDescriptorHeaps");
missing_list!(list_compute_root, "List.SetComputeRootSignature");
missing_list!(list_graphics_root, "List.SetGraphicsRootSignature");
missing_list!(list_compute_table, "List.SetComputeRootDescriptorTable");
missing_list!(list_graphics_table, "List.SetGraphicsRootDescriptorTable");
missing_list!(list_compute_constant, "List.SetComputeRoot32BitConstant");
missing_list!(list_graphics_constant, "List.SetGraphicsRoot32BitConstant");
missing_list!(list_compute_constants, "List.SetComputeRoot32BitConstants");
missing_list!(
    list_graphics_constants,
    "List.SetGraphicsRoot32BitConstants"
);
missing_list!(list_barrier_group, "List.BarrierGroup");
missing_list!(list_allocate_upload, "List.AllocateUploadMemory");
missing_list!(list_sync_top, "List.SyncTopOfPipeX");
missing_list!(list_sync_bottom, "List.SyncBottomOfPipeX");

extern "system" fn list_missing_unknown(
    this: *mut ListObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "Unknown");
    note_missing("List.Unknown");
    E_NOTIMPL as u32 as u64
}

fn list_vtable() -> &'static ListVTable {
    LIST_VTABLE.get_or_init(|| {
        let mut table = [list_missing_unknown as *const () as usize; 160];
        table[0] = list_query as *const () as usize;
        table[1] = list_add_ref as *const () as usize;
        table[2] = list_release as *const () as usize;
        table[7] = list_parent_device as *const () as usize;
        table[8] = list_get_type as *const () as usize;
        table[9] = list_close as *const () as usize;
        table[10] = list_reset as *const () as usize;
        table[12] = list_draw as *const () as usize;
        table[13] = list_draw_indexed as *const () as usize;
        table[14] = list_dispatch as *const () as usize;
        table[15] = list_copy as *const () as usize;
        table[16] = list_copy as *const () as usize;
        table[17] = list_copy as *const () as usize;
        table[19] = list_resolve as *const () as usize;
        table[20] = list_topology as *const () as usize;
        table[21] = list_viewports as *const () as usize;
        table[22] = list_scissors as *const () as usize;
        table[23] = list_blend as *const () as usize;
        table[24] = list_stencil as *const () as usize;
        table[25] = list_pipeline as *const () as usize;
        table[26] = list_barrier as *const () as usize;
        table[28] = list_begin_query as *const () as usize;
        table[29] = list_end_query as *const () as usize;
        table[30] = list_resolve_query as *const () as usize;
        table[32] = list_heaps as *const () as usize;
        table[33] = list_compute_root as *const () as usize;
        table[34] = list_graphics_root as *const () as usize;
        table[35] = list_compute_table as *const () as usize;
        table[36] = list_graphics_table as *const () as usize;
        table[37] = list_compute_constant as *const () as usize;
        table[38] = list_graphics_constant as *const () as usize;
        table[39] = list_compute_constants as *const () as usize;
        table[40] = list_graphics_constants as *const () as usize;
        table[139] = list_reset as *const () as usize;
        table[146] = list_barrier_group as *const () as usize;
        table[148] = list_allocate_upload as *const () as usize;
        table[131] = list_sync_top as *const () as usize;
        table[132] = list_sync_bottom as *const () as usize;
        ListVTable(table)
    })
}

extern "system" fn create_command_list_x(
    this: *mut DeviceObject,
    desc: *const CommandListDesc,
    allocator: *mut c_void,
    pipeline: *mut c_void,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || allocator.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    let Some(host_type) = host_queue_type(requested.kind) else {
        eprintln!(
            "D3D12-LIST unsupported console kind={} source=CreateCommandListX",
            requested.kind
        );
        return E_INVALIDARG;
    };
    let Some((allocator_kind, _, host_allocator)) = allocator_info(allocator) else {
        let from = describe_caller();
        eprintln!(
            "D3D12-LIST allocator is not a real allocator (list kind={} ({})) from {from} -> E_INVALIDARG",
            requested.kind,
            queue_kind_name(requested.kind)
        );
        return E_INVALIDARG;
    };
    if requested.kind != allocator_kind {
        let from = describe_caller();
        eprintln!(
            "D3D12-LIST kind mismatch list={} ({}) allocator={allocator_kind} ({}) from {from} -> E_INVALIDARG",
            requested.kind,
            queue_kind_name(requested.kind),
            queue_kind_name(allocator_kind)
        );
        tracing::error!(
            list_kind = requested.kind,
            allocator_kind,
            from = %from,
            "D3D12-LIST kind mismatch"
        );
        return E_INVALIDARG;
    }
    if !pipeline.is_null() {
        note_missing("List.CreateCommandListX initial pipeline");
        return E_NOTIMPL;
    }
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    eprintln!(
        "D3D12-LIST desc kind={} ({}) flags={:#x} nodes={} barrier_batch={} -> host type={} ({}) node_mask=0",
        requested.kind,
        queue_kind_name(requested.kind),
        requested.flags,
        requested.nodes,
        requested.barrier_batch,
        host_type,
        queue_kind_name(host_type)
    );
    log_list_flags_once(requested.flags);
    if requested.barrier_batch != 0 {
        eprintln!(
            "D3D12-LIST barrier batching requested ({}) ; the host has no equivalent and barriers are emitted at their calls until the policy is measured",
            requested.barrier_batch
        );
    }
    if device.host.is_null() {
        note_missing("Device.CreateCommandListX");
        return E_NOTIMPL;
    }
    let create = unsafe {
        host_method::<HostCreateCommandList>(device.host, pc::device::CREATE_COMMAND_LIST)
    };
    let mut host: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device, the host allocator, a null initial pipeline and
    // the host graphics-list interface. The console IID is not forwarded.
    let hr = unsafe {
        create(
            device.host,
            0,
            host_type,
            host_allocator,
            std::ptr::null_mut(),
            &IID_ID3D12_GRAPHICS_COMMAND_LIST,
            &mut host,
        )
    };
    if hr < 0 || host.is_null() {
        eprintln!(
            "D3D12-LIST host create failed kind={} hr={:#x}",
            requested.kind, hr as u32
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let list = Box::new(ListObject {
        vtable: list_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        kind: requested.kind,
        flags: requested.flags,
        put: [0; 5],
        reserved: [0; 64],
        graphics_root_headers: [0; 128],
        compute_root_headers: [0; 128],
        pipeline_shadow: [0; 8],
        newer: [0; 256],
        desc: requested,
        host,
        device: this,
        allocator,
        allocator_kind,
        _pad: 0,
        calls: AtomicU64::new(0),
    });
    let pointer = Box::into_raw(list);
    let _ = FIRST_LIST.compare_exchange(0, pointer as usize, Ordering::Relaxed, Ordering::Relaxed);
    LIST_COUNT.fetch_add(1, Ordering::Relaxed);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!(
        "D3D12-LIST created host={host:p} kind={} ({}) allocator_kind={} ({}); put/limits zero, every inline record takes the table",
        requested.kind,
        queue_kind_name(requested.kind),
        allocator_kind,
        queue_kind_name(allocator_kind)
    );
    log_stream_totals("after create");
    S_OK
}

// ---- descriptor heaps -----------------------------------------------------

/// The console/host `D3D12_DESCRIPTOR_HEAP_DESC` layout: heap type, descriptor
/// count, flags and node mask. The shader-visible bit is the one host
/// consequence; the console description is kept whole on the object.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DescriptorHeapDesc {
    kind: u32,
    count: u32,
    flags: u32,
    nodes: u32,
}

const _: () = assert!(std::mem::size_of::<DescriptorHeapDesc>() == 16);

/// The console extension after the 16-byte heap description: where the title
/// put the heap in its own 32-bit graphics memory. The CPU handle must be this
/// address, not a host pointer.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct DescriptorHeapPlacement {
    address: u64,
    size: u64,
}

const _: () = assert!(std::mem::size_of::<DescriptorHeapPlacement>() == 16);

const DESCRIPTOR_HEAP_SHADER_VISIBLE: u32 = 0x1;

/// The console heap object: header, the console description at `+0x10`, and
/// the first descriptor at `+0x20` (the CPU handle the host returned). The
/// CPU and GPU starts are read from the host heap by the methods; they are not
/// assumed equal.
#[repr(C)]
struct DescriptorHeapObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    desc: DescriptorHeapDesc,
    start: u64,
    host: *mut c_void,
    device: *mut DeviceObject,
    host_count: u32,
    host_start: u64,
    stride: u32,
}

/// Where a view creation's CPU handle belongs. A placed heap has a console
/// shadow start and a distinct host start; an unplaced heap has the same value
/// for both. The registry lets a view call translate the title's handle to the
/// host heap and copy the real descriptor back to the shadow.
#[derive(Clone, Copy)]
struct HeapRecord {
    start: u64,
    host_start: u64,
    host_count: u32,
    /// Slots the title's CPU shadow actually owns. A placed heap is usually
    /// smaller than the logical console heap; a handle past this is
    /// `DESC-SHADOW-BOUNDS`, not another allocation.
    shadow_count: u32,
    /// Slots in the console's logical heap (the placement.size range).
    logical_count: u32,
    stride: u32,
}

static HEAP_REGISTRY: OnceLock<Mutex<Vec<HeapRecord>>> = OnceLock::new();

fn heap_registry() -> &'static Mutex<Vec<HeapRecord>> {
    HEAP_REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_heap(record: HeapRecord) {
    heap_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(record);
}

fn unregister_heap(start: u64, host_start: u64) {
    heap_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|record| record.start != start || record.host_start != host_start);
}

fn heap_for_handle(handle: u64) -> Option<HeapRecord> {
    let registry = heap_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    registry.iter().copied().find(|record| {
        let len = u64::from(record.logical_count) * u64::from(record.stride);
        handle >= record.start && handle < record.start.saturating_add(len)
    })
}

const _: () = assert!(std::mem::offset_of!(DescriptorHeapObject, desc) == 0x10);
const _: () = assert!(std::mem::offset_of!(DescriptorHeapObject, start) == 0x20);

struct DescriptorHeapVTable([usize; 24]);
// SAFETY: function addresses only.
unsafe impl Sync for DescriptorHeapVTable {}

static DESCRIPTOR_HEAP_VTABLE: OnceLock<DescriptorHeapVTable> = OnceLock::new();
static DESCRIPTOR_HEAPS: AtomicU64 = AtomicU64::new(0);
static DESCRIPTOR_HEAP_CAPPED: AtomicU64 = AtomicU64::new(0);
static DESCRIPTOR_CPU_HANDLES: AtomicU64 = AtomicU64::new(0);
static DESCRIPTOR_GPU_HANDLES: AtomicU64 = AtomicU64::new(0);
static DESCRIPTOR_INCREMENT_LOGGED: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();

type HostCreateDescriptorHeap = unsafe extern "system" fn(
    *mut c_void,
    *const DescriptorHeapDesc,
    *const Guid,
    *mut *mut c_void,
) -> i32;
type HostDescriptorIncrement = unsafe extern "system" fn(*mut c_void, u32) -> u32;
type HostHeapHandle = unsafe extern "system" fn(*mut c_void, *mut u64);

fn descriptor_kind_name(kind: u32) -> &'static str {
    match kind {
        0 => "CBV_SRV_UAV",
        1 => "SAMPLER",
        2 => "RTV",
        3 => "DSV",
        _ => "UNKNOWN",
    }
}

extern "system" fn heap_query(
    _this: *mut DescriptorHeapObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("DescriptorHeap.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn heap_add_ref(this: *mut DescriptorHeapObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn heap_release(this: *mut DescriptorHeapObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        // SAFETY: the last reference releases the host heap and the wrapper.
        let host = unsafe { (*this).host };
        unregister_heap(unsafe { (*this).start }, unsafe { (*this).host_start });
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn heap_parent_device(this: *mut DescriptorHeapObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

extern "system" fn heap_desc(this: *mut DescriptorHeapObject, out: *mut DescriptorHeapDesc) {
    if this.is_null() || out.is_null() {
        return;
    }
    // SAFETY: checked non-null; the console description is copied out.
    unsafe { out.write((*this).desc) };
}

extern "system" fn heap_cpu_start(this: *mut DescriptorHeapObject) -> u64 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let (desc, start, host_count) = unsafe { ((*this).desc, (*this).start, (*this).host_count) };
    if start == 0 {
        note_missing("DescriptorHeap.GetCPUDescriptorHandleForHeapStart");
        return 0;
    }
    let n = DESCRIPTOR_CPU_HANDLES.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 5 {
        eprintln!(
            "D3D12-DESC cpu_handle n={n} kind={} ({}) count={} host_count={host_count} handle={start:#x} (console placement VA, or the host handle when not placed)",
            desc.kind,
            descriptor_kind_name(desc.kind),
            desc.count
        );
    }
    start
}

extern "system" fn heap_gpu_start(this: *mut DescriptorHeapObject) -> u64 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("DescriptorHeap.GetGPUDescriptorHandleForHeapStart");
        return 0;
    }
    let get = unsafe {
        host_method::<HostHeapHandle>(host, pc::heap::GET_GPU_DESCRIPTOR_HANDLE_FOR_HEAP_START)
    };
    // SAFETY: a host descriptor heap; the 8-byte handle comes back through the
    // hidden result pointer (the host thunk is `(this, out)`).
    let mut handle = 0u64;
    unsafe { get(host, &mut handle) };
    let n = DESCRIPTOR_GPU_HANDLES.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 5 {
        // SAFETY: checked non-null.
        let desc = unsafe { (*this).desc };
        eprintln!(
            "D3D12-DESC gpu_handle n={n} kind={} ({}) count={} host_count={} handle={handle:#x} (host GPU handle; the CPU handle may differ)",
            desc.kind,
            descriptor_kind_name(desc.kind),
            desc.count,
            unsafe { (*this).host_count }
        );
    }
    handle
}

extern "system" fn heap_missing_unknown(
    _this: *mut DescriptorHeapObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("DescriptorHeap.Unknown");
    E_NOTIMPL as u32 as u64
}

fn heap_vtable() -> &'static DescriptorHeapVTable {
    DESCRIPTOR_HEAP_VTABLE.get_or_init(|| {
        let mut table = [heap_missing_unknown as *const () as usize; 24];
        table[0] = heap_query as *const () as usize;
        table[1] = heap_add_ref as *const () as usize;
        table[2] = heap_release as *const () as usize;
        table[7] = heap_parent_device as *const () as usize;
        table[8] = heap_desc as *const () as usize;
        table[9] = heap_cpu_start as *const () as usize;
        table[10] = heap_gpu_start as *const () as usize;
        DescriptorHeapVTable(table)
    })
}

/// Device method `GetDescriptorHandleIncrementSize`: a query, answered with the
/// host's own number. The title multiplies it into its descriptor layout, so a
/// console number substituted here would show up later as a wrong stride.
extern "system" fn get_descriptor_handle_increment_size(this: *mut DeviceObject, kind: u32) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.GetDescriptorHandleIncrementSize");
        return 0;
    }
    let get = unsafe {
        host_method::<HostDescriptorIncrement>(
            device.host,
            pc::device::GET_DESCRIPTOR_HANDLE_INCREMENT_SIZE,
        )
    };
    // SAFETY: a host device and a host heap type.
    let size = unsafe { get(device.host, kind) };
    let first = DESCRIPTOR_INCREMENT_LOGGED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(kind);
    if first {
        eprintln!(
            "D3D12-DESC increment console kind={kind} ({}) -> host size={size}",
            descriptor_kind_name(kind)
        );
    }
    size
}

/// The host's shader-visible CBV/SRV/UAV heap maximum. The console heap can be
/// larger (1,245,184 in the retail title); cap the host heap and count every
/// touch past the cap. This is a probe, not a silent truncation.
const HOST_VIEW_HEAP_CAP: u32 = 1_000_000;

fn descriptor_host_count(requested: &DescriptorHeapDesc) -> (u32, bool) {
    let shader_visible = requested.flags & DESCRIPTOR_HEAP_SHADER_VISIBLE != 0;
    if requested.kind == 0 && shader_visible && requested.count > HOST_VIEW_HEAP_CAP {
        (HOST_VIEW_HEAP_CAP, true)
    } else {
        (requested.count, false)
    }
}

/// Device method `CreateDescriptorHeap`: a real host heap. The title populates
/// it through the host CPU handle; we copy nothing and rebuild nothing. The
/// console description (kind, count, flags, nodes) is kept on the object, and
/// the shader-visible bit is preserved for the host.
extern "system" fn create_descriptor_heap(
    this: *mut DeviceObject,
    desc: *const DescriptorHeapDesc,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreateDescriptorHeap");
        return E_NOTIMPL;
    }
    let host_flags = requested.flags & DESCRIPTOR_HEAP_SHADER_VISIBLE;
    let dropped_flags = requested.flags & !DESCRIPTOR_HEAP_SHADER_VISIBLE;
    // The host's shader-visible CBV/SRV/UAV heap maximum. The console heap is
    // larger (1,245,184 in the retail title); cap the host heap and count every
    // touch past the cap. This is a probe, not a silent truncation.
    let (host_count, capped) = descriptor_host_count(&requested);
    // The console description is followed by a placement: the title's own
    // 32-bit address for the descriptor memory. The CPU handle must be that
    // address; the host heap is the shader-visible side and is not where the
    // title writes.
    // SAFETY: the title passes the extended console description; the placement
    // is read unaligned because it follows the 16-byte desc on its stack.
    let placement = unsafe {
        desc.add(1)
            .cast::<DescriptorHeapPlacement>()
            .read_unaligned()
    };
    let get_increment = unsafe {
        host_method::<HostDescriptorIncrement>(
            device.host,
            pc::device::GET_DESCRIPTOR_HANDLE_INCREMENT_SIZE,
        )
    };
    // SAFETY: a host device and a host heap type.
    let stride = unsafe { get_increment(device.host, requested.kind) };
    let size = u64::from(stride) * u64::from(requested.count.max(1));
    let placed = placement.address != 0 && placement.size == size;
    eprintln!(
        "D3D12-DESC heap request kind={} ({}) count={} flags={:#x} nodes={} shader_visible={} dropped_flags={dropped_flags:#x}{}",
        requested.kind,
        descriptor_kind_name(requested.kind),
        requested.count,
        requested.flags,
        requested.nodes,
        host_flags & DESCRIPTOR_HEAP_SHADER_VISIBLE != 0,
        if capped {
            format!(
                " DESC-HEAP-CAP host={host_count} tail={}",
                requested.count - host_count
            )
        } else {
            String::new()
        }
    );
    if capped {
        DESCRIPTOR_HEAP_CAPPED.fetch_add(1, Ordering::Relaxed);
        eprintln!(
            "DESC-HEAP-CAP kind=0 requested={} host={host_count} tail={} (host shader-visible maximum; tail touches are counted)",
            requested.count,
            requested.count - host_count
        );
    }
    // SAFETY: checked non-null; the device lives for the call.
    let host_desc = DescriptorHeapDesc {
        kind: requested.kind,
        count: host_count,
        flags: host_flags,
        nodes: requested.nodes,
    };
    let create = unsafe {
        host_method::<HostCreateDescriptorHeap>(device.host, pc::device::CREATE_DESCRIPTOR_HEAP)
    };
    let mut host: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device and its own descriptor-heap interface.
    let hr = unsafe {
        create(
            device.host,
            &host_desc,
            &IID_ID3D12_DESCRIPTOR_HEAP,
            &mut host,
        )
    };
    if hr < 0 || host.is_null() {
        eprintln!(
            "D3D12-DESC heap create failed kind={} count={} hr={:#x}",
            requested.kind, requested.count, hr as u32
        );
        record_call(
            "Device.CreateDescriptorHeap",
            hr as i64,
            format!("kind={} count={}", requested.kind, requested.count),
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let mut shadow = crate::hle::xmem::PlacementShadow::default();
    if placed {
        // The console backs the placement with graphics memory; commit the
        // host reservation before the title writes its first descriptor.
        let page = crate::hle::xmem::query_page(placement.address);
        eprintln!(
            "D3D12-DESC placement page={page:?} address={:#x} size={size}",
            placement.address
        );
        shadow = crate::hle::xmem::commit_range(placement.address, size);
        eprintln!(
            "D3D12-DESC placement commit address={:#x} logical={} backed={}",
            placement.address, shadow.logical, shadow.backed
        );
        if shadow.backed == 0 {
            // The title writes descriptors at this CPU address. Handing it an
            // unbacked placement produces an access violation; fail by name.
            // SAFETY: a host descriptor heap we still own.
            unsafe { host_release(host) };
            eprintln!(
                "DESC-HEAP-BACKING unavailable address={:#x} size={size} reason=console placement is not committed (virtual heap required)",
                placement.address
            );
            return E_NOTIMPL;
        }
        // Count the highest descriptor written into the title's shadow. The
        // watch covers only the backed part; the logical tail is announced to
        // the watch so a crossing write is named `DESC-SHADOW-AV`.
        let watched = crate::hle::resource_watch::watch_descriptors(
            placement.address,
            shadow.backed,
            u64::from(stride),
            shadow.logical,
        );
        eprintln!(
            "DESC-INDEX-MAX watch va={:#x} bytes={} logical={} stride={stride} watched={watched}",
            placement.address, shadow.backed, shadow.logical
        );
    }
    let get_cpu = unsafe {
        host_method::<HostHeapHandle>(host, pc::heap::GET_CPU_DESCRIPTOR_HANDLE_FOR_HEAP_START)
    };
    // SAFETY: a host descriptor heap; the 8-byte handle comes back through the
    // hidden result pointer (the host thunk is `(this, out)`).
    let mut host_start = 0u64;
    unsafe { get_cpu(host, &mut host_start) };
    // A placed heap's CPU handle is the title's own 32-bit address; the host
    // heap stays the shader-visible side. This is the virtual-heap storage
    // split, not a copy at creation.
    let start = if placed {
        placement.address
    } else {
        host_start
    };
    eprintln!(
        "D3D12-DESC placement address={:#x} size={} expected={size} placed={placed} host_start={host_start:#x} start={start:#x}",
        placement.address, placement.size
    );
    let shadow_count = if placed {
        (shadow.backed / u64::from(stride)).min(u64::from(host_count)) as u32
    } else {
        host_count
    };
    register_heap(HeapRecord {
        start,
        host_start,
        host_count,
        shadow_count,
        logical_count: requested.count,
        stride,
    });
    let heap = Box::new(DescriptorHeapObject {
        vtable: heap_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        desc: requested,
        host_count,
        start,
        host_start,
        stride,
        host,
        device: this,
    });
    let pointer = Box::into_raw(heap);
    let total = DESCRIPTOR_HEAPS.fetch_add(1, Ordering::Relaxed) + 1;
    // The tail the console uses past the host cap. The title writes descriptors
    // at `start`; watch the tail so a write above the cap is counted.
    if capped {
        let tail = start + u64::from(host_count) * u64::from(stride);
        let tail_len = u64::from(requested.count - host_count) * u64::from(stride);
        let start_info = query_mbi(start);
        let tail_info = query_mbi(tail);
        eprintln!(
            "D3D12-DESC tail start={start:#x} host_count={host_count} stride={stride} tail={tail:#x} tail_bytes={tail_len} backed={} start_mbi={start_info:?} tail_mbi={tail_info:?}",
            shadow.backed
        );
        let tail_in_shadow = placed && tail < start.saturating_add(shadow.backed);
        if tail_in_shadow {
            let watched = crate::hle::resource_watch::watch_tail(tail, tail_len);
            eprintln!(
                "DESC-HEAP-TAIL watch va={tail:#x} bytes={tail_len} watched={watched} (write pages past the cap are counted)"
            );
        } else {
            eprintln!(
                "DESC-HEAP-TAIL unbacked va={tail:#x} bytes={tail_len} backed={} (the logical tail is not shadow; a crossing write is named DESC-SHADOW-AV)",
                shadow.backed
            );
        }
    }
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!(
        "D3D12-DESC heap created host={host:p} kind={} ({}) count={} host_count={host_count} flags={:#x} nodes={} shader_visible={} start={start:#x} heaps_total={total} capped={} copies=0",
        requested.kind,
        descriptor_kind_name(requested.kind),
        requested.count,
        requested.flags,
        requested.nodes,
        requested.flags & DESCRIPTOR_HEAP_SHADER_VISIBLE != 0,
        capped
    );
    record_call(
        "Device.CreateDescriptorHeap",
        S_OK as i64,
        format!(
            "kind={} count={} start={start:#x} shadow={shadow_count}",
            requested.kind, requested.count
        ),
    );
    S_OK
}

fn query_mbi(address: u64) -> Option<(usize, usize, usize, u32, u32)> {
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out structure and its size.
    let read = unsafe {
        VirtualQuery(
            address as *const c_void,
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    (read != 0).then_some((
        mbi.BaseAddress as usize,
        mbi.AllocationBase as usize,
        mbi.RegionSize,
        mbi.State,
        mbi.Protect,
    ))
}

// ---- the first GPU resource ------------------------------------------------

/// The console `CreatePlacedResourceX` description: the host
/// `D3D12_RESOURCE_DESC` layout plus the console layout word in `layout` and
/// trailing padding, 56 bytes in all.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceDesc {
    dimension: u32,
    _pad0: u32,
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
    _pad1: u32,
}

const _: () = assert!(std::mem::size_of::<ResourceDesc>() == 56);
const _: () = assert!(std::mem::offset_of!(ResourceDesc, alignment) == 8);
const _: () = assert!(std::mem::offset_of!(ResourceDesc, width) == 16);
const _: () = assert!(std::mem::offset_of!(ResourceDesc, height) == 24);
const _: () = assert!(std::mem::offset_of!(ResourceDesc, layout) == 44);
const _: () = assert!(std::mem::offset_of!(ResourceDesc, flags) == 48);

/// `D3D12_RESOURCE_DESC1`: the 56-byte description plus the 12-byte sampler
/// feedback mip region. The console's `create_committed3` description is the
/// 56-byte form in the translator; the mip region is zero for the back buffers
/// this path creates, and the translator does not read it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ResourceDesc1 {
    desc: ResourceDesc,
    mip_region: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<ResourceDesc1>() == 72);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResourceClass {
    /// Constants, vertex/index data, sampled textures: no copy is worth the
    /// PCIe read, so title-memory placement is the candidate.
    ReadOccasionally,
    /// Render targets, depth targets, UAV destinations: the GPU writes every
    /// frame; host-memory placement would turn each write into a stall.
    WriteHeavy,
    /// Nothing in the description says what it is.
    Unclassified,
}

fn resource_class(desc: &ResourceDesc) -> (ResourceClass, &'static str) {
    const WRITE_FLAGS: u32 = 0x1 | 0x2 | 0x4; // render target | depth | UAV
    if desc.flags & WRITE_FLAGS != 0 {
        return (
            ResourceClass::WriteHeavy,
            "flags request render-target, depth-stencil or unordered-access writes",
        );
    }
    match desc.dimension {
        1 => (
            ResourceClass::ReadOccasionally,
            "buffer with no write flags (constants, vertex/index or sampled data)",
        ),
        2..=4 => (
            ResourceClass::ReadOccasionally,
            "texture with no write flags (sampled or copy source)",
        ),
        _ => (
            ResourceClass::Unclassified,
            "dimension is neither a buffer nor a texture",
        ),
    }
}

fn host_resource_desc(desc: &ResourceDesc) -> ResourceDesc {
    let mut host = *desc;
    // A buffer is ROW_MAJOR; a texture is UNKNOWN. The console layout word is
    // kept in the console description for the title, not passed to the host.
    host.layout = if desc.dimension == 1 { 1 } else { 0 };
    host.flags = desc.flags & 0x1FF;
    host.sample_count = desc.sample_count.max(1);
    if host.sample_count == 1 {
        host.sample_quality = 0;
    }
    host.format = match desc.format {
        118 => 45,
        119 => 46,
        120 => 47,
        other => other,
    };
    host
}

fn legacy_state(layout: u32) -> u32 {
    // 0xffffffff is UNDEFINED; COMMON is the safe legacy state. Other console
    // barrier layouts are logged and also start COMMON for now.
    if layout != 0xffff_ffff {
        eprintln!(
            "D3D12-RESOURCE initial layout 0x{layout:x} is not UNDEFINED; starting COMMON (legacy mapping not implemented)"
        );
    }
    0
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct ResourceAllocationInfo {
    size: u64,
    alignment: u64,
}

/// `D3D12_HEAP_PROPERTIES` for a committed GPU-local default heap.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct HeapProperties {
    heap_type: u32,
    cpu_page_property: u32,
    memory_pool_preference: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
}

const _: () = assert!(std::mem::size_of::<HeapProperties>() == 20);
const D3D12_HEAP_TYPE_DEFAULT: u32 = 1;
const D3D12_HEAP_FLAG_NONE: u32 = 0;

type HostCreateCommittedResource = unsafe extern "system" fn(
    *mut c_void,
    *const HeapProperties,
    u32,
    *const ResourceDesc,
    u32,
    *const c_void,
    *const Guid,
    *mut *mut c_void,
) -> i32;
/// `ID3D12Device10::CreateCommittedResource3` (PC slot 76). The description is
/// the 72-byte `D3D12_RESOURCE_DESC1`, and the method carries the initial
/// barrier layout, the protected session and the castable-format array.
type HostCreateCommittedResource3 = unsafe extern "system" fn(
    *mut c_void,
    *const HeapProperties,
    u32,
    *const ResourceDesc1,
    u32,
    *const c_void,
    *mut c_void,
    u32,
    *const u32,
    *const Guid,
    *mut *mut c_void,
) -> i32;

type HostQueryInterface =
    unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
type HostAllocationInfo = unsafe extern "system" fn(
    *mut c_void,
    *mut ResourceAllocationInfo,
    u32,
    u32,
    *const ResourceDesc,
);
type HostOpenExistingHeap =
    unsafe extern "system" fn(*mut c_void, *const c_void, *const Guid, *mut *mut c_void) -> i32;
type HostOpenExistingHeap1 = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    usize,
    *const Guid,
    *mut *mut c_void,
) -> i32;
type HostCreatePlacedResource = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u64,
    *const ResourceDesc,
    u32,
    *const c_void,
    *const Guid,
    *mut *mut c_void,
) -> i32;
type HostResourceGpuAddress = unsafe extern "system" fn(*mut c_void) -> u64;
type HostResourceMap =
    unsafe extern "system" fn(*mut c_void, u32, *const c_void, *mut *mut c_void) -> i32;
type HostResourceUnmap = unsafe extern "system" fn(*mut c_void, u32, *const c_void);
type HostResourceHeapProperties =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> i32;

/// The console resource object: header, console description at `+0x10`, host
/// resource at `+0x48`, then the title address and the host GPU address.
#[repr(C)]
struct ResourceObject {
    vtable: *const usize,
    bits: u32,
    refs: AtomicU32,
    desc: ResourceDesc,
    host: *mut c_void,
    device: *mut DeviceObject,
    title_address: u64,
    gpu_address: u64,
}

const _: () = assert!(std::mem::offset_of!(ResourceObject, desc) == 0x10);
const _: () = assert!(std::mem::offset_of!(ResourceObject, host) == 0x48);

/// Resources by the title address the title keys them with. A placed view
/// (device slot 70/71) names a description and a title address, not a resource
/// object, so this is how the view finds the host resource already created for
/// that address.
static RESOURCE_REGISTRY: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

fn resource_registry() -> &'static Mutex<Vec<usize>> {
    RESOURCE_REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_resource(pointer: *mut ResourceObject) {
    if pointer.is_null() {
        return;
    }
    resource_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(pointer as usize);
}

fn unregister_resource(pointer: *mut ResourceObject) {
    resource_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|&entry| entry != pointer as usize);
}

fn resource_at(title_address: u64) -> Option<*mut ResourceObject> {
    let registry = resource_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    for &entry in registry.iter() {
        let pointer = entry as *mut ResourceObject;
        if pointer.is_null() {
            continue;
        }
        // SAFETY: the registry only holds live resource objects.
        if unsafe { (*pointer).title_address } == title_address {
            return Some(pointer);
        }
    }
    None
}

struct ResourceVTable([usize; 32]);
// SAFETY: function addresses only.
unsafe impl Sync for ResourceVTable {}

static RESOURCE_VTABLE: OnceLock<ResourceVTable> = OnceLock::new();
static RESOURCE_MBI_LOGGED: OnceLock<()> = OnceLock::new();
static RESOURCES_PLACED: AtomicU64 = AtomicU64::new(0);
static RESOURCES_GPU_LOCAL: AtomicU64 = AtomicU64::new(0);
static RESOURCES_REFUSED: AtomicU64 = AtomicU64::new(0);
static RESOURCE_BYTES: AtomicU64 = AtomicU64::new(0);
static DEBUG_COPIES: AtomicU64 = AtomicU64::new(0);

extern "system" fn resource_query(
    _this: *mut ResourceObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        note_missing("Resource.QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn resource_add_ref(this: *mut ResourceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    (unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) }) + 1
}

extern "system" fn resource_release(this: *mut ResourceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        unregister_resource(this);
        // SAFETY: the last reference releases the host resource and the wrapper.
        let (host, title_address) = unsafe { ((*this).host, (*this).title_address) };
        crate::hle::resource_watch::unwatch(title_address);
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        unsafe { drop(Box::from_raw(this)) };
    }
    left
}

extern "system" fn resource_parent_device(this: *mut ResourceObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    device_add_ref(device);
    device as *mut c_void
}

extern "system" fn resource_map(
    this: *mut ResourceObject,
    subresource: u32,
    range: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Resource.Map");
        return E_NOTIMPL;
    }
    let map = unsafe { host_method::<HostResourceMap>(host, pc::resource::MAP) };
    crate::hle::resource_watch::note_map();
    // SAFETY: a host resource, a subresource index and the title's range.
    let hr = unsafe { map(host, subresource, range, out) };
    // SAFETY: checked non-null; the out pointer was written by the host.
    let ptr = unsafe { *out };
    eprintln!("D3D12-RESOURCE map subresource={subresource} hr={hr:#x} ptr={ptr:p}");
    hr
}

extern "system" fn resource_unmap(
    this: *mut ResourceObject,
    subresource: u32,
    range: *const c_void,
) {
    if this.is_null() {
        return;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Resource.Unmap");
        return;
    }
    let unmap = unsafe { host_method::<HostResourceUnmap>(host, pc::resource::UNMAP) };
    // SAFETY: a host resource and the title's range.
    unsafe { unmap(host, subresource, range) };
}

extern "system" fn resource_desc(this: *mut ResourceObject, out: *mut ResourceDesc) {
    if this.is_null() || out.is_null() {
        return;
    }
    // SAFETY: checked non-null; the console description is copied out.
    unsafe { out.write((*this).desc) };
}

extern "system" fn resource_gpu_address(this: *mut ResourceObject) -> u64 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let (title, gpu) = unsafe { ((*this).title_address, (*this).gpu_address) };
    static LOGGED: OnceLock<()> = OnceLock::new();
    LOGGED.get_or_init(|| {
        eprintln!(
            "D3D12-RESOURCE gpu_address title_va={title:#x} host_gpu={gpu:#x} (the title VA is the placement key; shaders use the host GPU address)"
        );
    });
    gpu
}

extern "system" fn resource_heap_properties(
    this: *mut ResourceObject,
    properties: *mut c_void,
    flags: *mut u32,
) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let host = unsafe { (*this).host };
    if host.is_null() {
        note_missing("Resource.GetHeapProperties");
        return E_NOTIMPL;
    }
    let get = unsafe {
        host_method::<HostResourceHeapProperties>(host, pc::resource::GET_HEAP_PROPERTIES)
    };
    // SAFETY: a host resource and the title's out pointers.
    unsafe { get(host, properties, flags) }
}

extern "system" fn resource_missing_unknown(
    _this: *mut ResourceObject,
    _a: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    note_missing("Resource.Unknown");
    E_NOTIMPL as u32 as u64
}

fn resource_vtable() -> &'static ResourceVTable {
    RESOURCE_VTABLE.get_or_init(|| {
        let mut table = [resource_missing_unknown as *const () as usize; 32];
        table[0] = resource_query as *const () as usize;
        table[1] = resource_add_ref as *const () as usize;
        table[2] = resource_release as *const () as usize;
        table[7] = resource_parent_device as *const () as usize;
        table[8] = resource_map as *const () as usize;
        table[9] = resource_unmap as *const () as usize;
        table[10] = resource_desc as *const () as usize;
        table[11] = resource_gpu_address as *const () as usize;
        table[14] = resource_heap_properties as *const () as usize;
        ResourceVTable(table)
    })
}

fn refuse_placement(address: u64, desc: &ResourceDesc, reason: &str) -> i32 {
    let from = describe_caller();
    RESOURCES_REFUSED.fetch_add(1, Ordering::Relaxed);
    eprintln!(
        "RESOURCE-PLACEMENT {reason} va={address:#x} dimension={} width={} height={} format={} flags={:#x} from {from} -> E_NOTIMPL",
        desc.dimension, desc.width, desc.height, desc.format, desc.flags
    );
    record_call(
        "CreatePlacedResourceX",
        E_NOTIMPL as i64,
        format!("place {reason} va={address:#x}"),
    );
    tracing::error!(
        address = format_args!("{address:#x}"),
        reason,
        from = %from,
        "RESOURCE-PLACEMENT"
    );
    E_NOTIMPL
}

fn refuse_backing(address: u64, desc: &ResourceDesc, reason: &str) -> i32 {
    let from = describe_caller();
    RESOURCES_REFUSED.fetch_add(1, Ordering::Relaxed);
    eprintln!(
        "RESOURCE-BACKING {reason} va={address:#x} dimension={} width={} height={} format={} flags={:#x} from {from} -> E_NOTIMPL",
        desc.dimension, desc.width, desc.height, desc.format, desc.flags
    );
    record_call(
        "CreatePlacedResourceX",
        E_NOTIMPL as i64,
        format!("backing {reason} va={address:#x}"),
    );
    tracing::error!(
        address = format_args!("{address:#x}"),
        reason,
        from = %from,
        "RESOURCE-BACKING"
    );
    E_NOTIMPL
}

fn finish_resource(
    this: *mut DeviceObject,
    address: u64,
    requested: ResourceDesc,
    host_resource: *mut c_void,
    gpu_address: u64,
    out: *mut *mut c_void,
) -> i32 {
    let resource = Box::new(ResourceObject {
        vtable: resource_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        desc: requested,
        host: host_resource,
        device: this,
        title_address: address,
        gpu_address,
    });
    let pointer = Box::into_raw(resource);
    register_resource(pointer);
    // SAFETY: checked non-null by the caller.
    unsafe { out.write(pointer as *mut c_void) };
    record_call(
        "CreateResource",
        S_OK as i64,
        format!("address={address:#x} host={host_resource:p} gpu={gpu_address:#x}"),
    );
    S_OK
}

/// A real GPU-local committed resource for the write-heavy class. The title VA
/// is a key, not the backing; the first CPU touch of each title page is watched
/// (ADR 0016), and every byte moved is counted. No copy is made here.
fn create_gpu_local_resource(
    this: *mut DeviceObject,
    address: u64,
    requested: &ResourceDesc,
    layout: u32,
    clear: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreatePlacedResourceX");
        return E_NOTIMPL;
    }
    let host_desc = host_resource_desc(requested);
    if host_desc.flags != requested.flags {
        eprintln!(
            "D3D12-RESOURCE flags 0x{:x} -> host 0x{:x} (console-only bits dropped)",
            requested.flags, host_desc.flags
        );
    }
    if host_desc.format != requested.format {
        eprintln!(
            "D3D12-RESOURCE format {} -> host {} (console stand-in)",
            requested.format, host_desc.format
        );
    }
    let allocation = unsafe {
        host_method::<HostAllocationInfo>(device.host, pc::device::GET_RESOURCE_ALLOCATION_INFO)
    };
    let mut info = ResourceAllocationInfo::default();
    // SAFETY: a host device, one description and our out struct.
    unsafe { allocation(device.host, &mut info, 0, 1, &host_desc) };
    if info.size == 0 || info.size == u64::MAX {
        return refuse_backing(address, requested, "host refused the resource description");
    }

    let properties = HeapProperties {
        heap_type: D3D12_HEAP_TYPE_DEFAULT,
        cpu_page_property: 0,
        memory_pool_preference: 0,
        creation_node_mask: 1,
        visible_node_mask: 1,
    };
    let create = unsafe {
        host_method::<HostCreateCommittedResource>(
            device.host,
            pc::device::CREATE_COMMITTED_RESOURCE,
        )
    };
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device, a default heap description, the console
    // description and the title's clear value.
    let hr = unsafe {
        create(
            device.host,
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &host_desc,
            legacy_state(layout),
            clear,
            &IID_ID3D12_RESOURCE,
            &mut host_resource,
        )
    };
    if hr < 0 || host_resource.is_null() {
        eprintln!("D3D12-RESOURCE host committed create failed hr={hr:#x}");
        return refuse_backing(address, requested, "host CreateCommittedResource failed");
    }
    let gpu = unsafe {
        host_method::<HostResourceGpuAddress>(host_resource, pc::resource::GET_GPU_VIRTUAL_ADDRESS)
    };
    // SAFETY: a host resource.
    let gpu_address = unsafe { gpu(host_resource) };

    let watch_len = if requested.dimension == 1 && requested.width != 0 {
        requested.width
    } else {
        info.size
    };
    let page = crate::hle::xmem::query_page(address);
    eprintln!("D3D12-RESOURCE watch page va={address:#x} state={page:?}");
    let watched = crate::hle::resource_watch::watch_or_pend(address, watch_len);
    if !watched {
        eprintln!(
            "RESOURCE-WATCH pending va={address:#x} bytes={watch_len} (pages are not committed yet; armed on XMemMapPhysicalPages)"
        );
    }
    let created = RESOURCES_GPU_LOCAL.fetch_add(1, Ordering::Relaxed) + 1;
    RESOURCE_BYTES.fetch_add(info.size, Ordering::Relaxed);
    eprintln!(
        "D3D12-RESOURCE backing va={address:#x} class=WriteHeavy kind=gpu-local host={host_resource:p} gpu={gpu_address:#x} size={:#x} align={:#x} watch={watched} watch_bytes={watch_len} created_total={created} refused={} bytes={} debug_copies={}",
        info.size,
        info.alignment,
        RESOURCES_REFUSED.load(Ordering::Relaxed),
        RESOURCE_BYTES.load(Ordering::Relaxed),
        DEBUG_COPIES.load(Ordering::Relaxed)
    );
    finish_resource(this, address, *requested, host_resource, gpu_address, out)
}

static COMMITTED3_FALLBACKS: AtomicU64 = AtomicU64::new(0);

/// Console device slot 127 (`+0x3f8`): `CreateCommittedResource3`.
///
/// The translator's `resource::create_committed3` is a **committed** allocation,
/// not a placed one: the first argument after `this` is a heap description, not
/// a title address, and it forwards to `create_committed` with the initial
/// layout forced to COMMON. The console ABI is
/// `(this, heap, heap_flags, desc, layout, clear, protected, castable_count,
/// castable, iid, out)`.
///
/// The PC method is `ID3D12Device10::CreateCommittedResource3` (slot 76), with a
/// 72-byte `D3D12_RESOURCE_DESC1`, the initial barrier layout, the protected
/// session and the castable-format array. The host is QI'd for `ID3D12Device10`
/// first; if it is absent, the call falls back to `CreateCommittedResource`
/// (slot 27) in COMMON, counted and named.
extern "system" fn create_committed_resource3(
    this: *mut DeviceObject,
    heap: *const HeapProperties,
    heap_flags: u32,
    desc: *const ResourceDesc,
    layout: u32,
    clear: *const c_void,
    protected: *mut c_void,
    castable_count: u32,
    castable: *const u32,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || heap.is_null() || desc.is_null() || iid.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreateCommittedResource3");
        return E_NOTIMPL;
    }
    // SAFETY: checked non-null; the console description is copied out.
    let requested = unsafe { *desc };
    let host_desc = host_resource_desc(&requested);
    // The console `create_committed3` description is the 56-byte form in the
    // translator; its mip region is not read. The host form is 72 bytes.
    let desc1 = ResourceDesc1 {
        desc: host_desc,
        mip_region: [0, 0, 0],
    };
    let caller = crate::thunks::caller();
    let query =
        unsafe { host_method::<HostQueryInterface>(device.host, pc::device::QUERY_INTERFACE) };
    let mut device10: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device, the Device10 IID and our out pointer.
    let qi = unsafe { query(device.host, &IID_ID3D12_DEVICE10, &mut device10) };
    let used_device10 = qi >= 0 && !device10.is_null();
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    let hr = if used_device10 {
        let create = unsafe {
            host_method::<HostCreateCommittedResource3>(
                device10,
                pc::device::CREATE_COMMITTED_RESOURCE_3,
            )
        };
        // SAFETY: the Device10 host interface, the console's heap, description
        // and arguments; the host writes the resource pointer.
        let hr = unsafe {
            create(
                device10,
                heap,
                heap_flags,
                &desc1,
                layout,
                clear,
                protected,
                castable_count,
                castable,
                iid,
                &mut host_resource,
            )
        };
        unsafe { host_release(device10) };
        hr
    } else {
        let fallbacks = COMMITTED3_FALLBACKS.fetch_add(1, Ordering::Relaxed) + 1;
        eprintln!(
            "D3D12-RESOURCE CreateCommittedResource3 fallback=CreateCommittedResource count={fallbacks} qi={qi:#x} from={}",
            crate::boot::describe(caller)
        );
        let create = unsafe {
            host_method::<HostCreateCommittedResource>(
                device.host,
                pc::device::CREATE_COMMITTED_RESOURCE,
            )
        };
        // SAFETY: the host device, the console heap and description, COMMON, the
        // clear value, the title IID and a local host-resource out pointer.
        unsafe {
            create(
                device.host,
                heap,
                heap_flags,
                &host_desc,
                legacy_state(layout),
                clear,
                iid,
                &mut host_resource,
            )
        }
    };
    if hr < 0 || host_resource.is_null() {
        eprintln!(
            "D3D12-RESOURCE CreateCommittedResource3 host create failed hr={hr:#x} host={host_resource:p} from={}",
            crate::boot::describe(caller)
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let gpu = unsafe {
        host_method::<HostResourceGpuAddress>(host_resource, pc::resource::GET_GPU_VIRTUAL_ADDRESS)
    };
    // SAFETY: a host resource.
    let gpu_address = unsafe { gpu(host_resource) };
    eprintln!(
        "D3D12-RESOURCE CreateCommittedResource3 device10={used_device10} heap_flags={heap_flags:#x} layout={layout:#x} castable={castable_count} dim={} width={} height={} format={} flags={:#x} host={host_resource:p} gpu={gpu_address:#x} hr={hr:#x} from={}",
        requested.dimension,
        requested.width,
        requested.height,
        requested.format,
        requested.flags,
        crate::boot::describe(caller)
    );
    record_call(
        "Device.CreateCommittedResource3",
        S_OK as i64,
        format!(
            "heap_flags={heap_flags:#x} layout={layout:#x} castable={castable_count} host={host_resource:p}"
        ),
    );
    // The title receives a console resource object, not the raw host pointer:
    // its later view calls pass this pointer to our device, which reads the
    // wrapper's `host` field. A committed resource has no title address.
    finish_resource(this, 0, requested, host_resource, gpu_address, out)
}

/// Device method `CreatePlacedResourceX` (slot 133): a real GPU-local committed
/// resource for the write-heavy class, a real resource placed over the title's
/// pages for the read-occasionally class; a named failure when neither can be
/// made. Never a silent copy.
extern "system" fn create_placed_resource_x(
    this: *mut DeviceObject,
    address: u64,
    desc: *const ResourceDesc,
    layout: u32,
    clear: *const c_void,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    eprintln!(
        "D3D12-RESOURCE request va={address:#x} dimension={} width={} height={} depth={} mips={} format={} sample={} quality={} flags={:#x} console_layout=0x{:x} initial_layout=0x{layout:x}",
        requested.dimension,
        requested.width,
        requested.height,
        requested.depth_or_array_size,
        requested.mip_levels,
        requested.format,
        requested.sample_count,
        requested.sample_quality,
        requested.flags,
        requested.layout
    );
    let (class, reason) = resource_class(&requested);
    eprintln!("D3D12-RESOURCE class va={address:#x} class={class:?} reason={reason}");
    if address == 0 {
        return refuse_placement(address, &requested, "title address is zero");
    }
    if class == ResourceClass::WriteHeavy {
        return create_gpu_local_resource(this, address, &requested, layout, clear, out);
    }
    if class != ResourceClass::ReadOccasionally {
        return refuse_placement(address, &requested, reason);
    }
    let page = crate::hle::xmem::query_page(address);
    eprintln!("D3D12-RESOURCE page va={address:#x} state={page:?}");
    if !matches!(
        page,
        riptide_mem::PageState::Committed { .. } | riptide_mem::PageState::Mapped { .. }
    ) {
        return refuse_placement(
            address,
            &requested,
            "title address is not committed or mapped",
        );
    }

    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreatePlacedResourceX");
        return E_NOTIMPL;
    }

    let host_desc = host_resource_desc(&requested);
    if host_desc.flags != requested.flags {
        eprintln!(
            "D3D12-RESOURCE flags 0x{:x} -> host 0x{:x} (console-only bits dropped)",
            requested.flags, host_desc.flags
        );
    }
    if host_desc.format != requested.format {
        eprintln!(
            "D3D12-RESOURCE format {} -> host {} (console stand-in)",
            requested.format, host_desc.format
        );
    }

    // The host's size and alignment for this description.
    let allocation = unsafe {
        host_method::<HostAllocationInfo>(device.host, pc::device::GET_RESOURCE_ALLOCATION_INFO)
    };
    let mut info = ResourceAllocationInfo::default();
    // SAFETY: a host device, one description and our out struct.
    unsafe { allocation(device.host, &mut info, 0, 1, &host_desc) };
    if info.size == 0 || info.size == u64::MAX {
        return refuse_placement(address, &requested, "host refused the resource description");
    }

    // The committed range the title gave us.
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out structure and its size.
    let queried = unsafe {
        VirtualQuery(
            address as *const c_void,
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if queried == 0 {
        return refuse_placement(address, &requested, "VirtualQuery failed");
    }
    RESOURCE_MBI_LOGGED.get_or_init(|| {
        eprintln!(
            "D3D12-RESOURCE MBI base={:#x} allocation_base={:#x} region_size={:#x} state={:#x} protect={:#x} type={:#x} va_64k_aligned={}",
            mbi.BaseAddress as usize,
            mbi.AllocationBase as usize,
            mbi.RegionSize,
            mbi.State,
            mbi.Protect,
            mbi.Type,
            address.is_multiple_of(65_536)
        );
    });
    if mbi.State != 0x1000 {
        return refuse_placement(address, &requested, "title range is not MEM_COMMIT");
    }

    // Open a host heap over the committed pages: the part first, then the whole
    // allocation. The host decides whether the pages can be imported.
    let query_interface =
        unsafe { host_method::<HostQueryInterface>(device.host, pc::device::QUERY_INTERFACE) };
    let mut heap: *mut c_void = std::ptr::null_mut();
    let mut hr1 = -1i32;
    let mut device13: *mut c_void = std::ptr::null_mut();
    // SAFETY: QI on the host device.
    if unsafe { query_interface(device.host, &IID_ID3D12_DEVICE13, &mut device13) } >= 0
        && !device13.is_null()
    {
        let open = unsafe {
            host_method::<HostOpenExistingHeap1>(
                device13,
                pc::device::OPEN_EXISTING_HEAP_FROM_ADDRESS_1,
            )
        };
        let size = (info.size as usize).max(1);
        // SAFETY: the host device, the title's committed range and its size.
        hr1 = unsafe {
            open(
                device13,
                address as *const c_void,
                size,
                &IID_ID3D12_HEAP,
                &mut heap,
            )
        };
        unsafe { host_release(device13) };
    }
    let mut hr3 = -1i32;
    if heap.is_null() {
        let mut device3: *mut c_void = std::ptr::null_mut();
        // SAFETY: QI on the host device.
        if unsafe { query_interface(device.host, &IID_ID3D12_DEVICE3, &mut device3) } >= 0
            && !device3.is_null()
        {
            let open = unsafe {
                host_method::<HostOpenExistingHeap>(
                    device3,
                    pc::device::OPEN_EXISTING_HEAP_FROM_ADDRESS,
                )
            };
            // SAFETY: the host device and the title's allocation base.
            hr3 = unsafe {
                open(
                    device3,
                    address as *const c_void,
                    &IID_ID3D12_HEAP,
                    &mut heap,
                )
            };
            unsafe { host_release(device3) };
        }
    }
    eprintln!(
        "D3D12-RESOURCE heap va={address:#x} size={:#x} open_part_hr={hr1:#x} open_allocation_hr={hr3:#x} heap={heap:p}",
        info.size
    );
    if heap.is_null() {
        return refuse_placement(
            address,
            &requested,
            "OpenExistingHeapFromAddress/1 refused the title range",
        );
    }

    let create = unsafe {
        host_method::<HostCreatePlacedResource>(device.host, pc::device::CREATE_PLACED_RESOURCE)
    };
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host heap, one description and the title's clear value.
    let hr = unsafe {
        create(
            device.host,
            heap,
            0,
            &host_desc,
            legacy_state(layout),
            clear,
            &IID_ID3D12_RESOURCE,
            &mut host_resource,
        )
    };
    // The resource holds its own reference to the heap.
    unsafe { host_release(heap) };
    if hr < 0 || host_resource.is_null() {
        eprintln!("D3D12-RESOURCE host create failed hr={hr:#x}");
        return refuse_placement(address, &requested, "host CreatePlacedResource failed");
    }
    let gpu = unsafe {
        host_method::<HostResourceGpuAddress>(host_resource, pc::resource::GET_GPU_VIRTUAL_ADDRESS)
    };
    // SAFETY: a host resource.
    let gpu_address = unsafe { gpu(host_resource) };
    let resource = Box::new(ResourceObject {
        vtable: resource_vtable().0.as_ptr(),
        bits: 0,
        refs: AtomicU32::new(1),
        desc: requested,
        host: host_resource,
        device: this,
        title_address: address,
        gpu_address,
    });
    let pointer = Box::into_raw(resource);
    register_resource(pointer);
    let placed = RESOURCES_PLACED.fetch_add(1, Ordering::Relaxed) + 1;
    RESOURCE_BYTES.fetch_add(info.size, Ordering::Relaxed);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!(
        "D3D12-RESOURCE placed va={address:#x} host={host_resource:p} gpu={gpu_address:#x} size={:#x} align={:#x} class=read-occasionally placed_total={placed} refused={} bytes={} debug_copies={}",
        info.size,
        info.alignment,
        RESOURCES_REFUSED.load(Ordering::Relaxed),
        RESOURCE_BYTES.load(Ordering::Relaxed),
        DEBUG_COPIES.load(Ordering::Relaxed)
    );
    record_call(
        "CreatePlacedResourceX",
        S_OK as i64,
        format!("address={address:#x} host={host_resource:p} gpu={gpu_address:#x}"),
    );
    S_OK
}

// ---- console frame pacing -------------------------------------------------

const FRAME_ORIGIN: u32 = 0;
const FRAME_TOKEN_ON_TIMEOUT: u32 = 2;
const FRAME_DEFAULT_US: u64 = 16_667;

struct FrameClock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start`; ticks continue across interval changes.
    first: u64,
}

static FRAME_CLOCK: Mutex<Option<FrameClock>> = Mutex::new(None);
static FRAME_LAST: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static FRAME_OFFSET_US: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static FRAME_SCHEDULES_LOGGED: OnceLock<Mutex<HashSet<(u32, u32, u32)>>> = OnceLock::new();
static FRAME_WAITS: AtomicU64 = AtomicU64::new(0);
static FRAME_LIST_LOGGED: OnceLock<()> = OnceLock::new();

static FRAME_BASE_LISTS: AtomicU64 = AtomicU64::new(0);
static FRAME_BASE_CALLS: AtomicU64 = AtomicU64::new(0);
static FRAME_BASE_DRAWS: AtomicU64 = AtomicU64::new(0);
static FRAME_BASE_DISPATCHES: AtomicU64 = AtomicU64::new(0);
static FRAME_BASE_COPIES: AtomicU64 = AtomicU64::new(0);

fn frame_interval_from_us(length: u32) -> Duration {
    match length {
        0 => Duration::from_micros(FRAME_DEFAULT_US),
        us => Duration::from_micros(u64::from(us)),
    }
}

fn frame_slot(kind: u32) -> usize {
    (kind as usize).min(FRAME_LAST.len() - 1)
}

fn frame_last(kind: u32) -> &'static AtomicU64 {
    &FRAME_LAST[frame_slot(kind)]
}

/// The next tick after now and after the last one a wait for `kind` ended on.
/// The console's scheduled event offset is added as a host delay; a zero
/// offset (the observed value) leaves every event at the tick.
fn next_frame_tick(kind: u32) -> (u64, Duration) {
    let mut guard = FRAME_CLOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let clock = guard.get_or_insert_with(|| FrameClock {
        start: Instant::now(),
        interval: Duration::from_micros(FRAME_DEFAULT_US),
        first: 0,
    });
    let last = frame_last(kind).load(Ordering::Relaxed);
    if clock.interval.is_zero() {
        return (last + 1, Duration::ZERO);
    }
    let elapsed = clock.start.elapsed().as_nanos();
    let interval = clock.interval.as_nanos().max(1);
    let tick = (clock.first + (elapsed / interval + 1) as u64).max(last + 1);
    let at = u128::from(tick - clock.first) * interval;
    let wait = Duration::from_nanos(at.saturating_sub(elapsed) as u64);
    let offset = Duration::from_micros(FRAME_OFFSET_US[frame_slot(kind)].load(Ordering::Relaxed));
    (tick, wait.saturating_add(offset))
}

/// The per-frame deltas, so `lists_frame` means the lists created since the
/// previous frame rather than the whole warm-up. `lists_per_frame` is the
/// cumulative number, which includes the loading phase.
fn log_frame_stream(frame: u64) {
    if frame > 5 && !frame.is_multiple_of(60) {
        return;
    }
    let lists = LIST_COUNT.load(Ordering::Relaxed);
    let calls = LIST_CALL_TOTAL.load(Ordering::Relaxed);
    let draws = DRAW_CALLS.load(Ordering::Relaxed);
    let dispatches = DISPATCH_CALLS.load(Ordering::Relaxed);
    let copies = COPY_CALLS.load(Ordering::Relaxed);
    let base_lists = FRAME_BASE_LISTS.swap(lists, Ordering::Relaxed);
    let base_calls = FRAME_BASE_CALLS.swap(calls, Ordering::Relaxed);
    let base_draws = FRAME_BASE_DRAWS.swap(draws, Ordering::Relaxed);
    let base_dispatches = FRAME_BASE_DISPATCHES.swap(dispatches, Ordering::Relaxed);
    let base_copies = FRAME_BASE_COPIES.swap(copies, Ordering::Relaxed);
    eprintln!(
        "D3D12-STREAM frame={frame} lists_frame={} lists_total={lists} lists_per_frame={:.2} calls_frame={} draws_frame={} dispatches_frame={} copies_frame={}",
        lists.saturating_sub(base_lists),
        lists as f64 / frame as f64,
        calls.saturating_sub(base_calls),
        draws.saturating_sub(base_draws),
        dispatches.saturating_sub(base_dispatches),
        copies.saturating_sub(base_copies)
    );
    crate::hle::resource_watch::log_line(&format!("frame={frame}"));
}

/// The frame marker exists once `WaitFrameEventX` hands out an origin token.
pub(crate) fn frame_count() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// Device method `SetFrameIntervalX`: a frame every `length` microseconds
/// (0: 60 Hz). This is the host pacing clock; a real swapchain present
/// interval is not built yet, so the interval is the timer.
extern "system" fn set_frame_interval(
    this: *mut DeviceObject,
    output: *mut c_void,
    length: u32,
    period: u32,
    flags: u32,
) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    let interval = frame_interval_from_us(length);
    let first = FRAME_LAST
        .iter()
        .map(|tick| tick.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *FRAME_CLOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(FrameClock {
        start: Instant::now(),
        interval,
        first,
    });
    eprintln!(
        "D3D12-FRAME interval length_us={length} -> {} us period={period} flags={flags:#x} output={output:p} (host clock; no swapchain present interval yet)",
        interval.as_micros()
    );
    S_OK
}

/// Device method `ScheduleFrameEventX`: the host timer fires at the tick plus
/// the console offset. The observed offset is zero, so every event is at the
/// tick; a non-zero offset is a host delay, not a GPU fence yet.
extern "system" fn schedule_frame_event(
    this: *mut DeviceObject,
    kind: u32,
    offset: u32,
    list: *const c_void,
    flags: u32,
) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    FRAME_OFFSET_US[frame_slot(kind)].store(u64::from(offset), Ordering::Relaxed);
    let first = FRAME_SCHEDULES_LOGGED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert((kind, offset, flags));
    if first {
        eprintln!(
            "D3D12-FRAME schedule kind={kind} offset_us={offset} flags={flags:#x} list={list:p} -> host timer at tick+offset{}",
            if kind > 2 {
                " (console-only kind, own tick slot)"
            } else {
                ""
            }
        );
    }
    S_OK
}

/// Device method `WaitFrameEventX`: blocks until the next tick for the kind (or
/// the time-out). An origin wait hands out the frame token, making
/// `lists_per_frame` and the per-frame deltas real.
extern "system" fn wait_frame_event(
    this: *mut DeviceObject,
    kind: u32,
    timeout_ms: u32,
    list: *const c_void,
    flags: u32,
    token: *mut u64,
) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    if !list.is_null() {
        FRAME_LIST_LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-FRAME wait list={list:p} (console event list; no host list is attached yet)"
            );
        });
    }
    let origin = kind == FRAME_ORIGIN;
    let (mut tick, mut wait) = next_frame_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A wait for an event that has already passed ends at once, on the tick
    // that passed, rather than sleeping to the next one.
    if limit >= wait && tick > frame_last(kind).load(Ordering::Relaxed) + 1 {
        tick -= 1;
        wait = Duration::ZERO;
    }
    let hr = if wait > limit {
        if !limit.is_zero() {
            std::thread::sleep(limit);
        }
        S_FALSE
    } else {
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        frame_last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    };
    let mut frame = FRAMES.load(Ordering::Relaxed);
    if origin && (hr == S_OK || flags & FRAME_TOKEN_ON_TIMEOUT != 0) {
        frame = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
        if !token.is_null() {
            // SAFETY: the title passes room for its token.
            unsafe { token.write(frame) };
        }
        log_frame_stream(frame);
    }
    let n = FRAME_WAITS.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 10 || n.is_multiple_of(600) {
        eprintln!(
            "D3D12-FRAME wait kind={kind} timeout_ms={timeout_ms} flags={flags:#x} hr={hr:#x} tick={tick} wait_us={} frame={frame}",
            wait.as_micros()
        );
    }
    hr
}

/// Device method `GetFrameStatisticsX`: the console stats are not kept, so the
/// count is zero. Named as console-only in the log.
extern "system" fn get_frame_statistics(
    this: *mut DeviceObject,
    token: u64,
    kinds: u32,
    count: *mut u32,
    out: *mut c_void,
) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    static LOGGED: OnceLock<()> = OnceLock::new();
    LOGGED.get_or_init(|| {
        eprintln!(
            "D3D12-FRAME statistics token={token} kinds={kinds:#x} out={out:p} -> count=0 (console stats; the host keeps none)"
        );
    });
    S_OK
}

fn runner_at(value: usize) -> String {
    // SAFETY: the main module handle is stable for the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    if value >= base && value < base.saturating_add(0x40_0000) {
        format!("run.exe+{:#x}", value - base)
    } else {
        crate::boot::describe(value)
    }
}

fn device_vtable() -> &'static DeviceVTable {
    DEVICE_VTABLE.get_or_init(|| {
        let mut table = [device_missing_unknown as *const () as usize; 160];
        table[0] = device_query as *const () as usize;
        table[1] = device_add_ref as *const () as usize;
        table[2] = device_release as *const () as usize;
        table[7] = device_node_count as *const () as usize;
        table[8] = create_command_queue as *const () as usize;
        table[9] = create_command_allocator as *const () as usize;
        table[12] = create_command_list as *const () as usize;
        table[13] = check_feature_support as *const () as usize;
        table[14] = create_descriptor_heap as *const () as usize;
        table[15] = get_descriptor_handle_increment_size as *const () as usize;
        table[16] = create_root_signature as *const () as usize;
        table[17] = create_constant_buffer_view as *const () as usize;
        table[18] = create_shader_resource_view as *const () as usize;
        table[19] = create_unordered_access_view as *const () as usize;
        table[20] = create_render_target_view as *const () as usize;
        table[21] = create_depth_stencil_view as *const () as usize;
        table[25] = get_resource_allocation_info as *const () as usize;
        table[26] = get_custom_heap_properties as *const () as usize;
        table[27] = create_committed_resource as *const () as usize;
        table[28] = create_heap as *const () as usize;
        table[36] = create_fence as *const () as usize;
        table[39] = create_query_heap as *const () as usize;
        table[CREATE_COMMAND_SIGNATURE_SLOT] = create_command_signature as *const () as usize;
        table[48] = create_command_queue_x as *const () as usize;
        table[70] = create_placed_srv as *const () as usize;
        table[71] = create_placed_uav as *const () as usize;
        table[73] = create_command_list_x as *const () as usize;
        table[78] = set_frame_interval as *const () as usize;
        table[79] = schedule_frame_event as *const () as usize;
        table[80] = wait_frame_event as *const () as usize;
        table[81] = get_frame_statistics as *const () as usize;
        table[127] = create_committed_resource3 as *const () as usize;
        table[133] = create_placed_resource_x as *const () as usize;
        static DUMPED: std::sync::Once = std::sync::Once::new();
        DUMPED.call_once(|| {
            if std::env::var_os("RIPTIDE_VTABLE_DUMP").is_none_or(|value| value != "1") {
                return;
            }
            let nonnull = table.iter().filter(|&&value| value != 0).count();
            eprintln!("D3D12-VTABLE slots=160 nonnull={nonnull}");
            for (slot, &value) in table.iter().enumerate() {
                if value != 0 {
                    eprintln!(
                        "D3D12-VTABLE slot={slot} value={value:#x} at={}",
                        runner_at(value)
                    );
                }
            }
            eprintln!(
                "D3D12-VTABLE slot48 expected={:#x} actual={:#x} match={} at={}",
                create_command_queue_x as *const () as usize,
                table[48],
                table[48] == create_command_queue_x as *const () as usize,
                runner_at(table[48])
            );
        });
        DeviceVTable(table)
    })
}

fn device() -> &'static DeviceObject {
    DEVICE.get_or_init(|| DeviceObject {
        vtable: device_vtable().0.as_ptr(),
        _reserved: 0,
        _null_constant_buffer: 0,
        out_of_line: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        host: std::ptr::null_mut(),
        refs: AtomicUsize::new(1),
    })
}

fn create_device_with(
    real: bool,
    parameters: *const u32,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if parameters.is_null() || iid.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its version word and IID.
    let (version, iid) = unsafe { (*parameters, *iid) };
    tracing::info!(
        version = format_args!("{version:#x}"),
        iid = ?iid,
        real,
        "D3D12.X device"
    );
    if out.is_null() {
        return S_FALSE;
    }
    if !real {
        eprintln!("D3D12-DEVICE mode=instrument");
        let object = device() as *const DeviceObject as *mut c_void;
        // SAFETY: checked non-null.
        unsafe { out.write(object) };
        return S_OK;
    }
    let Some(create) = host_d3d12_create_device() else {
        eprintln!("D3D12-DEVICE mode=real d3d12.dll or D3D12CreateDevice missing");
        return E_FAIL;
    };
    let mut host: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host picks the adapter; the out pointer is ours.
    let hr = unsafe {
        create(
            std::ptr::null_mut(),
            D3D_FEATURE_LEVEL_12_0,
            &IID_ID3D12_DEVICE,
            &mut host,
        )
    };
    if hr < 0 || host.is_null() {
        eprintln!("D3D12-DEVICE mode=real create failed hr={:#x}", hr as u32);
        return if hr < 0 { hr } else { E_FAIL };
    }
    let object = Box::new(DeviceObject {
        vtable: device_vtable().0.as_ptr(),
        _reserved: 0,
        _null_constant_buffer: 0,
        out_of_line: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        host,
        refs: AtomicUsize::new(1),
    });
    let pointer = Box::into_raw(object);
    // SAFETY: checked non-null.
    unsafe { out.write(pointer as *mut c_void) };
    eprintln!("D3D12-DEVICE mode=real host={host:p} feature=12_0");
    S_OK
}

extern "system" fn create_device(
    _adapter: *const c_void,
    parameters: *const u32,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    create_device_with(real_device_enabled(), parameters, iid, out)
}

pub fn module() -> HleModule {
    HleModule {
        dlls: &["d3d12_xs.dll"],
        exports: vec![
            HleExport {
                name: "D3D12ConfigureVirtualMemoryX",
                address: configure_virtual_memory as *const () as usize,
            },
            HleExport {
                name: "D3D12XboxCreateDevice",
                address: create_device as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct SignatureTestDesc {
        stride: u32,
        count: u32,
        arguments: *const [u32; 4],
        nodes: u32,
    }

    type SignatureTestCreate = extern "system" fn(
        *mut DeviceObject,
        *const c_void,
        *mut c_void,
        *const Guid,
        *mut *mut c_void,
    ) -> i32;

    const SIGNATURE_TEST_IID: Guid = Guid {
        data1: 0xc36a_797c,
        data2: 0xec80,
        data3: 0x4f0a,
        data4: [0x89, 0x85, 0xa7, 0xb2, 0x47, 0x50, 0x82, 0xd1],
    };

    fn signature_test_create() -> SignatureTestCreate {
        let slot = device_vtable().0[41];
        assert_ne!(slot, device_missing_unknown as *const () as usize);
        // SAFETY: the title calls the filled slot 41 through this ABI.
        unsafe { std::mem::transmute(slot) }
    }

    #[test]
    fn command_signature_slot_refuses_a_null_description_or_output() {
        let create = signature_test_create();
        let device = std::ptr::from_ref(device()).cast_mut();
        let mut out = std::ptr::dangling_mut::<c_void>();
        assert_eq!(
            create(
                device,
                std::ptr::null(),
                std::ptr::null_mut(),
                &SIGNATURE_TEST_IID,
                &mut out,
            ),
            E_INVALIDARG
        );
        assert!(out.is_null());

        let argument = [0; 4];
        let desc = SignatureTestDesc {
            stride: 16,
            count: 1,
            arguments: &argument,
            nodes: 0,
        };
        assert_eq!(
            create(
                device,
                std::ptr::from_ref(&desc).cast(),
                std::ptr::null_mut(),
                &SIGNATURE_TEST_IID,
                std::ptr::null_mut(),
            ),
            E_INVALIDARG
        );
    }

    #[test]
    fn command_signature_slot_refuses_bad_records_before_checking_for_a_host() {
        let create = signature_test_create();
        let device = std::ptr::from_ref(device()).cast_mut();
        for (stride, count, kind, missing_arguments, hr) in [
            (16, 1, 2, false, E_INVALIDARG),
            (8, 1, 2, false, E_INVALIDARG),
            (16, 1, 0x1234, false, E_INVALIDARG),
            (16, 0, 0, false, E_INVALIDARG),
            (16, 1, 0, true, E_INVALIDARG),
            (16, 1, 0, false, E_NOTIMPL),
        ] {
            let argument = [kind, 0, 0, 0];
            let desc = SignatureTestDesc {
                stride,
                count,
                arguments: if missing_arguments {
                    std::ptr::null()
                } else {
                    &argument
                },
                nodes: 0,
            };
            let mut out = std::ptr::dangling_mut::<c_void>();
            assert_eq!(
                create(
                    device,
                    std::ptr::from_ref(&desc).cast(),
                    std::ptr::null_mut(),
                    &SIGNATURE_TEST_IID,
                    &mut out,
                ),
                hr,
                "stride={stride} count={count} type={kind:#x} null args={missing_arguments}"
            );
            assert!(out.is_null());
        }
    }

    #[repr(C)]
    struct SignatureTestHost {
        vtable: *const usize,
        received: Option<(u32, u32, [u32; 4], u32, Guid, bool)>,
    }

    extern "system" fn signature_test_host_create(
        this: *mut c_void,
        desc: *const c_void,
        root: *mut c_void,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32 {
        // SAFETY: the test supplies the mock device. The caller must supply the PC
        // descriptor, IID and writable output, each valid for this call.
        unsafe {
            let host = &mut *this.cast::<SignatureTestHost>();
            let desc = &*desc.cast::<SignatureTestDesc>();
            host.received = Some((
                desc.stride,
                desc.count,
                *desc.arguments,
                desc.nodes,
                *iid,
                root.is_null(),
            ));
            out.write(this);
        }
        S_OK
    }

    #[test]
    fn command_signature_slot_sends_each_observed_shape_to_host_slot_41() {
        let create = signature_test_create();
        let mut table = [0; 42];
        table[41] = signature_test_host_create as *const () as usize;
        let mut host = SignatureTestHost {
            vtable: table.as_ptr(),
            received: None,
        };
        let mut device = DeviceObject {
            vtable: device_vtable().0.as_ptr(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: std::ptr::from_mut(&mut host).cast(),
            refs: AtomicUsize::new(1),
        };
        for (stride, console_kind, host_kind) in [
            (16, 0, 0),
            (20, 1, 1),
            (12, 0x69, 2),
            (12, 2, 2),
            (12, 0xa, 0xa),
        ] {
            let argument = [console_kind, 0, 0, 0];
            let desc = SignatureTestDesc {
                stride,
                count: 1,
                arguments: &argument,
                nodes: 0,
            };
            let mut out = std::ptr::null_mut();
            assert_eq!(
                create(
                    &mut device,
                    std::ptr::from_ref(&desc).cast(),
                    std::ptr::null_mut(),
                    &SIGNATURE_TEST_IID,
                    &mut out,
                ),
                S_OK
            );
            assert_eq!(out, device.host);
            assert_eq!(
                host.received.take(),
                Some((stride, 1, [host_kind, 0, 0, 0], 0, SIGNATURE_TEST_IID, true))
            );
        }
    }

    #[test]
    fn the_configuration_has_the_console_layout() {
        assert_eq!(std::mem::size_of::<VirtualMemory>(), 0x20);
        assert_eq!(std::mem::offset_of!(VirtualMemory, lowest), 0x10);
        assert_eq!(std::mem::offset_of!(VirtualMemory, highest), 0x18);
    }

    #[test]
    fn a_null_configuration_is_invalid() {
        assert_eq!(configure_virtual_memory(std::ptr::null_mut()), E_INVALIDARG);
    }

    #[test]
    fn a_configuration_comes_back_with_the_user_space_range() {
        let mut config = VirtualMemory::default();
        assert_eq!(configure_virtual_memory(&mut config), S_OK);
        assert!(config.lowest > 0);
        assert!(config.highest > config.lowest);
    }

    #[test]
    fn the_exports_have_claims() {
        let module = module();
        assert_eq!(module.exports.len(), 2);
        for export in &module.exports {
            assert!(
                crate::bind::claim(export.name).is_some(),
                "{} has no claim",
                export.name
            );
        }
    }

    #[test]
    fn the_console_prefixes_are_where_the_title_reads_them() {
        assert_eq!(std::mem::offset_of!(DeviceObject, out_of_line), 0x18);
        assert_eq!(std::mem::offset_of!(DeviceObject, host), 0x58);
        assert_eq!(std::mem::offset_of!(QueueObject, kind), 0x10);
        assert_eq!(std::mem::offset_of!(QueueObject, desc), 0x18);
        assert_eq!(std::mem::offset_of!(FenceObject, value), 0x10);
        assert_eq!(std::mem::offset_of!(FenceObject, flags), 0x18);
        assert_eq!(std::mem::offset_of!(AllocatorObject, kind), 0x10);
        assert_eq!(std::mem::offset_of!(AllocatorObject, host_kind), 0x14);
        assert_eq!(std::mem::offset_of!(ListObject, kind), 0x10);
        assert_eq!(std::mem::offset_of!(ListObject, put), 0x18);
        assert_eq!(std::mem::offset_of!(ListObject, desc), 0x960);
        assert_eq!(std::mem::offset_of!(ListObject, calls), 0x990);
        assert_eq!(std::mem::offset_of!(DescriptorHeapObject, desc), 0x10);
        assert_eq!(std::mem::offset_of!(DescriptorHeapObject, start), 0x20);
        assert_eq!(std::mem::size_of::<CustomHeapProperties>(), 20);
        assert_eq!(std::mem::size_of::<CommandQueueDesc>(), 16);
        assert_eq!(std::mem::size_of::<CommandQueueDescX>(), 16);
    }

    #[test]
    fn device_creation_returns_the_boot_device() {
        let version = 0x0002_0004u32;
        let iid = [0u8; 16];
        let mut device: *mut c_void = std::ptr::null_mut();
        assert_eq!(create_device_with(false, &version, &iid, &mut device), S_OK);
        assert!(!device.is_null());
        // SAFETY: `create_device_with` wrote our static device object.
        unsafe {
            let object = device as *const DeviceObject;
            assert_ne!((*object).out_of_line[0], 0, "byte +0x18 must be non-zero");
            assert_eq!((*object).vtable, device_vtable().0.as_ptr());
            assert_eq!(device_node_count(object), 1);
            assert_eq!(device_add_ref(object.cast_mut()), 1);
            assert_eq!(device_release(object.cast_mut()), 0);
        }
    }

    #[test]
    fn device_creation_rejects_null_arguments() {
        let version = 0x0002_0004u32;
        let iid = [0u8; 16];
        assert_eq!(
            create_device_with(false, std::ptr::null(), &iid, std::ptr::null_mut()),
            E_INVALIDARG
        );
        assert_eq!(
            create_device_with(false, &version, std::ptr::null(), std::ptr::null_mut()),
            E_INVALIDARG
        );
    }

    #[test]
    fn custom_heap_properties_are_custom_and_cpu_visible() {
        let mut properties = CustomHeapProperties::default();
        let returned = get_custom_heap_properties(&mut properties, std::ptr::null_mut(), 0, 2);
        assert_eq!(returned, std::ptr::from_mut(&mut properties));
        assert_eq!(properties.kind, D3D12_HEAP_TYPE_CUSTOM);
        assert_eq!(properties.cpu_pages, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK);
        assert_eq!(properties.pool, 0);
        assert_eq!(properties.creation_nodes, 1);
        assert_eq!(properties.visible_nodes, 1);
    }

    #[test]
    fn custom_heap_properties_tolerate_a_null_output() {
        assert!(
            get_custom_heap_properties(std::ptr::null_mut(), std::ptr::null_mut(), 1, 1).is_null()
        );
    }

    #[test]
    fn the_instrument_queue_creation_fails_by_name() {
        let desc = CommandQueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            node_mask: 1,
        };
        let mut queue: *mut c_void = std::ptr::null_mut();
        let instrument = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            create_command_queue(instrument, &desc, std::ptr::null(), &mut queue),
            E_NOTIMPL
        );
        assert!(queue.is_null());
    }

    #[test]
    fn the_instrument_console_queue_creation_fails_by_name() {
        let desc = CommandQueueDescX {
            kind: 2,
            flags: 0,
            engine_or_pipe: 1,
            queue: 0,
        };
        let mut queue: *mut c_void = std::ptr::null_mut();
        let instrument = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            create_command_queue_x(instrument, &desc, std::ptr::null(), &mut queue),
            E_NOTIMPL
        );
        assert!(queue.is_null());
    }

    #[test]
    fn the_instrument_fence_creation_fails_by_name() {
        let mut fence: *mut c_void = std::ptr::null_mut();
        let instrument = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            create_fence(instrument, 1, 0, std::ptr::null(), &mut fence),
            E_NOTIMPL
        );
        assert!(fence.is_null());
    }

    #[test]
    fn the_instrument_allocator_creation_fails_by_name() {
        let mut allocator: *mut c_void = std::ptr::null_mut();
        let instrument = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            create_command_allocator(instrument, 0, std::ptr::null(), &mut allocator),
            E_NOTIMPL
        );
        assert!(allocator.is_null());
    }

    #[test]
    fn allocators_use_the_same_kind_table_as_queues() {
        for kind in 0..=3 {
            assert_eq!(host_queue_type(kind), Some(kind));
        }
        assert_eq!(host_queue_type(u32::MAX), None);
    }

    #[test]
    fn console_queue_kinds_map_to_the_host_list_types() {
        assert_eq!(host_queue_type(0), Some(0));
        assert_eq!(host_queue_type(1), Some(1));
        assert_eq!(host_queue_type(2), Some(2));
        assert_eq!(host_queue_type(3), Some(3));
        assert_eq!(host_queue_type(4), None);
        assert_eq!(queue_kind_name(0), "DIRECT");
        assert_eq!(queue_kind_name(2), "COMPUTE");
        assert_eq!(queue_kind_name(3), "COPY");
    }

    #[test]
    fn the_console_queue_description_is_the_documented_layout() {
        assert_eq!(std::mem::offset_of!(CommandQueueDescX, kind), 0);
        assert_eq!(std::mem::offset_of!(CommandQueueDescX, flags), 4);
        assert_eq!(std::mem::offset_of!(CommandQueueDescX, engine_or_pipe), 8);
        assert_eq!(std::mem::offset_of!(CommandQueueDescX, queue), 12);
    }

    #[cfg(target_arch = "x86_64")]
    fn test_queue(host: *mut c_void) -> QueueObject {
        QueueObject {
            vtable: queue_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            kind: 2,
            _pad: 0,
            desc: CommandQueueDesc {
                kind: 2,
                node_mask: 1,
                ..CommandQueueDesc::default()
            },
            console: CommandQueueDescX::default(),
            is_x: 0,
            _console_pad: 0,
            host,
            device: std::ptr::null_mut(),
        }
    }

    // Tail-call the slot as the title does. A wrong slot can have a different
    // signature, so do not transmute it to the expected Rust function type.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    unsafe extern "system" fn call_queue_slot(
        _queue: *mut QueueObject,
        _a: usize,
        _b: usize,
        _c: usize,
        _d: usize,
        _e: usize,
        _slot: usize,
    ) -> i32 {
        std::arch::naked_asm!(
            "mov rax, [rcx]",
            "mov r10, [rsp + 0x38]", // seventh argument on Win64
            "jmp qword ptr [rax + 8*r10]",
        )
    }

    #[cfg(target_arch = "x86_64")]
    const TEST_QUEUE_FREQUENCY: u64 = 19_200_000;

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_queue_frequency(_queue: *mut c_void, out: *mut u64) -> i32 {
        // SAFETY: the test supplies an aligned and writable output address.
        unsafe { out.write(TEST_QUEUE_FREQUENCY) };
        S_OK
    }

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_queue_signal(
        _queue: *mut c_void,
        fence: *mut c_void,
        value: u64,
    ) -> i32 {
        // SAFETY: the test's fake host fence is a writable u64.
        unsafe { fence.cast::<u64>().write(value) };
        S_OK
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn console_queue_slot_16_signals_without_overwriting_the_fence_header() {
        let mut host_table = [0; 17];
        host_table[14] = fake_queue_signal as *const () as usize;
        host_table[16] = fake_queue_frequency as *const () as usize;
        let mut host_queue = host_table.as_ptr();
        let mut queue = test_queue(std::ptr::from_mut(&mut host_queue).cast());
        let mut host_value = 0u64;
        let fence_table = fence_vtable().0.as_ptr();
        let mut fence = FenceObject {
            vtable: fence_table,
            bits: 0,
            refs: AtomicU32::new(1),
            value: AtomicU64::new(0),
            flags: 0,
            _pad: 0,
            initial: 0,
            host: std::ptr::from_mut(&mut host_value).cast(),
            device: std::ptr::null_mut(),
        };
        let fence_address = std::ptr::from_mut(&mut fence).addr();
        fence_registry().lock().unwrap().insert(fence_address);
        let value = 42;
        // SAFETY: the objects and both host callees remain live. The fence
        // header is writable so the old timestamp handler fails the assertion
        // below rather than faulting.
        let hr = unsafe { call_queue_slot(&mut queue, fence_address, value, 0, 0, 0, 16) };
        fence_registry().lock().unwrap().remove(&fence_address);

        assert_eq!(
            fence.vtable, fence_table,
            "slot 16 wrote to the fence header"
        );
        assert_eq!(hr, S_OK);
        assert_eq!(host_value, value as u64);
        assert_eq!(fence.value.load(Ordering::Relaxed), value as u64);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn console_queue_slot_18_writes_the_host_timestamp_frequency() {
        let mut host_table = [0; 17];
        host_table[16] = fake_queue_frequency as *const () as usize;
        let mut host_queue = host_table.as_ptr();
        let mut queue = test_queue(std::ptr::from_mut(&mut host_queue).cast());
        let mut frequency = 0u64;
        // SAFETY: the queue, host callee, and output are live.
        let hr = unsafe {
            call_queue_slot(
                &mut queue,
                std::ptr::from_mut(&mut frequency).addr(),
                0,
                0,
                0,
                0,
                18,
            )
        };

        assert_eq!(hr, S_OK);
        assert_eq!(frequency, TEST_QUEUE_FREQUENCY);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn console_queue_unsupported_methods_are_named_missing() {
        let mut queue = test_queue(std::ptr::null_mut());
        let mut fence = 0u64;
        // SAFETY: all calls use a live queue and their arguments fit the
        // console ABI. No missing handler dereferences the arguments.
        unsafe {
            assert_eq!(
                call_queue_slot(
                    &mut queue,
                    std::ptr::from_mut(&mut fence).addr(),
                    42,
                    0,
                    0,
                    0,
                    17
                ),
                E_NOTIMPL,
            );
            let _ = call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 23);
            let _ = call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 24);
            assert_eq!(call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 31), E_NOTIMPL);
            assert_eq!(call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 32), E_NOTIMPL);
            let _ = call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 35);
        }

        let missing = DEVICE_MISSING.get().unwrap().lock().unwrap();
        let absent: Vec<_> = [
            "Queue.Wait",
            "Queue.Suspend",
            "Queue.Resume",
            "Queue.CopyPageMappingsBatchX",
            "Queue.PresentX",
            "Queue.ExecuteCommandListsX",
        ]
        .into_iter()
        .filter(|label| !missing.contains(label))
        .collect();
        assert!(absent.is_empty(), "methods did not log by name: {absent:?}");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn console_queue_slots_26_and_28_copy_the_description() {
        let mut queue = test_queue(std::ptr::null_mut());
        for slot in [26, 28] {
            let mut desc = CommandQueueDesc::default();
            // SAFETY: the queue and writable description remain live.
            unsafe {
                let _ = call_queue_slot(
                    &mut queue,
                    std::ptr::from_mut(&mut desc).addr(),
                    0,
                    0,
                    0,
                    0,
                    slot,
                );
            }
            assert_eq!(
                desc,
                CommandQueueDesc {
                    kind: 2,
                    node_mask: 1,
                    ..CommandQueueDesc::default()
                },
                "slot {slot}"
            );
        }
    }

    #[test]
    fn the_console_list_description_is_the_documented_layout() {
        assert_eq!(std::mem::size_of::<CommandListDesc>(), 16);
        assert_eq!(std::mem::offset_of!(CommandListDesc, kind), 0);
        assert_eq!(std::mem::offset_of!(CommandListDesc, flags), 4);
        assert_eq!(std::mem::offset_of!(CommandListDesc, nodes), 8);
        assert_eq!(std::mem::offset_of!(CommandListDesc, barrier_batch), 12);
    }

    #[test]
    fn console_list_flags_are_decoded_without_passing_the_unknown_bits() {
        assert!(console_list_flags_note(0).contains("NONE"));
        assert!(console_list_flags_note(1).contains("ENABLE_IB_CHAINING"));
        let observed = console_list_flags_note(0x6);
        assert!(observed.contains("0x6"));
        assert!(observed.contains("ENABLE_IB_CHAINING"));
        assert!(observed.contains("clear"));
        assert!(observed.contains("unrecovered"));
    }

    #[test]
    fn frame_intervals_default_to_sixty_hertz() {
        assert_eq!(frame_interval_from_us(0), Duration::from_micros(16_667));
        assert_eq!(
            frame_interval_from_us(33_333),
            Duration::from_micros(33_333)
        );
        assert_eq!(frame_slot(0), 0);
        assert_eq!(frame_slot(2), 2);
        assert_eq!(frame_slot(99), 7);
    }

    #[test]
    fn frame_statistics_report_zero_without_a_host_statistic() {
        let device = std::ptr::from_ref(device()).cast_mut();
        let mut count = 99u32;
        assert_eq!(
            get_frame_statistics(device, 7, 0, &mut count, std::ptr::null_mut()),
            S_OK
        );
        assert_eq!(count, 0);
    }

    #[test]
    fn a_scheduled_offset_is_recorded_for_its_kind() {
        let device = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            schedule_frame_event(device, 7, 1234, std::ptr::null(), 0),
            S_OK
        );
        assert_eq!(FRAME_OFFSET_US[7].load(Ordering::Relaxed), 1234);
        FRAME_OFFSET_US[7].store(0, Ordering::Relaxed);
    }

    #[test]
    fn the_console_heap_description_is_the_host_layout() {
        assert_eq!(std::mem::size_of::<DescriptorHeapDesc>(), 16);
        assert_eq!(std::mem::offset_of!(DescriptorHeapDesc, kind), 0);
        assert_eq!(std::mem::offset_of!(DescriptorHeapDesc, count), 4);
        assert_eq!(std::mem::offset_of!(DescriptorHeapDesc, flags), 8);
        assert_eq!(std::mem::offset_of!(DescriptorHeapDesc, nodes), 12);
        assert_eq!(descriptor_kind_name(0), "CBV_SRV_UAV");
        assert_eq!(descriptor_kind_name(1), "SAMPLER");
        assert_eq!(descriptor_kind_name(3), "DSV");
    }

    #[test]
    fn a_placed_heap_record_translates_its_cpu_handle() {
        let record = HeapRecord {
            start: 0x1000_0000,
            host_start: 0x2000_0000,
            host_count: 8,
            shadow_count: 4,
            logical_count: 16,
            stride: 32,
        };
        register_heap(record);
        let (host, found) = view_handle("test", 0x1000_0000 + 3 * 32).expect("owned handle");
        assert_eq!(found.host_start, 0x2000_0000);
        assert_eq!(found.stride, 32);
        assert_eq!(host, 0x2000_0000 + 3 * 32);
        assert!(view_handle("test", 0x1000_0000 + 4 * 32).is_none());
        assert!(view_handle("test", 0x1000_0000 + 15 * 32).is_none());
        assert!(heap_for_handle(0x1000_0000 + 16 * 32).is_none());
        unregister_heap(0x1000_0000, 0x2000_0000);
        assert!(heap_for_handle(0x1000_0000).is_none());
    }

    #[test]
    fn a_placed_view_copy_writes_only_the_32_byte_slot() {
        let mut host = [0u8; 64];
        let shadow = [0u8; 64];
        host[..32].fill(0x5a);
        let record = HeapRecord {
            start: shadow.as_ptr() as u64,
            host_start: host.as_ptr() as u64,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
        };
        copy_view_to_shadow(record, host.as_ptr() as u64, shadow.as_ptr() as u64);
        assert_eq!(&shadow[..32], &[0x5a; 32]);
        assert_eq!(&shadow[32..], &[0u8; 32]);
    }

    #[repr(C)]
    struct FakeHost {
        vtable: *const usize,
        storage: [usize; 32],
    }

    static FAKE_CBV_DESC: AtomicU64 = AtomicU64::new(0);
    static FAKE_CBV_HANDLE: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_RESOURCE: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_COUNTER: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_DESC: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_HANDLE: AtomicU64 = AtomicU64::new(0);

    extern "system" fn fake_cbv(_this: *mut c_void, desc: *const c_void, handle: u64) {
        FAKE_CBV_DESC.store(desc as usize as u64, Ordering::Relaxed);
        FAKE_CBV_HANDLE.store(handle, Ordering::Relaxed);
        let pattern = [0xCBu8; 32];
        // SAFETY: the test passes a 32-byte shadow slot.
        unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), handle as *mut u8, 32) };
    }

    extern "system" fn fake_uav(
        _this: *mut c_void,
        resource: *mut c_void,
        counter: *mut c_void,
        desc: *const c_void,
        handle: u64,
    ) {
        FAKE_UAV_RESOURCE.store(resource as usize as u64, Ordering::Relaxed);
        FAKE_UAV_COUNTER.store(counter as usize as u64, Ordering::Relaxed);
        FAKE_UAV_DESC.store(desc as usize as u64, Ordering::Relaxed);
        FAKE_UAV_HANDLE.store(handle, Ordering::Relaxed);
        let pattern = [0xAAu8; 32];
        // SAFETY: the test passes a 32-byte shadow slot.
        unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), handle as *mut u8, 32) };
    }

    fn fake_device() -> (DeviceObject, Box<FakeHost>) {
        let mut fake_host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 32],
        });
        fake_host.storage[pc::device::CREATE_CONSTANT_BUFFER_VIEW] = fake_cbv as *const () as usize;
        fake_host.storage[pc::device::CREATE_UNORDERED_ACCESS_VIEW] =
            fake_uav as *const () as usize;
        fake_host.vtable = fake_host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: std::ptr::null_mut(),
            refs: AtomicUsize::new(1),
        };
        device.host = &*fake_host as *const FakeHost as *mut c_void;
        (device, fake_host)
    }

    #[test]
    fn a_cbv_call_passes_desc_then_handle_and_writes_the_shadow() {
        let (mut device, _host) = fake_device();
        let shadow = [0u8; 64];
        let start = shadow.as_ptr() as u64;
        let record = HeapRecord {
            start,
            host_start: start,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
        };
        register_heap(record);
        let desc_words = [0x11u32; 4];
        let desc = desc_words.as_ptr() as *const c_void;
        let handle = start + 32;
        let result = create_constant_buffer_view(&mut device, desc, handle);
        assert_eq!(result, 0);
        assert_eq!(FAKE_CBV_DESC.load(Ordering::Relaxed), desc as usize as u64);
        assert_eq!(FAKE_CBV_HANDLE.load(Ordering::Relaxed), handle);
        assert_eq!(&shadow[32..64], &[0xCBu8; 32]);
        assert_eq!(&shadow[..32], &[0u8; 32]);
        unregister_heap(start, start);
    }

    #[test]
    fn a_uav_call_passes_resource_counter_desc_then_handle_and_writes_the_shadow() {
        let (mut device, _host) = fake_device();
        let shadow = [0u8; 64];
        let start = shadow.as_ptr() as u64;
        let record = HeapRecord {
            start,
            host_start: start,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
        };
        register_heap(record);
        let desc_words = [0x22u32; 4];
        let desc = desc_words.as_ptr() as *const c_void;
        let handle = start;
        let host_marker = 0u8;
        let host_marker_ptr = &host_marker as *const u8 as *mut c_void;
        let mut resource = ResourceObject {
            vtable: resource_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            desc: ResourceDesc::default(),
            host: host_marker_ptr,
            device: std::ptr::null_mut(),
            title_address: 0,
            gpu_address: 0,
        };
        let result = create_unordered_access_view(
            &mut device,
            &mut resource,
            std::ptr::null_mut(),
            desc,
            handle,
        );
        assert_eq!(result, 0);
        assert_eq!(
            FAKE_UAV_RESOURCE.load(Ordering::Relaxed),
            host_marker_ptr as usize as u64
        );
        assert_eq!(FAKE_UAV_COUNTER.load(Ordering::Relaxed), 0);
        assert_eq!(FAKE_UAV_DESC.load(Ordering::Relaxed), desc as usize as u64);
        assert_eq!(FAKE_UAV_HANDLE.load(Ordering::Relaxed), handle);
        assert_eq!(&shadow[..32], &[0xAAu8; 32]);
        assert_eq!(&shadow[32..], &[0u8; 32]);
        unregister_heap(start, start);
    }

    #[test]
    fn the_instrument_increment_size_is_zero_not_a_stride() {
        let device = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(get_descriptor_handle_increment_size(device, 0), 0);
    }

    #[test]
    fn the_instrument_heap_creation_fails_by_name() {
        let desc = DescriptorHeapDesc {
            kind: 0,
            count: 64,
            flags: DESCRIPTOR_HEAP_SHADER_VISIBLE,
            nodes: 1,
        };
        let mut heap: *mut c_void = std::ptr::null_mut();
        let device = std::ptr::from_ref(device()).cast_mut();
        assert_eq!(
            create_descriptor_heap(device, &desc, std::ptr::null(), &mut heap),
            E_NOTIMPL
        );
        assert!(heap.is_null());
    }

    #[test]
    fn the_host_view_heap_caps_at_one_million() {
        let mut desc = DescriptorHeapDesc {
            kind: 0,
            count: 1_245_184,
            flags: DESCRIPTOR_HEAP_SHADER_VISIBLE,
            nodes: 1,
        };
        assert_eq!(descriptor_host_count(&desc), (1_000_000, true));
        desc.flags = 0;
        assert_eq!(descriptor_host_count(&desc), (1_245_184, false));
        desc.flags = DESCRIPTOR_HEAP_SHADER_VISIBLE;
        desc.kind = 1;
        assert_eq!(descriptor_host_count(&desc), (1_245_184, false));
        desc.kind = 0;
        desc.count = 64;
        assert_eq!(descriptor_host_count(&desc), (64, false));
    }

    #[test]
    fn the_console_resource_description_is_fifty_six_bytes() {
        assert_eq!(std::mem::size_of::<ResourceDesc>(), 56);
        assert_eq!(std::mem::offset_of!(ResourceDesc, alignment), 8);
        assert_eq!(std::mem::offset_of!(ResourceDesc, width), 16);
        assert_eq!(std::mem::offset_of!(ResourceDesc, height), 24);
        assert_eq!(std::mem::offset_of!(ResourceDesc, layout), 44);
        assert_eq!(std::mem::offset_of!(ResourceDesc, flags), 48);
    }

    #[test]
    fn resource_flags_decide_the_placement_class() {
        let mut desc = ResourceDesc {
            dimension: 1,
            width: 4096,
            height: 1,
            mip_levels: 1,
            ..ResourceDesc::default()
        };
        assert_eq!(resource_class(&desc).0, ResourceClass::ReadOccasionally);
        desc.dimension = 3;
        assert_eq!(resource_class(&desc).0, ResourceClass::ReadOccasionally);
        for flag in [0x1, 0x2, 0x4] {
            desc.flags = flag;
            assert_eq!(resource_class(&desc).0, ResourceClass::WriteHeavy);
        }
        desc.flags = 0;
        desc.dimension = 0;
        assert_eq!(resource_class(&desc).0, ResourceClass::Unclassified);
    }

    #[test]
    fn host_descriptions_clean_the_console_layout_and_flags() {
        let console = ResourceDesc {
            dimension: 1,
            width: 4096,
            height: 1,
            mip_levels: 1,
            layout: 0x101,
            flags: 0x8000_0001,
            format: 118,
            ..ResourceDesc::default()
        };
        let host = host_resource_desc(&console);
        assert_eq!(host.layout, 1, "a buffer is ROW_MAJOR");
        assert_eq!(host.flags, 0x1, "console-only flag bits dropped");
        assert_eq!(host.format, 45, "console 118 has a host stand-in");
        assert_eq!(host.sample_count, 1, "a console zero means one sample");
        assert_eq!(host.sample_quality, 0, "one sample has quality zero");
        let texture = ResourceDesc {
            dimension: 3,
            layout: 0x101,
            ..console
        };
        assert_eq!(
            host_resource_desc(&texture).layout,
            0,
            "a texture is UNKNOWN"
        );
    }

    #[test]
    fn the_instrument_placed_resource_is_not_faked() {
        let desc = ResourceDesc {
            dimension: 1,
            width: 64,
            height: 1,
            mip_levels: 1,
            ..ResourceDesc::default()
        };
        let device = std::ptr::from_ref(device()).cast_mut();
        let mut resource: *mut c_void = std::ptr::null_mut();
        // A zero address is refused before the host is asked.
        assert_eq!(
            create_placed_resource_x(
                device,
                0,
                &desc,
                0xffff_ffff,
                std::ptr::null(),
                std::ptr::null(),
                &mut resource
            ),
            E_NOTIMPL
        );
        assert!(resource.is_null());
    }

    #[test]
    fn a_null_or_foreign_allocator_is_refused_before_the_host() {
        let desc = CommandListDesc {
            kind: 2,
            flags: 2,
            nodes: 1,
            barrier_batch: 0,
        };
        let instrument = std::ptr::from_ref(device()).cast_mut();
        let mut list: *mut c_void = std::ptr::null_mut();
        assert_eq!(
            create_command_list_x(
                instrument,
                &desc,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                &mut list
            ),
            E_INVALIDARG
        );
        assert!(list.is_null());
        assert_eq!(
            create_command_list_x(
                instrument,
                &desc,
                std::ptr::dangling_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                &mut list
            ),
            E_INVALIDARG
        );
        assert!(list.is_null());
    }

    #[test]
    fn a_list_and_allocator_kind_mismatch_names_both() {
        let allocator = Box::new(AllocatorObject {
            vtable: std::ptr::null(),
            bits: 0,
            refs: AtomicU32::new(1),
            kind: 0,
            host_kind: 0,
            host: std::ptr::null_mut(),
            device: std::ptr::null_mut(),
        });
        let allocator = Box::into_raw(allocator);
        allocator_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(allocator as usize);
        let desc = CommandListDesc {
            kind: 2,
            flags: 2,
            nodes: 1,
            barrier_batch: 0,
        };
        let instrument = std::ptr::from_ref(device()).cast_mut();
        let mut list: *mut c_void = std::ptr::null_mut();
        assert_eq!(
            create_command_list_x(
                instrument,
                &desc,
                allocator as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                &mut list
            ),
            E_INVALIDARG
        );
        assert!(list.is_null());
        allocator_registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(allocator as usize));
        // SAFETY: the registry no longer holds it and nothing else does.
        unsafe { drop(Box::from_raw(allocator)) };
    }

    #[test]
    fn console_slot_127_calls_create_committed_resource3_in_order() {
        // The named PC slot and the console mapping are pinned.
        assert_eq!(pc::device::CREATE_COMMITTED_RESOURCE, 27);
        assert_eq!(pc::device::CREATE_COMMITTED_RESOURCE_3, 76);
        assert_eq!(
            device_vtable().0[127],
            create_committed_resource3 as *const () as usize
        );

        static FAKE3: Mutex<[usize; 11]> = Mutex::new([0; 11]);
        static FAKE3_DESC: Mutex<[usize; 8]> = Mutex::new([0; 8]);
        static QI_OK: AtomicU64 = AtomicU64::new(0);
        static FAKE_RESOURCE: AtomicU64 = AtomicU64::new(0);

        #[repr(C)]
        struct FakeResource {
            vtable: *const usize,
            storage: [usize; 16],
        }
        extern "system" fn fake_release(_this: *mut c_void) -> u32 {
            1
        }
        extern "system" fn fake_gpu_address(_this: *mut c_void) -> u64 {
            0xfeed
        }
        extern "system" fn fake_qi(
            this: *mut c_void,
            iid: *const [u8; 16],
            out: *mut *mut c_void,
        ) -> i32 {
            let expected = unsafe {
                std::slice::from_raw_parts(
                    &IID_ID3D12_DEVICE10 as *const Guid as *const u8,
                    std::mem::size_of::<Guid>(),
                )
            };
            // SAFETY: the host query passes a 16-byte IID.
            let given = unsafe { std::slice::from_raw_parts(iid as *const u8, 16) };
            QI_OK.store(u64::from(given == expected), Ordering::Relaxed);
            // SAFETY: checked non-null in the caller.
            unsafe { out.write(this) };
            S_OK
        }
        extern "system" fn fake_create3(
            this: *mut c_void,
            heap: *const HeapProperties,
            heap_flags: u32,
            desc: *const ResourceDesc1,
            layout: u32,
            clear: *const c_void,
            protected: *mut c_void,
            castable_count: u32,
            castable: *const u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32 {
            // SAFETY: the test passes a full description.
            let desc = unsafe { &*desc };
            *FAKE3.lock().unwrap_or_else(|error| error.into_inner()) = [
                this as usize,
                heap as usize,
                heap_flags as usize,
                desc as *const ResourceDesc1 as usize,
                layout as usize,
                clear as usize,
                protected as usize,
                castable_count as usize,
                castable as usize,
                iid as usize,
                out as usize,
            ];
            *FAKE3_DESC.lock().unwrap_or_else(|error| error.into_inner()) = [
                desc.desc.dimension as usize,
                desc.desc.width as usize,
                desc.desc.height as usize,
                desc.desc.format as usize,
                desc.desc.flags as usize,
                desc.mip_region[0] as usize,
                desc.mip_region[1] as usize,
                desc.mip_region[2] as usize,
            ];
            // SAFETY: checked non-null in the caller.
            unsafe { out.write(FAKE_RESOURCE.load(Ordering::Relaxed) as usize as *mut c_void) };
            S_OK
        }

        #[repr(C)]
        struct FakeHost {
            vtable: *const usize,
            storage: [usize; 96],
        }

        let mut host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 96],
        });
        host.storage[pc::object::RELEASE] = fake_release as *const () as usize;
        host.storage[pc::device::QUERY_INTERFACE] = fake_qi as *const () as usize;
        host.storage[pc::device::CREATE_COMMITTED_RESOURCE_3] = fake_create3 as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: &*host as *const FakeHost as *mut c_void,
            refs: AtomicUsize::new(1),
        };
        let heap = HeapProperties {
            heap_type: 1,
            ..HeapProperties::default()
        };
        let desc = ResourceDesc {
            dimension: 3,
            width: 1920,
            height: 1080,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 0,
            sample_count: 1,
            layout: 0,
            flags: 0x8,
            ..ResourceDesc::default()
        };
        let iid = IID_ID3D12_RESOURCE;
        let mut resource = Box::new(FakeResource {
            vtable: std::ptr::null(),
            storage: [0; 16],
        });
        resource.storage[pc::resource::GET_GPU_VIRTUAL_ADDRESS] =
            fake_gpu_address as *const () as usize;
        resource.vtable = resource.storage.as_ptr();
        FAKE_RESOURCE.store(
            &*resource as *const FakeResource as usize as u64,
            Ordering::Relaxed,
        );
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = create_committed_resource3(
            &mut device,
            &heap,
            8,
            &desc,
            2,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            &iid,
            &mut out,
        );
        assert_eq!(hr, S_OK);
        assert_eq!(QI_OK.load(Ordering::Relaxed), 1);
        let call = *FAKE3.lock().unwrap_or_else(|error| error.into_inner());
        assert_eq!(call[0], &*host as *const FakeHost as usize);
        assert_eq!(call[1], &heap as *const HeapProperties as usize);
        assert_eq!(call[2], 8);
        assert_eq!(call[4], 2);
        assert_eq!(call[7], 0);
        assert_eq!(call[9], &iid as *const Guid as usize);
        let wrapper = out as *mut ResourceObject;
        assert!(!wrapper.is_null());
        // SAFETY: the wrapper is the console object `finish_resource` made.
        unsafe {
            assert_eq!(
                (*wrapper).host,
                &*resource as *const FakeResource as *mut c_void
            );
            assert_eq!((*wrapper).gpu_address, 0xfeed);
            assert_eq!((*wrapper).vtable, resource_vtable().0.as_ptr());
            unregister_resource(wrapper);
            drop(Box::from_raw(wrapper));
        }
        let shape = *FAKE3_DESC.lock().unwrap_or_else(|error| error.into_inner());
        assert_eq!(shape[0], 3);
        assert_eq!(shape[1], 1920);
        assert_eq!(shape[2], 1080);
        assert_eq!(shape[4], 0x8);
        assert_eq!(&shape[5..], &[0, 0, 0]);
    }

    #[test]
    fn console_slot_127_falls_back_to_committed_resource_in_common() {
        static FALLBACK: Mutex<[usize; 8]> = Mutex::new([0; 8]);
        static FALLBACK_RESOURCE: AtomicU64 = AtomicU64::new(0);

        #[repr(C)]
        struct FakeResource {
            vtable: *const usize,
            storage: [usize; 16],
        }
        extern "system" fn fake_gpu_address(_this: *mut c_void) -> u64 {
            0xbeef
        }
        extern "system" fn fake_absent(
            _this: *mut c_void,
            _iid: *const [u8; 16],
            out: *mut *mut c_void,
        ) -> i32 {
            // SAFETY: the caller passes an out pointer.
            unsafe { out.write(std::ptr::null_mut()) };
            E_NOINTERFACE
        }
        extern "system" fn fake_create(
            this: *mut c_void,
            heap: *const HeapProperties,
            heap_flags: u32,
            desc: *const ResourceDesc,
            state: u32,
            clear: *const c_void,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32 {
            *FALLBACK.lock().unwrap_or_else(|error| error.into_inner()) = [
                this as usize,
                heap as usize,
                heap_flags as usize,
                desc as usize,
                state as usize,
                clear as usize,
                iid as usize,
                out as usize,
            ];
            // SAFETY: checked non-null in the caller.
            unsafe { out.write(FALLBACK_RESOURCE.load(Ordering::Relaxed) as usize as *mut c_void) };
            S_OK
        }

        #[repr(C)]
        struct FakeHost {
            vtable: *const usize,
            storage: [usize; 32],
        }

        let mut host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 32],
        });
        host.storage[pc::device::QUERY_INTERFACE] = fake_absent as *const () as usize;
        host.storage[pc::device::CREATE_COMMITTED_RESOURCE] = fake_create as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: &*host as *const FakeHost as *mut c_void,
            refs: AtomicUsize::new(1),
        };
        let heap = HeapProperties {
            heap_type: 1,
            ..HeapProperties::default()
        };
        let desc = ResourceDesc {
            dimension: 3,
            width: 1920,
            height: 1080,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 0,
            sample_count: 1,
            layout: 0,
            flags: 0x8,
            ..ResourceDesc::default()
        };
        let iid = IID_ID3D12_RESOURCE;
        let mut resource = Box::new(FakeResource {
            vtable: std::ptr::null(),
            storage: [0; 16],
        });
        resource.storage[pc::resource::GET_GPU_VIRTUAL_ADDRESS] =
            fake_gpu_address as *const () as usize;
        resource.vtable = resource.storage.as_ptr();
        FALLBACK_RESOURCE.store(
            &*resource as *const FakeResource as usize as u64,
            Ordering::Relaxed,
        );
        let mut out: *mut c_void = std::ptr::null_mut();
        let before = COMMITTED3_FALLBACKS.load(Ordering::Relaxed);
        let hr = create_committed_resource3(
            &mut device,
            &heap,
            8,
            &desc,
            2,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            &iid,
            &mut out,
        );
        assert_eq!(hr, S_OK);
        assert!(COMMITTED3_FALLBACKS.load(Ordering::Relaxed) > before);
        let call = *FALLBACK.lock().unwrap_or_else(|error| error.into_inner());
        assert_eq!(call[0], device.host as usize);
        assert_eq!(call[1], &heap as *const HeapProperties as usize);
        assert_eq!(call[2], 8);
        assert_eq!(call[4], 0);
        assert_eq!(call[6], &iid as *const Guid as usize);
        let wrapper = out as *mut ResourceObject;
        assert!(!wrapper.is_null());
        // SAFETY: the wrapper is the console object `finish_resource` made.
        unsafe {
            assert_eq!(
                (*wrapper).host,
                &*resource as *const FakeResource as *mut c_void
            );
            assert_eq!((*wrapper).gpu_address, 0xbeef);
            assert_eq!((*wrapper).vtable, resource_vtable().0.as_ptr());
            unregister_resource(wrapper);
            drop(Box::from_raw(wrapper));
        }
    }

    #[test]
    fn the_pc_device_slots_are_the_sdk_order() {
        // `d3d12.h` 10.0.26100.0. The `#if _MSC_VER` / `#else` pairs for the
        // struct-returning methods are one slot each, not two.
        assert_eq!(pc::device::GET_NODE_COUNT, 7);
        assert_eq!(pc::device::CREATE_COMMAND_QUEUE, 8);
        assert_eq!(pc::device::CREATE_COMMAND_ALLOCATOR, 9);
        assert_eq!(pc::device::CREATE_COMMAND_LIST, 12);
        assert_eq!(pc::device::CHECK_FEATURE_SUPPORT, 13);
        assert_eq!(pc::device::CREATE_DESCRIPTOR_HEAP, 14);
        assert_eq!(pc::device::GET_DESCRIPTOR_HANDLE_INCREMENT_SIZE, 15);
        assert_eq!(pc::device::CREATE_ROOT_SIGNATURE, 16);
        assert_eq!(pc::device::CREATE_CONSTANT_BUFFER_VIEW, 17);
        assert_eq!(pc::device::CREATE_SHADER_RESOURCE_VIEW, 18);
        assert_eq!(pc::device::CREATE_UNORDERED_ACCESS_VIEW, 19);
        assert_eq!(pc::device::CREATE_RENDER_TARGET_VIEW, 20);
        assert_eq!(pc::device::CREATE_DEPTH_STENCIL_VIEW, 21);
        assert_eq!(pc::device::GET_RESOURCE_ALLOCATION_INFO, 25);
        assert_eq!(pc::device::GET_CUSTOM_HEAP_PROPERTIES, 26);
        assert_eq!(pc::device::CREATE_COMMITTED_RESOURCE, 27);
        assert_eq!(pc::device::CREATE_HEAP, 28);
        assert_eq!(pc::device::CREATE_PLACED_RESOURCE, 29);
        assert_eq!(pc::device::CREATE_FENCE, 36);
        assert_eq!(pc::device::GET_DEVICE_REMOVED_REASON, 37);
        assert_eq!(pc::device::CREATE_QUERY_HEAP, 39);
        assert_eq!(pc::device::CREATE_COMMAND_SIGNATURE, 41);
        assert_eq!(pc::device::OPEN_EXISTING_HEAP_FROM_ADDRESS, 48);
        assert_eq!(pc::device::OPEN_EXISTING_HEAP_FROM_ADDRESS_1, 81);
    }
}
