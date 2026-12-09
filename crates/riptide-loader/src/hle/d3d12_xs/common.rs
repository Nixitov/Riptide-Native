use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION;

pub const S_OK: i32 = 0;
pub const S_FALSE: i32 = 1;
pub const E_FAIL: i32 = 0x8000_4005_u32 as i32;
pub const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
pub const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;

/// A Windows GUID with its natural alignment. The host D3D12 calls take
/// pointers to it, so it must not be a byte array.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Guid {
    pub(super) data1: u32,
    pub(super) data2: u16,
    pub(super) data3: u16,
    pub(super) data4: [u8; 8],
}

/// `ID3D12Device` and `ID3D12CommandQueue`. The title passes console IIDs; the
/// host is asked for its own interfaces and the console-shaped wrapper is what
/// the title receives.
pub(super) const IID_ID3D12_DEVICE: Guid = Guid {
    data1: 0x1898_19f1,
    data2: 0x1db6,
    data3: 0x4b57,
    data4: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
};
pub(super) const IID_ID3D12_COMMAND_QUEUE: Guid = Guid {
    data1: 0x0ec8_70a6,
    data2: 0x5d7e,
    data3: 0x4c22,
    data4: [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed],
};
pub(super) const IID_ID3D12_FENCE: Guid = Guid {
    data1: 0x0a75_3dcf,
    data2: 0xc4d8,
    data3: 0x4b91,
    data4: [0xad, 0xf6, 0xbe, 0x5a, 0x60, 0xd9, 0x5a, 0x76],
};
pub(super) const IID_ID3D12_COMMAND_ALLOCATOR: Guid = Guid {
    data1: 0x6102_dee4,
    data2: 0xaf59,
    data3: 0x4b09,
    data4: [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
};
pub(super) const IID_ID3D12_COMMAND_SIGNATURE: Guid = Guid {
    data1: 0xc36a_797c,
    data2: 0xec80,
    data3: 0x4f0a,
    data4: [0x89, 0x85, 0xa7, 0xb2, 0x47, 0x50, 0x82, 0xd1],
};
pub(super) const IID_ID3D12_GRAPHICS_COMMAND_LIST: Guid = Guid {
    data1: 0x5b16_0d0f,
    data2: 0xac1b,
    data3: 0x4185,
    data4: [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
};
pub(super) const IID_ID3D12_DESCRIPTOR_HEAP: Guid = Guid {
    data1: 0x8efb_471d,
    data2: 0x616c,
    data3: 0x4f49,
    data4: [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51],
};
pub(super) const IID_ID3D12_RESOURCE: Guid = Guid {
    data1: 0x6964_42be,
    data2: 0xa72e,
    data3: 0x4059,
    data4: [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
};
pub(super) const IID_ID3D12_ROOT_SIGNATURE: Guid = Guid {
    data1: 0xc54a_6b66,
    data2: 0x72df,
    data3: 0x4ee8,
    data4: [0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14],
};
pub(super) const IID_ID3D12_PIPELINE_STATE: Guid = Guid {
    data1: 0x765a_30f3,
    data2: 0xf624,
    data3: 0x4c6f,
    data4: [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
};
pub(super) const IID_ID3D12_QUERY_HEAP: Guid = Guid {
    data1: 0x0d96_58ae,
    data2: 0xed45,
    data3: 0x469e,
    data4: [0xa6, 0x1d, 0x97, 0x0e, 0xc5, 0x83, 0xca, 0xb4],
};
pub(super) const IID_ID3D12_HEAP: Guid = Guid {
    data1: 0x6b3b_2502,
    data2: 0x6e51,
    data3: 0x45b3,
    data4: [0x90, 0xee, 0x98, 0x84, 0x26, 0x5e, 0x8d, 0xf3],
};
pub(super) const IID_ID3D12_DEVICE3: Guid = Guid {
    data1: 0x81da_dc15,
    data2: 0x2bad,
    data3: 0x4392,
    data4: [0x93, 0xc5, 0x10, 0x13, 0x45, 0xc4, 0xaa, 0x98],
};
pub(super) const IID_ID3D12_DEVICE13: Guid = Guid {
    data1: 0x14ee_cffc,
    data2: 0x4df8,
    data3: 0x40f7,
    data4: [0xa1, 0x18, 0x5c, 0x81, 0x6f, 0x45, 0x69, 0x5e],
};
pub(super) const IID_IDXGI_DEVICE: Guid = Guid {
    data1: 0x54ec_77fa,
    data2: 0x1377,
    data3: 0x44e6,
    data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
};
pub(super) const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
pub(super) const IID_IDXGI_ADAPTER: Guid = Guid {
    data1: 0x2411_e7e1,
    data2: 0x12ac,
    data3: 0x4ccf,
    data4: [0xbd, 0x14, 0x97, 0x98, 0xe8, 0x53, 0x4d, 0xc0],
};
pub(super) const IID_IDXGI_OUTPUT: Guid = Guid {
    data1: 0xae02_eedb,
    data2: 0xc735,
    data3: 0x4690,
    data4: [0x8d, 0x52, 0x5a, 0x8d, 0xc2, 0x02, 0x13, 0xaa],
};
pub(super) const IID_IDXGI_FACTORY1: Guid = Guid {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};
pub(super) const E_POINTER: i32 = 0x8000_4003_u32 as i32;

pub(super) const IID_ID3D12_DEVICE10: Guid = Guid {
    data1: 0x517f_8718,
    data2: 0xaa66,
    data3: 0x49f9,
    data4: [0xb0, 0x2b, 0xa7, 0xab, 0x89, 0xc0, 0x60, 0x31],
};

pub(super) const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;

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
        pub const SET_GRAPHICS_ROOT_CBV: usize = 38;
        pub const SET_GRAPHICS_ROOT_SRV: usize = 40;
        pub const SET_GRAPHICS_ROOT_UAV: usize = 42;
        /// `ID3D12GraphicsCommandList` slots 43/44/46; the console list keeps
        /// them at 47/48/50 (the reference's `list.rs` table), so the handler
        /// names the host slot explicitly.
        pub const IA_SET_INDEX_BUFFER: usize = 43;
        pub const IA_SET_VERTEX_BUFFERS: usize = 44;
        pub const OM_SET_RENDER_TARGETS: usize = 46;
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

pub(super) type HostRelease = unsafe extern "system" fn(*mut c_void) -> u32;

pub(super) unsafe fn host_vtable(object: *mut c_void, slot: usize) -> usize {
    // SAFETY: a live COM object; its first word is the table.
    let vtable = unsafe { *(object as *mut *const usize) };
    // SAFETY: every D3D12 interface has at least this slot.
    unsafe { *vtable.add(slot) }
}

pub(super) unsafe fn host_method<F>(object: *mut c_void, slot: usize) -> F {
    let address = unsafe { host_vtable(object, slot) };
    // SAFETY: the caller names the interface method (slot) and its signature.
    unsafe { std::mem::transmute_copy(&address) }
}

static LEAKED_HOST_OBJECTS: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

pub(super) unsafe fn host_release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    // A released resource's pointer can be reused by a new resource; its cached
    // GetDesc width must not answer for the new one.
    super::invalidate_resource_width(object);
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

pub(super) fn host_d3d12_create_device() -> Option<HostD3D12CreateDevice> {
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

pub(super) fn iid_text(iid: &[u8; 16]) -> String {
    let data1 = u32::from_le_bytes([iid[0], iid[1], iid[2], iid[3]]);
    let data2 = u16::from_le_bytes([iid[4], iid[5]]);
    let data3 = u16::from_le_bytes([iid[6], iid[7]]);
    format!(
        "{data1:08x}-{data2:04x}-{data3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        iid[8], iid[9], iid[10], iid[11], iid[12], iid[13], iid[14], iid[15]
    )
}

pub(super) fn iid_bytes(iid: &Guid) -> [u8; 16] {
    // SAFETY: Guid is a C-layout 16-byte value with no padding.
    unsafe { *std::ptr::from_ref(iid).cast::<[u8; 16]>() }
}

pub(super) type HostQueueSignal = unsafe extern "system" fn(*mut c_void, *mut c_void, u64) -> i32;
pub(super) type HostQueueWait = unsafe extern "system" fn(*mut c_void, *mut c_void, u64) -> i32;

pub(super) type HostCreateFence =
    unsafe extern "system" fn(*mut c_void, u64, u32, *const Guid, *mut *mut c_void) -> i32;
pub(super) type HostGetCompletedValue = unsafe extern "system" fn(*mut c_void) -> u64;
pub(super) type HostSetEventOnCompletion =
    unsafe extern "system" fn(*mut c_void, u64, *mut c_void) -> i32;
pub(super) type HostFenceSignal = unsafe extern "system" fn(*mut c_void, u64) -> i32;

pub(super) type HostDeviceRemovedReason = unsafe extern "system" fn(*mut c_void) -> i32;

/// Where a view creation's CPU handle belongs. A placed heap has a console
/// shadow start and a distinct host start; an unplaced heap has the same value
/// for both. The registry lets a view call translate the title's handle to the
/// host heap and copy the real descriptor back to the shadow.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HeapRecord {
    pub(super) start: u64,
    pub(super) host_start: u64,
    /// The host descriptor heap COM pointer, and its host-side type/flags/size.
    pub(super) host_heap: usize,
    pub(super) kind: u32,
    pub(super) flags: u32,
    pub(super) host_count: u32,
    /// Slots the title's CPU shadow actually owns. A placed heap is usually
    /// smaller than the logical console heap; a handle past this is
    /// `DESC-SHADOW-BOUNDS`, not another allocation.
    pub(super) shadow_count: u32,
    /// Slots in the console's logical heap (the placement.size range).
    pub(super) logical_count: u32,
    pub(super) stride: u32,
}

pub(super) fn describe_caller() -> String {
    crate::boot::describe(crate::thunks::caller())
}

pub(super) fn query_mbi(address: u64) -> Option<(usize, usize, usize, u32, u32)> {
    if let Some(hit) = crate::hle::region_cache::lookup(address, 0) {
        return Some((
            hit.base as usize,
            hit.base as usize,
            usize::try_from(hit.end.saturating_sub(hit.base)).unwrap_or(usize::MAX),
            hit.state,
            hit.protect,
        ));
    }
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out structure and its size.
    let read = unsafe {
        crate::hle::cpu_profile::timed_virtual_query(
            address as *const c_void,
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if read == 0 {
        return None;
    }
    crate::hle::region_cache::remember(
        mbi.AllocationBase as u64,
        mbi.BaseAddress as u64,
        mbi.RegionSize as u64,
        mbi.State,
        mbi.Protect,
    );
    (read != 0).then_some((
        mbi.BaseAddress as usize,
        mbi.AllocationBase as usize,
        mbi.RegionSize,
        mbi.State,
        mbi.Protect,
    ))
}

/// The user address limit: a title-supplied pointer above it cannot be one of
/// our objects or a committed title page.
const USER_LIMIT: usize = 0x0000_8000_0000_0000;

pub(super) const TITLE_POINTER_NULL: &str = "title pointer is null";
pub(super) const TITLE_POINTER_OUTSIDE_USER_RANGE: &str = "title pointer is outside the user range";
pub(super) const TITLE_POINTER_UNREADABLE: &str = "title pointer is not a readable committed range";
const TITLE_SPAN_OVERFLOW: &str = "title array size overflows";

/// Check a title-supplied pointer before a probe reads it (run 196: a probe can
/// be hostile or stale). `Ok` carries the address; `Err` names why the pointer
/// was refused, so the caller returns without a dereference.
pub(super) fn title_pointer(address: usize, len: usize) -> Result<usize, &'static str> {
    if address == 0 {
        return Err(TITLE_POINTER_NULL);
    }
    if !(0x1_0000..USER_LIMIT).contains(&address) {
        return Err(TITLE_POINTER_OUTSIDE_USER_RANGE);
    }
    if !super::desc_readable(address, len) {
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
