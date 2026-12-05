//! `VirtualAlloc` is the one host allocator the title calls directly for its
//! CPU mirrors. The console's large-page allocation succeeds there; a host
//! process without SeLockMemoryPrivilege (or a size that is not a multiple of
//! the large-page size) refuses it. Retry without `MEM_LARGE_PAGES` and keep
//! the requested commit/reserve and protection.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use windows_sys::Win32::System::Memory::{
    GetLargePageMinimum, MEM_LARGE_PAGES, VirtualAlloc as HostVirtualAlloc,
};

/// The loader's replacement for `kernel32.dll!VirtualAlloc`.
///
/// A refused large-page request is retried with the same allocation type
/// minus `MEM_LARGE_PAGES`; the caller gets a normal-page pointer instead of
/// a null that would terminate the title's resource path.
///
/// # Safety
///
/// The arguments follow `VirtualAlloc`; the returned pointer is the host
/// allocation and must be released with `VirtualFree`.
pub unsafe extern "system" fn virtual_alloc(
    address: *mut c_void,
    size: usize,
    allocation_type: u32,
    protect: u32,
) -> *mut c_void {
    // SAFETY: the caller's arguments are the host VirtualAlloc contract.
    let pointer = unsafe { HostVirtualAlloc(address, size, allocation_type, protect) };
    if !pointer.is_null() || allocation_type & MEM_LARGE_PAGES == 0 {
        return pointer;
    }
    let fallback_type = allocation_type & !MEM_LARGE_PAGES;
    // SAFETY: no arguments; reports the system large-page size (0 when the
    // host does not support large pages).
    let alignment = unsafe { GetLargePageMinimum() };
    static FALLBACKS: AtomicU64 = AtomicU64::new(0);
    if FALLBACKS.fetch_add(1, Ordering::Relaxed) < 16 {
        eprintln!(
            "VIRTUALALLOC-LARGE-FALLBACK size={size} large_alignment={alignment:#x} allocation_type={allocation_type:#x} retry_type={fallback_type:#x} protect={protect:#x}"
        );
    }
    // SAFETY: the same caller arguments, minus the large-page requirement.
    unsafe { HostVirtualAlloc(address, size, fallback_type, protect) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_LARGE_PAGES, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualFree,
    };

    #[test]
    fn a_refused_large_page_request_retries_normal_pages() {
        // The run-143u mirror: 2,490,368 bytes is not a multiple of the 2 MiB
        // large-page size, so the host refuses MEM_LARGE_PAGES.
        let size = 2_490_368usize;
        let flags = MEM_COMMIT | MEM_RESERVE | MEM_LARGE_PAGES;
        // SAFETY: null address, a positive size, valid flags.
        let pointer = unsafe { virtual_alloc(std::ptr::null_mut(), size, flags, PAGE_READWRITE) };
        assert!(
            !pointer.is_null(),
            "the fallback must return a normal-page allocation"
        );
        // SAFETY: the pointer came from the host VirtualAlloc above.
        assert_ne!(unsafe { VirtualFree(pointer, 0, MEM_RELEASE) }, 0);
    }
}
