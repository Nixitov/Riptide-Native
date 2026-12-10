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
    DiscardVirtualMemory, PAGE_NOACCESS, PAGE_READWRITE, VirtualProtect,
};

/// Highest lock rank: the tracked-range table is only ever taken by the vector
/// handler, and the handler never blocks on a submit-path lock. The rank is
/// documentation only: this table's mutex is not routed through the checker.
#[allow(dead_code)]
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
    /// True once a GPU write to the host resource has been observed since the
    /// range was tracked; only then may a fault be rebuilt from the GPU.
    written: bool,
}

pub(crate) static FIRST_TOUCH_CPU: AtomicU64 = AtomicU64::new(0);
pub(crate) static FIRST_TOUCH_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static FIRST_TOUCH_TITLE: AtomicU64 = AtomicU64::new(0);
pub(crate) static FIRST_TOUCH_OTHER: AtomicU64 = AtomicU64::new(0);

/// Bytes currently tracked (discarded and not yet touched back).
pub(crate) fn tracked_bytes() -> u64 {
    table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ranges
        .values()
        .map(|t| (t.end - t.start) as u64)
        .sum()
}

/// The armed range containing `address`, as `(start, len)`, plus the nearest
/// armed start for the diagnostic log.
pub(crate) fn armed_range(address: usize) -> (Option<(usize, usize)>, Option<usize>) {
    let table = table().lock().unwrap_or_else(|e| e.into_inner());
    let key = table.ranges.range(..=address).next_back().map(|(k, _)| *k);
    let containing = key
        .and_then(|k| table.ranges.get(&k))
        .filter(|t| address < t.end)
        .map(|t| (t.start, t.end - t.start));
    (containing, key)
}

/// The module holding `address`, and its offset inside it.
fn module_of(address: usize) -> (String, usize) {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    };
    if ok == 0 || module.is_null() {
        return ("?".to_string(), address);
    }
    let mut buffer = [0u16; 260];
    let len =
        unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&buffer[..len.min(buffer.len())]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or("?").to_string();
    (name, address - module as usize)
}

/// Register a range to release once the title commits its pages. Called at
/// host-resource creation, when the pages are still `Reserved`.
pub(crate) fn note_pending(start: usize, end: usize, host: usize) {
    if !enabled() || start >= end {
        return;
    }
    let start = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending
        .insert(start, Pending { end, host });
}

/// The title committed `[start, end)`: discard the part that belongs to a
/// pending eligible resource and track it.
pub(crate) fn on_pages_mapped(start: usize, end: usize) {
    if !enabled() || start >= end {
        return;
    }
    let overlaps: Vec<(usize, usize, usize)> = {
        let table = table().lock().unwrap_or_else(|e| e.into_inner());
        table
            .pending
            .range(..end)
            .filter(|(_, p)| p.end > start)
            .map(|(s, p)| (*s, p.end, p.host))
            .collect()
    };
    for (pstart, pend, host) in overlaps {
        let lo = pstart.max(start);
        let hi = pend.min(end);
        if lo < hi {
            track(lo, hi, host, PAGE_READWRITE);
        }
    }
}

type Fill = unsafe fn(host: usize, destination: *mut u8, len: usize) -> bool;

/// A host resource whose pages are not committed yet. When the title maps
/// them, `on_pages_mapped` discards the newly committed interior.
struct Pending {
    end: usize,
    host: usize,
}

struct Table {
    ranges: BTreeMap<usize, Tracked>,
    pending: BTreeMap<usize, Pending>,
    fill: Option<Fill>,
}

fn table() -> &'static Mutex<Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    TABLE.get_or_init(|| {
        Mutex::new(Table {
            ranges: BTreeMap::new(),
            pending: BTreeMap::new(),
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
#[cfg(test)]
pub(crate) fn set_fill_provider(fill: Fill) {
    table().lock().unwrap_or_else(|e| e.into_inner()).fill = Some(fill);
}

/// Release the CPU copy of `[start, end)` and make it fault on touch.
/// `host` is the D3D12 resource that holds the bytes; `protect` is the title's
/// original page protection to restore on fault or untrack.
pub(crate) fn track(start: usize, end: usize, host: usize, protect: u32) -> bool {
    if !enabled() || start >= end {
        return false;
    }
    install_handler();
    let start = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    // Arm only: the title still CPU-initialises its render targets after
    // mapping, so the pages stay live until the GPU takes them over
    // (`mark_gpu_written`).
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
            written: false,
        },
    );
    true
}

