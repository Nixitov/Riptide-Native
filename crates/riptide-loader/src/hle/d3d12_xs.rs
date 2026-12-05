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

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW,
};

use riptide_render::pso::{
    ComputePipelineDesc, GraphicsPipelineDesc, PipelineDevice, RootSignatureDesc,
};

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
const IID_ID3D12_QUERY_HEAP: Guid = Guid {
    data1: 0x0d96_58ae,
    data2: 0xed45,
    data3: 0x469e,
    data4: [0xa6, 0x1d, 0x97, 0x0e, 0xc5, 0x83, 0xca, 0xb4],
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
const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IDXGI_ADAPTER: Guid = Guid {
    data1: 0x2411_e7e1,
    data2: 0x12ac,
    data3: 0x4ccf,
    data4: [0xbd, 0x14, 0x97, 0x98, 0xe8, 0x53, 0x4d, 0xc0],
};
const IID_IDXGI_OUTPUT: Guid = Guid {
    data1: 0xae02_eedb,
    data2: 0xc735,
    data3: 0x4690,
    data4: [0x8d, 0x52, 0x5a, 0x8d, 0xc2, 0x02, 0x13, 0xaa],
};
const IID_IDXGI_FACTORY1: Guid = Guid {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};
const E_POINTER: i32 = 0x8000_4003_u32 as i32;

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
        /// `ID3D12Device8` (`0x360`): `GetResourceAllocationInfo2`.
        pub const GET_RESOURCE_ALLOCATION_INFO_2: usize = 108;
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
        pub const DRAW_INSTANCED: usize = 12;
        pub const DRAW_INDEXED_INSTANCED: usize = 13;
        pub const DISPATCH: usize = 14;
        pub const COPY_BUFFER_REGION: usize = 15;
        pub const COPY_TEXTURE_REGION: usize = 16;
        pub const COPY_RESOURCE: usize = 17;
        pub const IA_SET_PRIMITIVE_TOPOLOGY: usize = 20;
        pub const OM_SET_STENCIL_REF: usize = 24;
        pub const RESOURCE_BARRIER: usize = 26;
        pub const CLEAR_DEPTH_STENCIL_VIEW: usize = 47;
        pub const CLEAR_RENDER_TARGET_VIEW: usize = 48;
        pub const DISCARD_RESOURCE: usize = 51;
        pub const BEGIN_QUERY: usize = 52;
        pub const END_QUERY: usize = 53;
        pub const RESOLVE_QUERY_DATA: usize = 54;
        pub const SET_PREDICATION: usize = 55;
        pub const SET_PIPELINE_STATE: usize = 25;
        pub const SET_DESCRIPTOR_HEAPS: usize = 28;
        pub const SET_COMPUTE_ROOT_SIGNATURE: usize = 29;
        pub const SET_GRAPHICS_ROOT_SIGNATURE: usize = 30;
        pub const SET_COMPUTE_ROOT_DESCRIPTOR_TABLE: usize = 31;
        pub const SET_GRAPHICS_ROOT_DESCRIPTOR_TABLE: usize = 32;
        pub const SET_COMPUTE_ROOT_32BIT_CONSTANT: usize = 33;
        pub const SET_GRAPHICS_ROOT_32BIT_CONSTANT: usize = 34;
        pub const SET_COMPUTE_ROOT_32BIT_CONSTANTS: usize = 35;
        pub const SET_GRAPHICS_ROOT_32BIT_CONSTANTS: usize = 36;
        pub const RS_SET_VIEWPORTS: usize = 21;
        pub const RS_SET_SCISSOR_RECTS: usize = 22;
        pub const OM_SET_BLEND_FACTOR: usize = 23;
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

static LEAKED_HOST_OBJECTS: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

unsafe fn host_release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    if std::env::var_os("RIPTIDE_LEAK_HOST_OBJECTS").is_some() {
        // Diagnostic: never free a host object, so a use-after-free on the GPU
        // or in the descriptor writes cannot happen. A run that still removes
        // the device excludes immediate release as the cause.
        LEAKED_HOST_OBJECTS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(object as usize);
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

fn debug_layer_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("RIPTIDE_D3D12_DEBUG")
            .and_then(|value| value.to_str().map(str::to_owned))
            .is_some_and(|value| value == "1")
    })
}

const IID_ID3D12_DEBUG: Guid = Guid {
    data1: 0x3444_88b7,
    data2: 0x6846,
    data3: 0x474b,
    data4: [0xb9, 0x89, 0xf0, 0x27, 0x44, 0x82, 0x45, 0xe0],
};
const IID_ID3D12_INFO_QUEUE: Guid = Guid {
    data1: 0x0742_a90b,
    data2: 0xc387,
    data3: 0x483f,
    data4: [0xb9, 0x46, 0x30, 0xa7, 0xe4, 0xe6, 0x14, 0x58],
};

/// `D3D12_MESSAGE` from `d3d12sdklayers.h`.
#[repr(C)]
struct D3D12Message {
    category: u32,
    severity: u32,
    id: i32,
    description: *const u8,
    description_len: usize,
}

/// Enables the D3D12 debug layer before the device exists. Its absence (the
/// optional Graphics Tools feature) is reported, not fatal: the run continues
/// without validation messages.
fn enable_debug_layer() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let name: Vec<u16> = "d3d12.dll\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated wide name.
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module.is_null() {
            eprintln!("D3D12-DEBUG d3d12.dll did not load");
            return;
        }
        // SAFETY: a NUL-terminated export name.
        let Some(get_debug) =
            (unsafe { GetProcAddress(module, c"D3D12GetDebugInterface".as_ptr().cast()) })
        else {
            eprintln!("D3D12-DEBUG D3D12GetDebugInterface missing");
            return;
        };
        // SAFETY: the export has the documented D3D12GetDebugInterface signature.
        let get_debug: unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(get_debug) };
        let mut debug: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { get_debug(&IID_ID3D12_DEBUG, &mut debug) };
        if hr < 0 || debug.is_null() {
            eprintln!("D3D12-DEBUG unavailable hr={:#x}", hr as u32);
            return;
        }
        // SAFETY: ID3D12Debug::EnableDebugLayer is slot 3.
        let enable = unsafe { host_method::<unsafe extern "system" fn(*mut c_void)>(debug, 3) };
        unsafe { enable(debug) };
        unsafe { host_release(debug) };
        eprintln!("D3D12-DEBUG layer enabled");
    });
}

fn info_queue(device: *mut c_void) -> Option<*mut c_void> {
    if device.is_null() {
        return None;
    }
    // SAFETY: IUnknown::QueryInterface is slot 0.
    let query = unsafe {
        host_method::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32>(
            device, 0,
        )
    };
    let mut queue: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { query(device, &IID_ID3D12_INFO_QUEUE, &mut queue) };
    (hr >= 0 && !queue.is_null()).then_some(queue)
}

/// `ID3D12InfoQueue::GetNumStoredMessages` (vtable slot 8).
fn info_queue_count(device: *mut c_void) -> u64 {
    let Some(queue) = info_queue(device) else {
        return 0;
    };
    // SAFETY: slot 8 is GetNumStoredMessages.
    let count =
        unsafe { host_method::<unsafe extern "system" fn(*mut c_void) -> u64>(queue, 8)(queue) };
    unsafe { host_release(queue) };
    count
}

/// Prints the messages the debug layer stored since `from`. `GetMessage` is
/// vtable slot 5; a null message returns the byte length.
fn dump_info_queue(device: *mut c_void, from: u64) {
    let Some(queue) = info_queue(device) else {
        eprintln!("D3D12-INFOQUEUE unavailable (debug layer not active)");
        return;
    };
    // SAFETY: slots 8 (count) and 5 (GetMessage) of ID3D12InfoQueue.
    let count =
        unsafe { host_method::<unsafe extern "system" fn(*mut c_void) -> u64>(queue, 8)(queue) };
    let get = unsafe {
        host_method::<
            unsafe extern "system" fn(*mut c_void, u64, *mut D3D12Message, *mut usize) -> i32,
        >(queue, 5)
    };
    eprintln!("D3D12-INFOQUEUE messages={count} from={from}");
    for index in from..count {
        let mut len = 0usize;
        let hr = unsafe { get(queue, index, std::ptr::null_mut(), &mut len) };
        if hr < 0 || len == 0 {
            continue;
        }
        let mut buffer = vec![0u8; len];
        let message = buffer.as_mut_ptr() as *mut D3D12Message;
        if unsafe { get(queue, index, message, &mut len) } < 0 {
            continue;
        }
        // SAFETY: GetMessage filled the fixed header and points into the buffer.
        let message = unsafe { &*message };
        let bytes =
            unsafe { std::slice::from_raw_parts(message.description, message.description_len) };
        let text = String::from_utf8_lossy(bytes);
        let severity = match message.severity {
            0 => "CORRUPTION",
            1 => "ERROR",
            2 => "WARNING",
            3 => "INFO",
            _ => "MESSAGE",
        };
        eprintln!(
            "D3D12-INFOQUEUE severity={severity} id={} category={} {}",
            message.id,
            message.category,
            text.trim_end_matches('\0')
        );
    }
    unsafe { host_release(queue) };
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

type HostAddRef = unsafe extern "system" fn(*mut c_void) -> u32;
type HostGetAdapterLuid = unsafe extern "system" fn(*mut c_void, *mut u64) -> u64;
type HostCreateDXGIFactory1 = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
type HostEnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type HostGetDesc1 = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type HostEnumOutputs = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type HostGetDisplayModeList =
    unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32, *mut c_void) -> i32;

/// The console `IDXGIDevice` the title gets from the D3D12 device. The host
/// D3D12 device does not implement it, so this is a thin wrapper over the real
/// host adapter for the device's LUID.
#[repr(C)]
struct DxgiDeviceObject {
    vtable: *const usize,
    refs: AtomicU32,
    adapter: *mut c_void,
}

/// A console `IDXGIAdapter` wrapper around the real host adapter. The title
/// calls console slot 7 (`EnumOutputs`), which is PC slot 7 too.
#[repr(C)]
struct DxgiAdapterObject {
    vtable: *const usize,
    refs: AtomicU32,
    host: *mut c_void,
}

/// A console `IDXGIOutput` wrapper. The title calls console slot 21, which is
/// the display-mode list: 32-byte `DXGI_MODE_DESC` entries and a 120 Hz test at
/// `+8`. It maps to the host's PC slot 8 (`GetDisplayModeList`).
#[repr(C)]
struct DxgiOutputObject {
    vtable: *const usize,
    refs: AtomicU32,
    host: *mut c_void,
}

struct DxgiDeviceVTable([usize; 16]);
struct DxgiAdapterVTable([usize; 16]);
struct DxgiOutputVTable([usize; 32]);
// SAFETY: function addresses only.
unsafe impl Sync for DxgiDeviceVTable {}
unsafe impl Sync for DxgiAdapterVTable {}
unsafe impl Sync for DxgiOutputVTable {}

static DXGI_DEVICE_TABLE: OnceLock<DxgiDeviceVTable> = OnceLock::new();
static DXGI_ADAPTER_TABLE: OnceLock<DxgiAdapterVTable> = OnceLock::new();
static DXGI_OUTPUT_TABLE: OnceLock<DxgiOutputVTable> = OnceLock::new();
static DXGI_SLOTS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();

fn dxgi_device_table() -> &'static DxgiDeviceVTable {
    DXGI_DEVICE_TABLE.get_or_init(|| {
        let mut table = [dxgi_missing as *const () as usize; 16];
        table[0] = dxgi_device_query as *const () as usize;
        table[1] = dxgi_add_ref as *const () as usize;
        table[2] = dxgi_device_release as *const () as usize;
        // Console slot 7: GetAdapter.
        table[7] = dxgi_device_get_adapter as *const () as usize;
        DxgiDeviceVTable(table)
    })
}

fn dxgi_adapter_table() -> &'static DxgiAdapterVTable {
    DXGI_ADAPTER_TABLE.get_or_init(|| {
        let mut table = [dxgi_missing as *const () as usize; 16];
        table[0] = dxgi_adapter_query as *const () as usize;
        table[1] = dxgi_add_ref as *const () as usize;
        table[2] = dxgi_adapter_release as *const () as usize;
        // Console slot 7: EnumOutputs (same as PC IDXGIAdapter slot 7).
        table[7] = dxgi_adapter_enum_outputs as *const () as usize;
        DxgiAdapterVTable(table)
    })
}

fn dxgi_output_table() -> &'static DxgiOutputVTable {
    DXGI_OUTPUT_TABLE.get_or_init(|| {
        let mut table = [dxgi_missing as *const () as usize; 32];
        table[0] = dxgi_output_query as *const () as usize;
        table[1] = dxgi_add_ref as *const () as usize;
        table[2] = dxgi_output_release as *const () as usize;
        // Console output slot 21: GetDisplayModeList.
        table[21] = dxgi_output_get_display_mode_list as *const () as usize;
        DxgiOutputVTable(table)
    })
}

fn log_dxgi_slot(slot: &'static str) {
    let mut set = DXGI_SLOTS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if set.insert(slot) {
        eprintln!("DXGI-SLOT {slot}");
    }
}

fn iid_bytes(iid: &Guid) -> [u8; 16] {
    // SAFETY: Guid is a C-layout 16-byte value with no padding.
    unsafe { *std::ptr::from_ref(iid).cast::<[u8; 16]>() }
}

extern "system" fn dxgi_missing(_this: *mut c_void) -> i32 {
    log_dxgi_slot("DXGI wrapper: unimplemented method");
    E_NOTIMPL
}

extern "system" fn dxgi_add_ref(this: *mut DxgiDeviceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: every wrapper starts with the same refcount field.
    unsafe { (*this).refs.fetch_add(1, Ordering::AcqRel) + 1 }
}

extern "system" fn dxgi_device_query(
    this: *mut DxgiDeviceObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() || iid.is_null() {
        return E_NOINTERFACE;
    }
    // SAFETY: the title passes a 16-byte IID.
    let bytes = unsafe { *iid };
    if bytes == iid_bytes(&IID_IUNKNOWN) || bytes == iid_bytes(&IID_IDXGI_DEVICE) {
        // SAFETY: checked non-null; the wrapper lives for the call.
        unsafe {
            (*this).refs.fetch_add(1, Ordering::AcqRel);
            out.write(this.cast());
        }
        log_dxgi_slot("IDXGIDevice.QueryInterface(IID_IDXGIDevice)");
        return S_OK;
    }
    E_NOINTERFACE
}

extern "system" fn dxgi_device_release(this: *mut DxgiDeviceObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the wrapper lives for the call.
    let object = unsafe { &*this };
    let refs = object.refs.fetch_sub(1, Ordering::AcqRel);
    if refs == 1 {
        if !object.adapter.is_null() {
            // SAFETY: the host adapter is a live COM object we own.
            unsafe { host_method::<HostRelease>(object.adapter, 2)(object.adapter) };
        }
        // SAFETY: the last reference; the box was made in `dxgi_device_new`.
        unsafe { drop(Box::from_raw(this)) };
        return 0;
    }
    refs.saturating_sub(1)
}

extern "system" fn dxgi_device_get_adapter(
    this: *mut DxgiDeviceObject,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() {
        return E_POINTER;
    }
    log_dxgi_slot("IDXGIDevice.GetAdapter (console slot 7)");
    // SAFETY: checked non-null; the wrapper lives for the call.
    let adapter = unsafe { (*this).adapter };
    let wrapper = dxgi_adapter_new(adapter);
    if wrapper.is_null() {
        return E_FAIL;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(wrapper) };
    S_OK
}

extern "system" fn dxgi_adapter_query(
    this: *mut DxgiAdapterObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() || iid.is_null() {
        return E_NOINTERFACE;
    }
    // SAFETY: the caller passes a 16-byte IID.
    let bytes = unsafe { *iid };
    if bytes == iid_bytes(&IID_IUNKNOWN) || bytes == iid_bytes(&IID_IDXGI_ADAPTER) {
        // SAFETY: checked non-null.
        unsafe {
            (*this).refs.fetch_add(1, Ordering::AcqRel);
            out.write(this.cast());
        }
        log_dxgi_slot("IDXGIAdapter.QueryInterface(IID_IDXGIAdapter)");
        return S_OK;
    }
    E_NOINTERFACE
}

extern "system" fn dxgi_adapter_release(this: *mut DxgiAdapterObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let object = unsafe { &*this };
    let refs = object.refs.fetch_sub(1, Ordering::AcqRel);
    if refs == 1 {
        if !object.host.is_null() {
            // SAFETY: the host adapter is a live COM object we own.
            unsafe { host_method::<HostRelease>(object.host, 2)(object.host) };
        }
        // SAFETY: the last reference; the box was made in `dxgi_adapter_new`.
        unsafe { drop(Box::from_raw(this)) };
        return 0;
    }
    refs.saturating_sub(1)
}

extern "system" fn dxgi_adapter_enum_outputs(
    this: *mut DxgiAdapterObject,
    index: u32,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() {
        return E_POINTER;
    }
    log_dxgi_slot("IDXGIAdapter.EnumOutputs (console slot 7)");
    // SAFETY: checked non-null; the wrapper lives for the call.
    let host = unsafe { (*this).host };
    let call = unsafe { host_method::<HostEnumOutputs>(host, 7) };
    let mut output: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host adapter, its method and our out pointer.
    let hr = unsafe { call(host, index, &mut output) };
    if hr < 0 || output.is_null() {
        return if hr < 0 { hr } else { E_FAIL };
    }
    let wrapper = Box::new(DxgiOutputObject {
        vtable: dxgi_output_table().0.as_ptr(),
        refs: AtomicU32::new(1),
        host: output,
    });
    // SAFETY: the box is new; the title gets the raw pointer.
    unsafe { out.write(Box::into_raw(wrapper).cast()) };
    S_OK
}

extern "system" fn dxgi_output_query(
    this: *mut DxgiOutputObject,
    iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    if this.is_null() || iid.is_null() {
        return E_NOINTERFACE;
    }
    // SAFETY: the caller passes a 16-byte IID.
    let bytes = unsafe { *iid };
    if bytes == iid_bytes(&IID_IUNKNOWN) || bytes == iid_bytes(&IID_IDXGI_OUTPUT) {
        // SAFETY: checked non-null.
        unsafe {
            (*this).refs.fetch_add(1, Ordering::AcqRel);
            out.write(this.cast());
        }
        log_dxgi_slot("IDXGIOutput.QueryInterface(IID_IDXGIOutput)");
        return S_OK;
    }
    E_NOINTERFACE
}

extern "system" fn dxgi_output_release(this: *mut DxgiOutputObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let object = unsafe { &*this };
    let refs = object.refs.fetch_sub(1, Ordering::AcqRel);
    if refs == 1 {
        if !object.host.is_null() {
            // SAFETY: the host output is a live COM object we own.
            unsafe { host_method::<HostRelease>(object.host, 2)(object.host) };
        }
        // SAFETY: the last reference; the box was made in `EnumOutputs`.
        unsafe { drop(Box::from_raw(this)) };
        return 0;
    }
    refs.saturating_sub(1)
}

extern "system" fn dxgi_output_get_display_mode_list(
    this: *mut DxgiOutputObject,
    format: u32,
    flags: u32,
    count: *mut u32,
    desc: *mut c_void,
) -> i32 {
    if this.is_null() || count.is_null() {
        return E_POINTER;
    }
    log_dxgi_slot("IDXGIOutput.GetDisplayModeList (console slot 21 -> host PC slot 8)");
    // SAFETY: checked non-null; the wrapper lives for the call.
    let host = unsafe { (*this).host };
    let call = unsafe { host_method::<HostGetDisplayModeList>(host, 8) };
    // SAFETY: the host output, its method and the title's buffers.
    unsafe { call(host, format, flags, count, desc) }
}

fn dxgi_adapter_new(host: *mut c_void) -> *mut c_void {
    if host.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the host adapter is a live COM object.
    let add_ref = unsafe { host_method::<HostAddRef>(host, 1) };
    unsafe { add_ref(host) };
    let object = Box::new(DxgiAdapterObject {
        vtable: dxgi_adapter_table().0.as_ptr(),
        refs: AtomicU32::new(1),
        host,
    });
    Box::into_raw(object).cast()
}

fn dxgi_device_new(adapter: *mut c_void) -> *mut c_void {
    if adapter.is_null() {
        return std::ptr::null_mut();
    }
    let object = Box::new(DxgiDeviceObject {
        vtable: dxgi_device_table().0.as_ptr(),
        refs: AtomicU32::new(1),
        adapter,
    });
    Box::into_raw(object).cast()
}

fn dxgi_factory() -> Option<*mut c_void> {
    let wide: Vec<u16> = "dxgi.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated module name.
    let mut module = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if module.is_null() {
        // SAFETY: as above.
        module = unsafe { LoadLibraryW(wide.as_ptr()) };
    }
    if module.is_null() {
        return None;
    }
    // SAFETY: the DXGI export, loaded by name.
    let create = unsafe { GetProcAddress(module, c"CreateDXGIFactory1".as_ptr().cast()) }?;
    let create: HostCreateDXGIFactory1 = unsafe { std::mem::transmute(create) };
    let mut factory: *mut c_void = std::ptr::null_mut();
    // SAFETY: the factory IID and our out pointer.
    let hr = unsafe { create(&IID_IDXGI_FACTORY1, &mut factory) };
    (hr >= 0 && !factory.is_null()).then_some(factory)
}

fn create_dxgi_device(device: *mut c_void) -> *mut c_void {
    if device.is_null() {
        return std::ptr::null_mut();
    }
    eprintln!("DXGI-PROBE device={device:p}");
    // SAFETY: the host device is live. `LUID` is 8 bytes; pass an out slot as
    // well as taking the return, so either host ABI shape works.
    let mut luid_out = 0u64;
    let luid = unsafe {
        host_method::<HostGetAdapterLuid>(device, pc::device::GET_ADAPTER_LUID)(
            device,
            &mut luid_out,
        )
    };
    // The host build writes the LUID through the out slot; the return is
    // not the LUID. Fall back to the return for the value-ABI shape.
    let luid = if luid_out != 0 { luid_out } else { luid };
    eprintln!("DXGI-PROBE luid={luid:#x} out={luid_out:#x}");
    let Some(factory) = dxgi_factory() else {
        eprintln!("DXGI-SLOT no host DXGI factory for adapter LUID {luid:#x}");
        return std::ptr::null_mut();
    };
    eprintln!("DXGI-PROBE factory={factory:p}");
    // SAFETY: the factory is a live COM object.
    let enum_adapters = unsafe { host_method::<HostEnumAdapters1>(factory, 12) };
    let release = unsafe { host_method::<HostRelease>(factory, 2) };
    let mut found: *mut c_void = std::ptr::null_mut();
    for index in 0..16u32 {
        let mut adapter: *mut c_void = std::ptr::null_mut();
        // SAFETY: the factory, its method and our out pointer.
        let hr = unsafe { enum_adapters(factory, index, &mut adapter) };
        eprintln!("DXGI-PROBE enum index={index} hr={hr:#x} adapter={adapter:p}");
        if hr < 0 || adapter.is_null() {
            break;
        }
        // SAFETY: the adapter is a live COM object.
        let get_desc = unsafe { host_method::<HostGetDesc1>(adapter, 10) };
        let mut desc = [0u8; 0x138];
        // SAFETY: the adapter, its method and our description buffer.
        let hr = unsafe { get_desc(adapter, desc.as_mut_ptr().cast()) };
        eprintln!(
            "DXGI-PROBE desc index={index} hr={hr:#x} first={:02x?}",
            &desc[0x128..0x130]
        );
        if hr >= 0 {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&desc[0x128..0x130]);
            if u64::from_le_bytes(bytes) == luid {
                found = adapter;
                break;
            }
        }
        // SAFETY: the host adapter is a live COM object we own.
        unsafe { host_method::<HostRelease>(adapter, 2)(adapter) };
    }
    // SAFETY: the factory is a live COM object we own.
    unsafe { release(factory) };
    if found.is_null() {
        eprintln!("DXGI-SLOT no host adapter for LUID {luid:#x}");
        return std::ptr::null_mut();
    }
    log_dxgi_slot("D3D12 device -> real host adapter by LUID");
    eprintln!("DXGI-PROBE found={found:p}");
    dxgi_device_new(found)
}

/// Tell the translator the host adapter's wave limit before the first
/// translated shader is looked up. D3D12 refuses a pipeline whose DXIL asks for
/// `WaveSize(64)` on a host of 32-lane waves (NVIDIA) with `E_INVALIDARG`; the
/// limit joins the pack key, so it must match the offline pack's.
fn configure_host_waves(host: *mut c_void) {
    if host.is_null() {
        return;
    }
    let mut luid_out = 0u64;
    // SAFETY: the host device is live and the out slot is ours.
    let luid = unsafe {
        host_method::<HostGetAdapterLuid>(host, pc::device::GET_ADAPTER_LUID)(host, &mut luid_out)
    };
    // The host build writes the LUID through the out slot; the return is not
    // the LUID. Fall back to the return for the value-ABI shape.
    let luid = if luid_out != 0 { luid_out } else { luid };
    let Some(factory) = dxgi_factory() else {
        eprintln!("WAVE-HOST no DXGI factory for LUID {luid:#x}; translator keeps no host limit");
        return;
    };
    // SAFETY: the factory is a live COM object.
    let enum_adapters = unsafe { host_method::<HostEnumAdapters1>(factory, 12) };
    let release = unsafe { host_method::<HostRelease>(factory, 2) };
    let mut vendor = None;
    for index in 0..16u32 {
        let mut adapter: *mut c_void = std::ptr::null_mut();
        // SAFETY: the factory, its method and our out pointer.
        let hr = unsafe { enum_adapters(factory, index, &mut adapter) };
        if hr < 0 || adapter.is_null() {
            break;
        }
        // SAFETY: the adapter is a live COM object.
        let get_desc = unsafe { host_method::<HostGetDesc1>(adapter, 10) };
        let mut desc = [0u8; 0x138];
        // SAFETY: the adapter, its method and our description buffer.
        let hr = unsafe { get_desc(adapter, desc.as_mut_ptr().cast()) };
        if hr >= 0 {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&desc[0x128..0x130]);
            if u64::from_le_bytes(bytes) == luid {
                // DXGI_ADAPTER_DESC1: VendorId at 0x100.
                vendor = u32::from_le_bytes(desc[0x100..0x104].try_into().unwrap()).into();
            }
        }
        // SAFETY: the adapter is a live COM object we own.
        unsafe { host_method::<HostRelease>(adapter, 2)(adapter) };
        if vendor.is_some() {
            break;
        }
    }
    // SAFETY: the factory is a live COM object we own.
    unsafe { release(factory) };
    match vendor {
        Some(vendor) => {
            riptide_render::host::configure_vendor(vendor);
        }
        None => {
            eprintln!("WAVE-HOST no adapter for LUID {luid:#x}; translator keeps no host limit");
        }
    }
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
        if this.is_null() || out.is_null() {
            return E_NOINTERFACE;
        }
        // SAFETY: checked non-null; the device lives for the call.
        let device = unsafe { &*this };
        let pointer = create_dxgi_device(device.host);
        if pointer.is_null() {
            note_missing_hr("Device.QueryInterface IDXGIDevice", E_NOINTERFACE);
            record_call(
                "Device.QueryInterface",
                E_NOINTERFACE as i64,
                format!("IDXGIDevice {text} adapter-backed failed"),
            );
            return E_NOINTERFACE;
        }
        // SAFETY: checked non-null; the title receives the wrapper.
        unsafe { out.write(pointer) };
        record_call(
            "Device.QueryInterface",
            S_OK as i64,
            format!("IDXGIDevice {text} adapter-backed"),
        );
        return S_OK;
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
missing_device!(create_heap, "Device.CreateHeap");

/// Console slot 27: `CreateCommittedResource`. The console description and the
/// IID are the PC forms (`D3D12_RESOURCE_DESC` and `IID_ID3D12Resource`), so the
/// host resource is created and wrapped in the console resource object. The
/// title reaches this for its query readback buffer, not for the resources it
/// places itself.
#[allow(clippy::too_many_arguments)]
extern "system" fn create_committed_resource(
    this: *mut DeviceObject,
    heap: *const HeapProperties,
    heap_flags: u32,
    desc: *const ResourceDesc,
    initial_state: u32,
    clear: *const c_void,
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
        note_missing("Device.CreateCommittedResource");
        return E_NOTIMPL;
    }
    // SAFETY: checked non-null; the heap and description are copied out.
    let properties = unsafe { *heap };
    let requested = unsafe { *desc };
    let host_desc = host_resource_desc(&requested);
    let create = unsafe {
        host_method::<HostCreateCommittedResource>(
            device.host,
            pc::device::CREATE_COMMITTED_RESOURCE,
        )
    };
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    probe_device_removed(device.host, "Device.CreateCommittedResource.before");
    // SAFETY: a live host device; the title's heap, description, state, clear
    // value and IID.
    let hr = unsafe {
        create(
            device.host,
            heap,
            heap_flags,
            &host_desc,
            initial_state,
            clear,
            iid,
            &mut host_resource,
        )
    };
    probe_device_removed(device.host, "Device.CreateCommittedResource");
    eprintln!(
        "D3D12-RESOURCE CreateCommittedResource heap_type={} heap_flags={heap_flags:#x} state={initial_state:#x} dim={} width={} height={} format={} flags={:#x} host={host_resource:p} hr={hr:#x} from={}",
        properties.heap_type,
        requested.dimension,
        requested.width,
        requested.height,
        requested.format,
        requested.flags,
        describe_caller()
    );
    oracle_after_call(device.host, "Device.CreateCommittedResource");
    if hr < 0 || host_resource.is_null() {
        eprintln!(
            "D3D12-RESOURCE CreateCommittedResource host create failed hr={hr:#x} host={host_resource:p}"
        );
        return if hr < 0 { hr } else { E_FAIL };
    }
    let gpu = unsafe {
        host_method::<HostResourceGpuAddress>(host_resource, pc::resource::GET_GPU_VIRTUAL_ADDRESS)
    };
    // SAFETY: a host resource.
    let gpu_address = unsafe { gpu(host_resource) };
    finish_resource(this, 0, requested, host_resource, gpu_address, out)
}

/// Console slot 39: `CreateQueryHeap`. The console passes the PC
/// `D3D12_QUERY_HEAP_DESC` and `IID_ID3D12QueryHeap`, and the title keeps the
/// object opaque (it is named by the query commands), so the host object itself
/// is handed back.
extern "system" fn create_query_heap(
    this: *mut DeviceObject,
    desc: *const QueryHeapDesc,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if this.is_null() || desc.is_null() || iid.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.CreateQueryHeap");
        return E_NOTIMPL;
    }
    // SAFETY: checked non-null; the description is copied out.
    let requested = unsafe { *desc };
    let create =
        unsafe { host_method::<HostCreateQueryHeap>(device.host, pc::device::CREATE_QUERY_HEAP) };
    let mut host: *mut c_void = std::ptr::null_mut();
    // The title already passes the PC `IID_ID3D12QueryHeap`; asking the host for
    // that exact interface keeps a console-only IID from ever reaching it.
    // SAFETY: a live host device; the title's description and our PC IID.
    let hr = unsafe { create(device.host, desc, &IID_ID3D12_QUERY_HEAP, &mut host) };
    eprintln!(
        "D3D12-QUERY-HEAP kind={} count={} node_mask={} host={host:p} hr={hr:#x} from={}",
        requested.kind,
        requested.count,
        requested.node_mask,
        describe_caller()
    );
    oracle_after_call(device.host, "Device.CreateQueryHeap");
    if hr < 0 || host.is_null() {
        eprintln!("D3D12-QUERY-HEAP host create failed hr={hr:#x} host={host:p}");
        return if hr < 0 { hr } else { E_FAIL };
    }
    // SAFETY: checked non-null.
    unsafe { out.write(host) };
    S_OK
}

type HostCreateRootSignature = unsafe extern "system" fn(
    *mut c_void,
    u32,
    *const c_void,
    usize,
    *const Guid,
    *mut *mut c_void,
) -> i32;

/// Console slot 16: `CreateRootSignature` has the PC contract, and the host's
/// root-signature object is the console's (IUnknown and `ID3D12Object` slots
/// are the same). The description was already serialized to a host blob.
extern "system" fn create_root_signature(
    this: *mut DeviceObject,
    node_mask: u32,
    blob: *const c_void,
    blob_size: usize,
    iid: *const Guid,
    object: *mut *mut c_void,
) -> i32 {
    // SAFETY: the title passes its live device object.
    let host = unsafe { (*this).host };
    if host.is_null() || blob.is_null() || object.is_null() {
        note_missing_hr("Device.CreateRootSignature", E_NOTIMPL);
        return E_NOTIMPL;
    }
    let call =
        unsafe { host_method::<HostCreateRootSignature>(host, pc::device::CREATE_ROOT_SIGNATURE) };
    // SAFETY: the host device is live; the title's arguments are forwarded.
    let hr = unsafe { call(host, node_mask, blob, blob_size, iid, object) };
    eprintln!("D3D12-ROOT-SIG host_hr={hr:#010x} node_mask={node_mask} bytes={blob_size}");
    probe_device_removed(host, "Device.CreateRootSignature");
    fence_oracle("RootSignature");
    oracle_after_call(host, "Device.CreateRootSignature");
    record_call(
        "Device.CreateRootSignature",
        hr as i64,
        format!("node_mask={node_mask} bytes={blob_size} hr={hr:#x}"),
    );
    if hr >= 0 {
        // SAFETY: a successful call wrote the out pointer.
        let handle = unsafe { *object } as usize;
        eprintln!("D3D12-ROOT-SIG object={handle:#x} node_mask={node_mask} bytes={blob_size}");
        if std::env::var_os("RIPTIDE_ROOT_SIG_DUMP").is_some()
            && blob_size > 0
            && blob_size <= (1 << 20)
        {
            // SAFETY: the title's blob is live for the call and capped above.
            let bytes = unsafe { std::slice::from_raw_parts(blob.cast::<u8>(), blob_size) };
            root_signature_blobs()
                .lock()
                .expect("root signature blobs")
                .insert(handle, bytes.to_vec());
        }
    }
    hr
}

fn root_signature_blobs() -> &'static Mutex<HashMap<usize, Vec<u8>>> {
    static BLOBS: OnceLock<Mutex<HashMap<usize, Vec<u8>>>> = OnceLock::new();
    BLOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

const IID_ID3D12_ROOT_SIGNATURE_DESERIALIZER: Guid = Guid {
    data1: 0x34ab_647b,
    data2: 0x3cc8,
    data3: 0x46ac,
    data4: [0x84, 0x1b, 0xc0, 0x96, 0x56, 0x45, 0xc0, 0x46],
};
const IID_ID3D12_VERSIONED_ROOT_SIGNATURE_DESERIALIZER: Guid = Guid {
    data1: 0x7f91_ce67,
    data2: 0x090c,
    data3: 0x4bb7,
    data4: [0xb7, 0x8e, 0xed, 0x8f, 0xf2, 0xe3, 0x1d, 0xa0],
};

#[repr(C)]
struct HostRootSignatureDesc {
    num_parameters: u32,
    _pad0: u32,
    parameters: *const HostRootParameter,
    num_static_samplers: u32,
    _pad1: u32,
    static_samplers: *const c_void,
    flags: u32,
    _pad2: u32,
}

#[repr(C)]
struct HostRootParameter {
    kind: u32,
    _pad: u32,
    union: [u64; 2],
    visibility: u32,
    _pad2: u32,
}

fn dump_root_signature(handle: usize) {
    let Some(blob) = root_signature_blobs()
        .lock()
        .expect("root signature blobs")
        .get(&handle)
        .cloned()
    else {
        eprintln!("ROOT-SIG-DUMP object={handle:#x} no recorded blob");
        return;
    };
    let name: Vec<u16> = "d3d12.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated wide module name.
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        eprintln!("ROOT-SIG-DUMP d3d12.dll missing");
        return;
    }
    // SAFETY: a NUL-terminated export name.
    let classic = unsafe {
        GetProcAddress(
            module,
            c"D3D12CreateRootSignatureDeserializer".as_ptr().cast(),
        )
    };
    // SAFETY: a NUL-terminated export name.
    let versioned = unsafe {
        GetProcAddress(
            module,
            c"D3D12CreateVersionedRootSignatureDeserializer"
                .as_ptr()
                .cast(),
        )
    };
    if let Some(classic) = classic {
        // SAFETY: the export has the documented deserializer signature.
        let create: unsafe extern "system" fn(
            *const c_void,
            usize,
            *const Guid,
            *mut *mut c_void,
        ) -> i32 = unsafe { std::mem::transmute(classic) };
        let mut deserializer: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            create(
                blob.as_ptr().cast(),
                blob.len(),
                &IID_ID3D12_ROOT_SIGNATURE_DESERIALIZER,
                &mut deserializer,
            )
        };
        if hr >= 0 && !deserializer.is_null() {
            // SAFETY: slot 3 is GetRootSignatureDesc.
            let get = unsafe {
                host_method::<unsafe extern "system" fn(*mut c_void) -> *const HostRootSignatureDesc>(
                    deserializer,
                    3,
                )
            };
            let desc = unsafe { get(deserializer) };
            if !desc.is_null() {
                // SAFETY: the deserializer owns a live description.
                print_root_signature_desc(handle, unsafe { &*desc });
            }
            unsafe { host_release(deserializer) };
            return;
        }
        eprintln!("ROOT-SIG-DUMP classic deserializer hr={hr:#x}");
    }
    if let Some(versioned) = versioned {
        // SAFETY: the export has the documented deserializer signature.
        let create: unsafe extern "system" fn(
            *const c_void,
            usize,
            *const Guid,
            *mut *mut c_void,
        ) -> i32 = unsafe { std::mem::transmute(versioned) };
        let mut deserializer: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            create(
                blob.as_ptr().cast(),
                blob.len(),
                &IID_ID3D12_VERSIONED_ROOT_SIGNATURE_DESERIALIZER,
                &mut deserializer,
            )
        };
        if hr < 0 || deserializer.is_null() {
            eprintln!("ROOT-SIG-DUMP versioned deserializer hr={hr:#x}");
            return;
        }
        // SAFETY: slot 4 is GetUnconvertedRootSignatureDesc.
        let get = unsafe {
            host_method::<unsafe extern "system" fn(*mut c_void) -> *const u8>(deserializer, 4)
        };
        let desc = unsafe { get(deserializer) };
        if !desc.is_null() {
            // SAFETY: Version (u32) + padding, then D3D12_ROOT_SIGNATURE_DESC(1)
            // at offset 8 for the 1.0/1.1 versioned layout.
            let version = unsafe { *(desc as *const u32) };
            let desc = unsafe { &*(desc.add(8) as *const HostRootSignatureDesc) };
            eprintln!("ROOT-SIG-DUMP object={handle:#x} version={version}");
            print_root_signature_desc(handle, desc);
        }
        unsafe { host_release(deserializer) };
    }
}

fn print_root_signature_desc(handle: usize, desc: &HostRootSignatureDesc) {
    eprintln!(
        "ROOT-SIG-DUMP object={handle:#x} params={} samplers={} flags={:#x}",
        desc.num_parameters, desc.num_static_samplers, desc.flags
    );
    for index in 0..desc.num_parameters {
        // SAFETY: the deserializer's parameter array has num_parameters entries.
        let parameter = unsafe { &*desc.parameters.add(index as usize) };
        let visibility = match parameter.visibility {
            0 => "ALL",
            1 => "VERTEX",
            2 => "HULL",
            3 => "DOMAIN",
            4 => "GEOMETRY",
            5 => "PIXEL",
            6 => "AMPLIFICATION",
            7 => "MESH",
            _ => "?",
        };
        match parameter.kind {
            0 => {
                let range = parameter.union.as_ptr().cast::<u32>();
                // SAFETY: DescriptorTable is { NumDescriptorRanges, pRanges }.
                let count = unsafe { *range };
                let pointer = unsafe {
                    *((parameter.union.as_ptr() as *const u8).add(8) as *const *const u32)
                };
                eprintln!(
                    "ROOT-SIG-DUMP param{index} table visibility={visibility} ranges={count}"
                );
                for range_index in 0..count {
                    // SAFETY: the table points at `count` 20-byte ranges.
                    let entry = unsafe { &*pointer.add(range_index as usize * 5) };
                    let entry = unsafe { std::slice::from_raw_parts(entry, 5) };
                    let kind = match entry[0] {
                        0 => "SRV",
                        1 => "UAV",
                        2 => "CBV",
                        3 => "SAMPLER",
                        _ => "?",
                    };
                    eprintln!(
                        "ROOT-SIG-DUMP   range{range_index} {kind} num={} reg={} space={} offset={}",
                        entry[1], entry[2], entry[3], entry[4]
                    );
                }
            }
            1 => {
                let words = parameter.union.as_ptr().cast::<u32>();
                // SAFETY: Constants is { Register, Space, Num32BitValues }.
                let (register, space, count) = unsafe { (*words, *words.add(1), *words.add(2)) };
                eprintln!(
                    "ROOT-SIG-DUMP param{index} constants visibility={visibility} reg={register} space={space} count={count}"
                );
            }
            2..=4 => {
                let kind = match parameter.kind {
                    2 => "CBV",
                    3 => "SRV",
                    _ => "UAV",
                };
                let words = parameter.union.as_ptr().cast::<u32>();
                // SAFETY: Descriptor is { Register, Space }.
                let (register, space) = unsafe { (*words, *words.add(1)) };
                eprintln!(
                    "ROOT-SIG-DUMP param{index} {kind} visibility={visibility} reg={register} space={space}"
                );
            }
            _ => {}
        }
    }
}

/// The console `D3D12_COMPUTE_PIPELINE_STATE_DESC` prefix the title uses. The
/// console extension list after it is ignored (`victory-gpu/src/pipeline.rs`
/// `create_compute_x`, 695-708).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConsoleComputeHead {
    root_signature: usize,
    cs: usize,
    cs_len: usize,
    node_mask: u32,
    flags: u32,
}

fn parse_compute_head(bytes: &[u8; 56]) -> ConsoleComputeHead {
    let word = |at: usize| usize::from_ne_bytes(bytes[at..at + 8].try_into().unwrap());
    let dword = |at: usize| u32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
    ConsoleComputeHead {
        root_signature: word(0),
        cs: word(8),
        cs_len: word(16),
        node_mask: dword(24),
        flags: dword(48),
    }
}

#[repr(C)]
struct ComputeShaderBytecode {
    code: *const c_void,
    size: usize,
}

#[repr(C)]
struct ComputeCachedState {
    blob: *const c_void,
    size: usize,
}

/// `D3D12_COMPUTE_PIPELINE_STATE_DESC`: root signature, CS, node mask, cached
/// PSO, flags.
#[repr(C)]
struct HostComputePipelineDesc {
    root_signature: *mut c_void,
    cs: ComputeShaderBytecode,
    node_mask: u32,
    cached_pso: ComputeCachedState,
    flags: u32,
}

type HostCreateComputePipelineState = unsafe extern "system" fn(
    *mut c_void,
    *const HostComputePipelineDesc,
    *const Guid,
    *mut *mut c_void,
) -> i32;

#[repr(C)]
struct HostStreamOutputDesc {
    so_declaration: *const c_void,
    num_entries: u32,
    _pad: u32,
    buffer_strides: *const u32,
    num_strides: u32,
    rasterized_stream: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HostRenderTargetBlendDesc {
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
    _pad: [u8; 3],
}

#[repr(C)]
struct HostBlendDesc {
    alpha_to_coverage_enable: i32,
    independent_blend_enable: i32,
    render_target: [HostRenderTargetBlendDesc; 8],
}

#[repr(C)]
struct HostRasterizerDesc {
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
#[derive(Clone, Copy)]
struct HostStencilOpDesc {
    stencil_fail_op: u32,
    stencil_depth_fail_op: u32,
    stencil_pass_op: u32,
    stencil_func: u32,
}

#[repr(C)]
struct HostDepthStencilDesc {
    depth_enable: i32,
    depth_write_mask: u32,
    depth_func: u32,
    stencil_enable: i32,
    stencil_read_mask: u8,
    stencil_write_mask: u8,
    _pad: [u8; 2],
    front_face: HostStencilOpDesc,
    back_face: HostStencilOpDesc,
}

#[repr(C)]
struct HostInputElementDesc {
    semantic_name: *const u8,
    semantic_index: u32,
    format: u32,
    input_slot: u32,
    aligned_byte_offset: u32,
    input_slot_class: u32,
    instance_data_step_rate: u32,
}

#[repr(C)]
struct HostInputLayoutDesc {
    elements: *const HostInputElementDesc,
    count: u32,
    _pad: u32,
}

#[repr(C)]
struct HostSampleDesc {
    count: u32,
    quality: u32,
}

/// `D3D12_GRAPHICS_PIPELINE_STATE_DESC`: the root signature, the five shader
/// stages, stream output, the fixed-function state, the input layout, the
/// topology and the render-target formats.
#[repr(C)]
struct HostGraphicsPipelineDesc {
    root_signature: *mut c_void,
    vs: ComputeShaderBytecode,
    ps: ComputeShaderBytecode,
    ds: ComputeShaderBytecode,
    hs: ComputeShaderBytecode,
    gs: ComputeShaderBytecode,
    stream_output: HostStreamOutputDesc,
    blend: HostBlendDesc,
    sample_mask: u32,
    rasterizer: HostRasterizerDesc,
    depth_stencil: HostDepthStencilDesc,
    input_layout: HostInputLayoutDesc,
    strip_cut: u32,
    topology: u32,
    num_render_targets: u32,
    rtv_formats: [u32; 8],
    dsv_format: u32,
    sample_desc: HostSampleDesc,
    node_mask: u32,
    cached_pso: ComputeCachedState,
    flags: u32,
}

type HostCreateGraphicsPipelineState = unsafe extern "system" fn(
    *mut c_void,
    *const HostGraphicsPipelineDesc,
    *const Guid,
    *mut *mut c_void,
) -> i32;

fn host_blend(desc: &riptide_render::pso::BlendDesc) -> HostBlendDesc {
    let mut targets = [HostRenderTargetBlendDesc {
        blend_enable: 0,
        logic_op_enable: 0,
        src_blend: 0,
        dest_blend: 0,
        blend_op: 0,
        src_blend_alpha: 0,
        dest_blend_alpha: 0,
        blend_op_alpha: 0,
        logic_op: 0,
        write_mask: 0,
        _pad: [0; 3],
    }; 8];
    for (target, source) in targets.iter_mut().zip(desc.render_target.iter()) {
        *target = HostRenderTargetBlendDesc {
            blend_enable: i32::from(source.blend_enable),
            logic_op_enable: i32::from(source.logic_op_enable),
            src_blend: source.src_blend,
            dest_blend: source.dest_blend,
            blend_op: source.blend_op,
            src_blend_alpha: source.src_blend_alpha,
            dest_blend_alpha: source.dest_blend_alpha,
            blend_op_alpha: source.blend_op_alpha,
            logic_op: source.logic_op,
            write_mask: source.render_target_write_mask,
            _pad: [0; 3],
        };
    }
    HostBlendDesc {
        alpha_to_coverage_enable: i32::from(desc.alpha_to_coverage_enable),
        independent_blend_enable: i32::from(desc.independent_blend_enable),
        render_target: targets,
    }
}

fn host_rasterizer(desc: &riptide_render::pso::RasterizerDesc) -> HostRasterizerDesc {
    HostRasterizerDesc {
        fill_mode: desc.fill_mode,
        cull_mode: desc.cull_mode,
        front_counter_clockwise: i32::from(desc.front_counter_clockwise),
        depth_bias: desc.depth_bias,
        depth_bias_clamp: desc.depth_bias_clamp,
        slope_scaled_depth_bias: desc.slope_scaled_depth_bias,
        depth_clip_enable: i32::from(desc.depth_clip_enable),
        multisample_enable: i32::from(desc.multisample_enable),
        antialiased_line_enable: i32::from(desc.antialiased_line_enable),
        forced_sample_count: desc.forced_sample_count,
        conservative_raster: desc.conservative_raster,
    }
}

fn host_stencil(desc: &riptide_render::pso::StencilOpDesc) -> HostStencilOpDesc {
    HostStencilOpDesc {
        stencil_fail_op: desc.stencil_fail_op,
        stencil_depth_fail_op: desc.stencil_depth_fail_op,
        stencil_pass_op: desc.stencil_pass_op,
        stencil_func: desc.stencil_func,
    }
}

fn host_depth_stencil(desc: &riptide_render::pso::DepthStencilDesc) -> HostDepthStencilDesc {
    HostDepthStencilDesc {
        depth_enable: i32::from(desc.depth_enable),
        depth_write_mask: desc.depth_write_mask,
        depth_func: desc.depth_func,
        stencil_enable: i32::from(desc.stencil_enable),
        stencil_read_mask: desc.stencil_read_mask,
        stencil_write_mask: desc.stencil_write_mask,
        _pad: [0; 2],
        front_face: host_stencil(&desc.front_face),
        back_face: host_stencil(&desc.back_face),
    }
}

#[derive(Debug)]
struct PipelineCreateError(i32);

impl std::fmt::Display for PipelineCreateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "host CreateComputePipelineState failed with {:#010x}",
            self.0 as u32
        )
    }
}

impl std::error::Error for PipelineCreateError {}

/// Bridges the merged `riptide-render` pipeline description to the host device.
struct HostPipelineDevice {
    host: *mut c_void,
    iid: *const Guid,
}

impl PipelineDevice for HostPipelineDevice {
    type RootSignature = *mut c_void;
    type Pipeline = *mut c_void;
    type Error = PipelineCreateError;

    fn create_root_signature(
        &mut self,
        _desc: &RootSignatureDesc<'_>,
    ) -> Result<Self::RootSignature, Self::Error> {
        // Slot 62 already carries the title's root signature; this adapter only
        // creates the compute pipeline.
        Err(PipelineCreateError(E_NOTIMPL))
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        let bytecode = |bytes: Option<&[u8]>| ComputeShaderBytecode {
            code: bytes.map_or(std::ptr::null(), |bytes| bytes.as_ptr().cast()),
            size: bytes.map_or(0, <[u8]>::len),
        };
        let inputs: Vec<HostInputElementDesc> = desc
            .input_layout
            .iter()
            .map(|element| HostInputElementDesc {
                semantic_name: element.semantic_name.as_ptr().cast(),
                semantic_index: element.semantic_index,
                format: element.format.0,
                input_slot: element.input_slot,
                aligned_byte_offset: element.aligned_byte_offset,
                input_slot_class: element.input_slot_class,
                instance_data_step_rate: element.instance_data_step_rate,
            })
            .collect();
        let host_desc = HostGraphicsPipelineDesc {
            root_signature: *desc.root_signature,
            vs: bytecode(desc.vs),
            ps: bytecode(desc.ps),
            ds: bytecode(None),
            hs: bytecode(None),
            gs: bytecode(None),
            stream_output: HostStreamOutputDesc {
                so_declaration: std::ptr::null(),
                num_entries: 0,
                _pad: 0,
                buffer_strides: std::ptr::null(),
                num_strides: 0,
                rasterized_stream: 0,
            },
            blend: host_blend(&desc.blend_state),
            sample_mask: desc.sample_mask,
            rasterizer: host_rasterizer(&desc.rasterizer_state),
            depth_stencil: host_depth_stencil(&desc.depth_stencil_state),
            input_layout: HostInputLayoutDesc {
                elements: inputs.as_ptr(),
                count: inputs.len() as u32,
                _pad: 0,
            },
            strip_cut: 0,
            topology: desc.primitive_topology_type as u32,
            num_render_targets: desc.num_render_targets,
            rtv_formats: desc.rtv_formats.map(|format| format.0),
            dsv_format: desc.dsv_format.0,
            sample_desc: HostSampleDesc {
                count: desc.sample_desc.count,
                quality: desc.sample_desc.quality,
            },
            node_mask: desc.node_mask,
            cached_pso: ComputeCachedState {
                blob: std::ptr::null(),
                size: 0,
            },
            flags: desc.flags,
        };
        let call = unsafe {
            host_method::<HostCreateGraphicsPipelineState>(
                self.host,
                pc::device::CREATE_GRAPHICS_PIPELINE_STATE,
            )
        };
        let mut object = std::ptr::null_mut();
        let debug = debug_layer_enabled();
        let first_message = if debug {
            info_queue_count(self.host)
        } else {
            0
        };
        // SAFETY: the host device is live, the description points at live
        // arrays and the shader bytes live through the call.
        let hr = unsafe { call(self.host, &host_desc, self.iid, &mut object) };
        if hr < 0 {
            if debug {
                dump_info_queue(self.host, first_message);
            }
            Err(PipelineCreateError(hr))
        } else {
            Ok(object)
        }
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        let host_desc = HostComputePipelineDesc {
            root_signature: *desc.root_signature,
            cs: ComputeShaderBytecode {
                code: desc.cs.as_ptr().cast(),
                size: desc.cs.len(),
            },
            node_mask: desc.node_mask,
            cached_pso: ComputeCachedState {
                blob: std::ptr::null(),
                size: 0,
            },
            flags: desc.flags,
        };
        let call = unsafe {
            host_method::<HostCreateComputePipelineState>(
                self.host,
                pc::device::CREATE_COMPUTE_PIPELINE_STATE,
            )
        };
        let mut object = std::ptr::null_mut();
        let debug = debug_layer_enabled();
        let first_message = if debug {
            info_queue_count(self.host)
        } else {
            0
        };
        // SAFETY: the host device is live and the description maps one-to-one.
        let hr = unsafe { call(self.host, &host_desc, self.iid, &mut object) };
        if hr < 0 {
            if debug {
                dump_info_queue(self.host, first_message);
            }
            Err(PipelineCreateError(hr))
        } else {
            Ok(object)
        }
    }
}

/// Console slot 62 (`0x1f0`): `CreateComputePipelineStateX`. Decode the PC
/// compute prefix, ignore the console extension list, and create the host PSO
/// through the merged builder's `ComputePipelineDesc` contract.
/// Console device slot 57 (`0x1c8`): `CreateGraphicsPipelineStateX`. The
/// description is the root signature in the first word, then seven
/// (address, length) pairs (the reference's `unknown_pipeline` layout). Dump
/// it under `RIPTIDE_PSO57_DUMP`; refuse the creation until the fields are
/// decoded, so nothing fabricates a PSO.
extern "system" fn create_graphics_pipeline_state_x(
    _this: *mut DeviceObject,
    desc: *const c_void,
    _iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if desc.is_null() || out.is_null() {
        note_missing_hr("Device.CreateGraphicsPipelineStateX", E_INVALIDARG);
        return E_INVALIDARG;
    }
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(folder) = std::env::var_os("RIPTIDE_PSO57_DUMP") {
        dump_pso57(std::path::Path::new(&folder), call, desc);
    }
    note_missing_hr("Device.CreateGraphicsPipelineStateX", E_NOTIMPL);
    E_NOTIMPL
}

fn dump_pso57(folder: &std::path::Path, call: u64, desc: *const c_void) {
    if call > 48 || !desc_readable(desc as usize, 128) {
        return;
    }
    let _ = std::fs::create_dir_all(folder);
    let mut words = [0u8; 128];
    // SAFETY: `desc_readable` checked the 128-byte prefix.
    unsafe { std::ptr::copy_nonoverlapping(desc as *const u8, words.as_mut_ptr(), 128) };
    let w: Vec<u64> = words
        .chunks(8)
        .map(|chunk| u64::from_le_bytes(chunk.try_into().expect("8 bytes")))
        .collect();
    let _ = std::fs::write(
        folder.join(format!("{call:02}-words.txt")),
        format!("{w:016x?}"),
    );
    for pair in 0..7 {
        let at = w[1 + 2 * pair] as usize;
        let len = w[2 + 2 * pair] as usize;
        if at > 0x10000 && (1..=1 << 22).contains(&len) && desc_readable(at, len) {
            // SAFETY: `desc_readable` checked the pair's bytes.
            let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
            let _ = std::fs::write(folder.join(format!("{call:02}-pair{pair}.bin")), bytes);
            let _ = std::fs::write(
                folder.join(format!("{call:02}-pair{pair}.len")),
                format!("{len}"),
            );
        }
    }
}

/// Console device slot 86 (`0x2b0`): the written pipeline stream. The title
/// passes `StreamDesc { size, stream }`; the stream is the reference's
/// subobject format (kinds 8/10/11/12/15 ...). Dump it under
/// `RIPTIDE_PSO86_DUMP`; refuse for now so the title's path is unchanged.
extern "system" fn create_stream(
    this: *mut DeviceObject,
    desc: *const c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if desc.is_null() || out.is_null() || !desc_readable(desc as usize, 16) {
        note_missing_hr("Device.CreateStream", E_INVALIDARG);
        return E_INVALIDARG;
    }
    // SAFETY: checked readable; the reference's StreamDesc is { size, stream }.
    let stream_desc = unsafe { &*(desc as *const StreamDesc) };
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(folder) = std::env::var_os("RIPTIDE_PSO86_DUMP") {
        dump_pso86(std::path::Path::new(&folder), call, stream_desc);
    }
    if std::env::var_os("RIPTIDE_PSO86_TRANSLATE").is_some() {
        probe_pso86_translation(call, stream_desc);
    }
    // SAFETY: checked non-null; the device lives for the call.
    let host = unsafe { (*this).host };
    let status = stream_pipeline(host, iid, stream_desc, out);
    if status != S_OK {
        note_missing_hr("Device.CreateStream", status);
    }
    status
}

#[repr(C)]
struct StreamDesc {
    size: usize,
    stream: *const u8,
}

#[repr(C)]
struct Bytecode {
    code: *const u8,
    size: usize,
}

fn subobject(kind: u32) -> Option<(usize, Option<&'static str>)> {
    let stage = |name| Some((24, Some(name)));
    match kind {
        1 => stage("vertex"),
        2 => stage("pixel"),
        3 => stage("domain"),
        4 => stage("hull"),
        5 => stage("geometry"),
        6 => stage("compute"),
        23 => stage("amplification"),
        24 => stage("mesh"),
        0 => Some((16, None)),
        12 | 19 => Some((24, None)),
        7 | 15 => Some((40, None)),
        8 => Some((336, None)),
        10 => Some((48, None)),
        11 => Some((56, None)),
        17 => Some((16, None)),
        21 => Some((64, None)),
        22 => Some((32, None)),
        9 | 13 | 14 | 16 | 18 | 20 => Some((8, None)),
        _ => None,
    }
}

fn probe_pso86_translation(call: u64, desc: &StreamDesc) {
    if desc.stream.is_null() || desc.size == 0 || !desc_readable(desc.stream as usize, desc.size) {
        return;
    }
    let mut at = 0usize;
    while at + 8 <= desc.size {
        // SAFETY: inside the readable stream.
        let kind = unsafe { *(desc.stream.add(at) as *const u32) };
        let Some((size, stage)) = subobject(kind) else {
            break;
        };
        if at + size > desc.size {
            break;
        }
        if let Some(stage) = stage {
            // SAFETY: a shader subobject has its Bytecode at +8.
            let code = unsafe { &*(desc.stream.add(at + 8) as *const Bytecode) };
            if !code.code.is_null() && code.size > 0 && desc_readable(code.code as usize, code.size)
            {
                // SAFETY: checked readable.
                let bytes = unsafe { std::slice::from_raw_parts(code.code, code.size) };
                match crate::hle::shader::prepare_with_state(bytes, 0, 0) {
                    Ok(crate::hle::shader::Prepared::Translated(host)) => eprintln!(
                        "PSO86-TRANSLATE call={call} stage={stage} ok host_stage={:?} dxil={} bytes={}",
                        host.stage,
                        host.dxil.len(),
                        code.size
                    ),
                    Ok(crate::hle::shader::Prepared::Rebuilt(rebuilt)) => eprintln!(
                        "PSO86-TRANSLATE call={call} stage={stage} rebuilt={} bytes={}",
                        rebuilt.len(),
                        code.size
                    ),
                    Ok(crate::hle::shader::Prepared::Unchanged) => eprintln!(
                        "PSO86-TRANSLATE call={call} stage={stage} unchanged bytes={}",
                        code.size
                    ),
                    Err(error) => {
                        eprintln!(
                            "PSO86-TRANSLATE call={call} stage={stage} {error} bytes={}",
                            code.size
                        )
                    }
                }
            }
        }
        at += size;
    }
}

/// Build one host graphics PSO from the written stream: the state is the
/// title's host-shaped subobjects, the VS/PS are translated through the pack.
fn stream_pipeline(
    host: *mut c_void,
    iid: *const Guid,
    desc: &StreamDesc,
    out: *mut *mut c_void,
) -> i32 {
    if host.is_null()
        || desc.stream.is_null()
        || desc.size == 0
        || !desc_readable(desc.stream as usize, desc.size)
    {
        return E_INVALIDARG;
    }
    let mut vs_container: Option<&[u8]> = None;
    let mut ps_container: Option<&[u8]> = None;
    let defaults = riptide_render::pso::GraphicsState::default();
    let mut blend = defaults.blend_state;
    let mut rasterizer = defaults.rasterizer_state;
    let mut depth = defaults.depth_stencil_state;
    let mut sample_mask = u32::MAX;
    let mut topology = riptide_render::pso::PrimitiveTopologyType::Undefined;
    let mut rtv_formats = [riptide_render::pso::Format::UNKNOWN; 8];
    let mut num_render_targets = 0u32;
    let mut dsv_format = riptide_render::pso::Format::UNKNOWN;
    let mut sample_desc = riptide_render::pso::SampleDesc {
        count: 1,
        quality: 0,
    };
    let mut inputs: Vec<riptide_render::pso::InputElementDesc> = Vec::new();
    let mut at = 0usize;
    while at + 8 <= desc.size {
        // SAFETY: inside the readable stream.
        let kind = unsafe { *(desc.stream.add(at) as *const u32) };
        let Some((size, stage)) = subobject(kind) else {
            break;
        };
        if at + size > desc.size {
            break;
        }
        let data = unsafe { desc.stream.add(at + 4) };
        match kind {
            1 | 2 => {
                // SAFETY: a shader subobject has its Bytecode at +8.
                let code = unsafe { &*(desc.stream.add(at + 8) as *const Bytecode) };
                if !code.code.is_null()
                    && code.size > 0
                    && desc_readable(code.code as usize, code.size)
                {
                    // SAFETY: checked readable.
                    let bytes = unsafe { std::slice::from_raw_parts(code.code, code.size) };
                    if stage == Some("vertex") {
                        vs_container = Some(bytes);
                    } else if stage == Some("pixel") {
                        ps_container = Some(bytes);
                    }
                }
            }
            8 => {
                // SAFETY: the subobject is the host D3D12_BLEND_DESC.
                let value = unsafe { std::ptr::read_unaligned(data as *const HostBlendDesc) };
                blend.alpha_to_coverage_enable = value.alpha_to_coverage_enable != 0;
                blend.independent_blend_enable = value.independent_blend_enable != 0;
                for (target, source) in blend
                    .render_target
                    .iter_mut()
                    .zip(value.render_target.iter())
                {
                    *target = riptide_render::pso::RenderTargetBlendDesc {
                        blend_enable: source.blend_enable != 0,
                        logic_op_enable: source.logic_op_enable != 0,
                        src_blend: source.src_blend,
                        dest_blend: source.dest_blend,
                        blend_op: source.blend_op,
                        src_blend_alpha: source.src_blend_alpha,
                        dest_blend_alpha: source.dest_blend_alpha,
                        blend_op_alpha: source.blend_op_alpha,
                        logic_op: source.logic_op,
                        render_target_write_mask: source.write_mask,
                    };
                }
            }
            9 => sample_mask = unsafe { *(data as *const u32) },
            10 => {
                // SAFETY: the subobject is the host D3D12_RASTERIZER_DESC.
                let value = unsafe { std::ptr::read_unaligned(data as *const HostRasterizerDesc) };
                rasterizer = riptide_render::pso::RasterizerDesc {
                    fill_mode: value.fill_mode,
                    cull_mode: value.cull_mode,
                    front_counter_clockwise: value.front_counter_clockwise != 0,
                    depth_bias: value.depth_bias,
                    depth_bias_clamp: value.depth_bias_clamp,
                    slope_scaled_depth_bias: value.slope_scaled_depth_bias,
                    depth_clip_enable: value.depth_clip_enable != 0,
                    multisample_enable: value.multisample_enable != 0,
                    antialiased_line_enable: value.antialiased_line_enable != 0,
                    forced_sample_count: value.forced_sample_count,
                    conservative_raster: value.conservative_raster,
                };
            }
            21 => {
                // SAFETY: the subobject is the host D3D12_DEPTH_STENCIL_DESC1.
                let value =
                    unsafe { std::ptr::read_unaligned(data as *const HostDepthStencilDesc) };
                depth = riptide_render::pso::DepthStencilDesc {
                    depth_enable: value.depth_enable != 0,
                    depth_write_mask: value.depth_write_mask,
                    depth_func: value.depth_func,
                    stencil_enable: value.stencil_enable != 0,
                    stencil_read_mask: value.stencil_read_mask,
                    stencil_write_mask: value.stencil_write_mask,
                    front_face: riptide_render::pso::StencilOpDesc {
                        stencil_fail_op: value.front_face.stencil_fail_op,
                        stencil_depth_fail_op: value.front_face.stencil_depth_fail_op,
                        stencil_pass_op: value.front_face.stencil_pass_op,
                        stencil_func: value.front_face.stencil_func,
                    },
                    back_face: riptide_render::pso::StencilOpDesc {
                        stencil_fail_op: value.back_face.stencil_fail_op,
                        stencil_depth_fail_op: value.back_face.stencil_depth_fail_op,
                        stencil_pass_op: value.back_face.stencil_pass_op,
                        stencil_func: value.back_face.stencil_func,
                    },
                };
            }
            14 => topology = pso_topology(unsafe { *(data as *const u32) }),
            15 => {
                num_render_targets = unsafe { *(data.add(32) as *const u32) };
                for (index, format) in rtv_formats.iter_mut().enumerate() {
                    *format = riptide_render::pso::Format(unsafe {
                        *(data.add(index * 4) as *const u32)
                    });
                }
            }
            16 => dsv_format = riptide_render::pso::Format(unsafe { *(data as *const u32) }),
            17 => {
                sample_desc = riptide_render::pso::SampleDesc {
                    count: unsafe { *(data as *const u32) },
                    quality: unsafe { *(data.add(4) as *const u32) },
                }
            }
            12 => {
                // SAFETY: the subobject's input layout desc is at +8.
                let layout = unsafe { &*(desc.stream.add(at + 8) as *const InputLayoutDesc) };
                if !layout.elements.is_null()
                    && layout.count > 0
                    && layout.count <= 32
                    && desc_readable(
                        layout.elements as usize,
                        layout.count as usize * std::mem::size_of::<InputElement>(),
                    )
                {
                    // SAFETY: checked readable.
                    let elements = unsafe {
                        std::slice::from_raw_parts(layout.elements, layout.count as usize)
                    };
                    for element in elements {
                        let name = if element.name.is_null() {
                            c"?"
                        } else {
                            // SAFETY: a bounded semantic name in the title's memory.
                            unsafe { std::ffi::CStr::from_ptr(element.name.cast()) }
                        };
                        inputs.push(riptide_render::pso::InputElementDesc {
                            semantic_name: name,
                            semantic_index: element.semantic_index,
                            format: riptide_render::pso::Format(element.format),
                            input_slot: element.input_slot,
                            aligned_byte_offset: element.offset,
                            input_slot_class: element.class,
                            instance_data_step_rate: element.step,
                        });
                    }
                }
            }
            _ => {}
        }
        at += size;
    }
    let (Some(vs), Some(ps)) = (vs_container, ps_container) else {
        eprintln!("D3D12-PSO graphics stream has no VS/PS");
        return E_INVALIDARG;
    };
    let vs = match crate::hle::shader::prepare_with_state(vs, 0, 0) {
        Ok(crate::hle::shader::Prepared::Translated(host)) => host,
        Ok(_) => return E_NOTIMPL,
        Err(error) => {
            eprintln!("D3D12-PSO graphics VS {error}");
            return E_NOTIMPL;
        }
    };
    let ps = match crate::hle::shader::prepare_with_state(ps, 0, 0) {
        Ok(crate::hle::shader::Prepared::Translated(host)) => host,
        Ok(_) => return E_NOTIMPL,
        Err(error) => {
            eprintln!("D3D12-PSO graphics PS {error}");
            return E_NOTIMPL;
        }
    };
    let Some(root) = crate::hle::native_bind::create_root_signature_many(host, &[&vs, &ps]) else {
        return E_FAIL;
    };
    let root_pointer = root;
    let pipeline = riptide_render::pso::GraphicsPipelineDesc {
        root_signature: &root_pointer,
        vs: Some(&vs.dxil),
        ps: Some(&ps.dxil),
        ms: None,
        input_layout: &inputs,
        blend_state: blend,
        sample_mask,
        rasterizer_state: rasterizer,
        depth_stencil_state: depth,
        primitive_topology_type: topology,
        num_render_targets,
        rtv_formats,
        dsv_format,
        sample_desc,
        node_mask: 0,
        flags: 0,
    };
    let mut device = HostPipelineDevice { host, iid };
    match device.create_graphics_pipeline(&pipeline) {
        Ok(object) => {
            let vs_len = vs.dxil.len();
            let ps_len = ps.dxil.len();
            // SAFETY: the caller's out pointer is non-null and writable.
            unsafe { *out = object };
            crate::hle::native_bind::register_pso(object, ps, root);
            eprintln!(
                "D3D12-PSO graphics object={object:p} root={root:p} vs={vs_len} ps={ps_len} rtv={} targets={num_render_targets} topology={:?}",
                rtv_formats[0].0, topology
            );
            S_OK
        }
        Err(error) => {
            eprintln!("D3D12-PSO graphics failed hr={:#x}", error.0 as u32);
            error.0
        }
    }
}

fn pso_topology(value: u32) -> riptide_render::pso::PrimitiveTopologyType {
    match value {
        1 => riptide_render::pso::PrimitiveTopologyType::Point,
        2 => riptide_render::pso::PrimitiveTopologyType::Line,
        3 => riptide_render::pso::PrimitiveTopologyType::Triangle,
        4 => riptide_render::pso::PrimitiveTopologyType::Patch,
        _ => riptide_render::pso::PrimitiveTopologyType::Undefined,
    }
}

fn dump_pso86(folder: &std::path::Path, call: u64, desc: &StreamDesc) {
    if call > 24
        || desc.stream.is_null()
        || desc.size == 0
        || !desc_readable(desc.stream as usize, desc.size)
    {
        return;
    }
    let _ = std::fs::create_dir_all(folder);
    let mut text = format!("call={call} size={} stream={:p}\n", desc.size, desc.stream);
    let mut at = 0usize;
    while at + 8 <= desc.size {
        // SAFETY: inside the readable stream.
        let kind = unsafe { *(desc.stream.add(at) as *const u32) };
        let Some((size, stage)) = subobject(kind) else {
            text.push_str(&format!("  at={at:#x} kind={kind} unknown\n"));
            break;
        };
        if at + size > desc.size {
            text.push_str(&format!("  at={at:#x} kind={kind} size={size} past end\n"));
            break;
        }
        match stage {
            Some(stage) => {
                // SAFETY: a shader subobject has its Bytecode at +8.
                let code = unsafe { &*(desc.stream.add(at + 8) as *const Bytecode) };
                text.push_str(&format!(
                    "  at={at:#x} kind={kind} size={size} stage={stage} code={:p} bytes={}\n",
                    code.code, code.size
                ));
                if !code.code.is_null()
                    && code.size > 0
                    && desc_readable(code.code as usize, code.size)
                {
                    // SAFETY: checked readable.
                    let bytes = unsafe { std::slice::from_raw_parts(code.code, code.size) };
                    let _ = std::fs::write(folder.join(format!("{call:02}-{stage}.bin")), bytes);
                }
            }
            None => {
                text.push_str(&format!("  at={at:#x} kind={kind} size={size}\n"));
                let data = unsafe { desc.stream.add(at + 4) };
                // SAFETY: the subobject lies inside the readable stream.
                let word = |offset: usize| unsafe { *(data.add(offset) as *const u32) };
                let float = |offset: usize| f32::from_bits(word(offset));
                match kind {
                    8 => {
                        text.push_str(&format!(
                            "    blend a2c={} indep={} rt0: enable={} logic={} src={} dst={} op={} srcA={} dstA={} opA={} logicOp={} mask={}\n",
                            word(0), word(4), word(8), word(12), word(16), word(20),
                            word(24), word(28), word(32), word(36), word(40), unsafe {
                                *data.add(44)
                            }
                        ));
                    }
                    9 => text.push_str(&format!("    sample_mask={:#x}\n", word(0))),
                    10 => {
                        text.push_str(&format!(
                            "    raster fill={} cull={} front_ccw={} bias={} clamp={} slope={} clip={} multi={} aa={} forced={} cons={}\n",
                            word(0), word(4), word(8), word(12) as i32, float(16), float(20),
                            word(24), word(28), word(32), word(36), word(40)
                        ));
                    }
                    21 => {
                        text.push_str(&format!(
                            "    depth enable={} write={} func={} stencil={} read={} writeMask={} bounds={}\n",
                            word(0), word(4), word(8), word(12), unsafe { *data.add(16) },
                            unsafe { *data.add(17) }, word(60)
                        ));
                    }
                    14 => text.push_str(&format!("    topology={}\n", word(0))),
                    15 => {
                        let count = word(32);
                        let mut formats = String::new();
                        for i in 0..8 {
                            formats.push_str(&format!("{} ", word(i * 4)));
                        }
                        text.push_str(&format!("    rt_formats count={count} [{formats}]\n"));
                    }
                    16 => text.push_str(&format!("    depth_format={}\n", word(0))),
                    17 => text.push_str(&format!(
                        "    samples count={} quality={}\n",
                        word(0),
                        word(4)
                    )),
                    _ => {}
                }
                if kind == 12 {
                    // D3D12_INPUT_LAYOUT_DESC: pInputElementDescs, NumElements.
                    // SAFETY: the subobject is 24 bytes with the desc at +8.
                    let layout = unsafe { &*(desc.stream.add(at + 8) as *const InputLayoutDesc) };
                    text.push_str(&format!(
                        "    input elements={} at={:p}\n",
                        layout.count, layout.elements
                    ));
                    if !layout.elements.is_null()
                        && layout.count > 0
                        && layout.count <= 32
                        && desc_readable(
                            layout.elements as usize,
                            layout.count as usize * std::mem::size_of::<InputElement>(),
                        )
                    {
                        // SAFETY: checked readable.
                        let elements = unsafe {
                            std::slice::from_raw_parts(layout.elements, layout.count as usize)
                        };
                        for (index, element) in elements.iter().enumerate() {
                            let name = if element.name.is_null() {
                                "?".to_owned()
                            } else {
                                let mut out = String::new();
                                for i in 0..64 {
                                    // SAFETY: bounded semantic name in the title's memory.
                                    let byte = unsafe { *element.name.add(i) };
                                    if byte == 0 {
                                        break;
                                    }
                                    out.push(byte as char);
                                }
                                out
                            };
                            text.push_str(&format!(
                                "    [{index}] {name} index={} format={} slot={} offset={} class={} step={}\n",
                                element.semantic_index,
                                element.format,
                                element.input_slot,
                                element.offset,
                                element.class,
                                element.step
                            ));
                        }
                    }
                }
            }
        }
        at += size;
    }
    let _ = std::fs::write(folder.join(format!("{call:02}-stream.txt")), text);
}

#[repr(C)]
struct InputLayoutDesc {
    elements: *const InputElement,
    count: u32,
    _pad: u32,
}

#[repr(C)]
struct InputElement {
    name: *const u8,
    semantic_index: u32,
    format: u32,
    input_slot: u32,
    offset: u32,
    class: u32,
    step: u32,
}

extern "system" fn create_compute_pipeline_state_x(
    this: *mut DeviceObject,
    desc: *const c_void,
    extensions: u32,
    extended: *const c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: the title passes its live device object.
    let host = unsafe { (*this).host };
    if host.is_null() || desc.is_null() || out.is_null() {
        note_missing_hr("Device.CreateComputePipelineStateX", E_NOTIMPL);
        return E_NOTIMPL;
    }
    if !desc_readable(desc as usize, 56) {
        eprintln!("D3D12-PSO compute desc={desc:p} unreadable -> E_INVALIDARG");
        return E_INVALIDARG;
    }
    let mut bytes = [0u8; 56];
    // SAFETY: desc_readable checked the 56-byte prefix.
    unsafe { std::ptr::copy_nonoverlapping(desc as *const u8, bytes.as_mut_ptr(), 56) };
    let head = parse_compute_head(&bytes);
    if head.cs == 0 || head.cs_len == 0 || !desc_readable(head.cs, head.cs_len) {
        eprintln!(
            "D3D12-PSO compute cs={:#x} len={} unreadable -> E_INVALIDARG",
            head.cs, head.cs_len
        );
        return E_INVALIDARG;
    }
    // SAFETY: desc_readable checked the shader bytes.
    let mut cs = unsafe { std::slice::from_raw_parts(head.cs as *const u8, head.cs_len) };
    let magic = if cs.len() >= 4 {
        format!("{:02x?}", &cs[..4])
    } else {
        "short".to_string()
    };
    let hash = blake3::hash(cs);
    let from = crate::eh::module_of(head.cs)
        .map(|module| module.describe())
        .unwrap_or_else(|| format!("{:#x}", head.cs));
    let call = PSO_CALLS.fetch_add(1, Ordering::Relaxed);
    if call < 64 {
        eprintln!(
            "D3D12-PSO compute call #{call} root={:#x} cs={:#x} from={from} bytes={} magic={magic} blake3={} node_mask={} flags={:#x}",
            head.root_signature,
            head.cs,
            head.cs_len,
            &hash.to_hex()[..16],
            head.node_mask,
            head.flags
        );
    }
    if std::env::var_os("RIPTIDE_ROOT_SIG_DUMP").is_some()
        && hash.to_hex().starts_with("5e68767498c57eb6")
    {
        dump_root_signature(head.root_signature);
    }
    // Optional diagnostic: keep every submitted shader container, keyed by hash.
    if let Ok(dir) = std::env::var("RIPTIDE_SHADER_DUMP") {
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("{}.bin", &hash.to_hex()[..16]);
        let _ = std::fs::write(std::path::Path::new(&dir).join(name), cs);
    }
    // A one-shot debug override, scoped to one source hash. The production
    // path below is hash-independent: `prepare` rebuilds the container when
    // (and only when) it replaces the DXIL part.
    let mut probe: Option<Vec<u8>> = None;
    let probe_hash = std::env::var("RIPTIDE_SHADER_PROBE_HASH")
        .unwrap_or_else(|_| "5e68767498c57eb6".to_owned());
    if let Ok(path) = std::env::var("RIPTIDE_SHADER_PROBE")
        && hash.to_hex().starts_with(&probe_hash)
    {
        match std::fs::read(&path) {
            Ok(bytes) => {
                eprintln!(
                    "SHADER-PROBE lowered={} original={} path={path:?}",
                    bytes.len(),
                    head.cs_len
                );
                probe = Some(bytes);
            }
            Err(error) => eprintln!("SHADER-PROBE read failed path={path:?}: {error}"),
        }
    }
    let probed = probe.is_some();
    let allow_console = std::env::var_os("RIPTIDE_SHADER_PROBE_ALLOW_CONSOLE").is_some();
    let mut replacement: Option<Vec<u8>> = None;
    let mut translated: Option<riptide_shader::emit::HostShader> = None;
    if probed && allow_console {
        eprintln!("SHADER-PROBE pre-pass bypassed (control)");
        replacement = probe.take();
    } else {
        let input = probe.as_deref().unwrap_or(cs);
        match crate::hle::shader::prepare_with_state(input, head.node_mask, head.flags) {
            Ok(crate::hle::shader::Prepared::Unchanged) => {}
            Ok(crate::hle::shader::Prepared::Rebuilt(bytes)) => {
                eprintln!(
                    "SHADER-REBUILD original={} rebuilt={} blake3={}",
                    head.cs_len,
                    bytes.len(),
                    &hash.to_hex()[..16]
                );
                replacement = Some(bytes);
            }
            Ok(crate::hle::shader::Prepared::Translated(host)) => {
                eprintln!(
                    "SHADER-TRANSLATED original={} dxil={} stage={:?} user_data_dwords={} root={:#x} node_mask={} flags={:#x} blake3={}",
                    head.cs_len,
                    host.dxil.len(),
                    host.stage,
                    host.user_data_dwords(),
                    head.root_signature,
                    head.node_mask,
                    head.flags,
                    &hash.to_hex()[..16]
                );
                replacement = Some(host.dxil.clone());
                translated = Some(host);
            }
            Err(crate::hle::shader::PrepareError::ConsoleOnly(console)) => {
                eprintln!(
                    "SHADER-CONSOLE-ONLY intrinsic={:?} lowering={:?} root={:#x} cs={:#x} from={from} bytes={} magic={magic} blake3={} -> E_NOTIMPL",
                    console.intrinsic,
                    console.lowering,
                    head.root_signature,
                    head.cs,
                    head.cs_len,
                    &hash.to_hex()[..16]
                );
                return E_NOTIMPL;
            }
            Err(error) => {
                eprintln!(
                    "SHADER-PREPARE {error} root={:#x} cs={:#x} from={from} bytes={} magic={magic} blake3={} -> E_FAIL",
                    head.root_signature,
                    head.cs,
                    head.cs_len,
                    &hash.to_hex()[..16]
                );
                return E_FAIL;
            }
        }
    }
    if let Some(bytes) = &replacement {
        cs = bytes;
    }
    let mut translated_root = std::ptr::null_mut();
    if let Some(host_shader) = &translated {
        let Some(root) = crate::hle::native_bind::create_root_signature(host, host_shader) else {
            eprintln!(
                "NATIVE-ROOT failed root={:#x} cs={:#x} blake3={} -> E_FAIL",
                head.root_signature,
                head.cs,
                &hash.to_hex()[..16]
            );
            return E_FAIL;
        };
        translated_root = root;
    }
    let root_signature = if translated_root.is_null() {
        head.root_signature as *mut c_void
    } else {
        translated_root
    };
    let mut device = HostPipelineDevice { host, iid };
    let pipeline = ComputePipelineDesc {
        root_signature: &root_signature,
        cs,
        node_mask: head.node_mask,
        flags: head.flags,
    };
    let result = device.create_compute_pipeline(&pipeline);
    probe_device_removed(host, "Device.CreateComputePipelineState");
    fence_oracle("PSOs");
    oracle_after_call(host, "Device.CreateComputePipelineState");
    match result {
        Ok(object) => {
            // SAFETY: the caller's out pointer is non-null and writable.
            unsafe { *out = object };
            if let Some(host_shader) = translated.take() {
                crate::hle::native_bind::register_pso(object, host_shader, translated_root);
                eprintln!(
                    "NATIVE-PSO registered pso={object:p} root={translated_root:p} cs={:#x} blake3={}",
                    head.cs,
                    &hash.to_hex()[..16]
                );
            }
            eprintln!(
                "D3D12-PSO compute object={object:p} root={:#x} cs={:#x} bytes={} node_mask={} flags={:#x} extensions={extensions} extended={extended:p}",
                head.root_signature, head.cs, head.cs_len, head.node_mask, head.flags
            );
            S_OK
        }
        Err(error) => {
            eprintln!(
                "D3D12-PSO compute failed hr={:#010x} root={:#x} cs={:#x} from={from} bytes={} magic={magic} blake3={} node_mask={} flags={:#x}",
                error.0 as u32,
                head.root_signature,
                head.cs,
                head.cs_len,
                &hash.to_hex()[..16],
                head.node_mask,
                head.flags
            );
            error.0
        }
    }
}

type HostCreateView = unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, u64);
type HostCreateCbv = unsafe extern "system" fn(*mut c_void, *const c_void, u64);
type HostCreateUav =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void, u64);
static VIEWS_CREATED: AtomicU64 = AtomicU64::new(0);
static VIEWS_SKIPPED: AtomicU64 = AtomicU64::new(0);
static DRAWS_SKIPPED: AtomicU64 = AtomicU64::new(0);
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
    if let Err(reason) = title_pointer(resource as usize, std::mem::size_of::<ResourceObject>()) {
        eprintln!("D3D12-VIEW {label} refuse resource={resource:p}: {reason}");
        return None;
    }
    // SAFETY: `title_pointer` checked the whole wrapper is a readable committed
    // range and the vtable check below proves it is ours.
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

fn cbv_probe_enabled() -> bool {
    std::env::var_os("RIPTIDE_CBV_PROBE").is_some()
}

fn cbv_untranslated_enabled() -> bool {
    std::env::var_os("RIPTIDE_CBV_UNTRANSLATED").is_some()
}

const D3D12_HEAP_TYPE_UPLOAD: u32 = 2;
const D3D12_RESOURCE_STATE_GENERIC_READ: u32 = 0x800;
const CBV_LARGEST: u32 = 64 << 10;

#[repr(C)]
#[derive(Clone, Copy)]
struct ConstantBufferViewDesc {
    buffer_location: u64,
    size_in_bytes: u32,
    _pad: u32,
}

const _: () = assert!(std::mem::size_of::<ConstantBufferViewDesc>() == 16);

/// The host's constant-buffer size for a title size: whole 256s, at most the
/// 64 KiB a shader can index. The host removes the device for a larger view or
/// for a size that is not a multiple of 256.
fn constant_bytes(size: u32) -> u32 {
    size.min(CBV_LARGEST).next_multiple_of(256)
}

#[derive(Clone, Copy)]
struct ConstantUpload {
    title: u64,
    size: u32,
    host_bytes: u32,
    host_handle: u64,
    resource: usize,
    cpu: usize,
    gpu: u64,
}

static CONSTANT_UPLOADS: OnceLock<Mutex<Vec<ConstantUpload>>> = OnceLock::new();

fn constant_uploads() -> &'static Mutex<Vec<ConstantUpload>> {
    CONSTANT_UPLOADS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Copy the title's bytes into the upload buffer, zeroing the 256-byte tail.
/// The title VA is read directly; a registered host resource is not required
/// for constants, but an uncommitted title range is a loud failure, not a
/// zero-filled substitute.
fn refresh_constant_upload(upload: &ConstantUpload) -> bool {
    let cpu = upload.cpu as *mut u8;
    // SAFETY: the persistent mapping covers `host_bytes` of upload memory.
    unsafe { std::ptr::write_bytes(cpu, 0, upload.host_bytes as usize) };
    let len = u64::from(upload.size).min(u64::from(CBV_LARGEST));
    if len == 0 {
        return true;
    }
    if !desc_readable(upload.title as usize, len as usize) {
        eprintln!(
            "CBV-SOURCE-UNREADABLE title={:#x} size={} page={:?}",
            upload.title,
            upload.size,
            crate::hle::xmem::query_page(upload.title)
        );
        return false;
    }
    // SAFETY: the title range is committed and the upload mapping holds `len`
    // bytes; both were checked above.
    unsafe { std::ptr::copy_nonoverlapping(upload.title as *const u8, cpu, len as usize) };
    true
}

/// One persistent upload buffer per `(title address, size, host descriptor
/// handle)`. The initial fill makes the descriptor valid at creation; the
/// authoritative refresh is at the submit entry, matching the translator's
/// `defer_constants`/submission policy. Keeping every buffer alive is
/// deliberate: a descriptor byte may have been copied to another title heap,
/// and this loader does not track those copies yet.
fn constant_upload(device: *mut c_void, title: u64, size: u32, host_handle: u64) -> Option<u64> {
    let host_bytes = constant_bytes(size);
    {
        let uploads = constant_uploads()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(upload) = uploads.iter().copied().find(|upload| {
            upload.title == title && upload.size == size && upload.host_handle == host_handle
        }) {
            drop(uploads);
            return refresh_constant_upload(&upload).then_some(upload.gpu);
        }
    }

    let heap = HeapProperties {
        heap_type: D3D12_HEAP_TYPE_UPLOAD,
        cpu_page_property: 0,
        memory_pool_preference: 0,
        creation_node_mask: 0,
        visible_node_mask: 0,
    };
    let desc = ResourceDesc {
        dimension: 1,
        width: u64::from(host_bytes).max(1),
        height: 1,
        depth_or_array_size: 1,
        mip_levels: 1,
        format: 0,
        sample_count: 1,
        sample_quality: 0,
        // D3D12_TEXTURE_LAYOUT_ROW_MAJOR, as host_resource_desc sets for buffers.
        layout: 1,
        flags: 0,
        ..ResourceDesc::default()
    };
    let create = unsafe {
        host_method::<HostCreateCommittedResource>(device, pc::device::CREATE_COMMITTED_RESOURCE)
    };
    let mut resource: *mut c_void = std::ptr::null_mut();
    if cbv_probe_enabled() {
        eprintln!(
            "CBV-TRANSLATE create heap_type={} node=({},{}) dim={} width={} height={} depth={} mips={} format={} sample={} layout={} flags={} state={:#x}",
            heap.heap_type,
            heap.creation_node_mask,
            heap.visible_node_mask,
            desc.dimension,
            desc.width,
            desc.height,
            desc.depth_or_array_size,
            desc.mip_levels,
            desc.format,
            desc.sample_count,
            desc.layout,
            desc.flags,
            D3D12_RESOURCE_STATE_GENERIC_READ
        );
    }
    // SAFETY: the host device, an upload heap and buffer description, the
    // GENERIC_READ initial state and the resource IID.
    probe_device_removed(device, "Device.CreateCommittedResource(upload).before");
    let hr = unsafe {
        create(
            device,
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            std::ptr::null(),
            &IID_ID3D12_RESOURCE,
            &mut resource,
        )
    };
    probe_device_removed(device, "Device.CreateCommittedResource(upload)");
    if hr < 0 || resource.is_null() {
        eprintln!(
            "CBV-TRANSLATE upload create failed hr={hr:#x} title={title:#x} size={size} host_bytes={host_bytes}"
        );
        return None;
    }
    let map = unsafe { host_method::<HostResourceMap>(resource, pc::resource::MAP) };
    let mut cpu: *mut c_void = std::ptr::null_mut();
    // SAFETY: a host upload resource, subresource 0 and the whole range.
    let map_hr = unsafe { map(resource, 0, std::ptr::null(), &mut cpu) };
    if map_hr < 0 || cpu.is_null() {
        eprintln!("CBV-TRANSLATE upload map failed hr={map_hr:#x} title={title:#x}");
        // SAFETY: the resource we just created.
        unsafe { host_release(resource) };
        return None;
    }
    let gpu_fn = unsafe {
        host_method::<HostResourceGpuAddress>(resource, pc::resource::GET_GPU_VIRTUAL_ADDRESS)
    };
    // SAFETY: a live upload resource.
    let gpu = unsafe { gpu_fn(resource) };
    let upload = ConstantUpload {
        title,
        size,
        host_bytes,
        host_handle,
        resource: resource as usize,
        cpu: cpu as usize,
        gpu,
    };
    if !refresh_constant_upload(&upload) {
        // SAFETY: the resource we just created and mapped.
        unsafe { host_release(resource) };
        return None;
    }
    constant_uploads()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(upload);
    let resource = resource_containing(title);
    if resource.is_none() {
        eprintln!(
            "CBV-SOURCE-UNREGISTERED title={title:#x} size={size:#x} page={:?} reason=CreatePlacedResourceX was never called for this title address (the copy uses the committed title page)",
            crate::hle::xmem::query_page(title)
        );
    }
    let resource_text = resource.map_or_else(
        || "none".to_owned(),
        |(pointer, offset, gpu_base, size)| {
            format!("{pointer:p} offset={offset:#x} host_gpu={gpu_base:#x} size={size:#x}")
        },
    );
    if cbv_probe_enabled() {
        eprintln!(
            "CBV-TRANSLATE title={title:#x} size={size:#x} host_bytes={host_bytes:#x} host_handle={host_handle:#x} upload_host={:#x} upload_gpu={gpu:#x} pool={:?} page={:?} resource={resource_text}",
            upload.resource,
            crate::hle::page_pool::containing(title).map(|(handle, pool)| (handle, pool.base)),
            crate::hle::xmem::query_page(title)
        );
    }
    Some(gpu)
}

/// Refresh every live constant upload from its title range. Called at the
/// submit entry: the reference copies constants when the list is submitted, not
/// once at view creation.
fn refresh_constant_uploads() {
    let uploads = constant_uploads()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    for upload in uploads.iter() {
        refresh_constant_upload(upload);
    }
}

/// Opt-in (`RIPTIDE_CBV_PROBE=1`) CBV input log: the CPU destination, its
/// bounds in the title shadow and the host heap, the description's
/// `BufferLocation`/`SizeInBytes`, the pool that owns the address and the host
/// resource whose range contains it. A console VA where the host expects the
/// host resource's GPU VA, or a size the host refuses, is visible here instead
/// of only as a removed device.
fn log_cbv_probe(desc: *const c_void, record: HeapRecord, handle: u64, host_handle: u64) {
    if !cbv_probe_enabled() || desc.is_null() {
        return;
    }
    // SAFETY: the title passes at least the standard 16-byte CBV description.
    let words = unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 4]>()) };
    let buffer_location = u64::from(words[0]) | (u64::from(words[1]) << 32);
    let size_in_bytes = u64::from(words[2]);
    let stride = u64::from(record.stride.max(1));
    let offset = handle.saturating_sub(record.start);
    let host_offset = host_handle.saturating_sub(record.host_start);
    let index = offset / stride;
    let shadow_bytes = u64::from(record.shadow_count) * stride;
    let logical_bytes = u64::from(record.logical_count) * stride;
    let host_bytes = u64::from(record.host_count) * stride;
    let in_shadow = offset.is_multiple_of(stride) && offset < shadow_bytes;
    let in_host = host_offset.is_multiple_of(stride) && host_offset < host_bytes;
    let pool = crate::hle::page_pool::containing(buffer_location);
    let resource = resource_containing(buffer_location);
    let page = crate::hle::xmem::query_page(buffer_location);
    let readable = size_in_bytes == 0
        || desc_readable(
            buffer_location as usize,
            size_in_bytes.min(u64::from(CBV_LARGEST)) as usize,
        );
    if resource.is_none() && buffer_location != 0 {
        eprintln!(
            "CBV-SOURCE-UNREGISTERED title={buffer_location:#x} size={size_in_bytes:#x} page={page:?} reason=CreatePlacedResourceX was never called for this title address (the copy uses the committed title page)"
        );
    }
    let pool_text = pool.map_or_else(
        || "pool=none".to_owned(),
        |(pool_handle, pool)| {
            format!(
                "pool=#{pool_handle} base={:#x} offset={:#x}",
                pool.base,
                buffer_location - pool.base
            )
        },
    );
    let resource_text = resource.map_or_else(
        || "resource=none".to_owned(),
        |(pointer, resource_offset, gpu_base, size)| {
            let expected = gpu_base.wrapping_add(resource_offset);
            format!(
                "resource={pointer:p} title_offset={resource_offset:#x} size={size:#x} host_gpu={gpu_base:#x} expected_host_gpu={expected:#x} matches_host_gpu={}",
                buffer_location == expected
            )
        },
    );
    eprintln!(
        "CBV-PROBE handle={handle:#x} host_handle={host_handle:#x} offset={offset:#x} index={index} stride={stride} shadow_bytes={shadow_bytes} logical_bytes={logical_bytes} host_bytes={host_bytes} in_shadow={in_shadow} in_host={in_host} buffer_location={buffer_location:#x} size_in_bytes={size_in_bytes:#x} location_256_aligned={} size_multiple_256={} size_in_cbv_limit={} desc=[{:#x},{:#x},{:#x},{:#x}] page={page:?} readable={readable} {pool_text} {resource_text}",
        buffer_location.is_multiple_of(256),
        size_in_bytes.is_multiple_of(256),
        (1..=65536).contains(&size_in_bytes),
        words[0],
        words[1],
        words[2],
        words[3],
    );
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
    // A console depth format 53 has no host-compatible shader view: a
    // shader view of the D32_FLOAT stand-in removes the device. Keep the
    // resource and write a null descriptor; the dependent view is named and
    // counted (the reference's lazy-skip path).
    let skip_86_srv = label == "Device.CreateShaderResourceView"
        && std::env::var_os("RIPTIDE_SKIP_86_SRV").is_some()
        && !resource.is_null()
        && unsafe { (*resource).desc.format == 86 };
    let host_resource = if skip_86_srv
        || ((label == "Device.CreateShaderResourceView"
            || label == "Device.CreateDepthStencilView")
            && !resource.is_null()
            && unsafe { (*resource).desc.flags & 0x2 != 0 }
            && (unsafe { (*resource).desc.format == 53 }
                || host_resource_desc(unsafe { &(*resource).desc }).format == 40))
    {
        let skip_format = if resource.is_null() {
            0
        } else {
            unsafe { (*resource).desc.format }
        };
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-VIEW {label} skip: console format {skip_format} has no host-compatible view; null descriptor (named deviation)"
            );
        });
        VIEWS_SKIPPED.fetch_add(1, Ordering::Relaxed);
        std::ptr::null_mut()
    } else {
        host_resource
    };
    // SAFETY: `host_view_resource` accepted the wrapper above.
    let resource_host_format = if resource.is_null() {
        0
    } else {
        host_resource_desc(unsafe { &(*resource).desc }).format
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
    // The console SRV record has a padding word at index 3; the PC union starts
    // there. Read the console width, then map the fields by name.
    let mut source_words = [0u32; MAX_VIEW_WORDS];
    let mut source_len = 0;
    if !desc.is_null() {
        // SAFETY: the first two words are the format and dimension; the caller
        // owns the description for this call.
        let dimension = unsafe { *(desc as *const u32).add(1) };
        let wanted = console_view_width(label, dimension).min(MAX_VIEW_WORDS);
        for count in (1..=wanted).rev() {
            if desc_readable(desc as usize, count * 4) {
                source_len = count;
                break;
            }
        }
        for (index, word) in source_words.iter_mut().take(source_len).enumerate() {
            // SAFETY: desc_readable checked the source_len words above.
            *word = unsafe { std::ptr::read_unaligned((desc as *const u32).add(index)) };
        }
    }
    let title_format = source_words[0];
    let (host_words, host_count) = match widen_view_desc(
        label,
        &source_words[..source_len],
        resource_host_format,
    ) {
        Ok(built) => built,
        Err(reason) => {
            eprintln!(
                "D3D12-VIEW {label} rejected: {reason} resource={host_resource:p} format={title_format:#x} handle={handle:#x} -> null descriptor (named deviation)"
            );
            write_null_view(label, record, host_handle, handle);
            VIEWS_SKIPPED.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
    };
    let host_desc = if desc.is_null() {
        desc
    } else if label == "Device.CreateShaderResourceView"
        || host_words[0] != title_format
        || host_count != 6
    {
        host_words.as_ptr().cast::<c_void>()
    } else {
        desc
    };
    let create = unsafe { host_method::<HostCreateView>(device.host, host_slot) };
    log_view_function(create as usize, host_slot, device.host);
    if std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_some() {
        let raw = if desc.is_null() || !desc_readable(desc as usize, 48) {
            [0u32; 12]
        } else {
            // SAFETY: `desc_readable` checked the 12 words at a user-space address.
            unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 12]>()) }
        };
        let (title_resource, host_resource_shape, title_va, resource_host_matches) =
            if resource.is_null() {
                (ResourceDesc::default(), ResourceDesc::default(), 0, false)
            } else {
                // SAFETY: `host_view_resource` accepted the wrapper above.
                let desc = unsafe { (*resource).desc };
                let host = host_resource_desc(&desc);
                let wrapper_host = unsafe { (*resource).host };
                (
                    desc,
                    host,
                    unsafe { (*resource).title_address },
                    wrapper_host == host_resource,
                )
            };
        let expected_heap_kind = match label {
            "Device.CreateShaderResourceView"
            | "Device.CreateUnorderedAccessView"
            | "Device.CreateConstantBufferView" => 0u32, // CBV_SRV_UAV
            "Device.CreateRenderTargetView" => 2, // RTV
            "Device.CreateDepthStencilView" => 3, // DSV
            _ => record.kind,
        };
        let stride = u64::from(record.stride.max(1));
        let handle_index = host_handle.saturating_sub(record.host_start) / stride;
        let shader_visible = record.flags & DESCRIPTOR_HEAP_SHADER_VISIBLE != 0;
        let heap_ok = record.kind == expected_heap_kind
            && (expected_heap_kind != 0 || shader_visible)
            && handle_index < u64::from(record.host_count);
        let resource_registered =
            !resource.is_null() && resource_at(title_va).is_some_and(|pointer| pointer == resource);
        if !heap_ok {
            eprintln!(
                "D3D12-VIEW {label} HEAP-VIEW-MISMATCH heap={:#x} kind={} expected_kind={expected_heap_kind} flags={:#x} shader_visible={shader_visible} handle={host_handle:#x} heap_start={:#x} index={handle_index} slots={} stride={}",
                record.host_heap,
                record.kind,
                record.flags,
                record.host_start,
                record.host_count,
                record.stride
            );
        }
        eprintln!(
            "D3D12-VIEW desc {label} resource={host_resource:p} resource_dim={} resource_w={} resource_h={} resource_mips={} resource_fmt={:#x} resource_flags={:#x} host_res_dim={} host_res_w={} host_res_h={} host_res_depth={} host_res_mips={} host_res_fmt={:#x} host_res_flags={:#x} host_res_layout={} host_res_sample={} title_va={title_va:#x} resource_registered={resource_registered} resource_host_matches={resource_host_matches} heap={:#x} heap_kind={} heap_flags={:#x} heap_slots={} heap_stride={} handle_index={handle_index} heap_ok={heap_ok} resource_format={resource_host_format:#x} title_format={title_format:#x} host_format={:#x} words={:08x?} raw={raw:08x?} handle={handle:#x} host_handle={host_handle:#x}",
            title_resource.dimension,
            title_resource.width,
            title_resource.height,
            title_resource.mip_levels,
            title_resource.format,
            title_resource.flags,
            host_resource_shape.dimension,
            host_resource_shape.width,
            host_resource_shape.height,
            host_resource_shape.depth_or_array_size,
            host_resource_shape.mip_levels,
            host_resource_shape.format,
            host_resource_shape.flags,
            host_resource_shape.layout,
            host_resource_shape.sample_count,
            record.host_heap,
            record.kind,
            record.flags,
            record.host_count,
            record.stride,
            host_words[0],
            &host_words[..host_count]
        );
    }
    bracket_call(device.host, label, || {
        // SAFETY: a host device, a host resource, the (stand-in) description and
        // a host descriptor handle. The host method returns void.
        unsafe { create(device.host, host_resource, host_desc, host_handle) }
    });
    if std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_some()
        && host_handle != 0
        && desc_readable(host_handle as usize, 32)
    {
        // The bytes the host actually wrote at the CPU handle, read back from
        // the descriptor heap (not through the desc helper).
        let dwords = unsafe { std::ptr::read_unaligned(host_handle as *const [u32; 8]) };
        eprintln!(
            "D3D12-VIEW descriptor {label} host_handle={host_handle:#x} dwords={dwords:08x?}"
        );
    }
    oracle_after_call(device.host, label);
    copy_view_to_shadow(record, host_handle, handle);
    if label == "Device.CreateShaderResourceView" {
        verify_view_equality(&ViewEquality {
            label,
            is_uav: false,
            host: device.host,
            resource: host_resource,
            counter: std::ptr::null_mut(),
            desc: host_desc,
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
    if host_slot == pc::device::CREATE_RENDER_TARGET_VIEW {
        rtv_resources()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(handle, host_resource as usize);
        rtv_words()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(handle, host_words[..6].try_into().expect("six words"));
    }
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
    log_cbv_probe(desc, record, handle, host_handle);
    if desc.is_null() {
        eprintln!(
            "D3D12-VIEW Device.CreateConstantBufferView reject handle={handle:#x} (null description)"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: the title passes at least the standard 16-byte CBV description.
    let words = unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 4]>()) };
    let title_location = u64::from(words[0]) | (u64::from(words[1]) << 32);
    let title_size = words[2];
    let host_desc = if title_location == 0 {
        if title_size != 0 {
            eprintln!(
                "CBV-NULL-SIZE title=0x0 size={title_size:#x} handle={handle:#x} (a null location is a null view)"
            );
        }
        ConstantBufferViewDesc {
            buffer_location: 0,
            size_in_bytes: 0,
            _pad: 0,
        }
    } else {
        match constant_upload(device.host, title_location, title_size, host_handle) {
            Some(gpu) => ConstantBufferViewDesc {
                buffer_location: gpu,
                size_in_bytes: constant_bytes(title_size),
                _pad: 0,
            },
            None => {
                eprintln!(
                    "CBV-TRANSLATE-FAILED title={title_location:#x} size={title_size:#x} handle={handle:#x} host_handle={host_handle:#x}"
                );
                if cbv_untranslated_enabled() {
                    eprintln!(
                        "CBV-UNTRANSLATED title={title_location:#x} size={title_size:#x} handle={handle:#x} (crawl aid: null descriptor written, the invalid descriptor is not forwarded)"
                    );
                    write_null_view(
                        "Device.CreateConstantBufferView",
                        record,
                        host_handle,
                        handle,
                    );
                    record_call(
                        "Device.CreateConstantBufferView",
                        E_FAIL as i64,
                        format!(
                            "untranslated title={title_location:#x} size={title_size:#x} handle={handle:#x}"
                        ),
                    );
                    return 0;
                }
                return E_FAIL as u32 as u64;
            }
        }
    };
    let create = unsafe {
        host_method::<HostCreateCbv>(device.host, pc::device::CREATE_CONSTANT_BUFFER_VIEW)
    };
    log_view_function(create as usize, 17, device.host);
    bracket_call(device.host, "Device.CreateConstantBufferView", || {
        // SAFETY: a host device, the translated CBV description and a host
        // descriptor handle. The host method returns void.
        unsafe {
            create(
                device.host,
                &host_desc as *const _ as *const c_void,
                host_handle,
            )
        }
    });
    fence_oracle("CBV");
    oracle_after_call(device.host, "Device.CreateConstantBufferView");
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
    // SAFETY: `host_view_resource` accepted the wrapper above.
    let resource_host_format = if resource.is_null() {
        0
    } else {
        host_resource_desc(unsafe { &(*resource).desc }).format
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
    if !resource.is_null() && is_depth_resource(unsafe { &(*resource).desc }, resource_host_format)
    {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-VIEW Device.CreateUnorderedAccessView skip: console depth format 53 has no host-compatible UAV; null descriptor (named deviation)"
            );
        });
        let title_format = unsafe { (*resource).desc.format };
        eprintln!(
            "D3D12-VIEW Device.CreateUnorderedAccessView skip: depth resource format={title_format:#x} host={resource_host_format:#x} handle={handle:#x} title_va={:#x}",
            unsafe { (*resource).title_address }
        );
        write_null_view(
            "Device.CreateUnorderedAccessView",
            record,
            host_handle,
            handle,
        );
        VIEWS_SKIPPED.fetch_add(1, Ordering::Relaxed);
        record_call(
            "Device.CreateUnorderedAccessView",
            0,
            format!("null depth handle={handle:#x} host={host_handle:#x}"),
        );
        note_view(
            "Device.CreateUnorderedAccessView",
            handle,
            host_handle,
            record,
        );
        return 0;
    }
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
    let mut source_words = [0u32; MAX_VIEW_WORDS];
    let mut source_len = 0;
    if !desc.is_null() {
        // SAFETY: the first two words are the format and dimension.
        let dimension = unsafe { *(desc as *const u32).add(1) };
        let wanted =
            console_view_width("Device.CreateUnorderedAccessView", dimension).min(MAX_VIEW_WORDS);
        for count in (1..=wanted).rev() {
            if desc_readable(desc as usize, count * 4) {
                source_len = count;
                break;
            }
        }
        for (index, word) in source_words.iter_mut().take(source_len).enumerate() {
            // SAFETY: desc_readable checked the source_len words above.
            *word = unsafe { std::ptr::read_unaligned((desc as *const u32).add(index)) };
        }
    }
    let title_format = source_words[0];
    let (host_words, host_count) = match widen_view_desc(
        "Device.CreateUnorderedAccessView",
        &source_words[..source_len],
        resource_host_format,
    ) {
        Ok(built) => built,
        Err(reason) => {
            eprintln!(
                "D3D12-VIEW Device.CreateUnorderedAccessView rejected: {reason} resource={host_resource:p} format={title_format:#x} handle={handle:#x} -> null descriptor (named deviation)"
            );
            write_null_view(
                "Device.CreateUnorderedAccessView",
                record,
                host_handle,
                handle,
            );
            VIEWS_SKIPPED.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
    };
    let host_desc = if desc.is_null() {
        desc
    } else if host_words[0] != title_format || host_count != 6 {
        host_words.as_ptr().cast::<c_void>()
    } else {
        desc
    };
    if std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_some() {
        let raw = if desc.is_null() || !desc_readable(desc as usize, 48) {
            [0u32; 12]
        } else {
            // SAFETY: `desc_readable` checked the 12 words.
            unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 12]>()) }
        };
        let (title_resource, host_resource_shape, title_va) = if resource.is_null() {
            (ResourceDesc::default(), ResourceDesc::default(), 0)
        } else {
            // SAFETY: `host_view_resource` accepted the wrapper above.
            let desc = unsafe { (*resource).desc };
            let host = host_resource_desc(&desc);
            (desc, host, unsafe { (*resource).title_address })
        };
        let stride = u64::from(record.stride.max(1));
        let handle_index = host_handle.saturating_sub(record.host_start) / stride;
        eprintln!(
            "D3D12-VIEW desc Device.CreateUnorderedAccessView resource={host_resource:p} resource_dim={} resource_w={} resource_h={} resource_mips={} resource_fmt={:#x} resource_flags={:#x} host_res_dim={} host_res_fmt={:#x} host_res_flags={:#x} title_va={title_va:#x} heap={:#x} heap_kind={} heap_flags={:#x} heap_slots={} heap_stride={} handle_index={handle_index} resource_format={resource_host_format:#x} title_format={title_format:#x} host_format={:#x} words={:08x?} raw={raw:08x?} handle={handle:#x} host_handle={host_handle:#x}",
            title_resource.dimension,
            title_resource.width,
            title_resource.height,
            title_resource.mip_levels,
            title_resource.format,
            title_resource.flags,
            host_resource_shape.dimension,
            host_resource_shape.format,
            host_resource_shape.flags,
            record.host_heap,
            record.kind,
            record.flags,
            record.host_count,
            record.stride,
            host_words[0],
            &host_words[..host_count]
        );
    }
    let create = unsafe {
        host_method::<HostCreateUav>(device.host, pc::device::CREATE_UNORDERED_ACCESS_VIEW)
    };
    log_view_function(create as usize, 19, device.host);
    bracket_call(device.host, "Device.CreateUnorderedAccessView", || {
        // SAFETY: a host device, a host resource and counter, the (stand-in)
        // description and a host descriptor handle. The host method returns void.
        unsafe {
            create(
                device.host,
                host_resource,
                host_counter,
                host_desc,
                host_handle,
            )
        }
    });
    if std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_some()
        && host_handle != 0
        && desc_readable(host_handle as usize, 32)
    {
        let dwords = unsafe { std::ptr::read_unaligned(host_handle as *const [u32; 8]) };
        eprintln!(
            "D3D12-VIEW descriptor Device.CreateUnorderedAccessView host_handle={host_handle:#x} dwords={dwords:08x?}"
        );
    }
    oracle_after_call(device.host, "Device.CreateUnorderedAccessView");
    copy_view_to_shadow(record, host_handle, handle);
    verify_view_equality(&ViewEquality {
        label: "Device.CreateUnorderedAccessView",
        is_uav: true,
        host: device.host,
        resource: host_resource,
        counter: host_counter,
        desc: host_desc,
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
    if std::env::var_os("RIPTIDE_PLACED_PROBE").is_some() {
        eprintln!(
            "PLACED-PROBE label={label} address={address:#x} caller={} resource_words={resource_words:?} view_words={view_words:?}",
            crate::boot::describe(crate::thunks::caller())
        );
    }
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
    let resource = match resource_at(address) {
        Some(resource) => resource,
        None => {
            let Some(desc) = placed_resource_desc(&resource_words) else {
                eprintln!(
                    "DESC-PLACED-RESOURCE invalid-record address={address:#x} handle={handle:#x} reason=the 14-dword record is not a resource description"
                );
                return E_INVALIDARG as u32 as u64;
            };
            let mut created: *mut c_void = std::ptr::null_mut();
            // The title placed the resource itself and never called
            // CreatePlacedResourceX for it (the translator's `texture_at`
            // case). Create the real host resource on demand from the
            // console resource record, not from the view description.
            //
            // A texture view names its resource by the record and carries no
            // placement address; there is no title page to place it on, so the
            // record is created as a committed host resource.
            let hr = if address == 0 {
                create_gpu_local_resource(
                    this,
                    0,
                    &desc,
                    0xffff_ffff,
                    std::ptr::null(),
                    &mut created,
                    "placed-view/record",
                )
            } else {
                create_placed_resource_impl(
                    this,
                    address,
                    &desc,
                    0xffff_ffff,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut created,
                    false,
                )
            };
            if hr < 0 || created.is_null() {
                eprintln!(
                    "DESC-PLACED-RESOURCE create-failed address={address:#x} dimension={} width={} flags={:#x} handle={handle:#x} hr={hr:#x} reason=host refused the on-demand resource",
                    desc.dimension, desc.width, desc.flags
                );
                return E_INVALIDARG as u32 as u64;
            }
            eprintln!(
                "DESC-PLACED-RESOURCE created address={address:#x} dimension={} width={} height={} format={} flags={:#x} host={created:p} (on demand from the resource record; named deviation until the title's creator call is implemented)",
                desc.dimension, desc.width, desc.height, desc.format, desc.flags
            );
            created.cast::<ResourceObject>()
        }
    };
    // SAFETY: the registry holds live resource objects.
    let object = unsafe { &*resource };
    if object.host.is_null() {
        eprintln!(
            "DESC-PLACED-RESOURCE unavailable address={address:#x} reason=resource has no host resource"
        );
        return E_INVALIDARG as u32 as u64;
    }
    let resource_host_format = host_resource_desc(&object.desc).format;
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
    let mut host_view_words = view_words;
    host_view_words[0] = host_view_format(view_words[0], resource_host_format, true);
    let host_desc = host_view_words.as_ptr() as *const c_void;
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
    oracle_after_call(device.host, label);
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
    if std::env::var_os("RIPTIDE_LIST_TRACE").is_some() {
        eprintln!("D3D12-DEVICE unknown from {}", describe_caller());
    }
    note_missing("Device.Unknown");
    E_NOTIMPL as u32 as u64
}

/// Console `RegisterPagePool` (device method `0x250`): `(address, pages, out)`.
/// The translator records `(address, pages)` after a 64 KiB alignment check and
/// never consults the table. This port also requires the whole range in a
/// modeled VA; the placement path uses the table for 40-bit addresses.
extern "system" fn register_page_pool(
    this: *mut DeviceObject,
    address: u64,
    pages: u32,
    out: *mut usize,
) -> i32 {
    if out.is_null() {
        eprintln!(
            "D3D12-PAGE-POOL reject address={address:#x} pages={pages} out=null -> E_INVALIDARG"
        );
        return E_INVALIDARG;
    }
    match crate::hle::page_pool::register(address, pages) {
        Ok(handle) => {
            let pool = crate::hle::page_pool::get(handle).expect("just-registered pool");
            // SAFETY: checked non-null; the title passes room for a handle.
            unsafe { *out = handle };
            eprintln!(
                "D3D12-PAGE-POOL register handle={handle} base={:#x} pages={} bytes={} end={:#x} alignment={:#x} bits={} from={}",
                pool.base,
                pool.pages,
                pool.bytes,
                pool.end(),
                pool.alignment,
                pool.bits,
                crate::boot::describe(crate::thunks::caller())
            );
            if pool_probe_enabled() {
                let extends = crate::hle::page_pool::ending_at(pool.base);
                eprintln!(
                    "D3D12-POOL-END-PROBE register handle={handle} base={:#x} end={:#x} extends_pool_end={}",
                    pool.base,
                    pool.end(),
                    extends.is_some()
                );
            }
            if !this.is_null() {
                // SAFETY: checked non-null; the device lives for the call.
                let host = unsafe { (*this).host };
                oracle_after_call(host, "RegisterPagePool");
            }
            S_OK
        }
        Err(error) => {
            eprintln!(
                "D3D12-PAGE-POOL reject address={address:#x} pages={pages}: {error} -> E_INVALIDARG"
            );
            E_INVALIDARG
        }
    }
}

/// Console `UnregisterPagePool` (device method `0x258`).
extern "system" fn unregister_page_pool(_this: *mut DeviceObject, handle: usize) -> i32 {
    if crate::hle::page_pool::unregister(handle) {
        eprintln!("D3D12-PAGE-POOL unregister handle={handle}");
        S_OK
    } else {
        eprintln!("D3D12-PAGE-POOL unregister handle={handle}: unknown -> E_INVALIDARG");
        E_INVALIDARG
    }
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
    let console_descs: Vec<ResourceDesc> = if descs.is_null() || count == 0 {
        Vec::new()
    } else {
        // SAFETY: the title passes `count` console descriptions.
        unsafe { std::slice::from_raw_parts(descs, count) }.to_vec()
    };
    let host_descs: Vec<ResourceDesc> = console_descs.iter().map(host_resource_desc).collect();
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
    for (console, host) in console_descs.iter().zip(host_descs.iter()) {
        log_target_allocation(console, host, info.size);
    }
    if info.size == 0 || info.size == u64::MAX {
        for (index, desc) in host_descs.iter().enumerate() {
            eprintln!(
                "D3D12-ALLOC refused index={index} dimension={} width={} height={} depth={} mips={} format={} sample={} quality={} layout={:#x} flags={:#x}",
                desc.dimension,
                desc.width,
                desc.height,
                desc.depth_or_array_size,
                desc.mip_levels,
                desc.format,
                desc.sample_count,
                desc.sample_quality,
                desc.layout,
                desc.flags
            );
        }
    }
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

/// Console slot 108 (`+0x360`): `GetResourceAllocationInfo2`, the newer
/// description form with a per-resource placement array. The console ABI is
/// `(out, this, visible, count, descs, each) -> out`; `each` is
/// `{offset, alignment, size}` per description (24 bytes).
extern "system" fn get_resource_allocation_info2(
    out: *mut ResourceAllocationInfo,
    this: *mut DeviceObject,
    visible: u32,
    count: u32,
    descs: *const ResourceDesc1,
    each: *mut AllocationInfo1,
) -> *mut ResourceAllocationInfo {
    if out.is_null() {
        return out;
    }
    // SAFETY: the caller passes room for the 16-byte result.
    unsafe { out.write(ResourceAllocationInfo::default()) };
    if this.is_null() || descs.is_null() || count == 0 {
        return out;
    }
    // SAFETY: checked non-null; the device lives for the call.
    let device = unsafe { &*this };
    if device.host.is_null() {
        note_missing("Device.GetResourceAllocationInfo2");
        return out;
    }
    let count = count as usize;
    // SAFETY: the title passes `count` 72-byte descriptions.
    let descs = unsafe { std::slice::from_raw_parts(descs, count) };
    let allocation = unsafe {
        host_method::<HostAllocationInfo>(device.host, pc::device::GET_RESOURCE_ALLOCATION_INFO)
    };
    let mut total = ResourceAllocationInfo {
        size: 0,
        alignment: 0x1000,
    };
    for (index, desc) in descs.iter().enumerate() {
        let host_desc = host_resource_desc(&desc.desc);
        let mut info = ResourceAllocationInfo::default();
        // SAFETY: the host device, one translated description and our out
        // struct.
        unsafe { allocation(device.host, &mut info, visible, 1, &host_desc) };
        log_target_allocation(&desc.desc, &host_desc, info.size);
        if info.size == 0 || info.size == u64::MAX || info.alignment == 0 {
            if !each.is_null() {
                // SAFETY: the title passes room for `count` entries.
                unsafe {
                    each.add(index).write(AllocationInfo1 {
                        offset: u64::MAX,
                        alignment: 0,
                        size: u64::MAX,
                    })
                };
            }
            total = ResourceAllocationInfo {
                size: u64::MAX,
                alignment: 0,
            };
            break;
        }
        let offset = total.size.next_multiple_of(info.alignment);
        if !each.is_null() {
            // SAFETY: the title passes room for `count` entries.
            unsafe {
                each.add(index).write(AllocationInfo1 {
                    offset,
                    alignment: info.alignment,
                    size: info.size,
                })
            };
        }
        total.size = offset + info.size;
        total.alignment = total.alignment.max(info.alignment);
    }
    // SAFETY: checked non-null at the top.
    unsafe { out.write(total) };
    let caller = crate::thunks::caller();
    eprintln!(
        "D3D12-ALLOC2 size={} alignment={} visible={visible} count={count} from={}",
        total.size,
        total.alignment,
        crate::boot::describe(caller)
    );
    record_call(
        "Device.GetResourceAllocationInfo2",
        0,
        format!(
            "size={} alignment={} count={count}",
            total.size, total.alignment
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
    /// A private host fence: every submit is signalled and waited for, so the
    /// title never resets a list the GPU is still running (decision 0007).
    submit_fence: *mut c_void,
    submit_value: u64,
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
        // SAFETY: the last reference releases the submit fence, the host queue
        // and the wrapper.
        let fence = unsafe { (*this).submit_fence };
        if !fence.is_null() {
            unsafe { host_release(fence) };
        }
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
/// The host device that owns a queue, for the device reason probe. A queue
/// pointer is not a device; `GetDeviceRemovedReason` on it reads a foreign
/// vtable.
fn queue_device_host(this: *mut QueueObject) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let device = unsafe { (*this).device };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the console device wrapper holds the host device.
    unsafe { (*device).host }
}

type HostExecuteCommandLists = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);

static SUBMITS: AtomicU64 = AtomicU64::new(0);

/// Signs the submit with a private host fence and waits for it. The reference
/// runs the lists and waits (decision 0007); without the wait the title resets
/// a list the GPU is still running, and the host `Reset` returns E_INVALIDARG.
fn wait_for_submit(this: *mut QueueObject, host: *mut c_void) -> Result<(), String> {
    let device = queue_device_host(this);
    if device.is_null() {
        eprintln!("D3D12-QUEUE submit wait skipped (no host device; instrument)");
        return Ok(());
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let mut fence = unsafe { (*this).submit_fence };
    if fence.is_null() {
        let create = unsafe { host_method::<HostCreateFence>(device, pc::device::CREATE_FENCE) };
        let mut created: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create(device, 0, 0, &IID_ID3D12_FENCE, &mut created) };
        if hr < 0 || created.is_null() {
            return Err(format!("submit fence creation failed hr={hr:#x}"));
        }
        fence = created;
        unsafe { (*this).submit_fence = fence };
    }
    let value = unsafe { (*this).submit_value } + 1;
    unsafe { (*this).submit_value = value };
    let signal = unsafe { host_method::<HostQueueSignal>(host, pc::queue::SIGNAL) };
    let hr = unsafe { signal(host, fence, value) };
    if hr < 0 {
        return Err(format!("submit signal failed hr={hr:#x}"));
    }
    let get =
        unsafe { host_method::<HostGetCompletedValue>(fence, pc::fence::GET_COMPLETED_VALUE) };
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completed = unsafe { get(fence) };
    // `0xffffffffffffffff` is the removed sentinel, not a value past `value`.
    // Check it before the loop: `MAX < value` is false, so the old loop skipped
    // the check and reported a removed device as a completed submit.
    if completed == u64::MAX {
        return Err("submit wait: device removed".to_owned());
    }
    while completed < value {
        if completed == u64::MAX {
            return Err("submit wait: device removed".to_owned());
        }
        if Instant::now() >= deadline {
            return Err(format!("submit wait timed out at {completed} < {value}"));
        }
        std::thread::sleep(Duration::from_micros(200));
        completed = unsafe { get(fence) };
    }
    static WAIT_LOGGED: AtomicU64 = AtomicU64::new(0);
    let seen = WAIT_LOGGED.fetch_add(1, Ordering::Relaxed);
    if seen < 8 {
        eprintln!("D3D12-QUEUE submit wait value={value} completed={completed}");
    }
    Ok(())
}

/// Runs the host lists behind the console list pointers. A pointer that is not
/// one of ours, a list with no host list, or a list that has not been closed is
/// refused by name; the host queue is never called with a partial array.
fn execute_lists(
    this: *mut QueueObject,
    count: u32,
    lists: *const *mut c_void,
    label: &'static str,
) -> i32 {
    if this.is_null() {
        eprintln!("D3D12-QUEUE submit {label} null queue -> E_INVALIDARG");
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let host = unsafe { (*this).host };
    if host.is_null() {
        eprintln!("D3D12-QUEUE submit {label} no host queue -> E_NOTIMPL");
        return E_NOTIMPL;
    }
    if count == 0 {
        return S_OK;
    }
    if lists.is_null() {
        eprintln!(
            "D3D12-QUEUE submit {label} count={count} with a null list array -> E_INVALIDARG"
        );
        return E_INVALIDARG;
    }
    if let Err(reason) = title_span(
        lists as usize,
        count as usize,
        std::mem::size_of::<*mut c_void>(),
    ) {
        eprintln!(
            "D3D12-QUEUE submit {label} lists={lists:p} count={count} refused: {reason} -> E_INVALIDARG"
        );
        return E_INVALIDARG;
    }
    // SAFETY: title_span checked `count` readable list pointers.
    let pointers = unsafe { std::slice::from_raw_parts(lists, count as usize) };
    let mut host_lists = Vec::with_capacity(pointers.len());
    let mut submitted = Vec::with_capacity(pointers.len());
    for &pointer in pointers {
        if !is_list_object(pointer) {
            eprintln!(
                "D3D12-QUEUE submit {label} list {pointer:p} is not one of ours -> E_INVALIDARG"
            );
            return E_INVALIDARG;
        }
        let list = pointer as *mut ListObject;
        // SAFETY: the registry says `pointer` is a live ListObject.
        let (host_list, closed, kind) = unsafe { ((*list).host, (*list).closed, (*list).kind) };
        if host_list.is_null() {
            eprintln!("D3D12-QUEUE submit {label} list {pointer:p} has no host list -> E_NOTIMPL");
            return E_NOTIMPL;
        }
        if closed == 0 {
            eprintln!(
                "D3D12-QUEUE submit {label} list {pointer:p} kind={kind} ({}) is not closed -> E_INVALIDARG",
                queue_kind_name(kind)
            );
            return E_INVALIDARG;
        }
        if let Err(reason) = check_waits(list) {
            eprintln!("D3D12-QUEUE submit {label} list {pointer:p} {reason} -> E_FAIL");
            return E_FAIL;
        }
        host_lists.push(host_list);
        submitted.push(list);
    }
    // D3D12 forbids the same command list twice in one ExecuteCommandLists; the
    // runtime treats it as an invalid call and may remove the device.
    for i in 0..host_lists.len() {
        for j in (i + 1)..host_lists.len() {
            if host_lists[i] == host_lists[j] {
                eprintln!(
                    "D3D12-QUEUE submit {label} duplicate host list {:p} at {i},{j} -> E_INVALIDARG",
                    host_lists[i]
                );
                return E_INVALIDARG;
            }
        }
    }
    if list_trace_enabled() {
        for &list in &submitted {
            // SAFETY: the registry says `list` is a live ListObject.
            let (pointer, calls, trace) = unsafe {
                let calls = (*list).calls.load(Ordering::Relaxed);
                let trace = list_trace()
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .get(&(list as usize))
                    .cloned()
                    .unwrap_or_default();
                ((*list).host, calls, trace)
            };
            eprintln!("D3D12-SUBMIT list={list:p} host={pointer:p} calls={calls} trace={trace:?}");
        }
    }
    let device = queue_device_host(this);
    let reason_now = |stage: &str| {
        if device.is_null() {
            return;
        }
        let removed = unsafe {
            host_method::<HostDeviceRemovedReason>(device, pc::device::GET_DEVICE_REMOVED_REASON)
        };
        // SAFETY: the host device and its own removed-reason method.
        let reason = unsafe { removed(device) };
        if list_trace_enabled() || reason != S_OK {
            eprintln!(
                "D3D12-SUBMIT reason {label} {stage}={reason:#010x} ({})",
                device_removed_reason_name(reason)
            );
        }
    };
    let execute =
        unsafe { host_method::<HostExecuteCommandLists>(host, pc::queue::EXECUTE_COMMAND_LISTS) };
    reason_now("before");
    bracket_call(device, "Queue.ExecuteCommandLists", || {
        // SAFETY: the host queue and the host lists are live; the lists are closed.
        unsafe { execute(host, count, host_lists.as_ptr()) }
    });
    reason_now("after_execute");
    if let Err(reason) = wait_for_submit(this, host) {
        eprintln!("D3D12-QUEUE submit {label} {reason} -> E_FAIL");
        reason_now("after_wait");
        return E_FAIL;
    }
    reason_now("after_wait");
    if list_trace_enabled() {
        let mut traces = list_trace()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for &list in &submitted {
            traces.remove(&(list as usize));
        }
    }
    for &list in &submitted {
        apply_writes(list);
    }
    let submits = SUBMITS.fetch_add(1, Ordering::Relaxed) + 1;
    // SAFETY: checked non-null.
    eprintln!(
        "D3D12-QUEUE submit {label} count={count} queue_kind={} submits={submits}",
        unsafe { (*this).kind }
    );
    log_stream_totals("after submit");
    S_OK
}

/// Diagnostic: wait for the host queue to reach a freshly signalled fence
/// after each submit. If the removal disappears, the device was removed by a
/// GPU/CPU race (an allocator reset or a resource reused while the queue still
/// ran a list), not by a bad command.
fn wait_queue_idle(this: *mut QueueObject) {
    // SAFETY: the caller checked the queue is live.
    let (host, device) = unsafe { ((*this).host, queue_device_host(this)) };
    if host.is_null() || device.is_null() {
        return;
    }
    // SAFETY: the host device and its fence creation slot.
    let create = unsafe { host_method::<HostCreateFence>(device, pc::device::CREATE_FENCE) };
    let mut fence: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create(device, 0, 0, &IID_ID3D12_FENCE, &mut fence) };
    if hr < 0 || fence.is_null() {
        eprintln!("D3D12-WAIT submit: fence create failed hr={hr:#x}");
        return;
    }
    // SAFETY: the host queue and the new host fence.
    let signal = unsafe { host_method::<HostQueueSignal>(host, pc::queue::SIGNAL) };
    let hr = unsafe { signal(host, fence, 1) };
    if hr < 0 {
        eprintln!("D3D12-WAIT submit: signal failed hr={hr:#x}");
        unsafe { host_release(fence) };
        return;
    }
    // SAFETY: the host fence and its completed-value slot.
    let get =
        unsafe { host_method::<HostGetCompletedValue>(fence, pc::fence::GET_COMPLETED_VALUE) };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let completed = unsafe { get(fence) };
        if completed >= 1 {
            break;
        }
        if completed == u64::MAX {
            eprintln!("D3D12-WAIT submit: device removed while waiting");
            break;
        }
        if Instant::now() >= deadline {
            eprintln!("D3D12-WAIT submit: wait timed out");
            break;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    unsafe { host_release(fence) };
}

fn wait_submit_enabled() -> bool {
    std::env::var_os("RIPTIDE_WAIT_SUBMIT").is_some()
}

extern "system" fn queue_execute(this: *mut QueueObject, count: u32, lists: *const *mut c_void) {
    refresh_constant_uploads();
    if !this.is_null() {
        // SAFETY: checked non-null; the queue lives for the call.
        let host = unsafe { (*this).host };
        probe_device_removed(queue_device_host(this), "Queue.ExecuteCommandLists");
        fence_oracle("Queue");
        oracle_after_call(host, "Queue.ExecuteCommandLists");
    }
    let _ = execute_lists(this, count, lists, "Queue.ExecuteCommandLists");
    if wait_submit_enabled() {
        wait_queue_idle(this);
    }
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
    probe_device_removed(queue_device_host(this), "Queue.Signal");
    fence_oracle("Queue");
    oracle_after_call(host, "Queue.Signal");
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
    this: *mut QueueObject,
    count: u32,
    batches: *const c_void,
    pool: u64,
    pool_pages: u32,
    flags: u32,
) -> i32 {
    if this.is_null() {
        note_missing_hr("Queue.CopyPageMappingsBatchX null queue", E_INVALIDARG);
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let host = unsafe { (*this).host };
    probe_device_removed(queue_device_host(this), "Queue.CopyPageMappingsBatchX");
    fence_oracle("Queue");
    oracle_after_call(host, "Queue.CopyPageMappingsBatchX");
    match crate::hle::xmem::copy_page_mappings(
        count,
        batches as *const crate::hle::xmem::PageBatch,
        pool,
        pool_pages,
        flags,
    ) {
        Ok(()) => {
            eprintln!(
                "D3D12-QUEUE page mappings count={count} pool={pool:#x} pool_pages={pool_pages}"
            );
            S_OK
        }
        Err(reason) => {
            eprintln!("D3D12-QUEUE page mappings {reason} -> E_INVALIDARG");
            E_INVALIDARG
        }
    }
}

/// One present plane prefix: frame token, resource count, resource array.
#[repr(C)]
struct PresentPlane {
    token: u64,
    count: u32,
    _pad: u32,
    resources: *const *mut c_void,
}

struct PresentPipeline {
    allocator: *mut c_void,
    list: *mut c_void,
    fence: *mut c_void,
    fence_value: u64,
    readback: *mut c_void,
    plane_readback: *mut c_void,
}

struct PresentState {
    window: HWND,
    swapchain: Option<riptide_render::Swapchain>,
    width: u32,
    height: u32,
    format: u32,
    pipeline: Option<PresentPipeline>,
}

impl Drop for PresentState {
    fn drop(&mut self) {
        if let Some(pipeline) = self.pipeline.take() {
            // SAFETY: our COM objects; each was created once and is released once.
            unsafe {
                for object in [
                    pipeline.list,
                    pipeline.allocator,
                    pipeline.fence,
                    pipeline.readback,
                    pipeline.plane_readback,
                ] {
                    if !object.is_null() {
                        host_release(object);
                    }
                }
            }
        }
        // The swapchain must go before its window.
        self.swapchain.take();
        // SAFETY: the window was created on this thread and is not visible.
        unsafe { DestroyWindow(self.window) };
    }
}

#[repr(C)]
struct ReadRange {
    begin: usize,
    end: usize,
}

const D3D12_RESOURCE_STATE_COPY_DEST: u32 = 0x400;
const D3D12_RESOURCE_STATE_COPY_SOURCE: u32 = 0x800;
const D3D12_HEAP_TYPE_READBACK: u32 = 3;

type HostCopyResource = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SubresourceFootprint {
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    row_pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PlacedFootprint {
    offset: u64,
    footprint: SubresourceFootprint,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextureCopyLocation {
    resource: *mut c_void,
    kind: u32,
    _pad: u32,
    placed: PlacedFootprint,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Box3 {
    left: u32,
    top: u32,
    front: u32,
    right: u32,
    bottom: u32,
    back: u32,
}

type HostCopyTextureRegion = unsafe extern "system" fn(
    *mut c_void,
    *const TextureCopyLocation,
    u32,
    u32,
    u32,
    *const TextureCopyLocation,
    *const Box3,
);

const D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX: u32 = 0;
const D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT: u32 = 1;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Copies the title's presented plane into the swapchain's current back buffer,
/// reads both back and logs the byte equality and PSNR. Returns an error by
/// name; the caller still presents so a copy failure does not fake a frame.
fn present_copy_and_readback(
    device: *mut c_void,
    queue: *mut c_void,
    state: &mut PresentState,
    plane: *mut c_void,
    plane_desc: &ResourceDesc,
) -> Result<(), String> {
    unsafe {
        let width = u32::try_from(plane_desc.width).map_err(|_| "plane width too large")?;
        let height = plane_desc.height;
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "present readback size overflow".to_owned())?;
        let row_pitch = width
            .checked_mul(4)
            .ok_or_else(|| "present row pitch overflow".to_owned())?;
        if state.pipeline.is_none() {
            let create_allocator = host_method::<HostCreateCommandAllocator>(
                device,
                pc::device::CREATE_COMMAND_ALLOCATOR,
            );
            let mut allocator: *mut c_void = std::ptr::null_mut();
            let hr = create_allocator(device, 0, &IID_ID3D12_COMMAND_ALLOCATOR, &mut allocator);
            if hr < 0 || allocator.is_null() {
                return Err(format!("present allocator create failed hr={hr:#x}"));
            }
            let create_list =
                host_method::<HostCreateCommandList>(device, pc::device::CREATE_COMMAND_LIST);
            let mut list: *mut c_void = std::ptr::null_mut();
            let hr = create_list(
                device,
                0,
                0,
                allocator,
                std::ptr::null_mut(),
                &IID_ID3D12_GRAPHICS_COMMAND_LIST,
                &mut list,
            );
            if hr < 0 || list.is_null() {
                host_release(allocator);
                return Err(format!("present list create failed hr={hr:#x}"));
            }
            // A freshly created list is open and holds the allocator. Close the
            // empty list so the allocator can be reset before the first copy.
            let close = host_method::<HostListClose>(list, pc::list::CLOSE);
            let close_hr = close(list);
            if close_hr < 0 {
                host_release(list);
                host_release(allocator);
                return Err(format!(
                    "present list initial close failed hr={close_hr:#x}"
                ));
            }
            let create_fence = host_method::<HostCreateFence>(device, pc::device::CREATE_FENCE);
            let mut fence: *mut c_void = std::ptr::null_mut();
            let hr = create_fence(device, 0, 0, &IID_ID3D12_FENCE, &mut fence);
            if hr < 0 || fence.is_null() {
                host_release(list);
                host_release(allocator);
                return Err(format!("present fence create failed hr={hr:#x}"));
            }
            let heap = HeapProperties {
                heap_type: D3D12_HEAP_TYPE_READBACK,
                cpu_page_property: 0,
                memory_pool_preference: 0,
                creation_node_mask: 0,
                visible_node_mask: 0,
            };
            let readback_desc = ResourceDesc {
                dimension: 1, // D3D12_RESOURCE_DIMENSION_BUFFER
                _pad0: 0,
                alignment: 0,
                width: bytes as u64,
                height: 1,
                depth_or_array_size: 1,
                mip_levels: 1,
                format: 0,
                sample_count: 1,
                sample_quality: 0,
                layout: 1, // D3D12_TEXTURE_LAYOUT_ROW_MAJOR
                flags: 0,
                _pad1: 0,
            };
            let create_resource = host_method::<HostCreateCommittedResource>(
                device,
                pc::device::CREATE_COMMITTED_RESOURCE,
            );
            let mut readback: *mut c_void = std::ptr::null_mut();
            probe_device_removed(device, "Present.CreateCommittedResource(readback).before");
            let hr = create_resource(
                device,
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &readback_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                std::ptr::null(),
                &IID_ID3D12_RESOURCE,
                &mut readback,
            );
            probe_device_removed(device, "Present.CreateCommittedResource(readback)");
            if hr < 0 || readback.is_null() {
                host_release(fence);
                host_release(list);
                host_release(allocator);
                return Err(format!("present readback create failed hr={hr:#x}"));
            }
            let mut plane_readback: *mut c_void = std::ptr::null_mut();
            probe_device_removed(device, "Present.CreateCommittedResource(plane).before");
            let hr = create_resource(
                device,
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &readback_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                std::ptr::null(),
                &IID_ID3D12_RESOURCE,
                &mut plane_readback,
            );
            probe_device_removed(device, "Present.CreateCommittedResource(plane)");
            if hr < 0 || plane_readback.is_null() {
                host_release(readback);
                host_release(fence);
                host_release(list);
                host_release(allocator);
                return Err(format!("plane readback create failed hr={hr:#x}"));
            }
            eprintln!(
                "D3D12-PRESENT copy pipeline width={width} height={height} bytes={bytes} readback={readback:p} plane_readback={plane_readback:p}"
            );
            state.pipeline = Some(PresentPipeline {
                allocator,
                list,
                fence,
                fence_value: 0,
                readback,
                plane_readback,
            });
        }
        let pipeline = state.pipeline.as_mut().expect("created above");
        let reset_allocator =
            host_method::<HostAllocatorReset>(pipeline.allocator, pc::allocator::RESET);
        probe_device_removed(device, "Present.Reset allocator.before");
        let allocator_hr = reset_allocator(pipeline.allocator);
        probe_device_removed(device, "Present.Reset allocator");
        if allocator_hr < 0 {
            return Err(format!(
                "present allocator reset failed hr={allocator_hr:#x}"
            ));
        }
        let reset_list = host_method::<HostListReset>(pipeline.list, pc::list::RESET);
        probe_device_removed(device, "Present.Reset list.before");
        let hr = reset_list(pipeline.list, pipeline.allocator, std::ptr::null_mut());
        probe_device_removed(device, "Present.Reset list");
        if hr < 0 {
            return Err(format!("present list reset failed hr={hr:#x}"));
        }
        let swapchain = state
            .swapchain
            .as_ref()
            .ok_or_else(|| "present swapchain missing".to_owned())?;
        let index = swapchain.current_back_buffer_index();
        let back = swapchain
            .back_buffer(index)
            .map_err(|hr| format!("present back buffer {index} failed hr={hr:#x}"))?
            .as_raw();
        let barrier = host_method::<HostResourceBarrier>(pipeline.list, pc::list::RESOURCE_BARRIER);
        let transition = |resource: *mut c_void, before: u32, after: u32| {
            let transition = Barrier {
                kind: 0,
                flags: 0,
                first: resource,
                second: 0xffff_ffff | (u64::from(before) << 32),
                last: u64::from(after),
            };
            // SAFETY: a live list and one transition.
            barrier(pipeline.list, 1, &transition);
        };
        transition(
            back,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        transition(
            plane,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        let copy = host_method::<HostCopyResource>(pipeline.list, pc::list::COPY_RESOURCE);
        // SAFETY: both textures have the swapchain's size and format, and the
        // barriers put them in COPY_DEST / COPY_SOURCE.
        copy(pipeline.list, back, plane);
        let copy_region =
            host_method::<HostCopyTextureRegion>(pipeline.list, pc::list::COPY_TEXTURE_REGION);
        let read_region = |destination: *mut c_void, source: *mut c_void| {
            let destination = TextureCopyLocation {
                resource: destination,
                kind: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                _pad: 0,
                placed: PlacedFootprint {
                    offset: 0,
                    footprint: SubresourceFootprint {
                        format: plane_desc.format,
                        width,
                        height,
                        depth: 1,
                        row_pitch,
                    },
                },
            };
            let source = TextureCopyLocation {
                resource: source,
                kind: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                _pad: 0,
                placed: PlacedFootprint::default(),
            };
            let region = Box3 {
                left: 0,
                top: 0,
                front: 0,
                right: width,
                bottom: height,
                back: 1,
            };
            // SAFETY: a live list, a READBACK buffer and a COPY_SOURCE texture.
            copy_region(pipeline.list, &destination, 0, 0, 0, &source, &region);
        };
        read_region(pipeline.plane_readback, plane);
        transition(
            plane,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COMMON,
        );
        transition(
            back,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        read_region(pipeline.readback, back);
        transition(
            back,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COMMON,
        );
        // The copy moved the title's plane out of RENDER_TARGET. Forget the
        // clear's tracked state so the next clear emits its own barrier.
        rtv_states()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(plane as usize));
        let close = host_method::<HostListClose>(pipeline.list, pc::list::CLOSE);
        let hr = close(pipeline.list);
        if hr < 0 {
            return Err(format!("present list close failed hr={hr:#x}"));
        }
        let execute =
            host_method::<HostExecuteCommandLists>(queue, pc::queue::EXECUTE_COMMAND_LISTS);
        let lists = [pipeline.list];
        // SAFETY: a live queue and one closed list.
        execute(queue, 1, lists.as_ptr());
        pipeline.fence_value += 1;
        let signal = host_method::<HostQueueSignal>(queue, pc::queue::SIGNAL);
        if signal(queue, pipeline.fence, pipeline.fence_value) < 0 {
            return Err("present copy fence signal failed".to_owned());
        }
        let get =
            host_method::<HostGetCompletedValue>(pipeline.fence, pc::fence::GET_COMPLETED_VALUE);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut completed = get(pipeline.fence);
        while completed < pipeline.fence_value {
            if completed == u64::MAX {
                return Err("present copy: device removed".to_owned());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "present copy wait timed out at {completed} < {}",
                    pipeline.fence_value
                ));
            }
            std::thread::sleep(Duration::from_micros(200));
            completed = get(pipeline.fence);
        }
        let read = |resource: *mut c_void| -> Result<Vec<u8>, String> {
            let map = host_method::<HostResourceMap>(resource, pc::resource::MAP);
            let range = ReadRange {
                begin: 0,
                end: bytes,
            };
            let mut pointer: *mut c_void = std::ptr::null_mut();
            // SAFETY: a readback resource, subresource 0 and a read range in bounds.
            let hr = map(
                resource,
                0,
                &range as *const _ as *const c_void,
                &mut pointer,
            );
            if hr < 0 || pointer.is_null() {
                return Err(format!("present readback map failed hr={hr:#x}"));
            }
            // SAFETY: the map returned `bytes` readable bytes; `bytes` matches the
            // readback texture, whose row pitch is width*4 here (3840*4 is 256-aligned).
            let pixels = std::slice::from_raw_parts(pointer as *const u8, bytes).to_vec();
            let unmap = host_method::<HostResourceUnmap>(resource, pc::resource::UNMAP);
            unmap(resource, 0, std::ptr::null());
            Ok(pixels)
        };
        let presented = read(pipeline.readback)?;
        let plane_pixels = read(pipeline.plane_readback)?;
        let nonzero = presented.iter().filter(|&&byte| byte != 0).count();
        let equal = presented == plane_pixels;
        let mut squared = 0.0f64;
        for (&a, &b) in presented.iter().zip(plane_pixels.iter()) {
            let delta = f64::from(a) - f64::from(b);
            squared += delta * delta;
        }
        let mse = squared / presented.len().max(1) as f64;
        let psnr = if mse <= f64::EPSILON {
            f64::INFINITY
        } else {
            10.0 * (255.0 * 255.0 / mse).log10()
        };
        eprintln!(
            "D3D12-PRESENT image tid={} width={width} height={height} bytes={bytes} nonzero={nonzero} equal={equal} psnr_db={psnr:.3} hash={:#x} plane_hash={:#x}",
            GetCurrentThreadId(),
            fnv1a(&presented),
            fnv1a(&plane_pixels)
        );
        Ok(())
    }
}

thread_local! {
    static PRESENT_STATE: RefCell<Option<PresentState>> = const { RefCell::new(None) };
}

static PRESENTS: AtomicU64 = AtomicU64::new(0);

fn create_hidden_window() -> HWND {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let title: Vec<u16> = "Riptide present\0".encode_utf16().collect();
    // SAFETY: STATIC is a system class; no WS_VISIBLE keeps the window hidden.
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            256,
            256,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    }
}

fn present_plane_prefix(planes: u32, plane_parameters: *const c_void) -> (u64, u32, *mut c_void) {
    if planes == 0 || plane_parameters.is_null() {
        return (0, 0, std::ptr::null_mut());
    }
    // SAFETY: the title passes `planes` plane prefixes.
    let plane = unsafe { &*(plane_parameters as *const PresentPlane) };
    let resource = if plane.count > 0 && !plane.resources.is_null() {
        // SAFETY: the plane lists `count` resources.
        unsafe { *plane.resources }
    } else {
        std::ptr::null_mut()
    };
    (plane.token, plane.count, resource)
}

/// A real swapchain present on a hidden window. The first call creates the
/// swapchain from the title's DIRECT queue; every call presents. The back
/// buffer is not cleared yet: a present with no draw is the milestone, not a
/// rendered frame. A queue that is not DIRECT, or a missing host queue/device,
/// fails by name.
extern "system" fn queue_present_x(
    this: *mut QueueObject,
    count: u32,
    planes: *const c_void,
    _parameters: *const c_void,
) -> i32 {
    if this.is_null() {
        note_missing_hr("Queue.PresentX null queue", E_INVALIDARG);
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the queue lives for the call.
    let (kind, host) = unsafe { ((*this).kind, (*this).host) };
    if kind != 0 {
        eprintln!(
            "D3D12-PRESENT present on queue kind={kind} ({}) is not DIRECT -> E_INVALIDARG",
            queue_kind_name(kind)
        );
        return E_INVALIDARG;
    }
    let device = queue_device_host(this);
    if host.is_null() || device.is_null() {
        note_missing_hr("Queue.PresentX no host queue", E_NOTIMPL);
        return E_NOTIMPL;
    }
    probe_device_removed(device, "Queue.PresentX");
    fence_oracle("Queue");
    let (token, resources, resource) = present_plane_prefix(count, planes);
    let plane_wrapper = resource as *mut ResourceObject;
    let plane_host = host_view_resource("PresentX", plane_wrapper);
    let plane_desc = if plane_host.is_some() && !plane_wrapper.is_null() {
        // SAFETY: the registry says `plane_wrapper` is one of our resources.
        Some(unsafe { (*plane_wrapper).desc })
    } else {
        None
    };
    if let (Some(plane_host), Some(desc)) = (plane_host, plane_desc) {
        eprintln!(
            "D3D12-PRESENT plane wrapper={resource:p} host={plane_host:p} dim={} width={} height={} format={} flags={:#x}",
            desc.dimension, desc.width, desc.height, desc.format, desc.flags
        );
    } else {
        eprintln!(
            "D3D12-PRESENT plane wrapper={resource:p} has no host backing (named deviation; not copied)"
        );
    }
    let frame = frame_count();
    let status = PRESENT_STATE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let hwnd = create_hidden_window();
            if hwnd.is_null() {
                eprintln!(
                    "D3D12-PRESENT CreateWindowExW failed error={:?}",
                    std::io::Error::last_os_error()
                );
                return E_FAIL;
            }
            let swap_width = plane_desc.map_or(256, |desc| desc.width as u32);
            let swap_height = plane_desc.map_or(256, |desc| desc.height);
            let swap_format = plane_desc.map_or(28, |desc| desc.format);
            let desc = riptide_render::SwapchainDesc {
                width: swap_width,
                height: swap_height,
                format: swap_format,
                buffer_count: 2,
            };
            // SAFETY: the hidden window, the host device and the title's host
            // DIRECT queue outlive the swapchain.
            match unsafe { riptide_render::Swapchain::new(hwnd, device, host, desc) } {
                Ok(swapchain) => {
                    eprintln!(
                        "D3D12-PRESENT swapchain created width={swap_width} height={swap_height} format={swap_format} buffers=2 queue={host:p} (hidden window; present is submission, not scanout)"
                    );
                    *slot = Some(PresentState {
                        window: hwnd,
                        swapchain: Some(swapchain),
                        width: swap_width,
                        height: swap_height,
                        format: swap_format,
                        pipeline: None,
                    });
                }
                Err(hr) => {
                    // SAFETY: the window was just created on this thread.
                    unsafe { DestroyWindow(hwnd) };
                    eprintln!("D3D12-PRESENT swapchain creation failed hr={hr:#010x}");
                    return hr;
                }
            }
        }
        let state = slot.as_mut().expect("present state created above");
        if let (Some(plane), Some(desc)) = (plane_host, plane_desc) {
            if state.width == desc.width as u32
                && state.height == desc.height
                && state.format == desc.format
            {
                if std::env::var_os("RIPTIDE_SKIP_PRESENT_COPY").is_some() {
                    static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
                    LOGGED.get_or_init(|| {
                        eprintln!("D3D12-PRESENT copy skipped on the host (diagnostic)");
                    });
                } else {
                    // SAFETY: the host device/queue and the title's plane outlive the call.
                    if let Err(error) =
                        present_copy_and_readback(device, host, state, plane, &desc)
                    {
                        eprintln!(
                            "D3D12-PRESENT image copy failed: {error} (named; present continues)"
                        );
                    }
                }
            } else {
                eprintln!(
                    "D3D12-PRESENT image plane {}x{} format {} != swapchain {}x{} format {} (named deviation; not copied)",
                    desc.width, desc.height, desc.format, state.width, state.height, state.format
                );
            }
        }
        let swapchain = state.swapchain.as_mut().expect("swapchain created above");
        let index = swapchain.current_back_buffer_index();
        let present_result = bracket_call(device, "Queue.PresentX", || swapchain.present(1, 0));
        match present_result {
            Ok(result) => {
                eprintln!(
                    "D3D12-PRESENT frame={frame} index={index} token={token:#x} planes={count} resources={resources} resource={resource:p} status={:#010x}",
                    result.status
                );
                result.status
            }
            Err(error) => {
                eprintln!(
                    "D3D12-PRESENT frame={frame} index={index} token={token:#x} planes={count} resources={resources} resource={resource:p} failed: {error}"
                );
                error.present_hr()
            }
        }
    });
    let presents = PRESENTS.fetch_add(1, Ordering::Relaxed) + 1;
    if status >= 0 {
        eprintln!(
            "D3D12-PRESENT accepted presents={presents} (see the image line above; 0 draws is still not a frame)"
        );
    } else {
        eprintln!("D3D12-PRESENT presents={presents} failed hr={status:#010x}");
    }
    probe_device_removed(device, "Queue.PresentX");
    oracle_after_call(host, "Queue.PresentX");
    status
}

extern "system" fn queue_execute_x(
    this: *mut QueueObject,
    count: u32,
    lists: *const *mut c_void,
    _token: u64,
    _flags: u32,
) {
    refresh_constant_uploads();
    if !this.is_null() {
        // SAFETY: checked non-null; the queue lives for the call.
        let host = unsafe { (*this).host };
        probe_device_removed(queue_device_host(this), "Queue.ExecuteCommandListsX");
        fence_oracle("Queue");
        oracle_after_call(host, "Queue.ExecuteCommandListsX");
    }
    let _ = execute_lists(this, count, lists, "Queue.ExecuteCommandListsX");
    if wait_submit_enabled() {
        wait_queue_idle(this);
    }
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
    /// Console slot 9 `SetAllocatorCallbackX`: the title's callback and its
    /// context, kept for the allocator's lifetime. The host allocator
    /// allocates internally, so the callback is not invoked here; its
    /// invocation ABI is not part of the measured setter.
    callback: *mut c_void,
    context: *mut c_void,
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

fn device_removed_reason_name(reason: i32) -> &'static str {
    match reason as u32 {
        0x0000_0000 => "S_OK",
        0x887A_0001 => "DXGI_ERROR_INVALID_CALL",
        0x887A_0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A_0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A_0007 => "DXGI_ERROR_DEVICE_RESET",
        0x887A_0020 => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        0x8007_000E => "E_OUTOFMEMORY",
        _ => "unknown",
    }
}

static DEVICE_REMOVED_FIRST: AtomicBool = AtomicBool::new(false);

/// Diagnostic: one global lock around the bracketed host calls, so two threads'
/// calls cannot overlap while the removal oracle reads before/after. Without
/// it a blocking `Present` (up to a vblank) overlaps a view create and either
/// can win the first-transition race.
fn host_bracket_lock() -> Option<std::sync::MutexGuard<'static, ()>> {
    std::env::var_os("RIPTIDE_SERIALIZE_HOST")?;
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    Some(
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|error| error.into_inner()),
    )
}

/// Read the host device's removed reason. The caller decides whether the probe
/// is enabled; this is the single host call both the bracket and the after-only
/// probe use.
fn device_reason(host: *mut c_void) -> i32 {
    if host.is_null() {
        return S_OK;
    }
    let removed = unsafe {
        host_method::<HostDeviceRemovedReason>(host, pc::device::GET_DEVICE_REMOVED_REASON)
    };
    // SAFETY: the host device and its own removed-reason method.
    unsafe { removed(host) }
}

/// One host call in the global removal sequence. `before` is `None` for an
/// after-only probe. `start_ns`/`end_ns` are monotonic so overlapping calls on
/// different threads can be named.
#[derive(Clone, Copy)]
struct HostCallRecord {
    seq: u64,
    tid: u32,
    label: &'static str,
    before: Option<i32>,
    after: i32,
    start_ns: u64,
    end_ns: u64,
}

static HOST_CALLS: OnceLock<Mutex<Vec<HostCallRecord>>> = OnceLock::new();
static HOST_CALL_SEQ: AtomicU64 = AtomicU64::new(0);
static HOST_CALL_BASE: OnceLock<Instant> = OnceLock::new();
static HOST_CALL_DUMPED: AtomicBool = AtomicBool::new(false);

fn host_now_ns() -> u64 {
    HOST_CALL_BASE
        .get_or_init(Instant::now)
        .elapsed()
        .as_nanos() as u64
}

fn record_host_call(
    label: &'static str,
    before: Option<i32>,
    after: i32,
    start_ns: u64,
    end_ns: u64,
) -> u64 {
    let seq = HOST_CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let mut calls = HOST_CALLS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    calls.push(HostCallRecord {
        seq,
        tid: unsafe { GetCurrentThreadId() },
        label,
        before,
        after,
        start_ns,
        end_ns,
    });
    if calls.len() > 1024 {
        calls.remove(0);
    }
    seq
}

/// Print the global sequence around the first transition: every recorded call,
/// the transition itself, and every call whose time window overlapped it.
fn dump_host_calls(seq: u64) {
    let calls = HOST_CALLS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some(transition) = calls.iter().find(|record| record.seq == seq).copied() else {
        return;
    };
    eprintln!(
        "D3CALL-TRANSITION seq={seq} tid={} label={} before={:?} after={:#010x} start_ns={} end_ns={}",
        transition.tid,
        transition.label,
        transition.before,
        transition.after,
        transition.start_ns,
        transition.end_ns
    );
    eprintln!("D3CALL-DUMP last={} transition_seq={seq}", calls.len());
    for record in calls.iter().rev().take(32).rev() {
        eprintln!(
            "D3CALL-REC seq={} tid={} label={} before={:?} after={:#010x} start_ns={} end_ns={}",
            record.seq,
            record.tid,
            record.label,
            record.before,
            record.after,
            record.start_ns,
            record.end_ns
        );
    }
    for record in calls.iter().filter(|record| {
        record.seq != seq
            && record.start_ns < transition.end_ns
            && record.end_ns > transition.start_ns
    }) {
        eprintln!(
            "D3CALL-OVERLAP seq={} tid={} label={} before={:?} after={:#010x} start_ns={} end_ns={}",
            record.seq,
            record.tid,
            record.label,
            record.before,
            record.after,
            record.start_ns,
            record.end_ns
        );
    }
}

/// Whether a reason pair names a removal transition. `None` means the probe was
/// not taken on that side; an after-only read can never be a transition.
fn is_removal_transition(before: Option<i32>, after: Option<i32>) -> bool {
    before == Some(S_OK) && after.is_some_and(|reason| reason != S_OK)
}

/// Run one host call between two reason reads on the same thread. A call that
/// turns `S_OK` into a failure is the first transition; the pair is what names
/// it, so an after-only probe cannot claim the call.
fn bracket_call<T>(host: *mut c_void, label: &'static str, call: impl FnOnce() -> T) -> T {
    if host.is_null() || std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_none() {
        return call();
    }
    let _serial = host_bracket_lock();
    let start_ns = host_now_ns();
    let before = device_reason(host);
    let result = call();
    let after = device_reason(host);
    let end_ns = host_now_ns();
    let seq = record_host_call(label, Some(before), after, start_ns, end_ns);
    if is_removal_transition(Some(before), Some(after)) {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let first = !LOGGED.swap(true, Ordering::Relaxed);
        eprintln!(
            "DEVICE-REMOVED-TRANSITION first={first} seq={seq} label={label} tid={} before={before:#010x} after={after:#010x} ({})",
            unsafe { GetCurrentThreadId() },
            device_removed_reason_name(after)
        );
        if !HOST_CALL_DUMPED.swap(true, Ordering::Relaxed) {
            dump_host_calls(seq);
        }
    }
    result
}

/// After-only observation, for the sites not yet bracketed. It names the first
/// observation, not the call; the bracket is the authority.
fn probe_device_removed(host: *mut c_void, label: &'static str) {
    if host.is_null() || std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_none() {
        return;
    }
    let reason = device_reason(host);
    let now = host_now_ns();
    record_host_call(label, None, reason, now, now);
    if reason == S_OK {
        return;
    }
    let first = !DEVICE_REMOVED_FIRST.swap(true, Ordering::Relaxed);
    eprintln!(
        "DEVICE-REMOVED first={first} label={label} tid={} reason={reason:#010x} ({})",
        unsafe { GetCurrentThreadId() },
        device_removed_reason_name(reason)
    );
}

static DEVICE_REMOVED_QUERIES: AtomicU64 = AtomicU64::new(0);
static DEVICE_REMOVED_LAST: AtomicU32 = AtomicU32::new(u32::MAX);

fn device_removed_probe_enabled() -> bool {
    std::env::var_os("RIPTIDE_DEVICE_REMOVED_PROBE").is_some()
}

/// Device `GetDeviceRemovedReason` (PC slot 37): forward the host's reason
/// whenever the host device exists. `verbose` only adds the per-query line; it
/// never changes the value returned.
fn get_device_removed_reason_with_probe(this: *mut DeviceObject, verbose: bool) -> i32 {
    if this.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the device lives for the call.
    let host = unsafe { (*this).host };
    let queries = DEVICE_REMOVED_QUERIES.fetch_add(1, Ordering::Relaxed) + 1;
    if host.is_null() {
        if verbose || queries == 1 {
            eprintln!(
                "D3D12-DEVICE-REMOVED query n={queries} host=missing -> E_FAIL (instrument default)"
            );
        }
        return E_FAIL;
    }
    let reason = device_reason(host);
    let previous = DEVICE_REMOVED_LAST.swap(reason as u32, Ordering::Relaxed);
    if verbose || queries == 1 || previous != reason as u32 {
        eprintln!(
            "D3D12-DEVICE-REMOVED query n={queries} reason={reason:#010x} ({})",
            device_removed_reason_name(reason)
        );
    }
    reason
}

extern "system" fn get_device_removed_reason(this: *mut DeviceObject) -> i32 {
    get_device_removed_reason_with_probe(this, device_removed_probe_enabled())
}

static FENCE_ORACLE: Mutex<Option<(usize, usize)>> = Mutex::new(None);
static FENCE_ORACLE_ACTIVE: AtomicBool = AtomicBool::new(false);
static FENCE_ORACLE_FIRST: AtomicBool = AtomicBool::new(false);
static FENCE_ORACLE_DUMPED: AtomicBool = AtomicBool::new(false);

fn fence_oracle_enabled() -> bool {
    std::env::var_os("RIPTIDE_FENCE_ORACLE").is_some()
}

/// Print the host device and the entries around `GetDeviceRemovedReason`, so a
/// shifted table is visible without trusting the reason call.
fn device_vtable_dump(host: *mut c_void) {
    if host.is_null() || FENCE_ORACLE_DUMPED.swap(true, Ordering::Relaxed) {
        return;
    }
    let vtable = unsafe { *(host as *const usize) };
    let mut entries = String::new();
    for slot in 32..=38usize {
        let function = unsafe { host_vtable(host, slot) };
        entries.push_str(&format!(
            " slot{slot}={function:#x}@{}",
            crate::eh::module_of(function)
                .map_or_else(|| format!("{function:#x}"), |module| module.describe())
        ));
    }
    eprintln!(
        "DEVICE-VTABLE host={host:p} vtable={vtable:#x}{entries} [pc 33=OPEN_SHARED_HANDLE_BY_NAME 34=MAKE_RESIDENT 35=EVICT 36=CREATE_FENCE 37=GET_DEVICE_REMOVED_REASON 38=GET_COPYABLE_FOOTPRINTS]"
    );
}

/// Independent removal oracle: one host fence, signalled once on the first host
/// queue, then `ID3D12Fence::GetCompletedValue` (slot 8) after each stage.
/// `0xFFFFFFFFFFFFFFFF` means removed, with no reason-slot argument.
fn fence_oracle_init(host: *mut c_void, queue: *mut c_void) {
    if !fence_oracle_enabled()
        || host.is_null()
        || queue.is_null()
        || FENCE_ORACLE_ACTIVE.swap(true, Ordering::Relaxed)
    {
        return;
    }
    let create = unsafe { host_method::<HostCreateFence>(host, pc::device::CREATE_FENCE) };
    let mut fence: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create(host, 0, 0, &IID_ID3D12_FENCE, &mut fence) };
    if hr < 0 || fence.is_null() {
        eprintln!("FENCE-ORACLE create failed hr={hr:#x}");
        return;
    }
    // Inherited chain: IUnknown 3 + ID3D12Object 4 + GetDevice 1 = 8; the
    // queue Signal is 14 and the fence GetCompletedValue is 8. Those are the
    // pc values; the probe previously called EndEvent (13) and GetDevice (7).
    let signal = unsafe { host_method::<HostQueueSignal>(queue, pc::queue::SIGNAL) };
    let hr = unsafe { signal(queue, fence, 1) };
    eprintln!(
        "FENCE-ORACLE init host={host:p} queue={queue:p} fence={fence:p} signal_hr={hr:#x} requested=1"
    );
    *FENCE_ORACLE
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some((fence as usize, queue as usize));
    device_vtable_dump(host);
    fresh_device_reason();
    fence_oracle("Device/Queue");
}

/// Fresh-device control: create a device on the same (default) adapter and call
/// `GetDeviceRemovedReason` (37) on it. S_OK proves the title's device is really
/// removed; `DXGI_ERROR_INVALID_CALL` here would mean our call path is wrong.
fn fresh_device_reason() {
    if !fence_oracle_enabled() {
        return;
    }
    let Some(create) = host_d3d12_create_device() else {
        eprintln!("FRESH-DEVICE no D3D12CreateDevice export");
        return;
    };
    let mut fresh: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host export, a null (default) adapter and its own device IID.
    let hr = unsafe { create(std::ptr::null_mut(), 0xc000, &IID_ID3D12_DEVICE, &mut fresh) };
    if hr < 0 || fresh.is_null() {
        eprintln!("FRESH-DEVICE create hr={hr:#x} fresh={fresh:p}");
        return;
    }
    let removed = unsafe {
        host_method::<HostDeviceRemovedReason>(fresh, pc::device::GET_DEVICE_REMOVED_REASON)
    };
    // SAFETY: the fresh host device and its own removed-reason method.
    let reason = unsafe { removed(fresh) };
    eprintln!(
        "FRESH-DEVICE reason={reason:#010x} ({})",
        device_removed_reason_name(reason)
    );
    // SAFETY: the fresh device is a COM object we own.
    unsafe { host_release(fresh) };
}

fn fence_oracle(stage: &'static str) {
    if !fence_oracle_enabled() {
        return;
    }
    let oracle = *FENCE_ORACLE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some((fence, _queue)) = oracle else {
        return;
    };
    let get = unsafe {
        host_method::<HostGetCompletedValue>(fence as *mut c_void, pc::fence::GET_COMPLETED_VALUE)
    };
    let completed = unsafe { get(fence as *mut c_void) };
    let removed = completed == u64::MAX;
    let first = removed && !FENCE_ORACLE_FIRST.swap(true, Ordering::Relaxed);
    eprintln!(
        "FENCE-ORACLE stage={stage} completed={completed:#x} removed={removed} first={first}"
    );
}

static FENCE_ORACLE_LAST: AtomicU64 = AtomicU64::new(0);
static FENCE_ORACLE_SEEN: AtomicBool = AtomicBool::new(false);

/// Per-call oracle: read the same fence after an individual host call and print
/// only when the completed value changes. The first `0xffffffffffffffff` line
/// names the call that flipped it, so the stage probes cannot blur two calls
/// together.
fn fence_oracle_call(host: *mut c_void, label: &'static str) {
    if !fence_oracle_enabled() {
        return;
    }
    let oracle = *FENCE_ORACLE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let Some((fence, _queue)) = oracle else {
        return;
    };
    let get = unsafe {
        host_method::<HostGetCompletedValue>(fence as *mut c_void, pc::fence::GET_COMPLETED_VALUE)
    };
    let completed = unsafe { get(fence as *mut c_void) };
    let previous = FENCE_ORACLE_LAST.swap(completed, Ordering::Relaxed);
    let first_seen = !FENCE_ORACLE_SEEN.swap(true, Ordering::Relaxed);
    if !first_seen && previous == completed {
        return;
    }
    let removed = completed == u64::MAX;
    let first = removed && !FENCE_ORACLE_FIRST.swap(true, Ordering::Relaxed);
    eprintln!(
        "FENCE-ORACLE call={label} host={host:p} completed={completed:#x} previous={previous:#x} removed={removed} first={first}"
    );
}

/// Probe an individual host call with the independent fence value. The device's
/// own reason is queried only by callers that hold a real host device pointer:
/// `GetDeviceRemovedReason` is a **device** method, and passing a queue, list or
/// resource `this` reads a foreign vtable (the earlier `0x11`/`0x14` "reasons"
/// were exactly that).
fn oracle_after_call(host: *mut c_void, label: &'static str) {
    fence_oracle_call(host, label);
}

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
    oracle_after_call(host, "Allocator.Reset");
    if hr < 0 {
        // SAFETY: checked non-null.
        let kind = unsafe { (*this).kind };
        eprintln!("D3D12-ALLOCATOR reset failed kind={kind} hr={hr:#x}");
    }
    hr
}

/// Console slot 9: `SetAllocatorCallbackX(callback, context)`. The console
/// allocator asks the title's callback for command memory; the host allocator
/// allocates internally, so this records the callback and context on the
/// allocator object and returns S_OK (the reference proxy's PC path). The
/// callback's own invocation ABI is not part of the measured setter; if a
/// future path needs to call it, it must be named there rather than guessed.
extern "system" fn allocator_allocation_callback(
    this: *mut AllocatorObject,
    callback: usize,
    context: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    if this.is_null() {
        note_missing("Allocator.AllocationCallback null allocator");
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: the call comes through this object's own vtable.
    unsafe {
        (*this).callback = callback as *mut c_void;
        (*this).context = context as *mut c_void;
    }
    eprintln!(
        "D3D12-ALLOCATOR callback allocator={this:p} callback={callback:#x} context={context:#x} -> S_OK (recorded; host allocator allocates internally)"
    );
    S_OK as u32 as u64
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
    oracle_after_call(device.host, "Device.CreateCommandAllocator");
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
        callback: std::ptr::null_mut(),
        context: std::ptr::null_mut(),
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
    oracle_after_call(device.host, "Device.CreateCommandSignature");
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
        submit_fence: std::ptr::null_mut(),
        submit_value: 0,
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
    fence_oracle_init(device.host, host_queue);
    oracle_after_call(device.host, source);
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

/// A bottom-of-pipe 32/64-bit write to title memory, applied at submit.
struct DeferredWrite {
    address: u64,
    value: u64,
    wide: bool,
}

/// A memory wait recorded by the list.
struct ValueWait {
    address: u64,
    comparison: u32,
    reference: u64,
    wide: bool,
}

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
    /// The translated pipeline bindings for this list, or null on the bitcode
    /// path.
    native: *mut crate::hle::native_bind::ListNative,
    /// The title root signatures last set, per stage.
    title_compute_root: *mut c_void,
    title_graphics_root: *mut c_void,
    /// 1 after a successful host `Close`, 0 after a reset. A submit refuses
    /// a list that is not closed.
    closed: u32,
    /// Bottom-of-pipe writes recorded since the last reset, applied at submit.
    writes: Vec<DeferredWrite>,
    /// Memory waits recorded since the last reset; a submit whose wait is
    /// unmet polls briefly, then fails by name.
    waits: Vec<ValueWait>,
    /// The `calls` value after the last successful reset (or skip). A reset
    /// with no calls since then finds the host list open and empty.
    reset_calls: u64,
    /// The host allocator this list was created with. The reference resets this
    /// one (`host.rs:7927-7937`), not the allocator a later `Reset` passes: the
    /// title rotates allocators, and resetting one another list still uses is
    /// an invalid call that removes the device.
    host_allocator: *mut c_void,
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
static LIST_OBJECTS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

fn list_objects() -> &'static Mutex<HashSet<usize>> {
    LIST_OBJECTS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Whether `pointer` is one of our live console list wrappers. Only those may
/// be mapped to a host list and submitted.
fn is_list_object(pointer: *mut c_void) -> bool {
    !pointer.is_null()
        && list_objects()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&(pointer as usize))
}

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
    let views_skipped = VIEWS_SKIPPED.load(Ordering::Relaxed);
    let draws_skipped = DRAWS_SKIPPED.load(Ordering::Relaxed);
    let dispatches = DISPATCH_CALLS.load(Ordering::Relaxed);
    let copies = COPY_CALLS.load(Ordering::Relaxed);
    let frames = FRAMES.load(Ordering::Relaxed);
    let per_frame = if frames == 0 {
        "n/a (no frame marker yet)".to_string()
    } else {
        format!("{:.2}", lists as f64 / frames as f64)
    };
    eprintln!(
        "D3D12-STREAM {context}: lists={lists} lists_per_frame={per_frame} frames={frames} calls={calls} draws={draws} skipped_views={views_skipped} skipped_draws={draws_skipped} dispatches={dispatches} copies={copies}"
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

static LIST_TRACE: OnceLock<Mutex<HashMap<usize, Vec<&'static str>>>> = OnceLock::new();
fn list_trace() -> &'static Mutex<HashMap<usize, Vec<&'static str>>> {
    LIST_TRACE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn list_trace_enabled() -> bool {
    std::env::var_os("RIPTIDE_LIST_TRACE").is_some()
}

fn list_call(this: *mut ListObject, name: &'static str) {
    if this.is_null() {
        return;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let calls = unsafe { (*this).calls.fetch_add(1, Ordering::Relaxed) } + 1;
    LIST_CALL_TOTAL.fetch_add(1, Ordering::Relaxed);
    if list_trace_enabled() {
        list_trace()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(this as usize)
            .or_default()
            .push(name);
    }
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

fn clear_native(this: *mut ListObject) {
    if this.is_null() {
        return;
    }
    // SAFETY: the pointer is either null or a Box::into_raw of ListNative.
    unsafe {
        let native = (*this).native;
        if !native.is_null() {
            drop(Box::from_raw(native));
            (*this).native = std::ptr::null_mut();
        }
    }
}

extern "system" fn list_release(this: *mut ListObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: checked non-null; the object lives for the call.
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    let left = previous - 1;
    if left == 0 {
        list_objects()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(this as usize));
        // SAFETY: the last reference releases the host list, its allocator and
        // the wrapper.
        let host = unsafe { (*this).host };
        if !host.is_null() {
            unsafe { host_release(host) };
        }
        let allocator = unsafe { (*this).host_allocator };
        if !allocator.is_null() {
            unsafe { host_release(allocator) };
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
    if hr >= 0 {
        // SAFETY: the list lives for the call.
        unsafe { (*this).closed = 1 };
    }
    oracle_after_call(host, "List.Close");
    // SAFETY: checked non-null.
    let kind = unsafe { (*this).kind };
    eprintln!(
        "D3D12-LIST close ptr={this:p} kind={kind} ({}) hr={hr:#x}",
        queue_kind_name(kind)
    );
    if list_trace_enabled() {
        let trace = list_trace()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&(this as usize))
            .cloned()
            .unwrap_or_default();
        if trace.iter().any(|name| {
            *name == "SetPipelineState"
                || *name == "DrawInstanced"
                || *name == "DrawIndexedInstanced"
        }) {
            // SAFETY: checked non-null.
            let calls = unsafe { (*this).calls.load(Ordering::Relaxed) };
            eprintln!(
                "D3D12-LIST draw-capable ptr={this:p} kind={kind} calls={calls} trace={trace:?}"
            );
        }
    }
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
    // The reference leaves a reset list open and empty, and its next reset
    // finds nothing to undo (`host.rs:7927-7931`). The host refuses to reset an
    // open list, so skip when no call has been recorded since the last reset.
    let calls = unsafe { (*this).calls.load(Ordering::Relaxed) };
    if calls == unsafe { (*this).reset_calls + 1 } {
        eprintln!(
            "D3D12-LIST reset open-empty calls={calls} (no call since the last reset) -> S_OK"
        );
        unsafe { (*this).closed = 0 };
        return S_OK;
    }
    let Some((allocator_kind, _, host_allocator)) = allocator_info(allocator) else {
        let from = describe_caller();
        eprintln!("D3D12-LIST reset allocator is not a real allocator from {from} -> E_INVALIDARG");
        return E_INVALIDARG;
    };
    // SAFETY: checked non-null; the list lives for the call.
    let stored_host = unsafe { (*this).host_allocator };
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST reset allocator arg={host_allocator:p} stored={stored_host:p} kind={allocator_kind}"
        );
    }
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
    // The reference resets the allocator the host list was created with, not
    // the title's argument (`host.rs:7927-7937`). The title rotates console
    // allocators; resetting a different host allocator that another list is
    // still using is an invalid call that removes the device. The list keeps a
    // host reference to its allocator, so this pointer is always live.
    let reset_host = if stored_host.is_null() {
        host_allocator
    } else {
        stored_host
    };
    // D3D12 resets the allocator first, then the list; the reference does the
    // same (`host.rs:7933-7937`). The title closes the list before this call;
    // closing it again here returns E_FAIL.
    eprintln!(
        "D3D12-LIST reset state tid={} ptr={:#x} calls={calls} reset_calls={} closed={} kind={list_kind} allocator={reset_host:p}",
        unsafe { GetCurrentThreadId() },
        this as usize,
        unsafe { (*this).reset_calls },
        unsafe { (*this).closed }
    );
    let reset_allocator =
        unsafe { host_method::<HostAllocatorReset>(reset_host, pc::allocator::RESET) };
    // SAFETY: checked non-null. The device wrapper lives with the list.
    let list_device = unsafe { (*this).device };
    let list_device_host = if list_device.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { (*list_device).host }
    };
    let allocator_hr = bracket_call(list_device_host, "List.Reset allocator", || {
        // SAFETY: the host allocator behind the title's allocator wrapper.
        unsafe { reset_allocator(reset_host) }
    });
    if allocator_hr < 0 {
        eprintln!("D3D12-LIST reset allocator failed kind={list_kind} hr={allocator_hr:#x}");
        return allocator_hr;
    }
    let reset = unsafe { host_method::<HostListReset>(host, pc::list::RESET) };
    let hr = bracket_call(list_device_host, "List.Reset", || {
        // SAFETY: a host command list, the reset host allocator and a null pipeline.
        unsafe { reset(host, reset_host, std::ptr::null_mut()) }
    });
    oracle_after_call(host, "List.Reset");
    if hr < 0 {
        eprintln!("D3D12-LIST reset failed kind={list_kind} hr={hr:#x}");
    } else {
        clear_native(this);
        list_trace()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(this as usize));
        unsafe {
            (*this).title_compute_root = std::ptr::null_mut();
            (*this).title_graphics_root = std::ptr::null_mut();
            (*this).closed = 0;
            (*this).writes.clear();
            (*this).waits.clear();
        }
        // SAFETY: checked non-null; keep the allocator the list now uses.
        unsafe {
            (*this).allocator = allocator;
            (*this).allocator_kind = allocator_kind;
            (*this).reset_calls = (*this).calls.load(Ordering::Relaxed);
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
    x: usize,
    y: usize,
    z: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "Dispatch");
    DISPATCH_CALLS.fetch_add(1, Ordering::Relaxed);
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST dispatch this={this:p} x={x:#x} y={y:#x} z={z:#x} from={}",
            describe_caller()
        );
    }
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let Some(native) = list_native(this) else {
        eprintln!(
            "D3D12-LIST Dispatch without a bound host pipeline (SetPipelineState missing) from={} -> E_NOTIMPL",
            describe_caller()
        );
        return E_NOTIMPL as u32 as u64;
    };
    if native.binding.pipeline.host.stage != riptide_shader::HwStage::Cs {
        eprintln!("D3D12-LIST Dispatch with a non-compute host pipeline -> E_NOTIMPL");
        return E_NOTIMPL as u32 as u64;
    }
    let call = unsafe { host_method::<HostDispatch>(host, pc::list::DISPATCH) };
    // SAFETY: a live host list, the bound compute PSO and the three counts.
    unsafe { call(host, x as u32, y as u32, z as u32) };
    S_OK as u32 as u64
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

type HostSetPipelineState = unsafe extern "system" fn(*mut c_void, *mut c_void);
type HostDispatch = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
type HostSetDescriptorHeaps = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
type HostSetComputeRootSignature = unsafe extern "system" fn(*mut c_void, *mut c_void);
type HostSetComputeRootDescriptorTable = unsafe extern "system" fn(*mut c_void, u32, u64);
type HostSetGraphicsRootSignature = unsafe extern "system" fn(*mut c_void, *mut c_void);
type HostSetGraphicsRootDescriptorTable = unsafe extern "system" fn(*mut c_void, u32, u64);
type HostSetComputeRoot32BitConstant = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
type HostSetComputeRoot32BitConstants =
    unsafe extern "system" fn(*mut c_void, u32, u32, *const c_void, u32);
type HostSetGraphicsRoot32BitConstants =
    unsafe extern "system" fn(*mut c_void, u32, u32, *const c_void, u32);
type HostRSSetViewports = unsafe extern "system" fn(*mut c_void, u32, *const c_void);
type HostRSSetScissorRects = unsafe extern "system" fn(*mut c_void, u32, *const c_void);
type HostOMSetBlendFactor = unsafe extern "system" fn(*mut c_void, *const f32);

fn list_native(this: *mut ListObject) -> Option<&'static mut crate::hle::native_bind::ListNative> {
    if this.is_null() {
        return None;
    }
    // SAFETY: checked non-null; the pointer is either null or a live box.
    unsafe {
        let native = (*this).native;
        if native.is_null() {
            None
        } else {
            Some(&mut *native)
        }
    }
}

/// Map the recorded title bindings and set the translated `b0` constants.
fn set_translated_b0(
    this: *mut ListObject,
    native: &crate::hle::native_bind::ListNative,
    label: &str,
    graphics: bool,
) -> u64 {
    let dwords = match native.binding.dwords() {
        Ok(dwords) => dwords,
        Err(error) => {
            eprintln!("NATIVE-BIND {label} {error} -> E_NOTIMPL");
            return E_NOTIMPL as u32 as u64;
        }
    };
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let set = unsafe {
        if graphics {
            host_method::<HostSetGraphicsRoot32BitConstants>(
                host,
                pc::list::SET_GRAPHICS_ROOT_32BIT_CONSTANTS,
            )
        } else {
            host_method::<HostSetComputeRoot32BitConstants>(
                host,
                pc::list::SET_COMPUTE_ROOT_32BIT_CONSTANTS,
            )
        }
    };
    // SAFETY: the host list is live and dwords is alive through the call.
    unsafe { set(host, 0, dwords.len() as u32, dwords.as_ptr().cast(), 0) };
    eprintln!("NATIVE-BIND {label} b0={dwords:08x?}");
    S_OK as u32 as u64
}

extern "system" fn list_pipeline(
    this: *mut ListObject,
    pso: usize,
    b: usize,
    c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetPipelineState");
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST pipeline this={this:p} pso={pso:#x} b={b:#x} c={c:#x} from={}",
            describe_caller()
        );
    }
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // Slot 25 `SetPipelineState` (`list.rs:2842`, `0xc8`). The console PSO is
    // the registry entry the loader returned from Create*PipelineState, so the
    // title's argument must be one of those keys. If it is a title wrapper
    // instead, only a single registered host PSO in its first 16 words is
    // accepted as the mapping; anything else fails by name.
    let (host_pso, pipeline) = if let Some(pipeline) =
        crate::hle::native_bind::pipeline(pso as *mut c_void)
    {
        (pso, pipeline)
    } else {
        let mut hits: Vec<(
            usize,
            usize,
            std::sync::Arc<crate::hle::native_bind::TranslatedPipeline>,
        )> = Vec::new();
        let pointer_refusal = match title_pointer(pso, 128) {
            Ok(_) => {
                for index in 0..16 {
                    // SAFETY: `title_pointer` checked the 16 words read here.
                    let word =
                        unsafe { std::ptr::read_unaligned((pso as *const usize).add(index)) };
                    if let Some(pipeline) = crate::hle::native_bind::pipeline(word as *mut c_void) {
                        hits.push((index, word, pipeline));
                    }
                }
                None
            }
            Err(reason) => Some(reason),
        };
        if hits.len() == 1 {
            let (index, word, pipeline) = hits.pop().expect("one hit");
            eprintln!(
                "NATIVE-BIND pipeline wrapper={pso:#x} host={word:#x} field=+{} from={}",
                index * 8,
                describe_caller()
            );
            (word, pipeline)
        } else {
            clear_native(this);
            match pointer_refusal {
                Some(reason) => eprintln!(
                    "D3D12-LIST SetPipelineState pso={pso:#x} refused: {reason}; {} host PSO fields in its first 16 words from={} -> E_NOTIMPL",
                    hits.len(),
                    describe_caller()
                ),
                None => eprintln!(
                    "D3D12-LIST SetPipelineState pso={pso:#x} is not a registered host pipeline and has {} host PSO fields in its first 16 words from={} -> E_NOTIMPL",
                    hits.len(),
                    describe_caller()
                ),
            }
            return E_NOTIMPL as u32 as u64;
        }
    };
    let call = unsafe { host_method::<HostSetPipelineState>(host, pc::list::SET_PIPELINE_STATE) };
    // SAFETY: a live host list and the registered host pipeline.
    unsafe { call(host, host_pso as *mut c_void) };
    clear_native(this);
    let graphics = pipeline.host.stage != riptide_shader::HwStage::Cs;
    let translated_root = pipeline.root as *mut c_void;
    let pointer = Box::into_raw(Box::new(crate::hle::native_bind::ListNative::new(pipeline)));
    // SAFETY: checked non-null; the box is owned by the list now.
    unsafe { (*this).native = pointer };
    let set_root = unsafe {
        if graphics {
            host_method::<HostSetGraphicsRootSignature>(host, pc::list::SET_GRAPHICS_ROOT_SIGNATURE)
        } else {
            host_method::<HostSetComputeRootSignature>(host, pc::list::SET_COMPUTE_ROOT_SIGNATURE)
        }
    };
    // SAFETY: a live host list and the translated root signature.
    unsafe { set_root(host, translated_root) };
    eprintln!(
        "NATIVE-BIND pipeline pso={pso:#x} host={host_pso:#x} translated graphics={graphics} root={translated_root:p}"
    );
    S_OK as u32 as u64
}

/// The host descriptor heap behind one of our console heap wrappers, and the
/// host GPU handle the title's table handles are relative to (the heap's
/// GetGPUDescriptorHandleForHeapStart, which is what the title stores).
fn descriptor_heap_parts(pointer: *mut c_void) -> Option<(*mut c_void, u64)> {
    if pointer.is_null() {
        return None;
    }
    if let Err(reason) = title_pointer(
        pointer as usize,
        std::mem::size_of::<DescriptorHeapObject>(),
    ) {
        eprintln!("NATIVE-BIND descriptor heap wrapper={pointer:p} refused: {reason}");
        return None;
    }
    // SAFETY: `title_pointer` checked the whole wrapper is a readable committed
    // range, and the vtable check below proves it is ours before the rest.
    let object = pointer as *mut DescriptorHeapObject;
    let expected = heap_vtable().0.as_ptr();
    unsafe {
        if (*object).vtable != expected || (*object).host.is_null() {
            return None;
        }
        Some(((*object).host, (*object).host_start))
    }
}

extern "system" fn list_heaps(
    this: *mut ListObject,
    count: usize,
    heaps: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetDescriptorHeaps");
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST heaps this={this:p} count={count} heaps={heaps:#x} from={}",
            describe_caller()
        );
    }
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    if count > 0 && heaps != 0 {
        let bytes = count.saturating_mul(std::mem::size_of::<*mut c_void>());
        if let Err(reason) = title_pointer(heaps, bytes) {
            eprintln!(
                "D3D12-LIST SetDescriptorHeaps heaps={heaps:#x} count={count} refused: {reason} -> E_NOTIMPL"
            );
            return E_NOTIMPL as u32 as u64;
        }
        // The host takes its own descriptor heaps, never our console wrappers.
        // SAFETY: `title_pointer` checked `count` pointers are readable.
        let wrappers = unsafe { std::slice::from_raw_parts(heaps as *const *mut c_void, count) };
        let mut host_heaps: Vec<*mut c_void> = Vec::with_capacity(count);
        let mut gpu_start = None;
        for (index, &wrapper) in wrappers.iter().enumerate() {
            match descriptor_heap_parts(wrapper) {
                Some((heap, start)) => {
                    if list_trace_enabled() {
                        // SAFETY: `descriptor_heap_parts` proved the wrapper is ours.
                        let flags = unsafe { (*(wrapper as *mut DescriptorHeapObject)).desc.flags };
                        eprintln!(
                            "D3D12-LIST SetDescriptorHeaps heap[{index}] wrapper={wrapper:p} host={heap:p} flags={flags:#x} start={start:#x}"
                        );
                    }
                    if index == 0 {
                        gpu_start = Some(start);
                    }
                    host_heaps.push(heap);
                }
                None => {
                    eprintln!(
                        "NATIVE-BIND heaps[{index}]={wrapper:p} is not a descriptor heap wrapper -> E_NOTIMPL"
                    );
                    return E_NOTIMPL as u32 as u64;
                }
            }
        }
        let call =
            unsafe { host_method::<HostSetDescriptorHeaps>(host, pc::list::SET_DESCRIPTOR_HEAPS) };
        // SAFETY: the host heaps are live and the array lives through the call.
        unsafe { call(host, count as u32, host_heaps.as_ptr()) };
        if let (Some(start), Some(native)) = (gpu_start, list_native(this)) {
            native.binding.set_heap_start(start);
            eprintln!("NATIVE-BIND heap host_gpu_start={start:#x} host_heaps={count}");
        }
        return S_OK as u32 as u64;
    }
    // SAFETY: the title passes `count` heap pointers.
    let call =
        unsafe { host_method::<HostSetDescriptorHeaps>(host, pc::list::SET_DESCRIPTOR_HEAPS) };
    unsafe { call(host, count as u32, heaps as *const *mut c_void) };
    S_OK as u32 as u64
}

extern "system" fn list_compute_root(
    this: *mut ListObject,
    root: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetComputeRootSignature");
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST compute-root this={this:p} root={root:#x} from={}",
            describe_caller()
        );
    }
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let title_root = root as *mut c_void;
    // SAFETY: checked non-null.
    unsafe { (*this).title_compute_root = title_root };
    let target = match list_native(this) {
        Some(native) if native.binding.pipeline.host.stage == riptide_shader::HwStage::Cs => {
            native.binding.pipeline.root as *mut c_void
        }
        _ => title_root,
    };
    let call = unsafe {
        host_method::<HostSetComputeRootSignature>(host, pc::list::SET_COMPUTE_ROOT_SIGNATURE)
    };
    // SAFETY: a live host list and one of the two root signatures.
    unsafe { call(host, target) };
    if !std::ptr::eq(target, title_root) {
        eprintln!("NATIVE-BIND root title={title_root:p} translated={target:p}");
    }
    S_OK as u32 as u64
}

extern "system" fn list_compute_table(
    this: *mut ListObject,
    slot: usize,
    handle: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetComputeRootDescriptorTable");
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST compute-table this={this:p} slot={slot} handle={handle:#x} from={}",
            describe_caller()
        );
    }
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let Some(native) = list_native(this)
        .filter(|native| native.binding.pipeline.host.stage == riptide_shader::HwStage::Cs)
    else {
        let call = unsafe {
            host_method::<HostSetComputeRootDescriptorTable>(
                host,
                pc::list::SET_COMPUTE_ROOT_DESCRIPTOR_TABLE,
            )
        };
        // SAFETY: a live host list; the title's slot and handle.
        unsafe { call(host, slot as u32, handle as u64) };
        return S_OK as u32 as u64;
    };
    if let Err(error) = native.binding.record_table(slot as u8, handle as u64) {
        eprintln!("NATIVE-BIND table slot={slot} {error} -> E_NOTIMPL");
        return E_NOTIMPL as u32 as u64;
    }
    set_translated_b0(this, native, "table", false)
}

extern "system" fn list_compute_constant(
    this: *mut ListObject,
    slot: usize,
    value: usize,
    dest: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetComputeRoot32BitConstant");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let Some(native) = list_native(this)
        .filter(|native| native.binding.pipeline.host.stage == riptide_shader::HwStage::Cs)
    else {
        let call = unsafe {
            host_method::<HostSetComputeRoot32BitConstant>(
                host,
                pc::list::SET_COMPUTE_ROOT_32BIT_CONSTANT,
            )
        };
        // SAFETY: a live host list; the title's slot, value and dword.
        unsafe { call(host, slot as u32, value as u32, dest as u32) };
        return S_OK as u32 as u64;
    };
    native
        .binding
        .record_constants(slot as u8, dest as u32, &[value as u32]);
    set_translated_b0(this, native, "constant", false)
}

extern "system" fn list_compute_constants(
    this: *mut ListObject,
    slot: usize,
    count: usize,
    data: usize,
    dest: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetComputeRoot32BitConstants");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    if count > 0
        && let Err(reason) = title_span(data, count, std::mem::size_of::<u32>())
    {
        eprintln!(
            "D3D12-LIST SetComputeRoot32BitConstants data={data:#x} count={count} refused: {reason} -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    }
    let Some(native) = list_native(this)
        .filter(|native| native.binding.pipeline.host.stage == riptide_shader::HwStage::Cs)
    else {
        let call = unsafe {
            host_method::<HostSetComputeRoot32BitConstants>(
                host,
                pc::list::SET_COMPUTE_ROOT_32BIT_CONSTANTS,
            )
        };
        // SAFETY: a live host list; the title's data pointer and count.
        unsafe {
            call(
                host,
                slot as u32,
                count as u32,
                data as *const c_void,
                dest as u32,
            )
        };
        return S_OK as u32 as u64;
    };
    // SAFETY: title_span checked `count` readable dwords.
    let values = unsafe { std::slice::from_raw_parts(data as *const u32, count) };
    native
        .binding
        .record_constants(slot as u8, dest as u32, values);
    set_translated_b0(this, native, "constants", false)
}

extern "system" fn list_graphics_root(
    this: *mut ListObject,
    root: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetGraphicsRootSignature");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let title_root = root as *mut c_void;
    // SAFETY: checked non-null.
    unsafe { (*this).title_graphics_root = title_root };
    let target = match list_native(this) {
        Some(native) if native.binding.pipeline.host.stage != riptide_shader::HwStage::Cs => {
            native.binding.pipeline.root as *mut c_void
        }
        _ => title_root,
    };
    let call = unsafe {
        host_method::<HostSetGraphicsRootSignature>(host, pc::list::SET_GRAPHICS_ROOT_SIGNATURE)
    };
    // SAFETY: a live host list and one of the two root signatures.
    unsafe { call(host, target) };
    if !std::ptr::eq(target, title_root) {
        eprintln!("NATIVE-BIND graphics root title={title_root:p} translated={target:p}");
    }
    S_OK as u32 as u64
}

extern "system" fn list_graphics_table(
    this: *mut ListObject,
    slot: usize,
    handle: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "SetGraphicsRootDescriptorTable");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let Some(native) = list_native(this)
        .filter(|native| native.binding.pipeline.host.stage != riptide_shader::HwStage::Cs)
    else {
        let call = unsafe {
            host_method::<HostSetGraphicsRootDescriptorTable>(
                host,
                pc::list::SET_GRAPHICS_ROOT_DESCRIPTOR_TABLE,
            )
        };
        // SAFETY: a live host list; the title's slot and handle.
        unsafe { call(host, slot as u32, handle as u64) };
        return S_OK as u32 as u64;
    };
    if let Err(error) = native.binding.record_table(slot as u8, handle as u64) {
        eprintln!("NATIVE-BIND graphics table slot={slot} {error} -> E_NOTIMPL");
        return E_NOTIMPL as u32 as u64;
    }
    set_translated_b0(this, native, "graphics table", true)
}

extern "system" fn list_viewports(
    this: *mut ListObject,
    count: usize,
    viewports: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "RSSetViewports");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let call = unsafe { host_method::<HostRSSetViewports>(host, pc::list::RS_SET_VIEWPORTS) };
    // SAFETY: the title passes `count` viewports.
    unsafe { call(host, count as u32, viewports as *const c_void) };
    S_OK as u32 as u64
}

extern "system" fn list_scissors(
    this: *mut ListObject,
    count: usize,
    rects: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "RSSetScissorRects");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let call =
        unsafe { host_method::<HostRSSetScissorRects>(host, pc::list::RS_SET_SCISSOR_RECTS) };
    // SAFETY: the title passes `count` rectangles.
    unsafe { call(host, count as u32, rects as *const c_void) };
    S_OK as u32 as u64
}

extern "system" fn list_blend(
    this: *mut ListObject,
    factor: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "OMSetBlendFactor");
    if this.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let call = unsafe { host_method::<HostOMSetBlendFactor>(host, pc::list::OM_SET_BLEND_FACTOR) };
    // SAFETY: the title passes four floats (or null).
    unsafe { call(host, factor as *const f32) };
    S_OK as u32 as u64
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
missing_list!(list_barrier, "List.ResourceBarrier");
missing_list!(list_begin_query, "List.BeginQuery");
missing_list!(list_end_query, "List.EndQuery");
missing_list!(list_resolve_query, "List.ResolveQueryData");
missing_list!(list_graphics_constant, "List.SetGraphicsRoot32BitConstant");
missing_list!(
    list_graphics_constants,
    "List.SetGraphicsRoot32BitConstants"
);
missing_list!(list_allocate_upload, "List.AllocateUploadMemory");

/// A console barrier as the host lays it out: type, flags, resource and the
/// transition/aliasing tail. The UAV barrier names no resource.
#[repr(C)]
struct Barrier {
    kind: u32,
    flags: u32,
    first: *mut c_void,
    second: u64,
    last: u64,
}

const _: () = assert!(std::mem::size_of::<Barrier>() == 32);

const UAV_BARRIER: Barrier = Barrier {
    kind: 2,
    flags: 0,
    first: std::ptr::null_mut(),
    second: 0,
    last: 0,
};

type HostIASetPrimitiveTopology = unsafe extern "system" fn(*mut c_void, u32);
type HostOMSetStencilRef = unsafe extern "system" fn(*mut c_void, u32);
type HostResourceBarrier = unsafe extern "system" fn(*mut c_void, u32, *const Barrier);

/// Console-only shapes become a triangle list, as the reference
/// (`victory-gpu/src/draw.rs:1448-1463`): RECTANGLES 17, LINE_LOOP 18,
/// QUADS 19, QUAD_STRIP 20, TRIANGLE_FAN 6.
fn host_topology(topology: u32) -> Option<u32> {
    match topology {
        1..=5 => Some(topology),
        6 | 17..=20 => Some(4),
        _ => None,
    }
}

extern "system" fn list_topology(
    this: *mut ListObject,
    topology: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "IASetPrimitiveTopology");
    let topology = topology as u32;
    let Some(host_topology) = host_topology(topology) else {
        eprintln!(
            "D3D12-LIST topology {topology} is not a console or host primitive topology -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    };
    if this.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let call = unsafe {
        host_method::<HostIASetPrimitiveTopology>(host, pc::list::IA_SET_PRIMITIVE_TOPOLOGY)
    };
    // SAFETY: a live host list.
    unsafe { call(host, host_topology) };
    if topology != host_topology {
        eprintln!(
            "D3D12-LIST topology console={topology} -> host={host_topology} (console-only shape drawn as a triangle list)"
        );
    }
    S_OK as u32 as u64
}

extern "system" fn list_stencil(
    this: *mut ListObject,
    reference: usize,
    _b: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "OMSetStencilRef");
    if this.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let reference = reference as u32;
    let call = unsafe { host_method::<HostOMSetStencilRef>(host, pc::list::OM_SET_STENCIL_REF) };
    // SAFETY: a live host list.
    unsafe { call(host, reference) };
    eprintln!("D3D12-LIST stencil ref={reference}");
    S_OK as u32 as u64
}

fn emit_uav_barrier(this: *mut ListObject) -> Result<(), i32> {
    if this.is_null() {
        return Err(E_INVALIDARG);
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return Err(E_NOTIMPL);
    }
    let call = unsafe { host_method::<HostResourceBarrier>(host, pc::list::RESOURCE_BARRIER) };
    // SAFETY: a live host list and the static UAV barrier.
    unsafe { call(host, 1, &UAV_BARRIER) };
    Ok(())
}

extern "system" fn list_barrier_group(
    this: *mut ListObject,
    count: usize,
    _groups: usize,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "BarrierGroup");
    let count = count as u32;
    if count == 0 {
        return S_OK as u32 as u64;
    }
    match emit_uav_barrier(this) {
        Ok(()) => {
            eprintln!("D3D12-LIST barrier group count={count} -> UAV barrier");
            S_OK as u32 as u64
        }
        Err(hr) => hr as u32 as u64,
    }
}

fn list_sync(
    this: *mut ListObject,
    flags: u32,
    control: u32,
    address: u64,
    size: u64,
    label: &'static str,
) -> u64 {
    list_call(this, label);
    match emit_uav_barrier(this) {
        Ok(()) => {
            eprintln!(
                "D3D12-LIST {label} flags={flags:#x} control={control:#x} address={address:#x} size={size:#x} -> UAV barrier"
            );
            S_OK as u32 as u64
        }
        Err(hr) => hr as u32 as u64,
    }
}

extern "system" fn list_sync_top(
    this: *mut ListObject,
    flags: usize,
    control: usize,
    address: usize,
    size: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_sync(
        this,
        flags as u32,
        control as u32,
        address as u64,
        size as u64,
        "SyncTopOfPipeX",
    )
}

extern "system" fn list_sync_bottom(
    this: *mut ListObject,
    flags: usize,
    control: usize,
    address: usize,
    size: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_sync(
        this,
        flags as u32,
        control as u32,
        address as u64,
        size as u64,
        "SyncBottomOfPipeX",
    )
}

type HostClearRenderTargetView =
    unsafe extern "system" fn(*mut c_void, u64, *const f32, u32, *const c_void);

/// The console/host rectangle for a partial clear.
#[repr(C)]
struct ClearRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const _: () = assert!(std::mem::size_of::<ClearRect>() == 16);

const D3D12_RESOURCE_STATE_COMMON: u32 = 0;
const D3D12_RESOURCE_STATE_RENDER_TARGET: u32 = 4;

/// Console list slot 52 `ClearRenderTargetView(handle, color, count, rects)`.
/// The handle is the title's RTV CPU handle; `view_handle` maps it to the host
/// heap. The host resource is put in `RENDER_TARGET` once, then the clear is
/// recorded into the open host list and runs at its submission.
extern "system" fn list_clear_rtv(
    this: *mut ListObject,
    handle: usize,
    color: usize,
    count: usize,
    rects: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    list_call(this, "ClearRenderTargetView");
    if this.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    let handle = handle as u64;
    let Some(resource) = rtv_resources()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&handle)
        .copied()
    else {
        eprintln!(
            "D3D12-LIST ClearRenderTargetView handle={handle:#x} is not a host RTV -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    };
    if resource == 0 {
        eprintln!(
            "D3D12-LIST ClearRenderTargetView handle={handle:#x} is a null RTV -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    }
    if color == 0 {
        eprintln!(
            "D3D12-LIST ClearRenderTargetView handle={handle:#x} has a null color -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: the title passes four floats.
    let color = unsafe { *(color as *const [f32; 4]) };
    let count = count as u32;
    let rects_ptr = rects as *const ClearRect;
    if count > 0 && rects_ptr.is_null() {
        eprintln!(
            "D3D12-LIST ClearRenderTargetView handle={handle:#x} count={count} with null rects -> E_INVALIDARG"
        );
        return E_INVALIDARG as u32 as u64;
    }
    if count > 0 {
        if let Err(reason) = title_span(rects, count as usize, std::mem::size_of::<ClearRect>()) {
            eprintln!(
                "D3D12-LIST ClearRenderTargetView handle={handle:#x} count={count} rects={rects:#x} refused: {reason} -> E_INVALIDARG"
            );
            return E_INVALIDARG as u32 as u64;
        }
        // SAFETY: title_span checked `count` readable rectangles; the console
        // and host layouts are both four i32s.
        let rects = unsafe { std::slice::from_raw_parts(rects_ptr, count as usize) };
        for (index, rect) in rects.iter().enumerate() {
            if rect.right < rect.left || rect.bottom < rect.top {
                eprintln!(
                    "D3D12-LIST ClearRenderTargetView rect {index}=({},{},{},{}) is unsupported -> E_INVALIDARG",
                    rect.left, rect.top, rect.right, rect.bottom
                );
                return E_INVALIDARG as u32 as u64;
            }
        }
    }
    // SAFETY: checked non-null; the host list is live.
    let host = unsafe { (*this).host };
    if host.is_null() {
        return E_NOTIMPL as u32 as u64;
    }
    let Some((host_handle, _record)) = view_handle("ClearRenderTargetView", handle) else {
        return E_INVALIDARG as u32 as u64;
    };
    if std::env::var_os("RIPTIDE_SKIP_CLEARS").is_some() {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!("D3D12-LIST ClearRenderTargetView skipped on the host (diagnostic)");
        });
        return S_OK as u32 as u64;
    }
    {
        let mut states = rtv_states()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let before = *states
            .get(&resource)
            .unwrap_or(&D3D12_RESOURCE_STATE_COMMON);
        if before != D3D12_RESOURCE_STATE_RENDER_TARGET {
            let barrier = Barrier {
                kind: 0,
                flags: 0,
                first: resource as *mut c_void,
                second: 0xffff_ffff | (u64::from(before) << 32),
                last: u64::from(D3D12_RESOURCE_STATE_RENDER_TARGET),
            };
            let call =
                unsafe { host_method::<HostResourceBarrier>(host, pc::list::RESOURCE_BARRIER) };
            // SAFETY: the host list and the host resource are live.
            unsafe { call(host, 1, &barrier) };
            states.insert(resource, D3D12_RESOURCE_STATE_RENDER_TARGET);
            eprintln!(
                "D3D12-LIST ClearRenderTargetView barrier resource={resource:#x} {before:#x} -> {D3D12_RESOURCE_STATE_RENDER_TARGET:#x}"
            );
        }
    }
    let words = rtv_words()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&handle)
        .copied();
    let list_device = unsafe { (*this).device };
    let host_device = if list_device.is_null() {
        std::ptr::null_mut()
    } else {
        // SAFETY: the list's device wrapper lives with the list.
        unsafe { (*list_device).host }
    };
    let clear_handle = if words
        .as_ref()
        .is_some_and(|words| target_stand_in(words[0]).is_some())
    {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-LIST ClearRenderTargetView uses the host RTV for the console target stand-in (no scratch; named deviation)"
            );
        });
        host_handle
    } else {
        words
            .as_ref()
            .and_then(|words| scratch_rtv(host_device, resource, words))
            .unwrap_or(host_handle)
    };
    let call = unsafe {
        host_method::<HostClearRenderTargetView>(host, pc::list::CLEAR_RENDER_TARGET_VIEW)
    };
    // SAFETY: a live host list, a host RTV CPU handle, four floats and the
    // title's rectangles (or null for the whole resource).
    unsafe { call(host, clear_handle, color.as_ptr(), count, rects_ptr.cast()) };
    let words_text = words
        .map(|words| format!("{words:08x?}"))
        .unwrap_or_else(|| "none".to_owned());
    eprintln!(
        "D3D12-LIST ClearRenderTargetView handle={handle:#x} host_handle={host_handle:#x} clear_handle={clear_handle:#x} resource={resource:#x} words={words_text} color=[{:.3},{:.3},{:.3},{:.3}] rects={count}",
        color[0], color[1], color[2], color[3]
    );
    S_OK as u32 as u64
}

fn record_write(
    this: *mut ListObject,
    address: u64,
    value: u64,
    wide: bool,
    flush: u32,
    flags: u32,
    label: &'static str,
) -> u64 {
    list_call(this, label);
    if this.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    if address == 0 {
        eprintln!("D3D12-LIST {label} address=0 -> E_INVALIDARG");
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: checked non-null; the list lives for the call.
    unsafe {
        (*this).writes.push(DeferredWrite {
            address,
            value,
            wide,
        })
    };
    eprintln!(
        "D3D12-LIST {label} address={address:#x} value={value:#x} flush={flush:#x} flags={flags:#x} (applied at submit)"
    );
    S_OK as u32 as u64
}

extern "system" fn list_write32(
    this: *mut ListObject,
    address: usize,
    value: usize,
    flush: usize,
    flags: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    record_write(
        this,
        address as u64,
        value as u32 as u64,
        false,
        flush as u32,
        flags as u32,
        "WriteValue32",
    )
}

extern "system" fn list_write64(
    this: *mut ListObject,
    address: usize,
    value: usize,
    flush: usize,
    flags: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    record_write(
        this,
        address as u64,
        value as u64,
        true,
        flush as u32,
        flags as u32,
        "WriteValue64",
    )
}

fn readable(address: u64, bytes: usize) -> bool {
    if address == 0 {
        return false;
    }
    // SAFETY: our own address space; the structure is ours.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let read = unsafe {
        VirtualQuery(
            address as *const c_void,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    read != 0
        && info.State == MEM_COMMIT
        && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
        && (address as usize).saturating_add(bytes)
            <= (info.BaseAddress as usize).saturating_add(info.RegionSize)
}

fn read_value(address: u64, wide: bool) -> Option<u64> {
    let bytes = if wide { 8 } else { 4 };
    if !readable(address, bytes) {
        return None;
    }
    // SAFETY: readable() checked the committed range.
    Some(unsafe {
        if wide {
            std::ptr::read_unaligned(address as *const u64)
        } else {
            u64::from(std::ptr::read_unaligned(address as *const u32))
        }
    })
}

fn wait_met(wait: &ValueWait) -> bool {
    let Some(value) = read_value(wait.address, wait.wide) else {
        return false;
    };
    let (value, reference) = if wait.wide {
        (value, wait.reference)
    } else {
        (value & 0xffff_ffff, wait.reference & 0xffff_ffff)
    };
    match wait.comparison {
        1 => false,
        2 => value < reference,
        3 => value == reference,
        4 => value <= reference,
        5 => value > reference,
        6 => value != reference,
        7 => value >= reference,
        _ => true,
    }
}

fn record_wait(
    this: *mut ListObject,
    address: u64,
    comparison: u32,
    reference: u64,
    wide: bool,
    label: &'static str,
) -> u64 {
    list_call(this, label);
    if this.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    let wait = ValueWait {
        address,
        comparison,
        reference,
        wide,
    };
    let met = wait_met(&wait);
    // SAFETY: checked non-null; the list lives for the call.
    unsafe { (*this).waits.push(wait) };
    eprintln!(
        "D3D12-LIST {label} address={address:#x} comparison={comparison} reference={reference:#x} wide={wide} met={met}"
    );
    S_OK as u32 as u64
}

extern "system" fn list_wait_value(
    this: *mut ListObject,
    address: usize,
    comparison: usize,
    reference: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    record_wait(
        this,
        address as u64,
        comparison as u32,
        reference as u64,
        false,
        "WaitValue32",
    )
}

extern "system" fn list_wait_value64(
    this: *mut ListObject,
    address: usize,
    comparison: usize,
    reference: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    record_wait(
        this,
        address as u64,
        comparison as u32,
        reference as u64,
        true,
        "WaitValue64",
    )
}

fn apply_writes(this: *mut ListObject) {
    if this.is_null() {
        return;
    }
    // SAFETY: checked non-null; the list lives for the call.
    let writes = unsafe { std::mem::take(&mut (*this).writes) };
    for write in writes {
        let bytes = if write.wide { 8 } else { 4 };
        if !readable(write.address, bytes) {
            eprintln!(
                "D3D12-LIST write address={:#x} is not committed memory; skipped",
                write.address
            );
            continue;
        }
        // SAFETY: readable() checked the committed range.
        unsafe {
            if write.wide {
                std::ptr::write_unaligned(write.address as *mut u64, write.value);
            } else {
                std::ptr::write_unaligned(write.address as *mut u32, write.value as u32);
            }
        }
        eprintln!(
            "D3D12-LIST write applied address={:#x} value={:#x}",
            write.address, write.value
        );
    }
}

fn check_waits(this: *mut ListObject) -> Result<(), String> {
    if this.is_null() {
        return Ok(());
    }
    // SAFETY: checked non-null; the list lives for the call.
    let waits = unsafe { &mut (*this).waits };
    if waits.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_millis(50);
    loop {
        if let Some(index) = waits.iter().position(|wait| !wait_met(wait)) {
            if Instant::now() >= deadline {
                let wait = &waits[index];
                return Err(format!(
                    "wait at {:#x} comparison {} reference {:#x} is unmet",
                    wait.address, wait.comparison, wait.reference
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        waits.clear();
        return Ok(());
    }
}

/// Console slot 142 (`0x470`, newer lists) is `OMSetSampleMaskX`; the reference
/// treats it as ignored state (`list.rs:2144-2159`, `sample_mask_x`), so the
/// host is not called. Log it and accept.
extern "system" fn list_ignored_state(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_call(this, "IgnoredState");
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST ignored state slot=142 a={a:#x} b={b:#x} c={c:#x} d={d:#x} e={e:#x} f={f:#x} from={}",
            describe_caller()
        );
    }
    S_OK as u32 as u64
}

/// A console-only list slot whose arguments we must see before mapping it.
/// Logs the object and every argument, then refuses by name.
#[allow(clippy::too_many_arguments)] // the vtable's own six arguments plus the list
fn list_probe_slot(
    this: *mut ListObject,
    slot: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_call(this, "ProbeSlot");
    let a_is_pso = crate::hle::native_bind::pipeline(a as *mut c_void).is_some();
    let b_is_pso = crate::hle::native_bind::pipeline(b as *mut c_void).is_some();
    eprintln!(
        "D3D12-LIST probe slot={slot} this={this:p} a={a:#x} b={b:#x} c={c:#x} d={d:#x} e={e:#x} f={f:#x} a_pso={a_is_pso} b_pso={b_is_pso} from={}",
        describe_caller()
    );
    // The argument may be the title's own pipeline wrapper, not the host PSO
    // the loader returned. Only a commit-checked, readable pointer is read; the
    // first eight words are matched against the loader's live PSO table (the
    // one `register_pso` fills). A flag or foreign pointer never reaches a read.
    const PROBE_BYTES: usize = 64;
    for (name, value) in [("a", a), ("b", b)] {
        if let Err(reason) = title_pointer(value, PROBE_BYTES) {
            // A null argument is an absent value, not a hostile pointer; keep
            // the old silent skip for it and name every other refusal.
            if value != 0 {
                eprintln!("D3D12-LIST probe slot={slot} arg={name}={value:#x} refused: {reason}");
            }
            continue;
        }
        let mut first = [0usize; 8];
        for (index, word) in first.iter_mut().enumerate() {
            // SAFETY: `desc_readable` checked 64 bytes at a user-space address.
            *word = unsafe { std::ptr::read_unaligned((value as *const usize).add(index)) };
        }
        let host_at: Vec<usize> = first
            .iter()
            .enumerate()
            .filter(|(_, word)| crate::hle::native_bind::pipeline(**word as *mut c_void).is_some())
            .map(|(index, _)| index)
            .collect();
        if !host_at.is_empty() {
            eprintln!(
                "D3D12-LIST probe pso-field slot={slot} arg={name} ptr={value:#x} first8={first:x?} host_pso_at={host_at:?}"
            );
        }
    }
    E_NOTIMPL as u32 as u64
}

extern "system" fn list_probe_44(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 44, a, b, c, d, e, f)
}
extern "system" fn list_probe_126(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 126, a, b, c, d, e, f)
}
extern "system" fn list_probe_47(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 47, a, b, c, d, e, f)
}
extern "system" fn list_probe_48(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 48, a, b, c, d, e, f)
}
extern "system" fn list_probe_50(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 50, a, b, c, d, e, f)
}
extern "system" fn list_probe_70(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 70, a, b, c, d, e, f)
}
extern "system" fn list_probe_75(
    this: *mut ListObject,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> u64 {
    list_probe_slot(this, 75, a, b, c, d, e, f)
}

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
    if list_trace_enabled() {
        eprintln!(
            "D3D12-LIST unknown this={this:p} a={_a:#x} b={_b:#x} c={_c:#x} d={_d:#x} e={_e:#x} f={_f:#x} from={}",
            describe_caller()
        );
    }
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
        table[pc::list::DRAW_INSTANCED] = list_draw as *const () as usize;
        table[pc::list::DRAW_INDEXED_INSTANCED] = list_draw_indexed as *const () as usize;
        table[pc::list::DISPATCH] = list_dispatch as *const () as usize;
        table[pc::list::COPY_BUFFER_REGION] = list_copy as *const () as usize;
        table[pc::list::COPY_TEXTURE_REGION] = list_copy as *const () as usize;
        table[pc::list::COPY_RESOURCE] = list_copy as *const () as usize;
        table[19] = list_resolve as *const () as usize;
        table[20] = list_topology as *const () as usize;
        table[21] = list_viewports as *const () as usize;
        table[22] = list_scissors as *const () as usize;
        table[23] = list_blend as *const () as usize;
        table[24] = list_stencil as *const () as usize;
        table[25] = list_pipeline as *const () as usize;
        // The console-only pipeline candidate (`[rax+0x470]`, called with the
        // title's current pipeline pointer) and the neighbouring unknown slots:
        // probe the arguments and match any pointer field against the loader's
        // live host PSO table. No slot is guessed.
        table[44] = list_probe_44 as *const () as usize;
        table[126] = list_probe_126 as *const () as usize;
        // Slot 142 is `OMSetSampleMaskX` on newer console lists; the reference
        // treats it as ignored state, not a pipeline setter (list.rs:2144-2159).
        table[142] = list_ignored_state as *const () as usize;
        // Console-only slots seen in the title's list wrappers: log their
        // arguments before mapping (the PSO bank/index must not be guessed).
        table[47] = list_probe_47 as *const () as usize;
        table[48] = list_probe_48 as *const () as usize;
        table[50] = list_probe_50 as *const () as usize;
        table[70] = list_probe_70 as *const () as usize;
        table[75] = list_probe_75 as *const () as usize;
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
        table[52] = list_clear_rtv as *const () as usize;
        table[71] = list_write32 as *const () as usize;
        table[72] = list_write64 as *const () as usize;
        table[73] = list_wait_value as *const () as usize;
        table[74] = list_wait_value64 as *const () as usize;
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
    let Some((allocator_kind, _, _title_allocator)) = allocator_info(allocator) else {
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
    // Each host list gets its own host allocator, as the reference's HostList
    // does. The title shares one console allocator across several lists; using
    // it for all of them means resetting one list's allocator invalidates the
    // others' recorded commands and their execution removes the device.
    let create_allocator = unsafe {
        host_method::<HostCreateCommandAllocator>(device.host, pc::device::CREATE_COMMAND_ALLOCATOR)
    };
    let mut host_allocator: *mut c_void = std::ptr::null_mut();
    // SAFETY: the host device, the list's host type and its allocator interface.
    let allocator_hr = unsafe {
        create_allocator(
            device.host,
            host_type,
            &IID_ID3D12_COMMAND_ALLOCATOR,
            &mut host_allocator,
        )
    };
    oracle_after_call(device.host, "Device.CreateCommandAllocator(list)");
    if allocator_hr < 0 || host_allocator.is_null() {
        eprintln!(
            "D3D12-LIST dedicated allocator create failed kind={} hr={allocator_hr:#x}",
            requested.kind
        );
        return if allocator_hr < 0 {
            allocator_hr
        } else {
            E_FAIL
        };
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
    oracle_after_call(device.host, "Device.CreateCommandList");
    if hr < 0 || host.is_null() {
        eprintln!(
            "D3D12-LIST host create failed kind={} hr={:#x}",
            requested.kind, hr as u32
        );
        // SAFETY: the dedicated allocator is a COM object we created.
        unsafe { host_release(host_allocator) };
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
        native: std::ptr::null_mut(),
        title_compute_root: std::ptr::null_mut(),
        title_graphics_root: std::ptr::null_mut(),
        closed: 0,
        writes: Vec::new(),
        waits: Vec::new(),
        reset_calls: 0,
        host_allocator,
    });
    let pointer = Box::into_raw(list);
    list_objects()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(pointer as usize);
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
#[derive(Clone, Copy, Debug, Default)]
struct HeapRecord {
    start: u64,
    host_start: u64,
    /// The host descriptor heap COM pointer, and its host-side type/flags/size.
    host_heap: usize,
    kind: u32,
    flags: u32,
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

/// The host resource behind an RTV CPU handle, recorded at
/// `CreateRenderTargetView`. A clear of a handle not in this map is foreign.
static RTV_RESOURCES: OnceLock<Mutex<HashMap<u64, usize>>> = OnceLock::new();
fn rtv_resources() -> &'static Mutex<HashMap<u64, usize>> {
    RTV_RESOURCES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The host RTV words behind a title's RTV CPU handle. The reference's clear
/// makes a fresh host RTV from this record instead of reusing the title's
/// descriptor (`list.rs:1472`).
static RTV_WORDS: OnceLock<Mutex<HashMap<u64, [u32; 6]>>> = OnceLock::new();
fn rtv_words() -> &'static Mutex<HashMap<u64, [u32; 6]>> {
    RTV_WORDS.get_or_init(|| Mutex::new(HashMap::new()))
}

struct ScratchRtv {
    _heap: *mut c_void,
    start: u64,
    stride: u64,
    count: u64,
    next: u64,
}
// SAFETY: the heap is a host COM object; the mutex serializes access.
unsafe impl Send for ScratchRtv {}

static SCRATCH_RTV: OnceLock<Mutex<Option<ScratchRtv>>> = OnceLock::new();

/// A fresh host RTV in a host-only heap, from the title's stored resource and
/// desc words. The title's own descriptor is not reused: the reference makes a
/// fresh one for the clear.
fn scratch_rtv(device: *mut c_void, resource: usize, words: &[u32; 6]) -> Option<u64> {
    if device.is_null() || resource == 0 {
        return None;
    }
    let mut slot = SCRATCH_RTV
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if slot.is_none() {
        let desc = DescriptorHeapDesc {
            kind: 2, // D3D12_DESCRIPTOR_HEAP_TYPE_RTV
            count: 64,
            flags: 0,
            nodes: 0,
        };
        let create = unsafe {
            host_method::<HostCreateDescriptorHeap>(device, pc::device::CREATE_DESCRIPTOR_HEAP)
        };
        let mut heap: *mut c_void = std::ptr::null_mut();
        // SAFETY: the host device, a host heap description and its IID.
        let hr = unsafe { create(device, &desc, &IID_ID3D12_DESCRIPTOR_HEAP, &mut heap) };
        if hr < 0 || heap.is_null() {
            eprintln!("D3D12-PRESENT scratch RTV heap failed hr={hr:#x}");
            return None;
        }
        let get_cpu = unsafe {
            host_method::<HostHeapHandle>(heap, pc::heap::GET_CPU_DESCRIPTOR_HANDLE_FOR_HEAP_START)
        };
        let mut start = 0u64;
        // SAFETY: the live heap and our out value.
        unsafe { get_cpu(heap, &mut start) };
        let increment = unsafe {
            host_method::<HostDescriptorIncrement>(
                device,
                pc::device::GET_DESCRIPTOR_HANDLE_INCREMENT_SIZE,
            )
        };
        // SAFETY: the host device and the RTV heap type.
        let stride = u64::from(unsafe { increment(device, 2) });
        eprintln!(
            "D3D12-PRESENT scratch RTV heap={heap:p} start={start:#x} stride={stride} count=64"
        );
        *slot = Some(ScratchRtv {
            _heap: heap,
            start,
            stride,
            count: 64,
            next: 0,
        });
    }
    let pool = slot.as_mut().expect("scratch RTV pool created above");
    let index = pool.next % pool.count;
    pool.next += 1;
    let cpu = pool.start + index * pool.stride;
    let create_view =
        unsafe { host_method::<HostCreateView>(device, pc::device::CREATE_RENDER_TARGET_VIEW) };
    // SAFETY: the host device, the host resource, the stored desc and a live
    // descriptor in our own heap.
    unsafe { create_view(device, resource as *mut c_void, words.as_ptr().cast(), cpu) };
    Some(cpu)
}

/// The last state a host resource was put in by our clear (for the
/// `RENDER_TARGET` transition, once).
static RTV_STATES: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();
fn rtv_states() -> &'static Mutex<HashMap<usize, u32>> {
    RTV_STATES.get_or_init(|| Mutex::new(HashMap::new()))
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
    oracle_after_call(device.host, "Device.CreateDescriptorHeap");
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
        host_heap: host as usize,
        kind: requested.kind,
        flags: host_flags,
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

/// Console target formats that no PC GPU renders to or writes as unordered
/// access, and the PC format that stands in. The stand-ins are wider (2 bytes a
/// texel -> 4 for 86/115; 4 -> 8 for 67), so the allocation is computed from the
/// stand-in and the size difference is recorded.
const TARGET_STAND_INS: [(u32, u32); 3] = [(86, 28), (115, 28), (67, 10)];

fn target_stand_in(format: u32) -> Option<u32> {
    TARGET_STAND_INS
        .iter()
        .find(|&&(console, _)| console == format)
        .map(|&(_, host)| host)
}

/// The console's depth format 53 has no host counterpart by number. Host it
/// as `D32_FLOAT` (40), the common PC depth target, for the resource and its
/// depth views; the stand-in is named when it is used.
fn depth_stand_in(format: u32) -> Option<u32> {
    (format == 53).then_some(40)
}

/// Whether `desc` names a texture the title renders to or writes as unordered
/// access. A buffer has no target format.
fn is_target(desc: &ResourceDesc) -> bool {
    desc.dimension != 1 && desc.flags & 0x5 != 0
}

/// A depth resource cannot carry a UAV on the host. Console format 53 hosts as
/// `D32_FLOAT` (40); a UAV that names it (or the stand-in) is a dependent view
/// the host cannot express, so it is skipped and counted rather than created.
fn is_depth_resource(desc: &ResourceDesc, host_format: u32) -> bool {
    desc.flags & 0x2 != 0 && (desc.format == 53 || host_format == 40)
}

/// The format a view of a stand-in target must name. The stand-in applies only
/// when the view names the console target format and the resource really is in
/// that stand-in; a sampled format-67 texture keeps 67.
fn host_view_format(view_format: u32, resource_host_format: u32, depth_view: bool) -> u32 {
    if let Some(resource_stand_in) = depth_stand_in(view_format)
        && resource_stand_in == resource_host_format
    {
        // The resource is D32_FLOAT: a depth-stencil view names it, while a
        // shader/colour view of the same bits names R32_FLOAT (41).
        return if depth_view { resource_stand_in } else { 41 };
    }
    match target_stand_in(view_format) {
        Some(stand_in) if stand_in == resource_host_format => stand_in,
        _ => view_format,
    }
}

/// PC dword width of a view description. `D3D12_SHADER_RESOURCE_VIEW_DESC` has
/// `Format`, `ViewDimension`, `Shader4ComponentMapping`, then four bytes of
/// padding because the union contains a 64-bit `FirstElement`; the union starts
/// at offset 16 (word 4). RTV/DSV/UAV have no such pad (union at word 2) and
/// match the console record directly.
const MAX_VIEW_WORDS: usize = 12;

fn host_view_width(label: &str, dimension: u32) -> usize {
    match label {
        "Device.CreateShaderResourceView" => match dimension {
            1 => 9,  // BUFFER: pad, FirstElement(2), NumElements, Stride, Flags
            2 => 7,  // TEXTURE1D
            3 => 9,  // TEXTURE1DARRAY
            4 => 8,  // TEXTURE2D: pad, MostDetailedMip, MipLevels, PlaneSlice, MinLOD
            5 => 10, // TEXTURE2DARRAY
            6 => 5,  // TEXTURE2DMS
            7 => 6,  // TEXTURE2DMSARRAY
            8 => 7,  // TEXTURE3D
            9 => 7,  // TEXTURECUBE
            10 => 9, // TEXTURECUBEARRAY
            11 => 5, // RAYTRACING_ACCELERATION_STRUCTURE
            _ => 8,
        },
        "Device.CreateRenderTargetView" => match dimension {
            1 => 4, // BUFFER
            2 => 3, // TEXTURE1D
            3 => 5, // TEXTURE1DARRAY
            4 => 4, // TEXTURE2D
            5 => 6, // TEXTURE2DARRAY
            6 => 3, // TEXTURE2DMS: UnusedField
            7 => 4, // TEXTURE2DMSARRAY: UnusedField, ArraySize
            8 => 5, // TEXTURE3D
            _ => 5,
        },
        "Device.CreateDepthStencilView" => match dimension {
            1 => 3, // TEXTURE1D
            2 => 5, // TEXTURE1DARRAY
            3 => 3, // TEXTURE2D
            4 => 5, // TEXTURE2DARRAY
            5 => 3, // TEXTURE2DMS
            6 => 4, // TEXTURE2DMSARRAY
            _ => 5,
        },
        "Device.CreateUnorderedAccessView" => match dimension {
            1 => 9, // BUFFER: FirstElement(2), NumElements, Stride, CounterOffset(2), Flags
            2 => 3, // TEXTURE1D
            3 => 5, // TEXTURE1DARRAY
            4 => 4, // TEXTURE2D
            5 => 6, // TEXTURE2DARRAY
            8 => 5, // TEXTURE3D
            _ => 6,
        },
        _ => 8,
    }
}

/// The console SRV record has the same padding word as the PC struct; every
/// other view description matches the PC width directly.
fn console_view_width(label: &str, dimension: u32) -> usize {
    host_view_width(label, dimension)
}

/// Build the host-width description by field name. The console record uses the
/// host offsets (the union starts at word 4 after the padding word), so the
/// words are copied in place; only the format word is rewritten. A TYPELESS
/// buffer SRV is valid only as RAW with stride 0; any other TYPELESS buffer is
/// refused by name instead of passed on.
fn widen_view_desc(
    label: &str,
    source: &[u32],
    resource_host_format: u32,
) -> Result<([u32; MAX_VIEW_WORDS], usize), &'static str> {
    let dimension = source.get(1).copied().unwrap_or(0);
    let host = host_view_width(label, dimension).min(MAX_VIEW_WORDS);
    let mut words = [0u32; MAX_VIEW_WORDS];
    let copy = source.len().min(host);
    words[..copy].copy_from_slice(&source[..copy]);
    if label == "Device.CreateShaderResourceView" && dimension == 1 {
        // Buffer: Format, Dimension, Mapping, pad, FirstElement(2),
        // NumElements (word 6), StructureByteStride (word 7), Flags (word 8).
        if words[0] == 0x27 && words[8] & 1 == 0 {
            return Err("TYPELESS buffer SRV without RAW");
        }
        if words[0] == 0x27 && words[7] != 0 {
            return Err("RAW buffer SRV with a nonzero stride");
        }
    }
    if host > 0 {
        words[0] = host_view_format(words[0], resource_host_format, false);
    }
    Ok((words, host))
}

/// Uncompressed texture bytes at `bytes_per_texel`, used to record the
/// console/stand-in size difference. Mips, slices and samples are counted.
fn texture_bytes(desc: &ResourceDesc, bytes_per_texel: u64) -> Option<u64> {
    if desc.dimension == 1 {
        return Some(desc.width);
    }
    let (depth, slices) = if desc.dimension == 3 {
        (u64::from(desc.depth_or_array_size), 1)
    } else {
        (1, u64::from(desc.depth_or_array_size))
    };
    let height = u64::from(desc.height);
    let mips = u32::from(desc.mip_levels.max(1));
    let mut total = 0u64;
    for mip in 0..mips {
        let width = (desc.width >> mip).max(1);
        let height = (height >> mip).max(1);
        let depth = (depth >> mip).max(1);
        total = total.checked_add(
            width
                .checked_mul(height)?
                .checked_mul(depth)?
                .checked_mul(bytes_per_texel)?,
        )?;
    }
    total
        .checked_mul(slices)?
        .checked_mul(u64::from(desc.sample_count.max(1)))
}

fn console_bytes_per_texel(format: u32) -> Option<u64> {
    match format {
        86 | 115 => Some(2),
        67 => Some(4),
        _ => None,
    }
}

/// The named failure line for a target allocation the host refused. `None` when
/// the descriptor is not a target.
fn target_allocation_note(desc: &ResourceDesc, host_format: u32) -> Option<String> {
    if !is_target(desc) {
        return None;
    }
    Some(format!(
        "TARGET-FORMAT refused target console_format={} host_format={} stand_in={:?} dimension={} width={} height={} flags={:#x}",
        desc.format,
        host_format,
        target_stand_in(desc.format),
        desc.dimension,
        desc.width,
        desc.height,
        desc.flags
    ))
}

/// Record a console target's stand-in allocation: the console size, the host
/// size computed from the stand-in, and the difference; then the named failure
/// when the host refused it.
fn log_target_allocation(console: &ResourceDesc, host: &ResourceDesc, size: u64) {
    if let Some(bytes_per_texel) = console_bytes_per_texel(console.format)
        && let Some(console_bytes) = texture_bytes(console, bytes_per_texel)
    {
        let delta = size.saturating_sub(console_bytes);
        eprintln!(
            "D3D12-ALLOC stand-in console_format={} host_format={} console_bytes={console_bytes} host_size={size} delta={delta}",
            console.format, host.format
        );
    }
    if (size == 0 || size == u64::MAX)
        && let Some(note) = target_allocation_note(console, host.format)
    {
        eprintln!("{note} -> E_NOTIMPL");
    }
}

fn host_resource_desc(desc: &ResourceDesc) -> ResourceDesc {
    let mut host = *desc;
    // A buffer is ROW_MAJOR; a texture is UNKNOWN. The console layout word is
    // kept in the console description for the title, not passed to the host.
    host.layout = if desc.dimension == 1 { 1 } else { 0 };
    host.flags = desc.flags & 0x1FF;
    // The host gives a depth texture no unordered access. The reference drops
    // the UAV bit and writes through a colour twin; until the twin exists, the
    // depth target is created without UAV so it can be created at all.
    if host.flags & 0x2 != 0 && host.flags & 0x4 != 0 {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-RESOURCE depth target drops unordered access for the host (colour twin not implemented)"
            );
        });
        host.flags &= !0x4;
    }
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
    if is_target(desc) {
        host.format = target_stand_in(host.format).unwrap_or(host.format);
    }
    if desc.flags & 0x2 != 0
        && let Some(stand_in) = depth_stand_in(host.format)
    {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-RESOURCE depth format {} -> host {stand_in} (D32_FLOAT; named stand-in)",
                desc.format
            );
        });
        host.format = stand_in;
    }
    host
}

/// The console **resource** record a placed view carries (14 dwords). The
/// view description is 16 dwords and does not hold the full resource; this
/// record does. Words 1 and 13 are layout filler, not part of the resource,
/// and are cleared before the host sees the description. Used only when the
/// title placed the resource itself but never called `CreatePlacedResourceX`
/// for it (the translator's `texture_at` case).
fn placed_resource_desc(words: &[u32; 14]) -> Option<ResourceDesc> {
    // SAFETY: 56 bytes in the console resource record's layout.
    let mut desc = unsafe {
        std::ptr::from_ref(words)
            .cast::<ResourceDesc>()
            .read_unaligned()
    };
    if !matches!(desc.dimension, 1..=4) {
        return None;
    }
    desc._pad0 = 0;
    desc._pad1 = 0;
    Some(desc)
}

fn legacy_state(layout: u32) -> u32 {
    // 0xffffffff is UNDEFINED; the reference forces COMMON for a committed
    // resource, and the title's layouts are reached through tracked transitions.
    if layout != 0xffff_ffff {
        eprintln!(
            "D3D12-RESOURCE initial layout 0x{layout:x} -> host COMMON (reference create_committed3 forces COMMON)"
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

/// Where one resource goes in `GetResourceAllocationInfo2`'s placement.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct AllocationInfo1 {
    offset: u64,
    alignment: u64,
    size: u64,
}
const _: () = assert!(std::mem::size_of::<AllocationInfo1>() == 24);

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

/// `D3D12_QUERY_HEAP_DESC` (12 bytes): the query kind, the query count and the
/// node mask. The title creates four of these as the second half of its ring.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct QueryHeapDesc {
    kind: u32,
    count: u32,
    node_mask: u32,
}

const _: () = assert!(std::mem::size_of::<QueryHeapDesc>() == 12);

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
/// `ID3D12Device::CreateQueryHeap` (PC slot 39). The description and the IID are
/// the PC forms; the console passes the same `IID_ID3D12QueryHeap`, so the host
/// object is returned as-is and the title treats it as opaque.
type HostCreateQueryHeap = unsafe extern "system" fn(
    *mut c_void,
    *const QueryHeapDesc,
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
        let placed = unsafe { (*pointer).title_address };
        // A committed resource has no title address; it is not a key. Matching
        // it for a zero address would hand a placed view the wrong resource.
        if placed != 0 && placed == title_address {
            return Some(pointer);
        }
    }
    None
}

/// The registered resource whose title range contains `address`, with the
/// offset into that resource and the host resource's GPU base. A CBV names a
/// byte inside a buffer, not the buffer's first byte, so an exact
/// `resource_at` lookup is not enough.
fn resource_containing(address: u64) -> Option<(*mut ResourceObject, u64, u64, u64)> {
    let registry = resource_registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    for &entry in registry.iter() {
        let pointer = entry as *mut ResourceObject;
        if pointer.is_null() {
            continue;
        }
        // SAFETY: the registry only holds live resource objects.
        let object = unsafe { &*pointer };
        if object.title_address == 0 || address < object.title_address {
            continue;
        }
        let size = if object.desc.dimension == 1 {
            object.desc.width
        } else {
            0
        };
        let offset = address - object.title_address;
        if size != 0 && offset < size {
            return Some((pointer, offset, object.gpu_address, size));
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

static RETIRED_HOST_RESOURCES: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

/// Keep a released host resource alive for the process instead of releasing it.
/// A diagnostic only: the reference retires host objects until the submission
/// that may read them finishes (`mandy/.../host.rs:72-77`, "freeing there is a
/// GPU page fault on the freed texture"). This proves or excludes that cause
/// before the real retirement fence is built.
fn retire_host_resource(host: *mut c_void) {
    let retired = RETIRED_HOST_RESOURCES.get_or_init(|| Mutex::new(Vec::new()));
    let mut retired = retired.lock().unwrap_or_else(|error| error.into_inner());
    retired.push(host as usize);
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
            if std::env::var_os("RIPTIDE_RETIRE_RESOURCES").is_some() {
                retire_host_resource(host);
            } else {
                unsafe { host_release(host) };
            }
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
    oracle_after_call(host, "Resource.Map");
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
    oracle_after_call(host, "Resource.Unmap");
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
    class_label: &'static str,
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
    // The console's clear value names the typeless depth format; the host
    // stand-in is the typed depth format, whose clear value would differ. The
    // resource starts COMMON (the reference forces it); omit the console clear
    // value for this stand-in only, rather than converting it.
    //
    // A format-86 colour target's console clear value is the direct test of the
    // optimized-clear dependency: supply a valid host clear value (host format
    // 28, colour zero) instead of omitting it. The console B5G5R5A1 channels
    // are not a safe direct map to R8G8B8A8 (BGR vs RGBA), so zero stands as the
    // named content deviation.
    let format_86_target =
        requested.format == 86 && requested.dimension != 1 && requested.flags & 0x1 != 0;
    let host_clear = [host_desc.format, 0u32, 0u32, 0u32, 0u32];
    let clear_value = if format_86_target {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-RESOURCE format 86 target: host clear value zero (format 28) as the named content deviation; the console clear colour is not mapped"
            );
        });
        host_clear.as_ptr().cast::<c_void>()
    } else if requested.flags & 0x2 != 0 && depth_stand_in(requested.format).is_some() {
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "D3D12-RESOURCE depth stand-in omits the console clear value for the host (named deviation)"
            );
        });
        std::ptr::null()
    } else {
        clear
    };
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    probe_device_removed(device.host, "Device.CreateCommittedResource.before");
    // SAFETY: the host device, a default heap description, the console
    // description and the clear value (converted or omitted for the depth
    // stand-in).
    let hr = unsafe {
        create(
            device.host,
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &host_desc,
            legacy_state(layout),
            clear_value,
            &IID_ID3D12_RESOURCE,
            &mut host_resource,
        )
    };
    probe_device_removed(device.host, "Device.CreateCommittedResource");
    fence_oracle("ResourcesHeaps");
    oracle_after_call(device.host, "Device.CreateCommittedResource");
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
        "D3D12-RESOURCE backing va={address:#x} class={class_label} kind=gpu-local heap_type={} host={host_resource:p} gpu={gpu_address:#x} size={:#x} align={:#x} watch={watched} watch_bytes={watch_len} created_total={created} refused={} bytes={} debug_copies={}",
        properties.heap_type,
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
    probe_device_removed(device.host, "Device.CreateCommittedResource3.before");
    let hr = if used_device10 {
        let create = unsafe {
            host_method::<HostCreateCommittedResource3>(
                device10,
                pc::device::CREATE_COMMITTED_RESOURCE_3,
            )
        };
        // SAFETY: the Device10 host interface, the console's heap, description
        // and arguments; the host writes the resource pointer.
        // The reference's `create_committed3` forwards to the committed
        // resource call with the initial layout forced to COMMON; the title's
        // barrier layouts are then reached through the tracked transitions.
        let host_layout = 0u32; // D3D12_BARRIER_LAYOUT_COMMON
        let hr = unsafe {
            create(
                device10,
                heap,
                heap_flags,
                &desc1,
                host_layout,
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
            "D3D12-RESOURCE CreateCommittedResource3 legacy=CreateCommittedResource count={fallbacks} qi={qi:#x} (reference create_committed3 forces COMMON) from={}",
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
    probe_device_removed(device.host, "Device.CreateCommittedResource3");
    oracle_after_call(device.host, "Device.CreateCommittedResource3");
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
    if layout != 0 {
        eprintln!(
            "D3D12-RESOURCE CreateCommittedResource3 layout={layout:#x} -> host COMMON (reference create_committed3 forces COMMON)"
        );
    }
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

/// Diagnostic only: `RIPTIDE_POOL_END_PROBE=1` adds a per-placement log and the
/// pool-register line. The named end deviation below is always on.
fn pool_probe_enabled() -> bool {
    std::env::var_os("RIPTIDE_POOL_END_PROBE").is_some_and(|value| value == "1")
}

/// The named deviation for a placement exactly at a registered pool's exclusive
/// end. The title's allocator places one page past its own last index, and that
/// page is committed in the xmem model. Only the exact end and only a committed
/// address; `end + 1` stays outside. Remove when the allocator is shown to
/// place inside.
fn pool_end_deviation(
    address: u64,
    committed: bool,
) -> Option<(usize, crate::hle::page_pool::PagePool)> {
    if !committed {
        return None;
    }
    crate::hle::page_pool::ending_at(address)
}

fn xmem_committed(address: u64) -> bool {
    matches!(
        crate::hle::xmem::query_page(address),
        riptide_mem::PageState::Committed { .. } | riptide_mem::PageState::Mapped { .. }
    )
}

/// Log one 40-bit placement with its pool membership and the xmem model state.
fn log_placement_probe(address: u64) {
    let inside = crate::hle::page_pool::containing(address)
        .map(|(handle, pool)| format!("#{handle} {:#x}..{:#x}", pool.base, pool.end()))
        .unwrap_or_else(|| "none".to_string());
    let ending = crate::hle::page_pool::ending_at(address)
        .map(|(handle, pool)| format!("#{handle} end={:#x}", pool.end()))
        .unwrap_or_else(|| "none".to_string());
    let state = crate::hle::xmem::query_page(address);
    eprintln!(
        "D3D12-POOL-PLACEMENT va={address:#x} inside={inside} ending={ending} xmem={state:?}"
    );
}

/// Device method `CreatePlacedResourceX` (slot 133): a real GPU-local committed
/// resource for the write-heavy class, a real resource placed over the title's
/// pages for the read-occasionally class; a named failure when neither can be
/// made. Never a silent copy.
#[allow(clippy::too_many_arguments)]
fn create_placed_resource_impl(
    this: *mut DeviceObject,
    address: u64,
    desc: *const ResourceDesc,
    layout: u32,
    clear: *const c_void,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
    require_pool: bool,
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
    // A 40-bit placed address is in the console's page-pool space. The early
    // 32-bit resource (the write-heavy span) is unaffected. After the title
    // registers a page pool, a 40-bit placement outside every pool is a broken
    // pool, not a resource to fake. The title's own 0x283 pool is committed but
    // never passed to RegisterPagePool; an explicit placement there is the
    // named title-pool deviation below.
    let title_pool_base = crate::hle::xmem::pool_283_base() as u64;
    let title_pool = title_pool_base != 0
        && address >= title_pool_base
        && address < title_pool_base.saturating_add(0x8970_0000)
        && matches!(
            crate::hle::xmem::query_page(address),
            riptide_mem::PageState::Committed { .. } | riptide_mem::PageState::Mapped { .. }
        );
    // A page the title committed through its own memory manager but did not
    // cover with `RegisterPagePool`: the resource record and the committed
    // page are both real, so create from them with a named deviation instead
    // of refusing a valid placement.
    let committed_page = !title_pool && xmem_committed(address);
    let pool_probe = address >= (1u64 << 32) && pool_probe_enabled();
    let mut pool_end_allowed = false;
    if pool_probe {
        log_placement_probe(address);
    }
    if address >= (1u64 << 32) {
        match crate::hle::page_pool::containing(address) {
            Some((handle, pool)) => eprintln!(
                "D3D12-PAGE-POOL resource va={address:#x} pool={handle} base={:#x} bytes={}",
                pool.base, pool.bytes
            ),
            None if require_pool && !title_pool && !committed_page => {
                if let Some((handle, pool)) = pool_end_deviation(address, xmem_committed(address)) {
                    pool_end_allowed = true;
                    eprintln!(
                        "D3D12-POOL-END-DEVIATION va={address:#x} pool={handle} end={:#x} xmem=committed (the title places one page past its own last index; allowed only at the exact committed end; remove when the allocator places inside)",
                        pool.end()
                    );
                } else {
                    eprintln!(
                        "D3D12-PAGE-POOL resource va={address:#x} outside every registered pool -> E_INVALIDARG"
                    );
                    return E_INVALIDARG;
                }
            }
            None => {
                if title_pool {
                    eprintln!(
                        "D3D12-PAGE-POOL title-pool va={address:#x} base={title_pool_base:#x} (0x283, committed; creating a real committed host resource from the console record; named deviation)"
                    );
                } else if committed_page {
                    eprintln!(
                        "D3D12-PAGE-POOL committed va={address:#x} outside every registered pool; creating from the committed title page and the resource record (named deviation)"
                    );
                } else {
                    // The title placed a view at an address in its own committed
                    // pool and never registered that pool. This is the on-demand
                    // path from the placed-view resource record (the translator's
                    // `texture_at` case); it is a named deviation, not a pool.
                    eprintln!(
                        "D3D12-PAGE-POOL on-demand va={address:#x} outside every registered pool; creating from the placed-view resource record (named deviation)"
                    );
                }
            }
        }
    }
    if class == ResourceClass::WriteHeavy
        || (class == ResourceClass::ReadOccasionally
            && (!require_pool || title_pool || pool_end_allowed || committed_page))
    {
        // A resource the title placed in its own memory and never registered:
        // the reference's `create_at_address` hands out a committed resource
        // (its host copy is filled on first use), not a host placement over the
        // title pages. The description comes from the console resource record.
        return create_gpu_local_resource(
            this,
            address,
            &requested,
            layout,
            clear,
            out,
            if title_pool {
                "title-pool/committed"
            } else if committed_page {
                "committed/outside-pool"
            } else if require_pool {
                "WriteHeavy"
            } else {
                "ReadOccasionally/on-demand"
            },
        );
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
    eprintln!(
        "D3D12-RESOURCE allocation va={address:#x} size={:#x} alignment={:#x}",
        info.size, info.alignment
    );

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
        probe_device_removed(device.host, "Device.OpenExistingHeapFromAddress1");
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
            probe_device_removed(device.host, "Device.OpenExistingHeapFromAddress");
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
    let mut placed_desc = host_desc;
    if !require_pool && placed_desc.alignment == 0 {
        // A placed resource needs an explicit placement alignment; the
        // console record leaves it 0, which is for committed resources.
        placed_desc.alignment = info.alignment.max(0x1_0000);
        eprintln!(
            "D3D12-RESOURCE placed alignment va={address:#x} 0 -> {:#x} (on-demand)",
            placed_desc.alignment
        );
    }
    let mut host_resource: *mut c_void = std::ptr::null_mut();
    probe_device_removed(device.host, "Device.CreatePlacedResource.before");
    // SAFETY: the host heap, one description and the title's clear value.
    let hr = unsafe {
        create(
            device.host,
            heap,
            0,
            &placed_desc,
            legacy_state(layout),
            clear,
            &IID_ID3D12_RESOURCE,
            &mut host_resource,
        )
    };
    // The resource holds its own reference to the heap.
    unsafe { host_release(heap) };
    probe_device_removed(device.host, "Device.CreatePlacedResource");
    fence_oracle("ResourcesHeaps");
    oracle_after_call(device.host, "Device.CreatePlacedResource");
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

/// The console `CreatePlacedResourceX` call: a 40-bit address must lie in a
/// registered page pool.
extern "system" fn create_placed_resource_x(
    this: *mut DeviceObject,
    address: u64,
    desc: *const ResourceDesc,
    layout: u32,
    clear: *const c_void,
    _iid: *const [u8; 16],
    out: *mut *mut c_void,
) -> i32 {
    create_placed_resource_impl(this, address, desc, layout, clear, _iid, out, true)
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
        table[pc::device::GET_RESOURCE_ALLOCATION_INFO_2] =
            get_resource_allocation_info2 as *const () as usize;
        table[26] = get_custom_heap_properties as *const () as usize;
        table[27] = create_committed_resource as *const () as usize;
        table[28] = create_heap as *const () as usize;
        table[36] = create_fence as *const () as usize;
        table[37] = get_device_removed_reason as *const () as usize;
        // Console slot 57 (0x1c8): CreateGraphicsPipelineStateX (the UI pipeline).
        table[57] = create_graphics_pipeline_state_x as *const () as usize;
        // Console slot 86 (0x2b0): the written pipeline stream.
        table[86] = create_stream as *const () as usize;
        // Console slot 62 (0x1f0): CreateComputePipelineStateX.
        table[62] = create_compute_pipeline_state_x as *const () as usize;
        table[39] = create_query_heap as *const () as usize;
        table[CREATE_COMMAND_SIGNATURE_SLOT] = create_command_signature as *const () as usize;
        table[48] = create_command_queue_x as *const () as usize;
        table[70] = create_placed_srv as *const () as usize;
        table[71] = create_placed_uav as *const () as usize;
        table[73] = create_command_list_x as *const () as usize;
        table[74] = register_page_pool as *const () as usize;
        table[75] = unregister_page_pool as *const () as usize;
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
    if debug_layer_enabled() {
        enable_debug_layer();
    }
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
    let core_name: Vec<u16> = "D3D12Core.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated wide module name.
    let core = unsafe { GetModuleHandleW(core_name.as_ptr()) };
    if core.is_null() {
        eprintln!("D3D12-DEVICE core=missing");
    } else {
        let mut path = [0u16; 512];
        // SAFETY: the module handle is live and the buffer is writable.
        let len = unsafe { GetModuleFileNameW(core, path.as_mut_ptr(), path.len() as u32) };
        let path = String::from_utf16_lossy(&path[..len as usize]);
        eprintln!("D3D12-DEVICE core={path}");
    }
    eprintln!("D3D12-DEVICE mode=real host={host:p} feature=12_0");
    configure_host_waves(host);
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

// ---- console root-signature flags -----------------------------------------

/// The console's own `D3D12_ROOT_SIGNATURE_FLAGS` bits (24 and up). The host PC
/// serializer rejects them with `E_INVALIDARG`; the translator drops them too
/// (`victory-gpu/src/root.rs`: `CONSOLE_FLAGS = 0xff00_0000`).
pub const CONSOLE_ROOT_SIGNATURE_FLAGS: u32 = 0xff00_0000;

static ROOT_SIG_LOGGED: AtomicUsize = AtomicUsize::new(0);
static ROOT_SIG_CONSOLE_FLAGS: AtomicUsize = AtomicUsize::new(0);
static PSO_CALLS: AtomicUsize = AtomicUsize::new(0);

/// The flags the host accepts.
pub fn mask_root_signature_flags(flags: u32) -> u32 {
    flags & !CONSOLE_ROOT_SIGNATURE_FLAGS
}

pub(crate) type HostSerializeVersionedRootSignature =
    unsafe extern "system" fn(*const c_void, *mut *mut c_void, *mut *mut c_void) -> i32;

pub(crate) fn host_serialize_versioned_root_signature()
-> Option<HostSerializeVersionedRootSignature> {
    static HOST: OnceLock<Option<usize>> = OnceLock::new();
    let address = *HOST.get_or_init(|| {
        let wide: Vec<u16> = "d3d12.dll\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated module name. The loader already asked for the
        // host d3d12 device, so the module is normally already loaded.
        let mut module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if module.is_null() {
            // SAFETY: as above.
            module = unsafe { LoadLibraryW(wide.as_ptr()) };
        }
        if module.is_null() {
            return None;
        }
        // SAFETY: a valid module and a NUL-terminated export name.
        unsafe {
            GetProcAddress(
                module,
                c"D3D12SerializeVersionedRootSignature".as_ptr().cast(),
            )
        }
        .map(|address| address as usize)
    });
    // SAFETY: the host export has this exact signature.
    address.map(|address| unsafe {
        std::mem::transmute::<usize, HostSerializeVersionedRootSignature>(address)
    })
}

fn desc_readable(address: usize, len: usize) -> bool {
    let Some((base, _, region, state, protect)) = query_mbi(address as u64) else {
        return false;
    };
    let end = address.saturating_add(len);
    let region_end = base.saturating_add(region);
    state == MEM_COMMIT
        && protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
        && address >= base
        && end <= region_end
}

/// The user address limit: a title-supplied pointer above it cannot be one of
/// our objects or a committed title page.
const USER_LIMIT: usize = 0x0000_8000_0000_0000;

const TITLE_POINTER_NULL: &str = "title pointer is null";
const TITLE_POINTER_OUTSIDE_USER_RANGE: &str = "title pointer is outside the user range";
const TITLE_POINTER_UNREADABLE: &str = "title pointer is not a readable committed range";
const TITLE_SPAN_OVERFLOW: &str = "title array size overflows";

/// Check a title-supplied pointer before a probe reads it (run 196: a probe can
/// be hostile or stale). `Ok` carries the address; `Err` names why the pointer
/// was refused, so the caller returns without a dereference.
fn title_pointer(address: usize, len: usize) -> Result<usize, &'static str> {
    if address == 0 {
        return Err(TITLE_POINTER_NULL);
    }
    if !(0x1_0000..USER_LIMIT).contains(&address) {
        return Err(TITLE_POINTER_OUTSIDE_USER_RANGE);
    }
    if !desc_readable(address, len) {
        return Err(TITLE_POINTER_UNREADABLE);
    }
    Ok(address)
}

/// Check a title-supplied array before any slice. `count * unit` is checked and
/// the whole span must be readable; a too-large count fails before arithmetic.
pub(crate) fn title_span(address: usize, count: usize, unit: usize) -> Result<usize, &'static str> {
    let len = count.checked_mul(unit).ok_or(TITLE_SPAN_OVERFLOW)?;
    title_pointer(address, len)
}

/// `d3d12_xs!D3D12SerializeVersionedRootSignature`: the description is the
/// host's layout, but the console flags in bits 24 and up must be dropped
/// before the host serializer sees them.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "system" fn serialize_versioned_root_signature(
    desc: *const c_void,
    blob: *mut *mut c_void,
    error: *mut *mut c_void,
) -> i32 {
    if desc.is_null() {
        return E_INVALIDARG;
    }
    // `D3D12_VERSIONED_ROOT_SIGNATURE_DESC`: Version, then the 40-byte union.
    const HEADER: usize = 48;
    const FLAGS_AT: usize = 40;
    if !desc_readable(desc as usize, HEADER) {
        eprintln!("ROOT-SIG desc={desc:p} unreadable -> E_INVALIDARG");
        return E_INVALIDARG;
    }
    let mut copy = [0u8; HEADER];
    // SAFETY: desc_readable checked the 48-byte header.
    unsafe { std::ptr::copy_nonoverlapping(desc as *const u8, copy.as_mut_ptr(), HEADER) };
    let version = u32::from_ne_bytes(copy[0..4].try_into().unwrap());
    let parameters = u32::from_ne_bytes(copy[8..12].try_into().unwrap());
    let samplers = u32::from_ne_bytes(copy[24..28].try_into().unwrap());
    let flags = u32::from_ne_bytes(copy[FLAGS_AT..FLAGS_AT + 4].try_into().unwrap());
    let masked = mask_root_signature_flags(flags);
    let seen = ROOT_SIG_LOGGED.fetch_add(1, Ordering::Relaxed);
    if seen < 64 {
        eprintln!(
            "ROOT-SIG version={version:#x} params={parameters} samplers={samplers} flags={flags:#x} -> {masked:#x}"
        );
    }
    if masked != flags {
        let count = ROOT_SIG_CONSOLE_FLAGS.fetch_add(1, Ordering::Relaxed) + 1;
        eprintln!(
            "ROOT-SIG console flags dropped {flags:#x} & !{CONSOLE_ROOT_SIGNATURE_FLAGS:#x} = {masked:#x} count={count}"
        );
        copy[FLAGS_AT..FLAGS_AT + 4].copy_from_slice(&masked.to_ne_bytes());
    }
    let Some(host) = host_serialize_versioned_root_signature() else {
        eprintln!("ROOT-SIG host d3d12.dll export missing -> E_FAIL");
        return E_FAIL;
    };
    // SAFETY: the host export has this signature; the copy has the same layout.
    unsafe { host(copy.as_ptr().cast(), blob, error) }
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
            HleExport {
                name: "D3D12SerializeVersionedRootSignature",
                address: serialize_versioned_root_signature as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_root_signature_flags_are_dropped() {
        assert_eq!(mask_root_signature_flags(0x0000_0001), 0x0000_0001);
        assert_eq!(mask_root_signature_flags(0x0100_0001), 0x0000_0001);
        assert_eq!(mask_root_signature_flags(0xff00_0000), 0);
        assert_eq!(mask_root_signature_flags(0xffff_ffff), 0x00ff_ffff);
    }

    #[test]
    fn reads_the_console_compute_head() {
        let mut bytes = [0u8; 56];
        bytes[0..8].copy_from_slice(&0x1111_2222_3333_4444usize.to_ne_bytes());
        bytes[8..16].copy_from_slice(&0x5555_6666_7777_8888usize.to_ne_bytes());
        bytes[16..24].copy_from_slice(&140usize.to_ne_bytes());
        bytes[24..28].copy_from_slice(&1u32.to_ne_bytes());
        bytes[48..52].copy_from_slice(&0x2u32.to_ne_bytes());
        let head = parse_compute_head(&bytes);
        assert_eq!(head.root_signature, 0x1111_2222_3333_4444);
        assert_eq!(head.cs, 0x5555_6666_7777_8888);
        assert_eq!(head.cs_len, 140);
        assert_eq!(head.node_mask, 1);
        assert_eq!(head.flags, 2);
    }

    #[test]
    fn the_compute_pipeline_slot_is_62() {
        let table = device_vtable();
        assert_eq!(
            table.0[62],
            create_compute_pipeline_state_x as *const () as usize
        );
    }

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
        super::test_support::fake_call("signature.host_create");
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
        assert_eq!(module.exports.len(), 3);
        assert!(
            module
                .exports
                .iter()
                .any(|export| export.name == "D3D12SerializeVersionedRootSignature")
        );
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
            submit_fence: std::ptr::null_mut(),
            submit_value: 0,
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
        super::test_support::fake_call("queue_desc.frequency");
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
        super::test_support::fake_call("queue_desc.signal");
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
    fn test_list(host: *mut c_void) -> ListObject {
        ListObject {
            vtable: list_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            kind: 0,
            flags: 0,
            put: [0; 5],
            reserved: [0; 64],
            graphics_root_headers: [0; 128],
            compute_root_headers: [0; 128],
            pipeline_shadow: [0; 8],
            newer: [0; 256],
            desc: CommandListDesc::default(),
            host,
            device: std::ptr::null_mut(),
            allocator: std::ptr::null_mut(),
            allocator_kind: 0,
            _pad: 0,
            calls: AtomicU64::new(0),
            native: std::ptr::null_mut(),
            title_compute_root: std::ptr::null_mut(),
            title_graphics_root: std::ptr::null_mut(),
            closed: 1,
            writes: Vec::new(),
            waits: Vec::new(),
            reset_calls: 0,
            host_allocator: std::ptr::null_mut(),
        }
    }

    #[cfg(target_arch = "x86_64")]
    static TEST_SUBMITTED: Mutex<Vec<(u32, Vec<usize>)>> = Mutex::new(Vec::new());

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_queue_execute(
        _queue: *mut c_void,
        count: u32,
        lists: *const *mut c_void,
    ) {
        super::test_support::fake_call("slot18.execute");
        // SAFETY: the test passes `count` list pointers.
        let pointers = unsafe { std::slice::from_raw_parts(lists, count as usize) }
            .iter()
            .map(|&pointer| pointer as usize)
            .collect();
        TEST_SUBMITTED.lock().unwrap().push((count, pointers));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_submit_runs_only_closed_known_lists() {
        let mut host_table = [0usize; 11];
        host_table[10] = fake_queue_execute as *const () as usize;
        let mut host_queue = host_table.as_ptr();
        let mut queue = test_queue(std::ptr::from_mut(&mut host_queue).cast());
        queue.kind = 0;
        let host_list = 0x1000usize as *mut c_void;
        let mut list = test_list(host_list);
        let list_address = std::ptr::from_mut(&mut list).addr();
        list_objects().lock().unwrap().insert(list_address);
        let mut pointers = [list_address as *mut c_void];
        TEST_SUBMITTED.lock().unwrap().clear();

        assert_eq!(
            execute_lists(&mut queue, 1, pointers.as_ptr(), "test"),
            S_OK
        );
        assert_eq!(
            TEST_SUBMITTED.lock().unwrap().as_slice(),
            &[(1, vec![host_list as usize])]
        );

        pointers[0] = 0xdead_beefusize as *mut c_void;
        TEST_SUBMITTED.lock().unwrap().clear();
        assert_eq!(
            execute_lists(&mut queue, 1, pointers.as_ptr(), "test"),
            E_INVALIDARG
        );
        assert!(TEST_SUBMITTED.lock().unwrap().is_empty());

        // SAFETY: the submit reads this list through `list_address`.
        unsafe { std::ptr::write(std::ptr::addr_of_mut!(list.closed), 0) };
        pointers[0] = list_address as *mut c_void;
        assert_eq!(
            execute_lists(&mut queue, 1, pointers.as_ptr(), "test"),
            E_INVALIDARG
        );
        assert!(TEST_SUBMITTED.lock().unwrap().is_empty());

        list_objects().lock().unwrap().remove(&list_address);
    }

    #[cfg(target_arch = "x86_64")]
    static TEST_TOPOLOGY: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_STENCIL: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_BARRIERS: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_BARRIER_CALLS: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_BARRIER_TYPE: AtomicU32 = AtomicU32::new(0);

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_topology(_this: *mut c_void, topology: u32) {
        super::test_support::fake_call("submit.topology");
        TEST_TOPOLOGY.store(topology, Ordering::Relaxed);
    }

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_stencil(_this: *mut c_void, reference: u32) {
        super::test_support::fake_call("submit.stencil");
        TEST_STENCIL.store(reference, Ordering::Relaxed);
    }

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_barrier(_this: *mut c_void, count: u32, barriers: *const u32) {
        super::test_support::fake_call("submit.barrier");
        TEST_BARRIER_CALLS.fetch_add(1, Ordering::Relaxed);
        TEST_BARRIERS.store(count, Ordering::Relaxed);
        if !barriers.is_null() {
            // SAFETY: the test passes a barrier array.
            TEST_BARRIER_TYPE.store(unsafe { *barriers }, Ordering::Relaxed);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn list_state_and_barriers_reach_the_host() {
        let mut host_table = [0usize; 27];
        host_table[20] = fake_topology as *const () as usize;
        host_table[24] = fake_stencil as *const () as usize;
        host_table[26] = fake_barrier as *const () as usize;
        let mut host_list = host_table.as_ptr();
        let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
        TEST_TOPOLOGY.store(0, Ordering::Relaxed);
        TEST_STENCIL.store(0, Ordering::Relaxed);
        TEST_BARRIERS.store(0, Ordering::Relaxed);
        TEST_BARRIER_CALLS.store(0, Ordering::Relaxed);

        let _ = list_topology(&mut list, 4, 0, 0, 0, 0, 0);
        let _ = list_stencil(&mut list, 7, 0, 0, 0, 0, 0);
        let _ = list_barrier_group(&mut list, 1, 0, 0, 0, 0, 0);
        let _ = list_sync_top(&mut list, 0x0070_0000, 0, 0, 0, 0, 0);

        assert_eq!(TEST_TOPOLOGY.load(Ordering::Relaxed), 4);
        assert_eq!(TEST_STENCIL.load(Ordering::Relaxed), 7);
        assert_eq!(TEST_BARRIER_CALLS.load(Ordering::Relaxed), 2);
        assert_eq!(TEST_BARRIERS.load(Ordering::Relaxed), 1);
        assert_eq!(TEST_BARRIER_TYPE.load(Ordering::Relaxed), 2);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_bottom_of_pipe_write_is_applied_at_submit() {
        let mut list = test_list(std::ptr::null_mut());
        let mut value = 0u32;
        let address = std::ptr::from_mut(&mut value).addr();
        let _ = list_write32(&mut list, address, 0x1234, 0, 0, 0, 0);
        assert_eq!(
            value, 0,
            "the write is deferred, not applied at record time"
        );
        apply_writes(&mut list);
        assert_eq!(value, 0x1234);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_met_wait_passes_and_an_unmet_wait_is_named() {
        let mut list = test_list(std::ptr::null_mut());
        let value = AtomicU32::new(7);
        let address = std::ptr::from_ref(&value).cast::<c_void>().addr();
        let _ = list_wait_value(&mut list, address, 3, 7, 0, 0, 0);
        assert!(check_waits(&mut list).is_ok());
        let _ = list_wait_value(&mut list, address, 3, 8, 0, 0, 0);
        let error = check_waits(&mut list).unwrap_err();
        assert!(error.contains("unmet"), "{error}");
    }

    #[cfg(target_arch = "x86_64")]
    static TEST_CLEARS: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_CLEAR_HANDLE: AtomicU64 = AtomicU64::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_CLEAR_RECTS: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_TRANSITIONS: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_TRANSITION_BEFORE: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_arch = "x86_64")]
    static TEST_TRANSITION_AFTER: AtomicU32 = AtomicU32::new(0);

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_clear(
        _this: *mut c_void,
        handle: u64,
        _color: *const f32,
        count: u32,
        _rects: *const c_void,
    ) {
        super::test_support::fake_call("wait.clear");
        TEST_CLEARS.fetch_add(1, Ordering::Relaxed);
        TEST_CLEAR_HANDLE.store(handle, Ordering::Relaxed);
        TEST_CLEAR_RECTS.store(count, Ordering::Relaxed);
    }

    #[cfg(target_arch = "x86_64")]
    extern "system" fn fake_transition(_this: *mut c_void, count: u32, barriers: *const Barrier) {
        super::test_support::fake_call("wait.transition");
        if count > 0 && !barriers.is_null() {
            TEST_TRANSITIONS.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the test passes a barrier array.
            let barrier = unsafe { &*barriers };
            TEST_TRANSITION_BEFORE.store((barrier.second >> 32) as u32, Ordering::Relaxed);
            TEST_TRANSITION_AFTER.store(barrier.last as u32, Ordering::Relaxed);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_clear_maps_the_rtv_and_transitions_once() {
        let mut host_table = [0usize; 53];
        host_table[26] = fake_transition as *const () as usize;
        host_table[48] = fake_clear as *const () as usize;
        let mut host_list = host_table.as_ptr();
        let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
        let host_slots = [0u8; 64];
        let shadow = [0u8; 64];
        let record = HeapRecord {
            start: shadow.as_ptr() as u64,
            host_start: host_slots.as_ptr() as u64,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
            ..HeapRecord::default()
        };
        register_heap(record);
        let handle = shadow.as_ptr() as u64 + 32;
        let resource = 0x2000usize;
        rtv_resources().lock().unwrap().insert(handle, resource);
        let color = [0.25f32, 0.5, 0.75, 1.0];
        let _ = list_clear_rtv(
            &mut list,
            handle as usize,
            color.as_ptr() as usize,
            0,
            0,
            0,
            0,
        );
        assert_eq!(TEST_CLEARS.load(Ordering::Relaxed), 1);
        assert_eq!(
            TEST_CLEAR_HANDLE.load(Ordering::Relaxed),
            host_slots.as_ptr() as u64 + 32
        );
        assert_eq!(TEST_CLEAR_RECTS.load(Ordering::Relaxed), 0);
        assert_eq!(TEST_TRANSITIONS.load(Ordering::Relaxed), 1);
        assert_eq!(TEST_TRANSITION_BEFORE.load(Ordering::Relaxed), 0);
        assert_eq!(TEST_TRANSITION_AFTER.load(Ordering::Relaxed), 4);

        // The same resource is already RENDER_TARGET: no second transition.
        let _ = list_clear_rtv(
            &mut list,
            handle as usize,
            color.as_ptr() as usize,
            0,
            0,
            0,
            0,
        );
        assert_eq!(TEST_TRANSITIONS.load(Ordering::Relaxed), 1);

        unregister_heap(shadow.as_ptr() as u64, host_slots.as_ptr() as u64);
        rtv_resources().lock().unwrap().remove(&handle);
        rtv_states().lock().unwrap().remove(&resource);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_clear_of_a_foreign_handle_is_named() {
        let mut list = test_list(std::ptr::null_mut());
        let color = [0f32; 4];
        assert_eq!(
            list_clear_rtv(&mut list, 0xdead_beef, color.as_ptr() as usize, 0, 0, 0, 0),
            E_INVALIDARG as u32 as u64
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_present_requires_a_direct_queue() {
        let host_table = [0usize; 11];
        let mut host_queue = host_table.as_ptr();
        let mut queue = test_queue(std::ptr::from_mut(&mut host_queue).cast());
        queue.kind = 2; // COMPUTE
        // SAFETY: the queue is live; the kind check runs before any host call.
        assert_eq!(
            unsafe { call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 32) },
            E_INVALIDARG
        );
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
            assert_eq!(call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 31), S_OK);
            assert_eq!(call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 32), E_INVALIDARG);
            let _ = call_queue_slot(&mut queue, 0, 0, 0, 0, 0, 35);
        }

        let missing = DEVICE_MISSING.get().unwrap().lock().unwrap();
        let absent: Vec<_> = ["Queue.Wait", "Queue.Suspend", "Queue.Resume"]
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
            ..HeapRecord::default()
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
            ..HeapRecord::default()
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

    static FAKE_CBV_LOCATION: AtomicU64 = AtomicU64::new(u64::MAX);
    static FAKE_CBV_SIZE: AtomicU64 = AtomicU64::new(u64::MAX);
    static FAKE_CBV_HANDLE: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_RESOURCE: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_COUNTER: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_DESC: AtomicU64 = AtomicU64::new(0);
    static FAKE_UAV_HANDLE: AtomicU64 = AtomicU64::new(0);

    extern "system" fn fake_allocation(
        _this: *mut c_void,
        out: *mut ResourceAllocationInfo,
        _visible: u32,
        _count: u32,
        descs: *const ResourceDesc,
    ) {
        super::test_support::fake_call("placed_view.allocation");
        // The first description's width is its allocation size; 4 KiB alignment.
        // SAFETY: the caller passes one description and room for the result.
        let desc = unsafe { *descs };
        unsafe {
            out.write(ResourceAllocationInfo {
                size: desc.width,
                alignment: 0x1000,
            })
        };
    }

    extern "system" fn fake_cbv(_this: *mut c_void, desc: *const c_void, handle: u64) {
        super::test_support::fake_call("placed_view.cbv");
        // SAFETY: the caller passes a 16-byte CBV description.
        let words = unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 4]>()) };
        FAKE_CBV_LOCATION.store(
            u64::from(words[0]) | (u64::from(words[1]) << 32),
            Ordering::Relaxed,
        );
        FAKE_CBV_SIZE.store(u64::from(words[2]), Ordering::Relaxed);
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
        super::test_support::fake_call("placed_view.uav");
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
        fake_host.storage[pc::device::GET_RESOURCE_ALLOCATION_INFO] =
            fake_allocation as *const () as usize;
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
            ..HeapRecord::default()
        };
        register_heap(record);
        let desc_words = [0u32, 0, 0x11, 0];
        let desc = desc_words.as_ptr() as *const c_void;
        let handle = start + 32;
        let result = create_constant_buffer_view(&mut device, desc, handle);
        assert_eq!(result, 0);
        // A null BufferLocation is a null view: the host receives zero
        // location and size, not the title's stray size word.
        assert_eq!(FAKE_CBV_LOCATION.load(Ordering::Relaxed), 0);
        assert_eq!(FAKE_CBV_SIZE.load(Ordering::Relaxed), 0);
        assert_eq!(FAKE_CBV_HANDLE.load(Ordering::Relaxed), handle);
        assert_eq!(&shadow[32..64], &[0xCBu8; 32]);
        assert_eq!(&shadow[..32], &[0u8; 32]);
        unregister_heap(start, start);
    }

    #[test]
    fn allocation_info2_packs_each_resource_and_total() {
        let (mut device, _host) = fake_device();
        let first = ResourceDesc1 {
            desc: ResourceDesc {
                dimension: 3,
                width: 4096,
                height: 1,
                ..ResourceDesc::default()
            },
            mip_region: [0; 3],
        };
        let second = ResourceDesc1 {
            desc: ResourceDesc {
                dimension: 3,
                width: 8192,
                height: 1,
                ..ResourceDesc::default()
            },
            mip_region: [0; 3],
        };
        let descs = [first, second];
        let mut out = ResourceAllocationInfo::default();
        let mut each = [AllocationInfo1::default(); 2];
        let result = get_resource_allocation_info2(
            &mut out,
            &mut device,
            1,
            2,
            descs.as_ptr(),
            each.as_mut_ptr(),
        );
        assert_eq!(result, &mut out as *mut ResourceAllocationInfo);
        assert_eq!(
            (each[0].offset, each[0].alignment, each[0].size),
            (0, 0x1000, 4096)
        );
        assert_eq!(
            (each[1].offset, each[1].alignment, each[1].size),
            (4096, 0x1000, 8192)
        );
        assert_eq!((out.size, out.alignment), (12_288, 0x1000));
    }

    #[test]
    fn constant_buffer_sizes_are_whole_256s_and_capped_at_64_kib() {
        assert_eq!(constant_bytes(0), 0);
        assert_eq!(constant_bytes(0x80), 0x100);
        assert_eq!(constant_bytes(480), 512);
        assert_eq!(constant_bytes(64 << 10), 64 << 10);
        assert_eq!(constant_bytes(u32::MAX), 64 << 10);
    }

    #[test]
    fn constant_upload_refresh_reuses_the_same_upload_across_two_submits() {
        let mut source = [0x5Au8; 16];
        let mut upload_bytes = [0xFFu8; 32];
        let upload = ConstantUpload {
            title: source.as_ptr() as u64,
            size: 16,
            host_bytes: 32,
            host_handle: 0,
            resource: 0,
            cpu: upload_bytes.as_mut_ptr() as usize,
            gpu: 0,
        };
        assert!(refresh_constant_upload(&upload));
        assert_eq!(&upload_bytes[..16], &[0x5Au8; 16]);
        assert_eq!(&upload_bytes[16..], &[0u8; 16]);

        // The same persistent upload is refreshed again at the next submit.
        source.fill(0xA5);
        assert!(refresh_constant_upload(&upload));
        assert_eq!(&upload_bytes[..16], &[0xA5u8; 16]);
        assert_eq!(&upload_bytes[16..], &[0u8; 16]);
    }

    #[test]
    fn a_placed_view_reads_the_resource_record_not_the_view() {
        let texture = [
            3,
            13,
            0,
            0,
            256,
            0,
            128,
            65537,
            61,
            1,
            0,
            261,
            0x0030_0000,
            65537,
        ];
        let view: [u32; 16] = [
            61,
            4,
            5768,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            1_228_939_264,
            13,
            0,
            0,
            0,
            3,
        ];
        let desc = placed_resource_desc(&texture).expect("a texture resource record");
        assert_eq!(
            (
                desc.dimension,
                desc.width,
                desc.height,
                desc.format,
                desc.flags
            ),
            (3, 256, 128, 61, 0x0030_0000)
        );
        assert_ne!(
            desc.width,
            u64::from(view[4]),
            "the view's zero is not the resource width"
        );

        let buffer = [1, 0, 0, 0, 6144, 0, 1, 65537, 0, 1, 0, 1, 0, 212];
        let desc = placed_resource_desc(&buffer).expect("a buffer resource record");
        assert_eq!((desc.dimension, desc.width), (1, 6144));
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
            ..HeapRecord::default()
        };
        register_heap(record);
        let desc_words = [0x22u32, 5, 0, 0, 0, 0];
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
            callback: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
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
    fn the_pc_list_clear_and_query_slots_are_the_sdk_order() {
        // The live ID3D12GraphicsCommandList vtable (windows crate) has
        // ClearDepthStencilView 47, ClearRenderTargetView 48, DiscardResource
        // 51, BeginQuery 52. The clear must not drift onto BeginQuery.
        assert_eq!(pc::list::DRAW_INSTANCED, 12);
        assert_eq!(pc::list::DRAW_INDEXED_INSTANCED, 13);
        assert_eq!(pc::list::DISPATCH, 14);
        assert_eq!(pc::list::COPY_BUFFER_REGION, 15);
        assert_eq!(pc::list::COPY_TEXTURE_REGION, 16);
        assert_eq!(pc::list::COPY_RESOURCE, 17);
        assert_eq!(pc::list::CLEAR_DEPTH_STENCIL_VIEW, 47);
        assert_eq!(pc::list::CLEAR_RENDER_TARGET_VIEW, 48);
        assert_eq!(pc::list::DISCARD_RESOURCE, 51);
        assert_eq!(pc::list::BEGIN_QUERY, 52);
        assert_eq!(pc::list::END_QUERY, 53);
        assert_eq!(pc::list::RESOLVE_QUERY_DATA, 54);
        assert_eq!(pc::list::SET_PREDICATION, 55);
        assert_ne!(pc::list::CLEAR_RENDER_TARGET_VIEW, pc::list::BEGIN_QUERY);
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
            super::test_support::fake_call("create3.release");
            1
        }
        extern "system" fn fake_gpu_address(_this: *mut c_void) -> u64 {
            super::test_support::fake_call("create3.gpu_address");
            0xfeed
        }
        extern "system" fn fake_qi(
            this: *mut c_void,
            iid: *const [u8; 16],
            out: *mut *mut c_void,
        ) -> i32 {
            super::test_support::fake_call("create3.qi");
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
            super::test_support::fake_call("create3.create");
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
        assert_eq!(call[4], 0); // the reference forces COMMON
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
            super::test_support::fake_call("fallback.gpu_address");
            0xbeef
        }
        extern "system" fn fake_absent(
            _this: *mut c_void,
            _iid: *const [u8; 16],
            out: *mut *mut c_void,
        ) -> i32 {
            super::test_support::fake_call("fallback.absent");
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
            super::test_support::fake_call("fallback.create");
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
    fn create_committed_resource_forwards_and_wraps_the_host_resource() {
        static CALL: Mutex<[usize; 8]> = Mutex::new([0; 8]);
        static HOST_RESOURCE: AtomicU64 = AtomicU64::new(0);

        #[repr(C)]
        struct FakeResource {
            vtable: *const usize,
            storage: [usize; 16],
        }
        extern "system" fn fake_gpu_address(_this: *mut c_void) -> u64 {
            super::test_support::fake_call("commit.gpu_address");
            0xbeef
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
            super::test_support::fake_call("commit.create");
            *CALL.lock().unwrap_or_else(|error| error.into_inner()) = [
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
            unsafe { out.write(HOST_RESOURCE.load(Ordering::Relaxed) as usize as *mut c_void) };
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
            heap_type: 3,
            ..HeapProperties::default()
        };
        let desc = ResourceDesc {
            dimension: 1,
            width: 2460,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            sample_count: 1,
            layout: 1,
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
        HOST_RESOURCE.store(
            &*resource as *const FakeResource as usize as u64,
            Ordering::Relaxed,
        );
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = create_committed_resource(
            &mut device,
            &heap,
            0,
            &desc,
            0x400,
            std::ptr::null(),
            &iid,
            &mut out,
        );
        assert_eq!(hr, S_OK);
        let call = *CALL.lock().unwrap_or_else(|error| error.into_inner());
        assert_eq!(call[0], device.host as usize);
        assert_eq!(call[1], &heap as *const HeapProperties as usize);
        assert_eq!(call[2], 0);
        assert_eq!(call[4], 0x400);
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
    fn create_query_heap_forwards_the_host_object() {
        static CALL: Mutex<[usize; 4]> = Mutex::new([0; 4]);
        static HOST_HEAP: AtomicU64 = AtomicU64::new(0);

        extern "system" fn fake_create(
            this: *mut c_void,
            desc: *const QueryHeapDesc,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32 {
            super::test_support::fake_call("query_heap.create");
            *CALL.lock().unwrap_or_else(|error| error.into_inner()) =
                [this as usize, desc as usize, iid as usize, out as usize];
            // SAFETY: checked non-null in the caller.
            unsafe { out.write(HOST_HEAP.load(Ordering::Relaxed) as usize as *mut c_void) };
            S_OK
        }

        #[repr(C)]
        struct FakeHost {
            vtable: *const usize,
            storage: [usize; 40],
        }

        let mut host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 40],
        });
        host.storage[pc::device::CREATE_QUERY_HEAP] = fake_create as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: &*host as *const FakeHost as *mut c_void,
            refs: AtomicUsize::new(1),
        };
        let desc = QueryHeapDesc {
            kind: 0,
            count: 2460,
            node_mask: 1,
        };
        let iid = IID_ID3D12_QUERY_HEAP;
        HOST_HEAP.store(0x1234_5678, Ordering::Relaxed);
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = create_query_heap(&mut device, &desc, &iid, &mut out);
        assert_eq!(hr, S_OK);
        assert_eq!(out as usize, 0x1234_5678);
        let call = *CALL.lock().unwrap_or_else(|error| error.into_inner());
        assert_eq!(call[0], device.host as usize);
        assert_eq!(call[1], &desc as *const QueryHeapDesc as usize);
        // SAFETY: the host receives our PC query-heap IID.
        assert_eq!(unsafe { *(call[2] as *const Guid) }, IID_ID3D12_QUERY_HEAP);
    }

    #[test]
    fn console_target_formats_have_explicit_stand_ins() {
        assert_eq!(target_stand_in(86), Some(28));
        assert_eq!(target_stand_in(115), Some(28));
        assert_eq!(target_stand_in(67), Some(10));
        assert_eq!(target_stand_in(28), None);
        assert_eq!(target_stand_in(10), None);

        let target = ResourceDesc {
            dimension: 3,
            width: 2560,
            height: 1440,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 86,
            sample_count: 1,
            flags: 0x5,
            ..ResourceDesc::default()
        };
        let mut sampled = target;
        sampled.flags = 0;
        let mut buffer = target;
        buffer.dimension = 1;
        assert_eq!(host_resource_desc(&target).format, 28);
        assert_eq!(host_resource_desc(&sampled).format, 86);
        assert_eq!(host_resource_desc(&buffer).format, 86);
    }

    #[test]
    fn the_pool_end_deviation_allows_only_a_committed_exact_end() {
        let base = 0x3_1000_0000;
        let handle = crate::hle::page_pool::register(base, 2).expect("pool");
        let end = crate::hle::page_pool::get(handle).expect("live pool").end();
        assert!(pool_end_deviation(end, false).is_none());
        assert_eq!(
            pool_end_deviation(end, true).map(|(handle, _)| handle),
            Some(handle)
        );
        assert!(pool_end_deviation(end - 1, true).is_none());
        assert!(pool_end_deviation(end + 1, true).is_none());
        assert!(crate::hle::page_pool::unregister(handle));
    }

    #[test]
    fn a_committed_resource_is_not_found_by_a_zero_title_address() {
        fn object(title_address: u64) -> ResourceObject {
            ResourceObject {
                vtable: resource_vtable().0.as_ptr(),
                bits: 0,
                refs: AtomicU32::new(1),
                desc: ResourceDesc::default(),
                host: std::ptr::null_mut(),
                device: std::ptr::null_mut(),
                title_address,
                gpu_address: 0,
            }
        }

        let mut committed = Box::new(object(0));
        let mut placed = Box::new(object(0x1234_5000));
        register_resource(&mut *committed);
        register_resource(&mut *placed);
        // A committed resource has no title address; a zero lookup must not
        // bind a placed view to it.
        assert!(resource_at(0).is_none());
        assert_eq!(
            resource_at(0x1234_5000).map(|pointer| pointer as usize),
            Some(&mut *placed as *mut ResourceObject as usize)
        );
        unregister_resource(&mut *committed);
        unregister_resource(&mut *placed);
    }

    #[test]
    fn a_depth_target_drops_unordered_access_for_the_host() {
        let depth = ResourceDesc {
            dimension: 3,
            format: 19,
            flags: 0x6,
            ..ResourceDesc::default()
        };
        let colour = ResourceDesc {
            dimension: 3,
            format: 86,
            flags: 0x5,
            ..ResourceDesc::default()
        };
        assert_eq!(host_resource_desc(&depth).flags & 0x6, 0x2);
        assert_eq!(host_resource_desc(&colour).flags & 0x5, 0x5);
    }

    #[test]
    fn the_console_depth_format_53_hosts_as_the_typed_depth_pair() {
        let depth = ResourceDesc {
            dimension: 3,
            format: 53,
            flags: 0x2,
            width: 1024,
            height: 4096,
            depth_or_array_size: 1,
            mip_levels: 1,
            sample_count: 1,
            ..ResourceDesc::default()
        };
        let host = host_resource_desc(&depth);
        assert_eq!(host.format, 40);
        assert_eq!(host.flags & 0x2, 0x2);
        assert_eq!(host_view_format(53, 40, true), 40);
        assert_eq!(host_view_format(53, 40, false), 41);
        assert_eq!(host_view_format(53, 53, false), 53);
    }

    #[test]
    fn allocation_for_a_format_86_target_is_computed_from_the_stand_in() {
        static SEEN_FORMAT: AtomicU64 = AtomicU64::new(u64::MAX);

        extern "system" fn fake_allocation(
            _this: *mut c_void,
            out: *mut ResourceAllocationInfo,
            _visible: u32,
            count: u32,
            descs: *const ResourceDesc,
        ) {
            super::test_support::fake_call("format86.allocation");
            assert_eq!(count, 1);
            // SAFETY: the caller passes one description and room for the result.
            let desc = unsafe { *descs };
            SEEN_FORMAT.store(u64::from(desc.format), Ordering::Relaxed);
            // The 2560x1440 stand-in (R8G8B8A8) is four bytes a texel.
            unsafe {
                out.write(ResourceAllocationInfo {
                    size: 2560 * 1440 * 4,
                    alignment: 0x10000,
                })
            };
        }

        let mut host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 32],
        });
        host.storage[pc::device::GET_RESOURCE_ALLOCATION_INFO] =
            fake_allocation as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: &*host as *const FakeHost as *mut c_void,
            refs: AtomicUsize::new(1),
        };
        let desc = ResourceDesc {
            dimension: 3,
            width: 2560,
            height: 1440,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 86,
            sample_count: 1,
            flags: 0x5,
            ..ResourceDesc::default()
        };
        let mut out = ResourceAllocationInfo::default();
        let result = get_resource_allocation_info(&mut out, &mut device, 1, 1, &desc);
        assert_eq!(result, &mut out as *mut ResourceAllocationInfo);
        assert_eq!(SEEN_FORMAT.load(Ordering::Relaxed), 28);
        assert_eq!(out.size, 2560 * 1440 * 4);
        // The console format is two bytes a texel; the difference is recorded.
        assert_eq!(console_bytes_per_texel(86), Some(2));
        assert_eq!(
            texture_bytes(&desc, console_bytes_per_texel(86).unwrap()),
            Some(2560 * 1440 * 2)
        );
    }

    #[test]
    fn a_format_86_target_view_carries_the_stand_in() {
        static SEEN_FORMAT: AtomicU64 = AtomicU64::new(u64::MAX);

        extern "system" fn fake_rtv(
            _this: *mut c_void,
            _resource: *mut c_void,
            desc: *const c_void,
            handle: u64,
        ) {
            super::test_support::fake_call("format86.rtv");
            // SAFETY: the caller passes a view description (at least the format
            // word) and a host descriptor slot.
            let words = unsafe { std::ptr::read_unaligned(desc.cast::<[u32; 6]>()) };
            SEEN_FORMAT.store(u64::from(words[0]), Ordering::Relaxed);
            unsafe { std::ptr::write_bytes(handle as *mut u8, 0x5A, 32) };
        }

        let mut host = Box::new(FakeHost {
            vtable: std::ptr::null(),
            storage: [0; 32],
        });
        host.storage[pc::device::CREATE_RENDER_TARGET_VIEW] = fake_rtv as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let mut device = DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host: &*host as *const FakeHost as *mut c_void,
            refs: AtomicUsize::new(1),
        };
        let mut resource = Box::new(ResourceObject {
            vtable: resource_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            desc: ResourceDesc {
                dimension: 3,
                width: 2560,
                height: 1440,
                depth_or_array_size: 1,
                mip_levels: 1,
                format: 86,
                sample_count: 1,
                flags: 0x5,
                ..ResourceDesc::default()
            },
            host: 0x1000 as *mut c_void,
            device: &mut device,
            title_address: 0,
            gpu_address: 0,
        });
        let host_slots = [0u8; 64];
        let shadow = [0u8; 64];
        let record = HeapRecord {
            start: shadow.as_ptr() as u64,
            host_start: host_slots.as_ptr() as u64,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
            ..HeapRecord::default()
        };
        register_heap(record);
        let mut view = [0u32; 6];
        view[0] = 86;
        view[1] = 4; // D3D12_RTV_DIMENSION_TEXTURE2D
        let handle = shadow.as_ptr() as u64 + 32;
        let result = create_render_target_view(
            &mut device,
            &mut *resource,
            view.as_ptr() as *const c_void,
            handle,
        );
        assert_eq!(result, 0);
        assert_eq!(SEEN_FORMAT.load(Ordering::Relaxed), 28);
        unregister_heap(shadow.as_ptr() as u64, host_slots.as_ptr() as u64);
    }

    #[test]
    fn a_refused_target_names_the_format_and_its_stand_in() {
        let target = ResourceDesc {
            dimension: 3,
            format: 86,
            flags: 0x5,
            ..ResourceDesc::default()
        };
        let note = target_allocation_note(&target, 28).expect("a target has a note");
        assert!(note.contains("stand_in=Some(28)"), "{note}");
        let unmapped = ResourceDesc {
            format: 42,
            ..target
        };
        let note = target_allocation_note(&unmapped, 42).expect("a target has a note");
        assert!(note.contains("stand_in=None"), "{note}");
        let sampled = ResourceDesc { flags: 0, ..target };
        assert!(target_allocation_note(&sampled, 86).is_none());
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
    #[test]
    fn console_output_slot_21_maps_to_host_display_modes() {
        static CALLED: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system" fn host_get(
            _this: *mut c_void,
            format: u32,
            flags: u32,
            count: *mut u32,
            desc: *mut c_void,
        ) -> i32 {
            super::test_support::fake_call("dxgi_output.host_get");
            CALLED.fetch_add(1, Ordering::Relaxed);
            assert_eq!(format, 0);
            assert_eq!(flags, 0);
            if count.is_null() {
                return E_POINTER;
            }
            // SAFETY: the title passes room for the count and, on the second
            // call, a 32-byte DXGI_MODE_DESC.
            unsafe {
                *count = 1;
                if !desc.is_null() {
                    std::ptr::write_bytes(desc as *mut u8, 0, 32);
                    (desc as *mut u8).add(8).cast::<u32>().write(0x78);
                }
            }
            S_OK
        }
        let mut vtable = [0usize; 9];
        vtable[8] = host_get as *const () as usize;
        let mut host = [0usize; 1];
        host[0] = vtable.as_ptr() as usize;
        let mut output = DxgiOutputObject {
            vtable: dxgi_output_table().0.as_ptr(),
            refs: AtomicU32::new(1),
            host: host.as_mut_ptr().cast(),
        };
        let mut count = 0u32;
        assert_eq!(
            dxgi_output_get_display_mode_list(&mut output, 0, 0, &mut count, std::ptr::null_mut()),
            S_OK
        );
        assert_eq!(count, 1);
        let mut mode = [0u8; 32];
        assert_eq!(
            dxgi_output_get_display_mode_list(
                &mut output,
                0,
                0,
                &mut count,
                mode.as_mut_ptr().cast()
            ),
            S_OK
        );
        assert_eq!(u32::from_le_bytes(mode[8..12].try_into().unwrap()), 0x78);
        assert!(CALLED.load(Ordering::Relaxed) >= 2);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn compute_constants_refuse_an_overflowing_span_before_the_host() {
        let mut list = test_list(0x1000usize as *mut c_void);
        let data = [0u32; 4];
        assert_eq!(
            list_compute_constants(&mut list, 0, usize::MAX, data.as_ptr() as usize, 0, 0, 0),
            E_INVALIDARG as u32 as u64
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_clear_with_an_overflowing_rect_count_is_refused() {
        let host_table = [0usize; 53];
        let mut host_list = host_table.as_ptr();
        let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
        let host_slots = [0u8; 64];
        let shadow = [0u8; 64];
        let record = HeapRecord {
            start: shadow.as_ptr() as u64,
            host_start: host_slots.as_ptr() as u64,
            host_count: 2,
            shadow_count: 2,
            logical_count: 2,
            stride: 32,
            ..HeapRecord::default()
        };
        register_heap(record);
        let handle = shadow.as_ptr() as u64 + 32;
        let resource = 0x2000usize;
        rtv_resources().lock().unwrap().insert(handle, resource);
        let color = [0.25f32, 0.5, 0.75, 1.0];
        let rects = [ClearRect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }];
        let before = TEST_CLEARS.load(Ordering::Relaxed);
        assert_eq!(
            list_clear_rtv(
                &mut list,
                handle as usize,
                color.as_ptr() as usize,
                usize::MAX,
                rects.as_ptr() as usize,
                0,
                0,
            ),
            E_INVALIDARG as u32 as u64
        );
        assert_eq!(TEST_CLEARS.load(Ordering::Relaxed), before);
        unregister_heap(shadow.as_ptr() as u64, host_slots.as_ptr() as u64);
        rtv_resources().lock().unwrap().remove(&handle);
        rtv_states().lock().unwrap().remove(&resource);
    }

    static HOSTILE_HEAPS_HOST_CALLS: AtomicUsize = AtomicUsize::new(0);
    static HOSTILE_PIPELINE_HOST_CALLS: AtomicUsize = AtomicUsize::new(0);
    static HOSTILE_PROBE_HOST_CALLS: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn hostile_heaps_host(
        _this: *mut c_void,
        _count: u32,
        _heaps: *const *mut c_void,
    ) {
        super::test_support::fake_call("hostile.heaps");
        HOSTILE_HEAPS_HOST_CALLS.fetch_add(1, Ordering::Relaxed);
    }

    extern "system" fn hostile_pipeline_host(_this: *mut c_void, _pso: *mut c_void) {
        super::test_support::fake_call("hostile.pipeline");
        HOSTILE_PIPELINE_HOST_CALLS.fetch_add(1, Ordering::Relaxed);
    }

    #[allow(clippy::too_many_arguments)] // every list vtable call has this shape
    extern "system" fn hostile_probe_host(
        _this: *mut c_void,
        _a: usize,
        _b: usize,
        _c: usize,
        _d: usize,
        _e: usize,
        _f: usize,
    ) -> u64 {
        super::test_support::fake_call("hostile.probe");
        HOSTILE_PROBE_HOST_CALLS.fetch_add(1, Ordering::Relaxed);
        0
    }

    /// The test harness captures `stderr`, so run the test once in a child with
    /// `--nocapture` and return the log there. The child sees the marker and
    /// runs the body; the parent asserts the captured text.
    fn probe_log(test: &str, child: &str) -> Option<String> {
        if std::env::var(child).as_deref() == Ok("child") {
            return None;
        }
        let filter = format!("hle::d3d12_xs::tests::{test}");
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", &filter, "--nocapture"])
            .env(child, "child")
            .output()
            .expect("run the probe test in a child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{test} child failed:\n{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains("test result: ok. 1 passed;"),
            "{test}: {stdout}"
        );
        Some(stderr.into_owned())
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn list_heaps_refuses_a_hostile_pointer_by_name_without_a_host_call() {
        const TEST: &str = "list_heaps_refuses_a_hostile_pointer_by_name_without_a_host_call";
        let Some(stderr) = probe_log(TEST, "RIPTIDE_TEST_LIST_HEAPS_HOSTILE_CHILD") else {
            let mut host_table = [0usize; pc::list::SET_DESCRIPTOR_HEAPS + 1];
            host_table[pc::list::SET_DESCRIPTOR_HEAPS] = hostile_heaps_host as *const () as usize;
            let mut host_list = host_table.as_ptr();
            let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
            HOSTILE_HEAPS_HOST_CALLS.store(0, Ordering::Relaxed);
            assert_eq!(
                list_heaps(&mut list, 1, 1, 0, 0, 0, 0),
                E_NOTIMPL as u32 as u64
            );
            assert_eq!(
                HOSTILE_HEAPS_HOST_CALLS.load(Ordering::Relaxed),
                0,
                "a refused heap array must not reach the host"
            );
            // Positive control: the fake slot is reachable, so the zero above
            // means the probe did not call it.
            let call = unsafe {
                host_method::<HostSetDescriptorHeaps>(
                    std::ptr::from_mut(&mut host_list).cast(),
                    pc::list::SET_DESCRIPTOR_HEAPS,
                )
            };
            unsafe {
                call(
                    std::ptr::from_mut(&mut host_list).cast(),
                    0,
                    std::ptr::null(),
                )
            };
            assert_eq!(HOSTILE_HEAPS_HOST_CALLS.load(Ordering::Relaxed), 1);
            return;
        };
        assert!(
            stderr.lines().any(|line| {
                line.starts_with(
                    "D3D12-LIST SetDescriptorHeaps heaps=0x1 count=1 refused: title pointer is outside the user range",
                ) && line.ends_with(" -> E_NOTIMPL")
            }),
            "{stderr}"
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call() {
        const TEST: &str = "list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call";
        let Some(stderr) = probe_log(TEST, "RIPTIDE_TEST_LIST_PIPELINE_HOSTILE_CHILD") else {
            let mut host_table = [0usize; pc::list::SET_PIPELINE_STATE + 1];
            host_table[pc::list::SET_PIPELINE_STATE] = hostile_pipeline_host as *const () as usize;
            let mut host_list = host_table.as_ptr();
            let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
            HOSTILE_PIPELINE_HOST_CALLS.store(0, Ordering::Relaxed);
            assert_eq!(
                list_pipeline(&mut list, 1, 0, 0, 0, 0, 0),
                E_NOTIMPL as u32 as u64
            );
            assert_eq!(
                HOSTILE_PIPELINE_HOST_CALLS.load(Ordering::Relaxed),
                0,
                "a refused pipeline pointer must not reach the host"
            );
            // Positive control: the fake slot is reachable, so the zero above
            // means the probe did not call it.
            let call = unsafe {
                host_method::<HostSetPipelineState>(
                    std::ptr::from_mut(&mut host_list).cast(),
                    pc::list::SET_PIPELINE_STATE,
                )
            };
            unsafe {
                call(
                    std::ptr::from_mut(&mut host_list).cast(),
                    std::ptr::null_mut(),
                )
            };
            assert_eq!(HOSTILE_PIPELINE_HOST_CALLS.load(Ordering::Relaxed), 1);
            return;
        };
        assert!(
            stderr.lines().any(|line| {
                line.starts_with(
                    "D3D12-LIST SetPipelineState pso=0x1 refused: title pointer is outside the user range; 0 host PSO fields in its first 16 words from=",
                ) && line.ends_with(" -> E_NOTIMPL")
            }),
            "{stderr}"
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call() {
        const TEST: &str = "list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call";
        let Some(stderr) = probe_log(TEST, "RIPTIDE_TEST_LIST_PROBE_HOSTILE_CHILD") else {
            let host_table = [hostile_probe_host as *const () as usize; 160];
            let mut host_list = host_table.as_ptr();
            let mut list = test_list(std::ptr::from_mut(&mut host_list).cast());
            HOSTILE_PROBE_HOST_CALLS.store(0, Ordering::Relaxed);
            assert_eq!(
                list_probe_slot(&mut list, 47, 1, usize::MAX, 0, 0, 0, 0),
                E_NOTIMPL as u32 as u64
            );
            assert_eq!(
                HOSTILE_PROBE_HOST_CALLS.load(Ordering::Relaxed),
                0,
                "a refused probe argument must not reach the host"
            );
            // Positive control: the fake slot is reachable, so the zero above
            // means the probe did not call it.
            let call: unsafe extern "system" fn(
                *mut c_void,
                usize,
                usize,
                usize,
                usize,
                usize,
                usize,
            ) -> u64 = unsafe { std::mem::transmute(host_table[0]) };
            unsafe { call(std::ptr::from_mut(&mut host_list).cast(), 0, 0, 0, 0, 0, 0) };
            assert_eq!(HOSTILE_PROBE_HOST_CALLS.load(Ordering::Relaxed), 1);
            return;
        };
        assert!(
            stderr.contains(
                "D3D12-LIST probe slot=47 arg=a=0x1 refused: title pointer is outside the user range"
            ),
            "{stderr}"
        );
        assert!(
            stderr.contains(
                "D3D12-LIST probe slot=47 arg=b=0xffffffffffffffff refused: title pointer is outside the user range"
            ),
            "{stderr}"
        );
    }
}

#[cfg(test)]
mod allocator_callback_tests {
    use super::*;

    fn allocator() -> Box<AllocatorObject> {
        Box::new(AllocatorObject {
            vtable: std::ptr::null(),
            bits: 0,
            refs: AtomicU32::new(1),
            kind: 0,
            host_kind: 0,
            host: std::ptr::null_mut(),
            device: std::ptr::null_mut(),
            callback: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
        })
    }

    #[test]
    fn the_allocator_callback_records_callback_and_context() {
        let mut allocator = allocator();
        let callback = 0x1000usize;
        let context = 0x2000usize;
        let hr = allocator_allocation_callback(
            &mut *allocator as *mut AllocatorObject,
            callback,
            context,
            0,
            0,
            0,
            0,
        );
        assert_eq!(hr as u32, S_OK as u32);
        assert_eq!(allocator.callback, callback as *mut c_void);
        assert_eq!(allocator.context, context as *mut c_void);
        assert_eq!(
            allocator_allocation_callback(std::ptr::null_mut(), 0, 0, 0, 0, 0, 0) as u32,
            E_INVALIDARG as u32
        );
    }

    /// A host that removes the device on call N: the before/after pair names
    /// exactly that call, and an after-only read cannot. Table-driven over N so
    /// a probe that never records the before (or reads only after) goes red.
    #[test]
    fn the_bracket_names_the_call_that_flips_the_reason() {
        static REASON: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn fake_removed(_this: *mut c_void) -> i32 {
            super::test_support::fake_call("bracket.removed");
            REASON.load(Ordering::Relaxed) as i32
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
        host.storage[pc::device::GET_DEVICE_REMOVED_REASON] = fake_removed as *const () as usize;
        host.vtable = host.storage.as_ptr();
        let fake = &*host as *const FakeHost as *mut c_void;
        const REMOVED: usize = 0x887a_0001;
        for flip in 1..=5usize {
            REASON.store(0, Ordering::Relaxed);
            for call in 1..=5usize {
                let before = device_reason(fake);
                if call == flip {
                    REASON.store(REMOVED, Ordering::Relaxed);
                }
                let after = device_reason(fake);
                assert_eq!(
                    is_removal_transition(Some(before), Some(after)),
                    call == flip,
                    "flip={flip} call={call} before={before:#x} after={after:#x}"
                );
                // The same observation without a before token is not a transition.
                assert!(!is_removal_transition(None, Some(after)));
            }
        }
        REASON.store(0, Ordering::Relaxed);
    }

    /// A console TEXTURE2D SRV record uses the host union offset (word 4 after
    /// the padding word); the loader passes the full eight-word host description
    /// (the old six-word copy dropped `PlaneSlice`/`ResourceMinLODClamp`).
    #[test]
    fn a_six_word_texture2d_srv_gets_the_seventh_host_word() {
        let console = [0x56u32, 4, 0x1688, 0, 0, 0, 1, 0];
        let (words, count) =
            widen_view_desc("Device.CreateShaderResourceView", &console, 0x1c).unwrap();
        assert_eq!(count, 8);
        assert_eq!(&words[..count], &[0x1c, 4, 0x1688, 0, 0, 0, 1, 0]);
        let console_with_lod = [0x56u32, 4, 0x1688, 0, 0, 0, 0, 0x3f80_0000];
        let (words, count) =
            widen_view_desc("Device.CreateShaderResourceView", &console_with_lod, 0x1c).unwrap();
        assert_eq!(count, 8);
        assert_eq!(words[7], 0x3f80_0000);
    }

    /// A real console buffer SRV record: the union starts at word 4
    /// (`Format, Dimension, Mapping, pad`), so `0x01680000` is NumElements (the
    /// buffer's dword count), not the stride. The host fields are asserted by
    /// name: FirstElement 0, NumElements `0x01680000`, stride 0, RAW flag 1.
    #[test]
    fn a_console_buffer_srv_maps_its_fields_by_name() {
        let console = [0x27u32, 1, 0x1688, 0, 0, 0, 0x0168_0000, 0, 1];
        let (words, count) =
            widen_view_desc("Device.CreateShaderResourceView", &console, 0).unwrap();
        assert_eq!(count, 9);
        assert_eq!(
            &words[..count],
            &[0x27, 1, 0x1688, 0, 0, 0, 0x0168_0000, 0, 1]
        );
        let first_element = u64::from(words[4]) | (u64::from(words[5]) << 32);
        assert_eq!(first_element, 0);
        assert_eq!(words[6], 0x0168_0000);
        assert_eq!(words[7], 0);
        assert_eq!(words[8], 1);
        // TYPELESS without RAW is refused, not passed to the host.
        let mut no_raw = console;
        no_raw[8] = 0;
        assert_eq!(
            widen_view_desc("Device.CreateShaderResourceView", &no_raw, 0),
            Err("TYPELESS buffer SRV without RAW")
        );
    }

    /// The real console buffer resource and its SRV stay a buffer/buffer pair:
    /// `host_resource_desc` must not turn the record into a texture, and the
    /// view width/fields stay the structured-buffer ones.
    #[test]
    fn a_console_buffer_resource_and_its_srv_keep_buffer_types() {
        let resource = ResourceDesc {
            dimension: 1,
            width: 460_800,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 0,
            sample_count: 1,
            flags: 0x4,
            ..ResourceDesc::default()
        };
        let host = host_resource_desc(&resource);
        assert_eq!(host.dimension, 1);
        assert_eq!(host.width, 460_800);
        assert_eq!(host.format, 0);
        assert_eq!(host.flags, 0x4);
        let console = [0u32, 1, 0x1688, 0, 0, 0, 0x1c200, 4, 0];
        let (words, count) =
            widen_view_desc("Device.CreateShaderResourceView", &console, host.format).unwrap();
        assert_eq!(count, 9);
        assert_eq!(words[1], 1);
        assert_eq!(words[6], 0x1c200);
        assert_eq!(words[7], 4);
        assert_eq!(words[8], 0);
    }

    /// A handle in the last slot of a shader-visible CBV/SRV/UAV heap maps;
    /// one past the end is refused by name. This is the bound the view calls
    /// rely on before the host call.
    #[test]
    fn a_view_handle_is_valid_at_the_last_heap_slot_and_not_one_past() {
        let start = 0x7fff_0000u64;
        let host_start = 0x7ffe_0000u64;
        register_heap(HeapRecord {
            start,
            host_start,
            host_heap: 0x1111,
            kind: 0,
            flags: DESCRIPTOR_HEAP_SHADER_VISIBLE,
            host_count: 4,
            shadow_count: 4,
            logical_count: 4,
            stride: 32,
        });
        let last = start + 3 * 32;
        let (host_handle, record) =
            view_handle("Device.CreateShaderResourceView", last).expect("last slot");
        assert_eq!(host_handle, host_start + 3 * 32);
        assert_eq!(record.host_count, 4);
        assert_eq!(record.kind, 0);
        assert!(record.flags & DESCRIPTOR_HEAP_SHADER_VISIBLE != 0);
        let past = start + 4 * 32;
        assert!(view_handle("Device.CreateShaderResourceView", past).is_none());
        unregister_heap(start, host_start);
    }

    /// Device-gated: the real PC D3D12 struct with named fields accepts the
    /// buffer SRV the loader builds. If this passes, the loader's bytes/offsets
    /// (not the values) are the remaining difference.
    #[cfg(windows)]
    #[test]
    fn a_minimal_host_buffer_srv_with_named_fields_is_accepted() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

        let mut device: Option<ID3D12Device> = None;
        if unsafe {
            D3D12CreateDevice(
                None::<&windows::core::IUnknown>,
                D3D_FEATURE_LEVEL_11_0,
                &mut device,
            )
        }
        .is_err()
        {
            eprintln!("minimal buffer SRV: no D3D12 device; skipped");
            return;
        }
        let device = device.expect("device");
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: 460_800,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        };
        let mut resource: Option<ID3D12Resource> = None;
        if unsafe {
            device.CreateCommittedResource::<ID3D12Resource>(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &resource_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
        }
        .is_err()
        {
            eprintln!("minimal buffer SRV: resource creation failed; skipped");
            return;
        }
        let resource = resource.expect("resource");
        let heap_desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        let dheap = unsafe {
            device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&heap_desc)
                .expect("descriptor heap")
        };
        let handle = unsafe { dheap.GetCPUDescriptorHandleForHeapStart() };
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    FirstElement: 0,
                    NumElements: 0x1c200,
                    StructureByteStride: 4,
                    Flags: D3D12_BUFFER_SRV_FLAG_NONE,
                },
            },
        };
        unsafe { device.CreateShaderResourceView(&resource, Some(&srv), handle) };
        let reason = unsafe { device.GetDeviceRemovedReason() };
        assert!(
            reason.is_ok(),
            "device removed after the named-field buffer SRV: {reason:?}"
        );
    }

    /// Pins the full width matrix from `host_view_width`/`console_view_width`.
    /// Every shape is code-derived from the PC union; the observed subset is in
    /// `docs/plans/console-view-descriptors.md`.
    #[test]
    fn every_view_dimension_matches_the_documented_width() {
        let srv = [
            (1, 9),  // BUFFER
            (2, 7),  // TEXTURE1D
            (3, 9),  // TEXTURE1DARRAY
            (4, 8),  // TEXTURE2D
            (5, 10), // TEXTURE2DARRAY
            (6, 5),  // TEXTURE2DMS
            (7, 6),  // TEXTURE2DMSARRAY
            (8, 7),  // TEXTURE3D
            (9, 7),  // TEXTURECUBE
            (10, 9), // TEXTURECUBEARRAY
            (11, 5), // RAYTRACING_ACCELERATION_STRUCTURE
        ];
        for (dimension, width) in srv {
            assert_eq!(
                host_view_width("Device.CreateShaderResourceView", dimension),
                width,
                "SRV dimension {dimension}"
            );
            assert_eq!(
                console_view_width("Device.CreateShaderResourceView", dimension),
                width,
                "console SRV dimension {dimension}"
            );
        }
        for (dimension, width) in [
            (1, 4),
            (2, 3),
            (3, 5),
            (4, 4),
            (5, 6),
            (6, 3),
            (7, 4),
            (8, 5),
        ] {
            assert_eq!(
                host_view_width("Device.CreateRenderTargetView", dimension),
                width,
                "RTV dimension {dimension}"
            );
        }
        for (dimension, width) in [(1, 3), (2, 5), (3, 3), (4, 5), (5, 3), (6, 4)] {
            assert_eq!(
                host_view_width("Device.CreateDepthStencilView", dimension),
                width,
                "DSV dimension {dimension}"
            );
        }
        for (dimension, width) in [(1, 9), (2, 3), (3, 5), (4, 4), (5, 6), (8, 5)] {
            assert_eq!(
                host_view_width("Device.CreateUnorderedAccessView", dimension),
                width,
                "UAV dimension {dimension}"
            );
        }
    }

    /// The loader's eight host words sit exactly where the PC struct puts them.
    /// This is the byte-offset comparison for the minimal device test.
    #[cfg(windows)]
    #[test]
    fn the_loader_buffer_srv_words_match_the_host_struct_offsets() {
        use std::mem::offset_of;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_BUFFER_SRV, D3D12_SHADER_RESOURCE_VIEW_DESC,
        };
        assert_eq!(offset_of!(D3D12_SHADER_RESOURCE_VIEW_DESC, Format), 0);
        assert_eq!(
            offset_of!(D3D12_SHADER_RESOURCE_VIEW_DESC, ViewDimension),
            4
        );
        assert_eq!(
            offset_of!(D3D12_SHADER_RESOURCE_VIEW_DESC, Shader4ComponentMapping),
            8
        );
        assert_eq!(offset_of!(D3D12_SHADER_RESOURCE_VIEW_DESC, Anonymous), 16);
        assert_eq!(offset_of!(D3D12_BUFFER_SRV, FirstElement), 0);
        assert_eq!(offset_of!(D3D12_BUFFER_SRV, NumElements), 8);
        assert_eq!(offset_of!(D3D12_BUFFER_SRV, StructureByteStride), 12);
        assert_eq!(offset_of!(D3D12_BUFFER_SRV, Flags), 16);
        // The loader's words: 0 format, 1 dimension, 2 mapping, 3 padding,
        // 4/5 FirstElement, 6 NumElements, 7 StructureByteStride, 8 Flags.
        let loader = [0u32, 1, 0x1688, 0, 0, 0, 0x1c200, 4, 0];
        assert_eq!(loader[0], 0); // Format UNKNOWN at 0
        assert_eq!(loader[1], 1); // BUFFER at 4
        assert_eq!(loader[2], 0x1688); // mapping at 8
        assert_eq!(loader[3], 0); // padding at 12
        let first = u64::from(loader[4]) | (u64::from(loader[5]) << 32);
        assert_eq!(first, 0); // FirstElement at 16
        assert_eq!(loader[6], 0x1c200); // NumElements at 24
        assert_eq!(loader[7], 4); // StructureByteStride at 28
        assert_eq!(loader[8], 0); // Flags at 32
    }

    /// The loader's UAV words sit where the PC struct puts them: Format 0,
    /// ViewDimension 4, union at 8 (no component-mapping word), then
    /// FirstElement 8-15, NumElements 16, Stride 20, CounterOffset 24-31,
    /// Flags 32.
    #[cfg(windows)]
    #[test]
    fn the_loader_buffer_uav_words_match_the_host_struct_offsets() {
        use std::mem::offset_of;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_BUFFER_UAV, D3D12_UNORDERED_ACCESS_VIEW_DESC,
        };
        assert_eq!(offset_of!(D3D12_UNORDERED_ACCESS_VIEW_DESC, Format), 0);
        assert_eq!(
            offset_of!(D3D12_UNORDERED_ACCESS_VIEW_DESC, ViewDimension),
            4
        );
        assert_eq!(offset_of!(D3D12_UNORDERED_ACCESS_VIEW_DESC, Anonymous), 8);
        assert_eq!(offset_of!(D3D12_BUFFER_UAV, FirstElement), 0);
        assert_eq!(offset_of!(D3D12_BUFFER_UAV, NumElements), 8);
        assert_eq!(offset_of!(D3D12_BUFFER_UAV, StructureByteStride), 12);
        assert_eq!(offset_of!(D3D12_BUFFER_UAV, CounterOffsetInBytes), 16);
        assert_eq!(offset_of!(D3D12_BUFFER_UAV, Flags), 24);
        // Loader words: 0 format, 1 dimension, 2/3 FirstElement, 4
        // NumElements, 5 StructureByteStride, 6/7 CounterOffset, 8 Flags.
        let loader = [0u32, 1, 0, 0, 0x1c200, 4, 0, 0, 0];
        assert_eq!(loader[0], 0); // Format UNKNOWN at 0
        assert_eq!(loader[1], 1); // BUFFER at 4
        let first = u64::from(loader[2]) | (u64::from(loader[3]) << 32);
        assert_eq!(first, 0); // FirstElement at 8
        assert_eq!(loader[4], 0x1c200); // NumElements at 16
        assert_eq!(loader[5], 4); // StructureByteStride at 20
        let counter = u64::from(loader[6]) | (u64::from(loader[7]) << 32);
        assert_eq!(counter, 0); // CounterOffsetInBytes at 24
        assert_eq!(loader[8], 0); // Flags at 32
    }

    /// Device-gated: the real PC UAV struct with named fields accepts the
    /// buffer UAV the loader builds over the same 460,800-byte UAV buffer.
    #[cfg(windows)]
    #[test]
    fn a_minimal_host_buffer_uav_with_named_fields_is_accepted() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

        let mut device: Option<ID3D12Device> = None;
        if unsafe {
            D3D12CreateDevice(
                None::<&windows::core::IUnknown>,
                D3D_FEATURE_LEVEL_11_0,
                &mut device,
            )
        }
        .is_err()
        {
            eprintln!("minimal buffer UAV: no D3D12 device; skipped");
            return;
        }
        let device = device.expect("device");
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: 460_800,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        };
        let mut resource: Option<ID3D12Resource> = None;
        if unsafe {
            device.CreateCommittedResource::<ID3D12Resource>(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &resource_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
        }
        .is_err()
        {
            eprintln!("minimal buffer UAV: resource creation failed; skipped");
            return;
        }
        let resource = resource.expect("resource");
        let heap_desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        let dheap = unsafe {
            device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&heap_desc)
                .expect("descriptor heap")
        };
        let handle = unsafe { dheap.GetCPUDescriptorHandleForHeapStart() };
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    FirstElement: 0,
                    NumElements: 0x1c200,
                    StructureByteStride: 4,
                    CounterOffsetInBytes: 0,
                    Flags: D3D12_BUFFER_UAV_FLAG_NONE,
                },
            },
        };
        unsafe {
            device.CreateUnorderedAccessView(&resource, None, Some(&uav), handle);
        }
        let reason = unsafe { device.GetDeviceRemovedReason() };
        assert!(
            reason.is_ok(),
            "device removed after the named-field buffer UAV: {reason:?}"
        );
    }

    /// Run 196: a title-supplied pointer can be a flag or a stale value. Every
    /// title-pointer probe must refuse it by name instead of dereferencing it.
    #[test]
    fn a_hostile_title_pointer_is_refused_without_a_dereference() {
        for pointer in [1usize, 0xdead_beef, usize::MAX] {
            assert_eq!(
                descriptor_heap_parts(pointer as *mut c_void),
                None,
                "descriptor heap probe read {pointer:#x}"
            );
            assert_eq!(
                host_view_resource("HostilePointerTest", pointer as *mut ResourceObject),
                None,
                "resource probe read {pointer:#x}"
            );
        }
    }

    /// The shared guard names each refusal, so a probe logs a reason rather
    /// than reaching an unreadable address.
    #[test]
    fn title_pointer_refusals_are_named() {
        assert_eq!(title_pointer(0, 8), Err(TITLE_POINTER_NULL));
        assert_eq!(title_pointer(1, 8), Err(TITLE_POINTER_OUTSIDE_USER_RANGE));
        assert_eq!(
            title_pointer(0x0000_7000_0000_0000, 8),
            Err(TITLE_POINTER_UNREADABLE)
        );
        let words = [0usize; 8];
        assert_eq!(
            title_pointer(words.as_ptr() as usize, 64),
            Ok(words.as_ptr() as usize)
        );
    }

    /// The guard adds no behavior for a valid wrapper: a heaps wrapper and a
    /// resource wrapper are still recognized and still hand back their host
    /// object.
    #[test]
    fn readable_wrappers_are_still_recognized() {
        let host = 0x1234usize as *mut c_void;
        let mut heap = DescriptorHeapObject {
            vtable: heap_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            desc: DescriptorHeapDesc::default(),
            start: 0,
            host,
            device: std::ptr::null_mut(),
            host_count: 1,
            host_start: 0x1122,
            stride: 32,
        };
        assert_eq!(
            descriptor_heap_parts(std::ptr::from_mut(&mut heap).cast()),
            Some((host, 0x1122))
        );

        let mut resource = ResourceObject {
            vtable: resource_vtable().0.as_ptr(),
            bits: 0,
            refs: AtomicU32::new(1),
            desc: ResourceDesc::default(),
            host,
            device: std::ptr::null_mut(),
            title_address: 0,
            gpu_address: 0,
        };
        assert_eq!(
            host_view_resource("ReadableWrapperTest", std::ptr::from_mut(&mut resource)),
            Some(host)
        );
    }

    /// A UAV over the depth-53 stand-in (console 53 or host 40, depth flag) is
    /// skipped; a colour UAV is not.
    #[test]
    fn the_depth_stand_in_uav_is_skipped() {
        let depth = ResourceDesc {
            dimension: 3,
            format: 53,
            flags: 0x2,
            ..ResourceDesc::default()
        };
        assert!(is_depth_resource(&depth, 40));
        assert!(is_depth_resource(&depth, 0));
        let mut host_only = depth;
        host_only.format = 0;
        assert!(is_depth_resource(&host_only, 40));
        let colour = ResourceDesc {
            dimension: 3,
            format: 28,
            flags: 0x4,
            ..ResourceDesc::default()
        };
        assert!(!is_depth_resource(&colour, 28));
    }
}

#[cfg(test)]
mod device_removed_reason_tests {
    use super::*;

    const REMOVED: i32 = 0x887a_0005u32 as i32;

    #[repr(C)]
    struct FakeReasonHost {
        vtable: *const usize,
        storage: [usize; 96],
    }

    extern "system" fn host_healthy(_this: *mut c_void) -> i32 {
        S_OK
    }

    extern "system" fn host_removed(_this: *mut c_void) -> i32 {
        REMOVED
    }

    fn fake_host(reason: unsafe extern "system" fn(*mut c_void) -> i32) -> Box<FakeReasonHost> {
        let mut host = Box::new(FakeReasonHost {
            vtable: std::ptr::null(),
            storage: [0; 96],
        });
        host.storage[pc::device::GET_DEVICE_REMOVED_REASON] = reason as *const () as usize;
        host.vtable = host.storage.as_ptr();
        host
    }

    fn device_with(host: *mut c_void) -> DeviceObject {
        DeviceObject {
            vtable: std::ptr::null(),
            _reserved: 0,
            _null_constant_buffer: 0,
            out_of_line: [0; 16],
            host,
            refs: AtomicUsize::new(1),
        }
    }

    #[test]
    fn a_healthy_host_reason_is_forwarded() {
        let host = fake_host(host_healthy);
        let mut device = device_with(&*host as *const FakeReasonHost as *mut c_void);
        assert_eq!(
            get_device_removed_reason_with_probe(&mut device, false),
            S_OK
        );
    }

    #[test]
    fn a_removed_host_returns_the_host_reason() {
        let host = fake_host(host_removed);
        let mut device = device_with(&*host as *const FakeReasonHost as *mut c_void);
        assert_eq!(
            get_device_removed_reason_with_probe(&mut device, false),
            REMOVED
        );
    }

    #[test]
    fn the_probe_logging_does_not_change_the_answer() {
        for (reason, expected) in [
            (
                host_healthy as unsafe extern "system" fn(*mut c_void) -> i32,
                S_OK,
            ),
            (
                host_removed as unsafe extern "system" fn(*mut c_void) -> i32,
                REMOVED,
            ),
        ] {
            let host = fake_host(reason);
            let mut device = device_with(&*host as *const FakeReasonHost as *mut c_void);
            assert_eq!(
                get_device_removed_reason_with_probe(&mut device, false),
                expected
            );
            assert_eq!(
                get_device_removed_reason_with_probe(&mut device, true),
                expected
            );
        }
    }

    #[test]
    fn a_missing_host_device_keeps_the_default_failure() {
        let mut device = device_with(std::ptr::null_mut());
        assert_eq!(
            get_device_removed_reason_with_probe(&mut device, false),
            E_FAIL
        );
        assert_eq!(
            get_device_removed_reason_with_probe(&mut device, true),
            E_FAIL
        );
        assert_eq!(
            get_device_removed_reason(std::ptr::null_mut()),
            E_INVALIDARG
        );
    }
}
