//! The write-heavy resource watch (ADR 0016).
//!
//! A GPU-local resource is keyed by the title VA, not backed by it. The title
//! still reads and writes that VA directly, so the first CPU touch of each page
//! is observed with a page guard: the handler records read or write, clears the
//! guard, and makes the page read-only after a read so a later write is caught
//! too. The counts are a lower bound in pages: one read page and one write page
//! per page for the life of the watch.
//!
//! Slice 1 only observes. Uploads and copy-backs are counters wired for slice 2;
//! they stay zero until `ExecuteCommandLists` exists and GPU work consumes the
//! data.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Duration;

use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE,
    VirtualProtect, VirtualQuery,
};

const PAGE: u64 = 4096;
const MAX_WATCHES: usize = 8;
const STATUS_GUARD_PAGE_VIOLATION: i32 = 0x8000_0001_u32 as i32;
const STATUS_SINGLE_STEP: i32 = 0x8000_0004_u32 as i32;
const STATUS_ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
const TRAP_FLAG: u32 = 0x100;

thread_local! {
    /// The page a kind-3 slot watch made writable for one instruction. It is
    /// re-armed read-only after the single-step. Single-step is per-thread, so
    /// this must be too.
    static SLOT_STEP: Cell<u64> = const { Cell::new(0) };
    /// The kind-3 target whose store just executed, so the single-step can read
    /// the value the writer produced.
    static SLOT_HIT: Cell<u64> = const { Cell::new(0) };
}

struct Watch {
    base: AtomicU64,
    len: AtomicU64,
    original: AtomicU32,
    kind: AtomicU8,
    stride: AtomicU64,
    /// For kind 3, the 8-byte slot whose writers are logged.
    target: AtomicU64,
    /// Candidate stores logged around the kind-3 slot. The watch keeps arming
    /// until this cap; it does not stop on the first store.
    target_writes: AtomicU64,
    max_write: AtomicU64,
    first_write: AtomicU64,
    first_rip: AtomicU64,
    active: AtomicBool,
    read_pages: AtomicU64,
    write_pages: AtomicU64,
    failures: AtomicU64,
}

impl Watch {
    const fn new() -> Self {
        Self {
            base: AtomicU64::new(0),
            len: AtomicU64::new(0),
            original: AtomicU32::new(0),
            kind: AtomicU8::new(0),
            stride: AtomicU64::new(0),
            target: AtomicU64::new(0),
            target_writes: AtomicU64::new(0),
            max_write: AtomicU64::new(0),
            first_write: AtomicU64::new(u64::MAX),
            first_rip: AtomicU64::new(0),
            active: AtomicBool::new(false),
            read_pages: AtomicU64::new(0),
            write_pages: AtomicU64::new(0),
            failures: AtomicU64::new(0),
        }
    }
}

static WATCHES: [Watch; MAX_WATCHES] = [const { Watch::new() }; MAX_WATCHES];
/// Slot watches (kind 3) get their own small pool: the loader fills the
/// resource pool, and an instrumentation slot must not be starved by it.
static SLOT_WATCHES: [Watch; 4] = [const { Watch::new() }; 4];
static SETUP: Mutex<()> = Mutex::new(());
static PENDING: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static INSTALL: Once = Once::new();
static REPORTER: Once = Once::new();

/// The descriptor heap's logical range on the title side. Only the part that
/// starts at the placement and belongs to its allocation is backed; an access
/// violation in the rest is the title crossing that boundary, not a resource.
static DESC_LOGICAL_BASE: AtomicU64 = AtomicU64::new(0);
static DESC_LOGICAL_END: AtomicU64 = AtomicU64::new(0);
static DESC_AV_LOGGED: AtomicBool = AtomicBool::new(false);
static GUARD_UNWATCHED: AtomicU64 = AtomicU64::new(0);
static SLOT_AV_SEEN: AtomicU64 = AtomicU64::new(0);

static UPLOADS: AtomicU64 = AtomicU64::new(0);
static UPLOAD_BYTES: AtomicU64 = AtomicU64::new(0);
static COPYBACKS: AtomicU64 = AtomicU64::new(0);
static COPYBACK_BYTES: AtomicU64 = AtomicU64::new(0);
static MAPS: AtomicU64 = AtomicU64::new(0);
static GPU_WRITES: AtomicU64 = AtomicU64::new(0);