/// Discard and guard the committed parts of `[start, end)`, split at every
/// VirtualQuery region (the title maps its pool as many separate views).
fn discard_subranges(start: usize, end: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

    let mut tracked_any = false;
    let mut cursor = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    while cursor < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let queried = unsafe {
            VirtualQuery(
                cursor as *const _,
                &mut mbi,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            log_refusal("VirtualQuery", 0, cursor);
            break;
        }
        let base = mbi.BaseAddress as usize;
        let region_end = base.saturating_add(mbi.RegionSize);
        let sub_start = cursor.max(base) & !0xfff;
        let sub_end = end.min(region_end) & !0xfff;
        cursor = region_end;
        if mbi.State != 0x1000 || sub_start >= sub_end {
            continue;
        }
        let len = sub_end - sub_start;
        let discarded = unsafe { DiscardVirtualMemory(sub_start as *mut _, len) } == 0;
        let discard_error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        let mut old = 0u32;
        let protected =
            unsafe { VirtualProtect(sub_start as *const _, len, PAGE_NOACCESS, &mut old) } != 0;
        if !discarded || !protected {
            let error = if !discarded {
                discard_error
            } else {
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            };
            log_refusal(
                if !discarded { "Discard" } else { "Protect" },
                error,
                sub_start,
            );
            continue;
        }
        DECOMMITS.fetch_add(1, Ordering::Relaxed);
        DECOMMIT_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        tracked_any = true;
    }
    tracked_any
}

