//! GPU-only pages: release the CPU copy of a page while the GPU keeps its
//! resource, and rebuild the page from a readback on the first CPU touch.
//!
//! The title's console pages are `MEM_MAPPED` views of sections where
//! `VirtualFree(MEM_DECOMMIT)` is invalid. `DiscardVirtualMemory` succeeds on
//! them, returns the physical pages to the system (measured: 512 MiB dirtied,
//! +513 MB available), and the next touch raises `STATUS_ACCESS_VIOLATION`
//! rather than returning zeros (`examples/section_discard_probe.rs`).
//!
//! Lock rank: [`RANK`] is the highest rank in `lock_order`, taken by the
//! vector handler only. The handler never waits on a GPU submit lock: a fill
//! provider must use its own queue/fence and must not be called with any
//! submit-path lock held. Until a provider is registered the handler zero-fills
//! and says so once.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::Memory::{
    DiscardVirtualMemory, VirtualProtect, PAGE_NOACCESS, PAGE_READWRITE,
};

/// Highest lock rank: the tracked-range table is only ever taken by the vector
/// handler, and the handler never blocks on a submit-path lock.
pub(crate) const RANK: u8 = 250;

pub(crate) static DECOMMITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static DECOMMIT_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static FAULTBACKS: AtomicU64 = AtomicU64::new(0);
pub(crate) static FAULTBACK_MS: AtomicU64 = AtomicU64::new(0);

/// A page range whose CPU copy is gone; `host` names the D3D12 resource that
/// still holds the bytes.
struct Tracked {
    start: usize,
    end: usize,
    protect: u32,
    host: usize,
}

type Fill = unsafe fn(host: usize, destination: *mut u8, len: usize) -> bool;

struct Table {
    ranges: BTreeMap<usize, Tracked>,
    fill: Option<Fill>,
}

fn table() -> &'static Mutex<Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    TABLE.get_or_init(|| {
        Mutex::new(Table {
            ranges: BTreeMap::new(),
            fill: None,
        })
    })
}

/// `RIPTIDE_GPU_ONLY_DECOMMIT=0` disables the slice.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RIPTIDE_GPU_ONLY_DECOMMIT").is_none_or(|v| v != "0"))
}

/// Register the readback provider (once). The provider runs on the faulting
/// thread with no submit lock held and must fill `destination[..len]` from
/// `host` or return false.
pub(crate) fn set_fill_provider(fill: Fill) {
    table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .fill = Some(fill);
}

/// Release the CPU copy of `[start, end)` and make it fault on touch.
/// `host` is the D3D12 resource that holds the bytes; `protect` is the title's
/// original page protection to restore on fault or untrack.
pub(crate) fn track(start: usize, end: usize, host: usize, protect: u32) -> bool {
    if !enabled() || start >= end {
        return false;
    }
    let start = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    let len = end - start;
    install_handler();
    // Track first: the discard below makes the range fault, and the handler
    // must find it or the title dies on the first touch.
    {
        let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
        if guard.ranges.contains_key(&start) {
            return false;
        }
        guard.ranges.insert(
            start,
            Tracked {
                start,
                end,
                protect,
                host,
            },
        );
    }
    let discarded = unsafe { DiscardVirtualMemory(start as *mut _, len) } == 0;
    let mut old = 0u32;
    let protected = unsafe { VirtualProtect(start as *const _, len, PAGE_NOACCESS, &mut old) } != 0;
    if !discarded || !protected {
        untrack(start, end);
        return false;
    }
    DECOMMITS.fetch_add(1, Ordering::Relaxed);
    DECOMMIT_BYTES.fetch_add(len as u64, Ordering::Relaxed);
    true
}

/// Restore `[start, end)` and forget it, e.g. when the resource goes away.
pub(crate) fn untrack(start: usize, end: usize) {
    let start = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    let found = {
        let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let key = guard.ranges.range(..start).next_back().map(|(k, _)| *k);
        match key {
            Some(k) if guard.ranges.get(&k).is_some_and(|t| t.end == end) => guard.ranges.remove(&k),
            _ => guard.ranges.remove(&start),
        }
    };
    if let Some(tracked) = found {
        let mut old = 0u32;
        unsafe {
            VirtualProtect(
                tracked.start as *const _,
                tracked.end - tracked.start,
                tracked.protect,
                &mut old,
            )
        };
    }
}

fn install_handler() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| unsafe {
        AddVectoredExceptionHandler(1, Some(handler));
    });
}

unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    if info.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let record = unsafe { (*info).ExceptionRecord };
    if record.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if unsafe { (*record).ExceptionCode } != EXCEPTION_ACCESS_VIOLATION {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let count = unsafe { (*record).NumberParameters };
    if count < 2 || unsafe { (*record).ExceptionInformation[1] } == 0 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let address = unsafe { (*record).ExceptionInformation[1] } as usize;
    let tracked = {
        let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let key = guard
            .ranges
            .range(..=address)
            .next_back()
            .map(|(k, _)| *k);
        match key {
            Some(k) => guard.ranges.get(&k).map(|t| (t.start, t.end, t.host, t.protect)),
            None => None,
        }
    };
    let Some((start, end, host, protect)) = tracked else {
        return EXCEPTION_CONTINUE_SEARCH;
    };
    let started = std::time::Instant::now();
    let len = end - start;
    let mut old = 0u32;
    unsafe { VirtualProtect(start as *const _, len, PAGE_READWRITE, &mut old) };
    let fill = table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .fill;
    let filled = match fill {
        // SAFETY: the range is RW and tracked; the provider writes only it.
        Some(fill) => unsafe { fill(host, start as *mut u8, len) },
        None => false,
    };
    if !filled {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            eprintln!(
                "GPU-ONLY faultback without a readback: zero-filling va={start:#x} bytes={len} (no provider registered)"
            );
        }
        // SAFETY: the range is RW; zero-filling it is the documented fallback.
        unsafe { std::ptr::write_bytes(start as *mut u8, 0, len) };
    }
    let mut old = 0u32;
    unsafe { VirtualProtect(start as *const _, len, protect, &mut old) };
    untrack(start, end);
    FAULTBACKS.fetch_add(1, Ordering::Relaxed);
    FAULTBACK_MS.fetch_add(started.elapsed().as_millis() as u64, Ordering::Relaxed);
    EXCEPTION_CONTINUE_EXECUTION
}

/// Handle one fault at `address` without Windows, for the tests: returns true
/// when the range was tracked and rebuilt.
pub(crate) fn handle_fault_for_test(address: usize) -> bool {
    let tracked = {
        let guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let key = guard.ranges.range(..=address).next_back().map(|(k, _)| *k);
        match key {
            Some(k) => guard
                .ranges
                .get(&k)
                .filter(|t| address < t.end)
                .map(|t| (t.start, t.end, t.host, t.protect)),
            None => None,
        }
    };
    let Some((start, end, host, protect)) = tracked else {
        return false;
    };
    let len = end - start;
    let mut old = 0u32;
    unsafe { VirtualProtect(start as *const _, len, PAGE_READWRITE, &mut old) };
    let fill = table().lock().unwrap_or_else(|e| e.into_inner()).fill;
    let filled = match fill {
        Some(fill) => unsafe { fill(host, start as *mut u8, len) },
        None => false,
    };
    if !filled {
        unsafe { std::ptr::write_bytes(start as *mut u8, 0, len) };
    }
    unsafe { VirtualProtect(start as *const _, len, protect, &mut old) };
    untrack(start, end);
    FAULTBACKS.fetch_add(1, Ordering::Relaxed);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{VirtualAlloc, MEM_COMMIT, MEM_RESERVE};

    const PAGE: usize = 4096;

    fn scratch() -> *mut u8 {
        let p = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                PAGE,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        assert!(!p.is_null());
        p as *mut u8
    }

    #[test]
    fn a_tracked_range_is_rebuilt_from_the_readback_and_untracked() {
        unsafe fn fill(_host: usize, destination: *mut u8, len: usize) -> bool {
            // The mock readback: a recognisable pattern, not zeros.
            unsafe { std::ptr::write_bytes(destination, 0x5A, len) };
            true
        }
        let page = scratch();
        unsafe { std::ptr::write_bytes(page, 0x11, PAGE) };
        set_fill_provider(fill);
        assert!(track(page as usize, page as usize + PAGE, 0, PAGE_READWRITE));
        assert!(handle_fault_for_test(page as usize));
        let bytes = unsafe { std::slice::from_raw_parts(page, 16) };
        assert!(bytes.iter().all(|&b| b == 0x5A), "rebuilt from the mock readback");
        // Protection restored: the page is writable again.
        unsafe { std::ptr::write_bytes(page, 0x22, PAGE) };
        assert!(!handle_fault_for_test(page as usize), "untracked after the fill");
    }

    #[test]
    fn releasing_a_tracked_range_restores_its_protection() {
        let page = scratch();
        assert!(track(page as usize, page as usize + PAGE, 0, PAGE_READWRITE));
        untrack(page as usize, page as usize + PAGE);
        // Writable again, and no longer tracked.
        unsafe { std::ptr::write_bytes(page, 0x33, PAGE) };
        assert!(!handle_fault_for_test(page as usize));
    }

    #[test]
    fn an_untracked_address_is_not_ours() {
        assert!(!handle_fault_for_test(0x1000));
    }
}