fn query(address: u64) -> Option<MEMORY_BASIC_INFORMATION> {
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out structure and its size.
    let read = unsafe {
        VirtualQuery(
            address as *const c_void,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    (read != 0).then_some(info)
}

fn protect(address: u64, len: u64, protection: u32) -> bool {
    if len == 0 {
        return false;
    }
    // Guarding changes the page's VirtualQuery answer; invalidate the
    // committed-range cache around the change.
    crate::hle::region_cache::bump();
    let mut old = 0u32;
    // SAFETY: the caller passes a range inside the process's own address space.
    let changed = unsafe {
        VirtualProtect(address as *const c_void, len as usize, protection, &mut old) != 0
    };
    crate::hle::region_cache::bump();
    changed
}

/// Observe the first CPU touch of every page in `[address, address + len)` for
/// a resource. Returns false when no page could be guarded; the resource is
/// still real and the caller logs the unavailable watch.
pub fn watch(address: u64, len: u64) -> bool {
    watch_kind(address, len, 0, 0)
}

/// Watch a descriptor shadow: the same first-touch pages, but record the
/// highest byte written and print `DESC-INDEX-MAX` (kind 2). `logical_len` is
/// the heap size the title asked for; `len` is only the part the placement
/// actually owns. A write between the two is reported as `DESC-SHADOW-AV`.
pub fn watch_descriptors(address: u64, len: u64, stride: u64, logical_len: u64) -> bool {
    DESC_LOGICAL_BASE.store(address & !(PAGE - 1), Ordering::Release);
    DESC_LOGICAL_END.store(address.saturating_add(logical_len), Ordering::Release);
    watch_kind(address, len, 2, stride)
}

/// Observe a descriptor heap's tail (the slots past the host cap). It uses the
/// same guard machinery; the line reports `tail_read_pages` / `tail_write_pages`
/// separately from the resource watch.
pub fn watch_tail(address: u64, len: u64) -> bool {
    watch_kind(address, len, 1, 0)
}

/// Watch one 8-byte slot and log every store around it. The page is made
/// read-only, so only writes fault; each unrelated write is let through for one
/// instruction and the page is re-armed. Each candidate store logs the faulting
/// RIP, the old value and the registers, and the single-step logs the value the
/// store produced. The watch stops after 512 candidate stores.
pub fn watch_slot(address: u64) -> bool {
    watch_kind(address, 8, 3, 0)
}

fn watch_kind(address: u64, len: u64, kind: u8, stride: u64) -> bool {
    if address == 0 || len == 0 {
        return false;
    }
    install();
    let base = address & !(PAGE - 1);
    let end = address.saturating_add(len).saturating_add(PAGE - 1) & !(PAGE - 1);
    if end <= base {
        return false;
    }
    let _setup = SETUP.lock().unwrap_or_else(|error| error.into_inner());
    let pool: &[Watch] = if kind == 3 { &SLOT_WATCHES } else { &WATCHES };
    let Some(slot) = pool.iter().find(|slot| {
        !slot.active.load(Ordering::Acquire) && slot.base.load(Ordering::Acquire) == 0
    }) else {
        return false;
    };
    let Some(first) = query(base) else {
        eprintln!("RESOURCE-WATCH probe va={base:#x} VirtualQuery failed");
        return false;
    };
    eprintln!(
        "RESOURCE-WATCH probe va={base:#x} base={:#x} allocation={:#x} region={:#x} state={:#x} protect={:#x} type={:#x}",
        first.BaseAddress as usize,
        first.AllocationBase as usize,
        first.RegionSize,
        first.State,
        first.Protect,
        first.Type
    );
    let original = first.Protect & !PAGE_GUARD;
    slot.base.store(base, Ordering::Release);
    slot.len.store(end - base, Ordering::Release);
    slot.original.store(original, Ordering::Release);
    slot.kind.store(kind, Ordering::Release);
    slot.stride.store(stride, Ordering::Release);
    slot.target
        .store(if kind == 3 { address } else { 0 }, Ordering::Release);
    slot.target_writes.store(0, Ordering::Relaxed);
    slot.max_write.store(0, Ordering::Relaxed);
    slot.first_write.store(u64::MAX, Ordering::Relaxed);
    slot.first_rip.store(0, Ordering::Relaxed);
    slot.read_pages.store(0, Ordering::Relaxed);
    slot.write_pages.store(0, Ordering::Relaxed);
    slot.failures.store(0, Ordering::Relaxed);
    // Publish before guarding: a concurrent first touch is then handled,
    // not a crash, even if it lands while the range is being protected.
    slot.active.store(true, Ordering::Release);
    let guarded = if kind == 3 {
        read_only_range(base, end)
    } else {
        guard_range(base, end)
    };
    if guarded != end - base {
        eprintln!(
            "RESOURCE-WATCH deferred va={base:#x} guarded={guarded} requested={} (retry on the next mapping)",
            end - base
        );
        restore_range(base, end);
        slot.active.store(false, Ordering::Release);
        slot.base.store(0, Ordering::Release);
        slot.len.store(0, Ordering::Release);
        return false;
    }
    let target = slot.target.load(Ordering::Acquire);
    eprintln!(
        "RESOURCE-WATCH armed va={base:#x} requested={} guarded={guarded} bytes={} protect={original:#x} kind={kind} target={target:#x} rearm={}",
        end - base,
        end - base,
        kind == 3
    );
    ensure_reporter();
    true
}

/// Watch now if the pages are committed, otherwise retry when `XMemMap*` puts
/// a view over them. The title creates the placed resource before it maps the
/// physical pages, so the first attempt legitimately finds MEM_RESERVE.
pub fn watch_or_pend(address: u64, len: u64) -> bool {
    if watch(address, len) {
        return true;
    }
    let base = address & !(PAGE - 1);
    let mut pending = PENDING.lock().unwrap_or_else(|error| error.into_inner());
    if !pending.iter().any(|&(at, _)| at == base) {
        pending.push((base, len));
    }
    false
}

/// Retry up to `limit` pending ranges, newest order preserved, and report how
/// many became watchable. A title that commits a placeholder with an ordinary
/// `VirtualAlloc` never reaches `on_mapped`, so without this the range stays
/// pending for the life of the process. Bounded so a submit does not pay for
/// thousands of `VirtualQuery` calls at once.
pub fn retry_pending(limit: usize) -> (usize, usize) {
    let batch: Vec<(u64, u64)> = {
        let mut pending = PENDING.lock().unwrap_or_else(|error| error.into_inner());
        let take = pending.len().min(limit);
        pending.drain(..take).collect()
    };
    let mut resolved = 0usize;
    for (address, len) in batch.iter().copied() {
        if watch(address, len) {
            resolved += 1;
        } else {
            PENDING
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((address, len));
        }
    }
    (batch.len(), resolved)
}

/// Called after `MapViewOfFile3` replaced a placeholder. Retries only pending
/// watches that overlap the range now backed; retrying an unrelated range
/// would guard another allocation (the 174 MiB resource once sat inside the
/// descriptor heap's logical tail).
pub fn on_mapped(address: u64, len: u64) {
    let end = address.saturating_add(len);
    let retry: Vec<(u64, u64)> = {
        let mut pending = PENDING.lock().unwrap_or_else(|error| error.into_inner());
        let mut retry = Vec::new();
        pending.retain(|&(at, pending_len)| {
            let pending_end = at.saturating_add(pending_len);
            let overlaps = at < end && address < pending_end;
            if overlaps {
                retry.push((at, pending_len));
                false
            } else {
                true
            }
        });
        retry
    };
    static MAPPED_CALLS: AtomicU64 = AtomicU64::new(0);
    let call = MAPPED_CALLS.fetch_add(1, Ordering::Relaxed);
    if call < 8 {
        eprintln!(
            "RESOURCE-WATCH on_mapped address={address:#x} len={len} retry={}",
            retry.len()
        );
    }
    for (address, len) in retry {
        if !watch(address, len) {
            PENDING
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((address, len));
        }
    }
}

/// Make the whole range read-only so only writes fault. Used by the kind-3
/// slot watch, which needs the exact store, not the first read of the page.
fn read_only_range(base: u64, end: u64) -> u64 {
    let mut at = base;
    let mut total = 0u64;
    while at < end {
        let Some(info) = query(at) else {
            return 0;
        };
        let region_base = info.BaseAddress as u64;
        let region_end = region_base.saturating_add(info.RegionSize as u64);
        let from = at.max(region_base);
        let to = end.min(region_end);
        if to > from {
            if info.State != MEM_COMMIT || !protect(from, to - from, PAGE_READONLY) {
                return 0;
            }
            total += to - from;
        }
        if region_end <= at {
            break;
        }
        at = region_end;
    }
    total
}

fn guard_range(base: u64, end: u64) -> u64 {
    // First confirm the whole range is committed; guarding part of it would
    // leave a guard with no watch if the watch is then deferred.
    let mut at = base;
    let mut total = 0u64;
    while at < end {
        let Some(info) = query(at) else {
            eprintln!("RESOURCE-WATCH guard stop va={at:#x} VirtualQuery failed");
            return 0;
        };
        let region_base = info.BaseAddress as u64;
        let region_end = region_base.saturating_add(info.RegionSize as u64);
        let from = at.max(region_base);
        let to = end.min(region_end);
        if to > from {
            if info.State != MEM_COMMIT {
                eprintln!(
                    "RESOURCE-WATCH guard wait va={from:#x} len={:#x} state={:#x} protect={:#x} type={:#x}",
                    to - from,
                    info.State,
                    info.Protect,
                    info.Type
                );
                return 0;
            }
            total += to - from;
        }
        if region_end <= at {
            break;
        }
        at = region_end;
    }
    if total != end - base {
        eprintln!(
            "RESOURCE-WATCH guard wait partial={total} requested={}",
            end - base
        );
        return 0;
    }
    let mut at = base;
    let mut guarded = 0u64;
    while at < end {
        let Some(info) = query(at) else {
            break;
        };
        let region_base = info.BaseAddress as u64;
        let region_end = region_base.saturating_add(info.RegionSize as u64);
        let from = at.max(region_base);
        let to = end.min(region_end);
        if to > from {
            let protection = (info.Protect & !PAGE_GUARD) | PAGE_GUARD;
            if protect(from, to - from, protection) {
                guarded += to - from;
            } else {
                eprintln!(
                    "RESOURCE-WATCH guard failed va={from:#x} len={:#x} protect={protection:#x} error={:?}",
                    to - from,
                    std::io::Error::last_os_error().raw_os_error()
                );
                restore_range(base, from);
                return guarded;
            }
        }
        if region_end <= at {
            break;
        }
        at = region_end;
    }
    eprintln!(
        "RESOURCE-WATCH guard end va={base:#x} requested={} guarded={guarded}",
        end - base
    );
    guarded
}

fn restore_range(base: u64, end: u64) {
    let mut at = base;
    while at < end {
        let Some(info) = query(at) else {
            break;
        };
        let region_base = info.BaseAddress as u64;
        let region_end = region_base.saturating_add(info.RegionSize as u64);
        let from = at.max(region_base);
        let to = end.min(region_end);
        if to > from && info.State == MEM_COMMIT {
            protect(from, to - from, info.Protect & !PAGE_GUARD);
        }
        if region_end <= at {
            break;
        }
        at = region_end;
    }
}

/// Stop watching `address` and restore the pages. The title may have unmapped
/// them already; a failed restore is not an error.
pub fn unwatch(address: u64) {
    let base = address & !(PAGE - 1);
    let _setup = SETUP.lock().unwrap_or_else(|error| error.into_inner());
    PENDING
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|&(at, _)| at != base);
    for slot in &WATCHES {
        if !slot.active.load(Ordering::Acquire) || slot.base.load(Ordering::Acquire) != base {
            continue;
        }
        let len = slot.len.load(Ordering::Acquire);
        let original = slot.original.load(Ordering::Acquire);
        // Restore while the handler is still active, then stop.
        protect(base, len, original);
        slot.active.store(false, Ordering::Release);
        eprintln!(
            "RESOURCE-WATCH released va={base:#x} bytes={len} read_pages={} write_pages={} failures={}",
            slot.read_pages.load(Ordering::Relaxed),
            slot.write_pages.load(Ordering::Relaxed),
            slot.failures.load(Ordering::Relaxed)
        );
        slot.base.store(0, Ordering::Release);
        slot.len.store(0, Ordering::Release);
        return;
    }
}

/// Install the process-wide exception handler even when no resource watch is
/// requested: a lazily backed xmem page commits from it.
pub(crate) fn install_handler() {
    install();
}

fn install() {
    INSTALL.call_once(|| {
        // SAFETY: a process-wide handler; it returns search for every exception
        // it does not own.
        unsafe {
            AddVectoredExceptionHandler(1, Some(guard_handler));
        }
    });
}

fn ensure_reporter() {
    REPORTER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("resource-watch".to_string())
            .spawn(|| {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    if crate::hle::d3d12_xs::frame_count() == 0 {
                        log_line("interval=1s");
                    }
                }
            });
    });
}