/// Log the first refusals with their error code and the allocation bases across
/// the range, so a boundary fault is named rather than guessed.
fn log_refusal(api: &'static str, code: i32, address: usize) {
    static LOGGED: AtomicU64 = AtomicU64::new(0);
    let n = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
    if n > 8 {
        return;
    }
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut bases = String::new();
    let mut cursor = address;
    for _ in 0..4 {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let queried = unsafe {
            VirtualQuery(
                cursor as *const _,
                &mut mbi,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            break;
        }
        bases.push_str(&format!(
            "{:#x}/{} ",
            mbi.BaseAddress as usize, mbi.RegionSize
        ));
        let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if next <= cursor {
            break;
        }
        cursor = next;
    }
    eprintln!("GPU-ONLY refused n={n} api={api} error={code} va={address:#x} regions=[{bases}]");
}

/// Restore `[start, end)` and forget it, e.g. when the resource goes away.
pub(crate) fn untrack(start: usize, end: usize) {
    let start = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    let removed: Vec<Tracked> = {
        let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<usize> = guard
            .ranges
            .range(start..end.max(start + 1))
            .map(|(k, _)| *k)
            .collect();
        keys.into_iter()
            .filter_map(|k| guard.ranges.remove(&k))
            .collect()
    };
    for tracked in removed {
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

/// `RIPTIDE_GPU_ONLY_DRYRUN=0` turns the guarded dry run off (the default is
/// on): promotion only removes access, never the data, so a wrong promotion
/// costs a fault and a counter, not a corrupted frame.
pub(crate) fn dryrun() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RIPTIDE_GPU_ONLY_DRYRUN").is_none_or(|v| v != "0"))
}

pub(crate) static TOUCH_READ: AtomicU64 = AtomicU64::new(0);
pub(crate) static TOUCH_WRITE: AtomicU64 = AtomicU64::new(0);
pub(crate) static TOUCH_READ_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static TOUCH_WRITE_BYTES: AtomicU64 = AtomicU64::new(0);

/// Remove access to the committed parts of `[start, end)` without discarding.
fn guard_subranges(start: usize, end: usize) {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut cursor = start & !0xfff;
    let end = (end + 0xfff) & !0xfff;
    while cursor < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let queried = unsafe {
            VirtualQuery(
                cursor as *const _,
                &mut mbi,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            break;
        }
        let base = mbi.BaseAddress as usize;
        let region_end = base.saturating_add(mbi.RegionSize);
        let sub_start = cursor.max(base) & !0xfff;
        let sub_end = end.min(region_end) & !0xfff;
        cursor = region_end;
        if mbi.State == 0x1000 && sub_start < sub_end {
            let mut old = 0u32;
            unsafe {
                VirtualProtect(
                    sub_start as *const _,
                    sub_end - sub_start,
                    PAGE_NOACCESS,
                    &mut old,
                )
            };
        }
    }
}

/// Mark the range holding `address` as GPU-written, so a later CPU fault is
/// rebuilt from the readback rather than handed back empty.
pub(crate) fn mark_gpu_written(address: usize) {
    let range = {
        let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let key = guard.ranges.range(..=address).next_back().map(|(k, _)| *k);
        match key {
            Some(k) => guard.ranges.get_mut(&k).and_then(|tracked| {
                if address >= tracked.end || tracked.written {
                    return None;
                }
                tracked.written = true;
                Some((tracked.start, tracked.end))
            }),
            None => None,
        }
    };
    if let Some((start, end)) = range {
        if dryrun() {
            guard_subranges(start, end);
        } else {
            discard_subranges(start, end);
        }
        REDISCARDS.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) static REDISCARDS: AtomicU64 = AtomicU64::new(0);

fn install_handler() {
    // A test process is shared with tests that deliberately fault and abort:
    // a process-wide first-chance handler there turns an unrelated fault into a
    // fast-fail. The tests drive `handle_fault_for_test` instead.
    if cfg!(test) {
        return;
    }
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
    let address = unsafe { (*record).ExceptionInformation[1] };
    let tracked = {
        let guard = table().lock().unwrap_or_else(|e| e.into_inner());
        let key = guard.ranges.range(..=address).next_back().map(|(k, _)| *k);
        match key {
            Some(k) => guard
                .ranges
                .get(&k)
                .map(|t| (t.start, t.end, t.host, t.protect)),
            None => None,
        }
    };
    let Some((start, end, host, protect)) = tracked else {
        return EXCEPTION_CONTINUE_SEARCH;
    };
    let started = std::time::Instant::now();
    let len = end - start;
    let rw = unsafe { (*record).ExceptionInformation[0] };
    let rip = unsafe {
        (*info)
            .ContextRecord
            .as_ref()
            .map_or(0, |context| context.Rip as usize)
    };
    let written = table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ranges
        .get(&start)
        .is_some_and(|t| t.written);
    if written && dryrun() {
        // Dry run: no data was removed, so give the page back and record who
        // wanted it. A read here is what would need a readback provider.
        let mut old = 0u32;
        unsafe { VirtualProtect(start as *const _, len, protect, &mut old) };
        untrack(start, end);
        if rw == 1 {
            TOUCH_WRITE.fetch_add(1, Ordering::Relaxed);
            TOUCH_WRITE_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        } else {
            TOUCH_READ.fetch_add(1, Ordering::Relaxed);
            TOUCH_READ_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        }
        let (module, offset) = module_of(rip);
        static LOGGED: AtomicU64 = AtomicU64::new(0);
        let n = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 16 {
            eprintln!(
                "GPU-ONLY dryrun-touch n={n} rw={} rip={rip:#x} {module}+{offset:#x} va={start:#x} bytes={len}",
                if rw == 1 { "write" } else { "read" }
            );
        }
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if !written {
        // The CPU (or our own upload) is the producer: this is the title's
        // first touch, so hand the pages back instead of reading the GPU.
        let mut old = 0u32;
        unsafe { VirtualProtect(start as *const _, len, protect, &mut old) };
        untrack(start, end);
        FIRST_TOUCH_CPU.fetch_add(1, Ordering::Relaxed);
        FIRST_TOUCH_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        let rw = unsafe { (*record).ExceptionInformation[0] };
        let rip = unsafe {
            (*info)
                .ContextRecord
                .as_ref()
                .map_or(0, |context| context.Rip as usize)
        };
        let (module, offset) = module_of(rip);
        if module.contains("game_scarlett") || module.contains("riptide-image") {
            FIRST_TOUCH_TITLE.fetch_add(1, Ordering::Relaxed);
        } else {
            FIRST_TOUCH_OTHER.fetch_add(1, Ordering::Relaxed);
        }
        static LOGGED: AtomicU64 = AtomicU64::new(0);
        let n = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 12 {
            let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
            eprintln!(
                "GPU-ONLY first-touch n={n} tid={tid} rw={} rip={rip:#x} {module}+{offset:#x} va={start:#x} bytes={len}",
                if rw == 1 { "write" } else { "read" }
            );
        }
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    let mut old = 0u32;
    unsafe { VirtualProtect(start as *const _, len, PAGE_READWRITE, &mut old) };
    let fill = table().lock().unwrap_or_else(|e| e.into_inner()).fill;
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
#[cfg(test)]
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
    let written = table()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ranges
        .get(&start)
        .is_some_and(|t| t.written);
    if !written {
        let mut old = 0u32;
        unsafe { VirtualProtect(start as *const _, len, protect, &mut old) };
        untrack(start, end);
        FIRST_TOUCH_CPU.fetch_add(1, Ordering::Relaxed);
        return true;
    }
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

/// View handle -> title VA, recorded when a view is created.
static VIEW_VAS: OnceLock<Mutex<std::collections::HashMap<u64, usize>>> = OnceLock::new();
/// Per list, the title VAs its write binds name since the last submit.
static WRITERS: OnceLock<Mutex<std::collections::HashMap<usize, Vec<u64>>>> = OnceLock::new();

/// The writer set's lock rank: above the list/heap locks taken while a bind is
/// recorded, below the GPU-only range table (250).
#[allow(dead_code)]
/// Documented rank for the writer set.
pub(crate) const WRITER_RANK: u8 = 240;

fn view_vas() -> &'static Mutex<std::collections::HashMap<u64, usize>> {
    VIEW_VAS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn writers() -> &'static Mutex<std::collections::HashMap<usize, Vec<u64>>> {
    WRITERS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Remember which title resource a view handle names, at view creation.
pub(crate) fn note_view(handle: u64, address: usize) {
    if handle == 0 || address == 0 {
        return;
    }
    view_vas()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(handle, address);
}

/// The title VA a view handle names, if it was created for one.
pub(crate) fn view_title_va(handle: u64) -> Option<u64> {
    view_vas()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&handle)
        .map(|address| *address as u64)
}

/// Record that `list` bound a write view naming `title_va`.
pub(crate) fn note_writer(list: usize, title_va: u64) {
    if list == 0 || title_va == 0 {
        return;
    }
    let mut writers = writers().lock().unwrap_or_else(|e| e.into_inner());
    let entry = writers.entry(list).or_default();
    if !entry.contains(&title_va) {
        entry.push(title_va);
    }
}

/// At submit: promote every armed range the list wrote, then clear.
pub(crate) fn promote_writers(list: usize) -> usize {
    let written = writers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&list)
        .unwrap_or_default();
    let mut promoted = 0;
    WRITERS_SEEN.fetch_add(written.len() as u64, Ordering::Relaxed);
    for address in written {
        if armed_contains(address as usize) {
            WRITERS_MATCHED.fetch_add(1, Ordering::Relaxed);
            mark_gpu_written(address as usize);
            promoted += 1;
        }
    }
    promoted
}

/// Title VAs submitted lists wrote, and how many fell in an armed range.
pub(crate) static WRITERS_SEEN: AtomicU64 = AtomicU64::new(0);
pub(crate) static WRITERS_MATCHED: AtomicU64 = AtomicU64::new(0);

/// The census line: promotions and what touched promoted ranges afterwards.
pub(crate) fn census_line(frame: u64) -> String {
    let load = |c: &AtomicU64| c.load(Ordering::Relaxed);
    format!(
        "GPU-ONLY-CENSUS frame={frame} writers_seen={} writers_matched={} promoted={} touch_read={} touch_read_bytes={} touch_write={} touch_write_bytes={} dryrun={}",
        load(&WRITERS_SEEN),
        load(&WRITERS_MATCHED),
        load(&REDISCARDS),
        load(&TOUCH_READ),
        load(&TOUCH_READ_BYTES),
        load(&TOUCH_WRITE),
        load(&TOUCH_WRITE_BYTES),
        dryrun(),
    )
}

/// Reset: forget what the list wrote without promoting it.
pub(crate) fn clear_writers(list: usize) {
    writers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&list);
}

/// Whether an armed range contains `address`.
pub(crate) fn armed_contains(address: usize) -> bool {
    let table = table().lock().unwrap_or_else(|e| e.into_inner());
    let key = table.ranges.range(..=address).next_back().map(|(k, _)| *k);
    key.and_then(|k| table.ranges.get(&k))
        .is_some_and(|t| address < t.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, VirtualAlloc};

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
        assert!(track(
            page as usize,
            page as usize + PAGE,
            0,
            PAGE_READWRITE
        ));
        mark_gpu_written(page as usize);
        assert!(handle_fault_for_test(page as usize));
        let bytes = unsafe { std::slice::from_raw_parts(page, 16) };
        assert!(
            bytes.iter().all(|&b| b == 0x5A),
            "rebuilt from the mock readback"
        );
        // Protection restored: the page is writable again.
        unsafe { std::ptr::write_bytes(page, 0x22, PAGE) };
        assert!(
            !handle_fault_for_test(page as usize),
            "untracked after the fill"
        );
    }

    #[test]
    fn releasing_a_tracked_range_restores_its_protection() {
        let page = scratch();
        assert!(track(
            page as usize,
            page as usize + PAGE,
            0,
            PAGE_READWRITE
        ));
        untrack(page as usize, page as usize + PAGE);
        // Writable again, and no longer tracked.
        unsafe { std::ptr::write_bytes(page, 0x33, PAGE) };
        assert!(!handle_fault_for_test(page as usize));
    }

    #[test]
    fn a_writer_is_promoted_once_and_cleared_on_reset() {
        let page = scratch();
        let list = 0x1234_5000usize;
        assert!(track(
            page as usize,
            page as usize + PAGE,
            0,
            PAGE_READWRITE
        ));
        note_writer(list, page as usize as u64);
        assert_eq!(promote_writers(list), 1, "armed range promoted once");
        assert_eq!(promote_writers(list), 0, "cleared after the submit");

        let other = 0x1234_6000usize;
        note_writer(other, page as usize as u64);
        clear_writers(other);
        assert_eq!(promote_writers(other), 0, "Reset clears without promoting");
    }

    #[test]
    fn an_untracked_address_is_not_ours() {
        assert!(!handle_fault_for_test(0x1000));
    }

    #[test]
    fn a_pending_range_is_tracked_when_its_pages_are_mapped() {
        let page = scratch();
        note_pending(page as usize, page as usize + PAGE, 0);
        on_pages_mapped(page as usize, page as usize + PAGE);
        let before = FIRST_TOUCH_CPU.load(Ordering::Relaxed);
        assert!(
            handle_fault_for_test(page as usize),
            "tracked after the map"
        );
        assert!(
            FIRST_TOUCH_CPU.load(Ordering::Relaxed) > before,
            "a never-written range is a first touch"
        );
        unsafe { std::ptr::write_bytes(page, 0x44, PAGE) };
    }

    #[test]
    fn a_first_touch_is_not_rebuilt_from_the_gpu() {
        unsafe fn fill(_host: usize, destination: *mut u8, len: usize) -> bool {
            unsafe { std::ptr::write_bytes(destination, 0x5A, len) };
            true
        }
        let page = scratch();
        set_fill_provider(fill);
        note_pending(page as usize, page as usize + PAGE, 0);
        on_pages_mapped(page as usize, page as usize + PAGE);
        assert!(handle_fault_for_test(page as usize));
        let bytes = unsafe { std::slice::from_raw_parts(page, 8) };
        assert!(
            bytes.iter().all(|&b| b != 0x5A),
            "the CPU is the producer; no GPU readback on a first touch"
        );
    }
}
