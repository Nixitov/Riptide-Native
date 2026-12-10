//! Which API frees the physical pages of a pagefile-backed section view?
//!
//! Console pages are `MEM_MAPPED` views of sections, where `VirtualFree(MEM_DECOMMIT)`
//! is invalid. This probe measures `DiscardVirtualMemory`, `VirtualAlloc(MEM_RESET)`
//! and `OfferVirtualMemory` on a scratch section (never on game memory): it dirties
//! 512 MiB, records free physical RAM, applies each API and records it again.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEM_RESET, MapViewOfFile, PAGE_NOACCESS,
    PAGE_READWRITE, UnmapViewOfFile, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const SIZE: usize = 512 * 1024 * 1024;

type DiscardVirtualMemoryFn = unsafe extern "system" fn(*mut c_void, usize) -> u32;
type OfferVirtualMemoryFn = unsafe extern "system" fn(*mut c_void, usize, i32) -> u32;

fn avail() -> u64 {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut status) };
    status.ullAvailPhys
}

fn proc_address(name: &str) -> *const c_void {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    let module = std::ffi::CString::new("kernel32.dll").unwrap();
    let name = std::ffi::CString::new(name).unwrap();
    unsafe {
        let handle = GetModuleHandleA(module.as_ptr() as *const u8);
        if handle.is_null() {
            return std::ptr::null();
        }
        GetProcAddress(handle, name.as_ptr() as *const u8)
            .map_or(std::ptr::null(), |f| f as *const c_void)
    }
}

fn main() {
    let avail0 = avail();
    let mapping = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            (SIZE >> 32) as u32,
            SIZE as u32,
            std::ptr::null(),
        )
    };
    if mapping.is_null() || mapping == INVALID_HANDLE_VALUE {
        println!(
            "SLICE-SECTION create-mapping failed err={}",
            std::io::Error::last_os_error()
        );
        return;
    }
    let mapped = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, SIZE) };
    if mapped.Value.is_null() {
        println!(
            "SLICE-SECTION map-view failed err={}",
            std::io::Error::last_os_error()
        );
        return;
    }
    let view = mapped.Value as *mut u8;
    // Dirty every page so the physical pages are real.
    unsafe { std::ptr::write_bytes(view, 0xA5, SIZE) };
    let avail1 = avail();

    let discard: Option<DiscardVirtualMemoryFn> =
        unsafe { std::mem::transmute_copy(&proc_address("DiscardVirtualMemory")) };
    let offer: Option<OfferVirtualMemoryFn> =
        unsafe { std::mem::transmute_copy(&proc_address("OfferVirtualMemory")) };

    let mut discard_result = "absent".to_string();
    if let Some(call) = discard {
        let rc = unsafe { call(view as *mut c_void, SIZE) };
        let avail2 = avail();
        discard_result = format!("rc={rc} avail_delta={}", avail2 as i64 - avail1 as i64);
    }

    let reset = unsafe { VirtualAlloc(view as *const c_void, SIZE, MEM_RESET, PAGE_READWRITE) };
    let avail3 = avail();
    let reset_result = format!(
        "ok={} avail_delta={}",
        !reset.is_null(),
        avail3 as i64 - avail1 as i64
    );

    let mut offer_result = "absent".to_string();
    if let Some(call) = offer {
        // VMOFFER_PRIORITY_LOW = 1
        let rc = unsafe { call(view as *mut c_void, SIZE, 1) };
        let avail4 = avail();
        offer_result = format!("rc={rc} avail_delta={}", avail4 as i64 - avail1 as i64);
    }

    let mut protect = 0u32;
    let noaccess =
        unsafe { VirtualProtect(view as *const c_void, SIZE, PAGE_NOACCESS, &mut protect) };
    let protect_result = format!("ok={} old={protect:#x}", noaccess != 0);

    println!(
        "SLICE-SECTION size={SIZE} avail_baseline={avail0} avail_dirty={avail1} | discard {discard_result} | mem_reset {reset_result} | offer {offer_result} | noaccess {protect_result}"
    );

    unsafe {
        let mut old = 0;
        VirtualProtect(view as *const c_void, SIZE, PAGE_READWRITE, &mut old);
        UnmapViewOfFile(mapped);
        CloseHandle(mapping);
    }
}