unsafe extern "system" fn guard_handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    if info.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: checked non-null.
    let record = unsafe { (*info).ExceptionRecord };
    if record.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: the exception record is valid for the duration of the handler.
    let (code, write, at, rip) = unsafe {
        (
            (*record).ExceptionCode,
            (*record).ExceptionInformation[0] == 1,
            (*record).ExceptionInformation[1] as u64,
            (*record).ExceptionAddress as u64,
        )
    };
    // SAFETY: the context record is valid for the duration of the handler.
    let context = unsafe { (*info).ContextRecord };
    // A lazily reserved xmem page becomes readable on its first touch: the
    // handler commits it and resumes the instruction that faulted.
    if code == STATUS_ACCESS_VIOLATION && crate::hle::xmem::lazy_commit(at) {
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if code == STATUS_ACCESS_VIOLATION && write {
        // When any write AV is raised, show what a watched slot holds. A low
        // fault address is where a null destination shows up, so it is always
        // reported; the rest are capped.
        for slot in SLOT_WATCHES.iter().chain(WATCHES.iter()) {
            if !slot.active.load(Ordering::Acquire) || slot.kind.load(Ordering::Acquire) != 3 {
                continue;
            }
            let target = slot.target.load(Ordering::Acquire);
            if target == 0 {
                continue;
            }
            // SAFETY: the slot is on the committed title page.
            let value = unsafe { std::ptr::read_volatile(target as *const u64) };
            let seen = SLOT_AV_SEEN.fetch_add(1, Ordering::Relaxed);
            if seen < 8 || at < 0x10000 {
                eprintln!("SLOT-AV at={at:#x} rip={rip:#x} target={target:#x} value={value:#x}");
            }
        }
    }
    if code == STATUS_SINGLE_STEP {
        // A kind-3 watch made its page writable for one store and set the trap
        // flag. Re-arm read-only now, and read the value a target store left.
        let page = SLOT_STEP.with(|step| step.replace(0));
        let hit = SLOT_HIT.with(|value| value.replace(0));
        if page != 0 {
            if WATCHES.iter().any(|slot| {
                slot.active.load(Ordering::Acquire)
                    && slot.kind.load(Ordering::Acquire) == 3
                    && slot.base.load(Ordering::Acquire) == page
            }) {
                if hit != 0 {
                    // SAFETY: the watch armed this committed page.
                    let value = unsafe { std::ptr::read_volatile(hit as *const u64) };
                    eprintln!("SLOT-NOW target={hit:#x} value={value:#x}");
                }
                let _ = protect(page, PAGE, PAGE_READONLY);
            }
            if !context.is_null() {
                // SAFETY: the context the system passes.
                unsafe { (*context).EFlags &= !TRAP_FLAG };
            }
            return EXCEPTION_CONTINUE_EXECUTION;
        }
    }
    if code == STATUS_GUARD_PAGE_VIOLATION {
        for slot in &WATCHES {
            if !slot.active.load(Ordering::Acquire) {
                continue;
            }
            let base = slot.base.load(Ordering::Acquire);
            let len = slot.len.load(Ordering::Acquire);
            if at.wrapping_sub(base) >= len {
                continue;
            }
            let page = at & !(PAGE - 1);
            let protection = if write {
                slot.write_pages.fetch_add(1, Ordering::Relaxed);
                slot.max_write.fetch_max(at, Ordering::Relaxed);
                let _ = slot.first_write.compare_exchange(
                    u64::MAX,
                    at,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
                let _ =
                    slot.first_rip
                        .compare_exchange(0, rip, Ordering::Relaxed, Ordering::Relaxed);
                PAGE_READWRITE
            } else {
                slot.read_pages.fetch_add(1, Ordering::Relaxed);
                PAGE_READONLY
            };
            if protect(page, PAGE, protection) {
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            slot.failures.fetch_add(1, Ordering::Relaxed);
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // No watch covers the fault: every covered page returns above.
        {
            let seen = GUARD_UNWATCHED.fetch_add(1, Ordering::Relaxed);
            if seen < 16 {
                eprintln!(
                    "GUARD-UNWATCHED at={at:#x} rip={rip:#x} write={write} thread={:?}",
                    std::thread::current().id()
                );
            }
        }
    } else if code == STATUS_ACCESS_VIOLATION && write {
        // A kind-3 watch made its page read-only, so only writes fault. A write
        // to the watched slot is the event; any other write on the page is let
        // through for one instruction and the page is made read-only again.
        for slot in SLOT_WATCHES.iter().chain(WATCHES.iter()) {
            if !slot.active.load(Ordering::Acquire) || slot.kind.load(Ordering::Acquire) != 3 {
                continue;
            }
            let base = slot.base.load(Ordering::Acquire);
            let len = slot.len.load(Ordering::Acquire);
            if at.wrapping_sub(base) >= len {
                continue;
            }
            let page = at & !(PAGE - 1);
            // Only a page this watch made read-only is ours.
            let ours = query(page).is_some_and(|info| {
                info.State == MEM_COMMIT && (info.Protect & !PAGE_GUARD) & 0xFF == PAGE_READONLY
            });
            if !ours {
                continue;
            }
            let target = slot.target.load(Ordering::Acquire);
            let original = slot.original.load(Ordering::Acquire);
            if at >= target.saturating_sub(32) && at < target.saturating_add(8) {
                // The fault is before the store, so this is the old value.
                // SAFETY: the watch armed this committed page.
                let old = unsafe { std::ptr::read_volatile(target as *const u64) };
                let count = slot.target_writes.fetch_add(1, Ordering::Relaxed) + 1;
                let mut code = [0u8; 16];
                // SAFETY: rip is inside the mapped title image.
                unsafe {
                    std::ptr::copy_nonoverlapping(rip as *const u8, code.as_mut_ptr(), code.len());
                }
                let bytes: String = code.iter().map(|byte| format!("{byte:02x}")).collect();
                eprintln!(
                    "SLOT-WRITE #{count} target={target:#x} at={at:#x} rip={rip:#x} {} code={bytes} old={old:#x} tid={}",
                    crate::boot::describe(rip as usize),
                    // SAFETY: reads the current thread id.
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                );
                if !context.is_null() {
                    // SAFETY: the context the system passes.
                    unsafe {
                        let c = &*context;
                        eprintln!(
                            "SLOT-WRITE regs rax={:#x} rbx={:#x} rcx={:#x} rdx={:#x} rsi={:#x} rdi={:#x} r8={:#x} r9={:#x} r10={:#x} r11={:#x} rsp={:#x} rbp={:#x}",
                            c.Rax,
                            c.Rbx,
                            c.Rcx,
                            c.Rdx,
                            c.Rsi,
                            c.Rdi,
                            c.R8,
                            c.R9,
                            c.R10,
                            c.R11,
                            c.Rsp,
                            c.Rbp,
                        );
                    }
                }
                if count >= 512 {
                    slot.active.store(false, Ordering::Release);
                    let _ = protect(page, PAGE, original);
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
                // Let the store run, trap, and log the value it produced. The
                // watch stays armed for the next writer.
                if protect(page, PAGE, original) {
                    SLOT_STEP.with(|step| step.set(page));
                    SLOT_HIT.with(|hit| hit.set(target));
                    if !context.is_null() {
                        // SAFETY: the context the system passes.
                        unsafe {
                            (*context).EFlags |= TRAP_FLAG;
                        }
                    }
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
                slot.failures.fetch_add(1, Ordering::Relaxed);
                return EXCEPTION_CONTINUE_SEARCH;
            }
            // Unrelated write: allow it, single-step, and re-arm read-only.
            if protect(page, PAGE, original) {
                SLOT_STEP.with(|step| step.set(page));
                slot.write_pages.fetch_add(1, Ordering::Relaxed);
                if !context.is_null() {
                    // SAFETY: the context the system passes.
                    unsafe {
                        (*context).EFlags |= TRAP_FLAG;
                    }
                }
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            slot.failures.fetch_add(1, Ordering::Relaxed);
            return EXCEPTION_CONTINUE_SEARCH;
        }
        for slot in &WATCHES {
            if !slot.active.load(Ordering::Acquire) {
                continue;
            }
            let base = slot.base.load(Ordering::Acquire);
            let len = slot.len.load(Ordering::Acquire);
            if at.wrapping_sub(base) >= len {
                continue;
            }
            let page = at & !(PAGE - 1);
            // Only a page this watch made read-only is ours; anything else is a
            // real access violation and stays one.
            let ours = query(page).is_some_and(|info| {
                info.State == MEM_COMMIT && (info.Protect & !PAGE_GUARD) & 0xFF == PAGE_READONLY
            });
            if !ours {
                continue;
            }
            slot.write_pages.fetch_add(1, Ordering::Relaxed);
            if protect(page, PAGE, PAGE_READWRITE) {
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            slot.failures.fetch_add(1, Ordering::Relaxed);
            return EXCEPTION_CONTINUE_SEARCH;
        }
    }
    // A write in the heap's logical range but past the backed part is the
    // title crossing the placement boundary. The violation is real and stays
    // real; the line names the index so the slot model can be sized from it.
    if code == STATUS_ACCESS_VIOLATION && write {
        let logical_base = DESC_LOGICAL_BASE.load(Ordering::Acquire);
        let logical_end = DESC_LOGICAL_END.load(Ordering::Acquire);
        if logical_base != 0 && at >= logical_base && at < logical_end {
            let backed_end = WATCHES
                .iter()
                .filter(|slot| {
                    slot.active.load(Ordering::Acquire)
                        && slot.kind.load(Ordering::Acquire) == 2
                        && slot.base.load(Ordering::Acquire) == logical_base
                })
                .map(|slot| {
                    slot.base
                        .load(Ordering::Acquire)
                        .saturating_add(slot.len.load(Ordering::Acquire))
                })
                .max()
                .unwrap_or(logical_base);
            if at >= backed_end && !DESC_AV_LOGGED.swap(true, Ordering::Relaxed) {
                let stride = WATCHES
                    .iter()
                    .find(|slot| {
                        slot.active.load(Ordering::Acquire)
                            && slot.kind.load(Ordering::Acquire) == 2
                            && slot.base.load(Ordering::Acquire) == logical_base
                    })
                    .map(|slot| slot.stride.load(Ordering::Acquire))
                    .unwrap_or(32)
                    .max(1);
                eprintln!(
                    "DESC-SHADOW-AV address={at:#x} index={} base={logical_base:#x} backed_end={backed_end:#x} logical_end={logical_end:#x} rip={rip:#x}",
                    (at - logical_base) / stride
                );
            }
        }
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// Count a CPU `Map`/`Unmap` on a watched resource. Slice 1 only reports it;
/// a DEFAULT resource cannot be mapped, so a map is evidence for a CPU-writable
/// backing in slice 2.
pub fn note_map() {
    MAPS.fetch_add(1, Ordering::Relaxed);
}

/// Bytes moved to the GPU-local resource (slice 2).
pub fn note_upload(pages: u64, bytes: u64) {
    UPLOADS.fetch_add(pages, Ordering::Relaxed);
    UPLOAD_BYTES.fetch_add(bytes, Ordering::Relaxed);
}

/// Bytes copied back to the title because a CPU read was observed (slice 2).
pub fn note_copyback(bytes: u64) {
    COPYBACKS.fetch_add(1, Ordering::Relaxed);
    COPYBACK_BYTES.fetch_add(bytes, Ordering::Relaxed);
}

/// GPU writes observed in the command stream (slice 2).
pub fn note_gpu_writes(bytes: u64) {
    GPU_WRITES.fetch_add(bytes, Ordering::Relaxed);
}

/// Whether an active watch owns `address`'s page. A protection fault on such a
/// page belongs to the watch handler, not to the lazy xmem restore.
pub(crate) fn watches_page(address: u64) -> bool {
    let page = address & !(PAGE - 1);
    WATCHES.iter().chain(SLOT_WATCHES.iter()).any(|slot| {
        slot.active.load(Ordering::Acquire)
            && page.wrapping_sub(slot.base.load(Ordering::Acquire))
                < slot.len.load(Ordering::Acquire)
    })
}

/// The cumulative first-touch counts over every active watch.
pub fn counts() -> (u64, u64) {
    let mut reads = 0;
    let mut writes = 0;
    for slot in &WATCHES {
        if slot.active.load(Ordering::Acquire) {
            reads += slot.read_pages.load(Ordering::Relaxed);
            writes += slot.write_pages.load(Ordering::Relaxed);
        }
    }
    (reads, writes)
}

/// The descriptor-tail pages touched past the host cap.
pub fn tail_counts() -> (u64, u64) {
    let mut reads = 0;
    let mut writes = 0;
    for slot in &WATCHES {
        if slot.active.load(Ordering::Acquire) && slot.kind.load(Ordering::Acquire) == 1 {
            reads += slot.read_pages.load(Ordering::Relaxed);
            writes += slot.write_pages.load(Ordering::Relaxed);
        }
    }
    (reads, writes)
}

/// One line per frame (when the frame marker exists) and per second before it.
/// `uploads` and `copybacks` are real counters; slice 1 has no execution, so
/// they stay zero and the reason says why.
/// `RIPTIDE_DESC_SCAN=1` turns on the full descriptor-shadow scan in
/// [`log_line`]; anything else, or no setting, leaves it off.
fn descriptor_scan_requested(setting: Option<&str>) -> bool {
    setting.is_some_and(|value| value.trim() == "1")
}

pub fn log_line(context: &str) {
    let (reads, writes) = counts();
    let (tail_reads, tail_writes) = tail_counts();
    let watched = WATCHES
        .iter()
        .filter(|slot| slot.active.load(Ordering::Acquire))
        .count();
    let failures: u64 = WATCHES
        .iter()
        .filter(|slot| slot.active.load(Ordering::Acquire))
        .map(|slot| slot.failures.load(Ordering::Relaxed))
        .sum();
    let uploads = UPLOADS.load(Ordering::Relaxed);
    let upload_bytes = UPLOAD_BYTES.load(Ordering::Relaxed);
    let copybacks = COPYBACKS.load(Ordering::Relaxed);
    let copyback_bytes = COPYBACK_BYTES.load(Ordering::Relaxed);
    let maps = MAPS.load(Ordering::Relaxed);
    let gpu_writes = GPU_WRITES.load(Ordering::Relaxed);
    // The scan walks the whole backed descriptor shadow (10 MiB) and was run
    // from the every-60-frames stream log, costing ~400 ms per call on the
    // render thread. It is a diagnostic, so it runs only when asked for.
    static SCAN: OnceLock<bool> = OnceLock::new();
    let scan = *SCAN.get_or_init(|| {
        descriptor_scan_requested(std::env::var("RIPTIDE_DESC_SCAN").ok().as_deref())
    });
    for slot in &WATCHES {
        if scan && slot.active.load(Ordering::Acquire) && slot.kind.load(Ordering::Acquire) == 2 {
            let base = slot.base.load(Ordering::Acquire);
            let len = slot.len.load(Ordering::Acquire);
            let stride = slot.stride.load(Ordering::Acquire).max(1);
            let first_write = slot.first_write.load(Ordering::Relaxed);
            let first_rip = slot.first_rip.load(Ordering::Relaxed);
            let max = slot.max_write.load(Ordering::Relaxed);
            // The page guard reports the first touch of each page, not the
            // highest descriptor in it. Scan the whole backed shadow once per
            // report: descriptors are non-zero, empty slots are zero.
            let mut nonzero = 0u64;
            let mut first_index = None;
            let mut last_index = None;
            let mut first_samples: Vec<(u64, String)> = Vec::new();
            let mut last_offsets: Vec<u64> = Vec::new();
            let sample = |off: u64| -> String {
                let mut text = String::with_capacity(stride as usize * 2);
                for k in 0..stride {
                    // SAFETY: `off` is inside the committed shadow.
                    let byte = unsafe { ((base + off + k) as *const u8).read_volatile() };
                    text.push_str(&format!("{byte:02x}"));
                }
                text
            };
            let mut off = 0u64;
            while off + stride <= len {
                let mut any = false;
                let mut k = 0u64;
                while k < stride {
                    // SAFETY: as above; volatile so a concurrent title write is
                    // not optimized away.
                    let word = unsafe { ((base + off + k) as *const u64).read_volatile() };
                    if word != 0 {
                        any = true;
                        break;
                    }
                    k += 8;
                }
                if any {
                    let index = off / stride;
                    nonzero += 1;
                    first_index.get_or_insert(index);
                    last_index = Some(index);
                    if first_samples.len() < 2 {
                        first_samples.push((index, sample(off)));
                    }
                    // Keep offsets only; format the last two once the scan ends.
                    last_offsets.push(off);
                    if last_offsets.len() > 2 {
                        last_offsets.remove(0);
                    }
                }
                off += stride;
            }
            eprintln!(
                "DESC-INDEX-MAX index={} nonzero={nonzero} stride={stride} base={base:#x} backed_end={:#x} watched_bytes={len} first_write={first_write:#x} first_rip={first_rip:#x} max_address={max:#x}",
                last_index.unwrap_or(0),
                base.saturating_add(len)
            );
            let last_samples = last_offsets
                .into_iter()
                .map(|off| (off / stride, sample(off)));
            for (index, bytes) in first_samples.into_iter().chain(last_samples) {
                eprintln!("DESC-SAMPLE index={index} bytes={bytes}");
            }
        }
    }
    let reason = if copybacks > 0 {
        "cpu-read-observed"
    } else if reads > 0 {
        "read-observed-copyback-deferred-no-execution"
    } else {
        "no-read-observed"
    };
    eprintln!(
        "RESOURCE-WATCH {context} watched={watched} cpu_read_pages={reads} cpu_write_pages={writes} read_bytes={} write_bytes={} tail_read_pages={tail_reads} tail_write_pages={tail_writes} uploads={uploads} upload_bytes={upload_bytes} copybacks={copybacks} copyback_bytes={copyback_bytes} copyback_reason={reason} maps={maps} gpu_writes={gpu_writes} failures={failures} page=4096 first_touch=per-page",
        reads * PAGE,
        writes * PAGE
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_shadow_scan_is_off_unless_asked_for() {
        assert!(!descriptor_scan_requested(None));
        assert!(!descriptor_scan_requested(Some("0")));
        assert!(!descriptor_scan_requested(Some("")));
        assert!(descriptor_scan_requested(Some("1")));
    }
    use windows_sys::Win32::System::Memory::{
        MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

    fn page() -> (*mut c_void, *mut u8) {
        // Wine's is_inside_thread_stack (dlls/ntdll/unix/virtual.c) includes
        // StackBase. A guard at that address is consumed as stack growth
        // without calling the vectored handler. Use the second page, not the
        // allocation base, which can equal StackBase.
        // SAFETY: a fresh two-page private allocation.
        let base = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                (2 * PAGE) as usize,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        assert!(!base.is_null(), "VirtualAlloc failed");
        // SAFETY: the second page is within the allocation.
        let watched = unsafe { base.cast::<u8>().add(PAGE as usize) };
        let mut stack_low = 0;
        let mut stack_base = 0;
        // SAFETY: both output pointers refer to writable locals.
        unsafe { GetCurrentThreadStackLimits(&mut stack_low, &mut stack_base) };
        assert_ne!(
            watched as usize, stack_base,
            "watched page must not start at the test thread's StackBase"
        );
        (base, watched)
    }

    #[test]
    fn a_watched_page_counts_a_read_then_a_write() {
        let (base, first) = page();
        assert!(watch(first as u64, PAGE));
        // SAFETY: our own committed page; the guard is handled by the watch.
        // black_box keeps the read a separate instruction: in a release build
        // LLVM folds a volatile load, add and store into one x86
        // read-modify-write, which faults once, as a write, and no read is seen.
        let value = std::hint::black_box(unsafe { first.read_volatile() });
        // SAFETY: the write turns the page read-only first and is handled too.
        unsafe { first.write_volatile(value.wrapping_add(1)) };
        // The second write must not be counted twice.
        // SAFETY: the page is read-write again.
        unsafe { first.write_volatile(7) };
        let mut reads = 0;
        let mut writes = 0;
        for slot in &WATCHES {
            if slot.base.load(Ordering::Acquire) == first as u64 {
                reads = slot.read_pages.load(Ordering::Relaxed);
                writes = slot.write_pages.load(Ordering::Relaxed);
            }
        }
        assert_eq!(reads, 1, "one read page");
        assert_eq!(writes, 1, "one write page, counted once");
        unwatch(first as u64);
        // SAFETY: our allocation, released once.
        unsafe { VirtualFree(base, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_watched_page_counts_a_direct_write() {
        let (base, second) = page();
        assert!(watch(second as u64, PAGE));
        // SAFETY: our own committed page; the guard is handled by the watch.
        unsafe { second.write_volatile(1) };
        let mut writes = 0;
        for slot in &WATCHES {
            if slot.base.load(Ordering::Acquire) == second as u64 {
                writes = slot.write_pages.load(Ordering::Relaxed);
            }
        }
        assert_eq!(writes, 1, "one write page");
        unwatch(second as u64);
        // SAFETY: our allocation, released once.
        unsafe { VirtualFree(base, 0, MEM_RELEASE) };
    }
}
