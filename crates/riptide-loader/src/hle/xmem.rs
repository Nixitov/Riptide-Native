//! `xmem.dll`: the console memory ABI over host memory.
//!
//! This is the first HLE export layer. The address space is `riptide_mem`'s
//! `AddressSpace` (ADR 0002): reservations, commits, physical-page allocation,
//! page-number encoding, mappings and refcounts live there. Windows provides the
//! bytes: a placeholder for a 64 KiB reservation, a pagefile-backed section per
//! physical-page allocation, and `MapViewOfFile3` to put section pages over the
//! title's placeholders.
//!
//! The translator's `xmem.rs` is the behavioural reference. Deliberately not
//! ported yet: the 3 GiB page cache and the write-watch shortcuts. Those are
//! performance and observation machinery, not the ABI; N2 owns the policy that
//! replaces them. `RIPTIDE_LAZY_XMEM=1` (or `anon`) makes plain console
//! commits lazy; `=all` also makes mapped physical pages lazy.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use riptide_mem::{AddressSpace, MAX_ADDRESS, MemoryBudget, MemoryUsage, PAGE_SIZE, PageNumber};

use super::d3d12_xs::title_span;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, GetProcessHeap, HEAP_ZERO_MEMORY, HeapAlloc, HeapFree,
    MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_FREE, MEM_MAPPED,
    MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
    MEM_RESERVE_PLACEHOLDER, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3,
    PAGE_NOACCESS, PAGE_READWRITE, SEC_RESERVE, UnmapViewOfFile2, VirtualAlloc, VirtualAlloc2,
    VirtualFree, VirtualProtect, VirtualQuery, VirtualQueryEx,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

#[cfg(test)]
use windows_sys::Win32::System::Memory::{MEM_PRIVATE, PAGE_EXECUTE_READ, PAGE_READONLY};

use super::{HleExport, HleModule};

const PAGES_2M: u32 = 0x2000_0000;
const PAGES_64K_BIT: u32 = 0x40_0000;
const PAGES_64K: u32 = PAGES_2M | PAGES_64K_BIT;
const HOST_PROTECTION: u32 = 0x1ff;
const GRAPHICS: u64 = 3;
const ADDRESS_32BIT: u64 = 4;
const MEM_WRITE_WATCH: u32 = 0x20_0000;
const PAGE: usize = PAGE_SIZE as usize;
#[cfg(test)]
const FRAMES: usize = PAGE >> 12;

static MAIN_BASE: AtomicUsize = AtomicUsize::new(0);
/// The host base of the title's 0x283 40-bit pool (`0x89700000` bytes). The
/// pool cursor dispatcher uses it; it is the allocation's own base, not a
/// literal address.
static POOL_283_BASE: AtomicUsize = AtomicUsize::new(0);
static SPACE: OnceLock<Mutex<AddressSpace>> = OnceLock::new();
static PHYSICAL: OnceLock<Mutex<Physical>> = OnceLock::new();
/// Serializes physical allocate/free so the model accounting and the backing
/// map change as one step to a concurrent allocation of the same frame.
static PHYSICAL_OPS: Mutex<()> = Mutex::new(());
/// Base -> size of every reservation this layer made, so `XMemFree*` can
/// release the model without asking Windows first.
/// A reservation this layer made, with the fact `VirtualQuery` does not report:
/// whether the host range is a placeholder (`MEM_RESERVE_PLACEHOLDER`).
#[derive(Clone, Copy, Debug)]
struct Reservation {
    size: usize,
    placeholder: bool,
}

static RESERVATIONS: OnceLock<Mutex<HashMap<usize, Reservation>>> = OnceLock::new();

struct Section {
    handle: HANDLE,
}

// SAFETY: a section handle is a process-wide handle; use from any thread is fine.
unsafe impl Send for Section {}
// SAFETY: as above; Section has no interior mutability.
unsafe impl Sync for Section {}

impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateFileMappingW` and is dropped once.
        unsafe { CloseHandle(self.handle) };
    }
}

struct Physical {
    /// Emitted page number (frame) -> the section page that backs it.
    pages: HashMap<usize, (Arc<Section>, usize)>,
}

fn physical() -> std::sync::MutexGuard<'static, Physical> {
    PHYSICAL
        .get_or_init(|| {
            Mutex::new(Physical {
                pages: HashMap::new(),
            })
        })
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn physical_ops() -> MutexGuard<'static, ()> {
    PHYSICAL_OPS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn budget_from(profile: Option<&str>) -> MemoryBudget {
    match profile.map(str::to_ascii_lowercase).as_deref() {
        Some("low-memory" | "low_memory") => MemoryBudget::low_memory(),
        Some("default") | None => MemoryBudget::default_profile(),
        Some(other) => {
            eprintln!("MEM-PROFILE unknown={other} using Default");
            MemoryBudget::default_profile()
        }
    }
}

fn log_profile(usage: MemoryUsage) {
    eprintln!(
        "MEM-PROFILE profile={} physical_pages_cap={} physical_pages_in_use={} alias_pages_cap={} staging_bytes_cap={} shader_directory_entries_cap={}",
        usage.profile.name(),
        usage.physical_pages.cap,
        usage.physical_pages.in_use,
        usage.alias_pages.cap,
        usage.staging_bytes.cap,
        usage.shader_directory_entries.cap,
    );
}

fn space() -> std::sync::MutexGuard<'static, AddressSpace> {
    SPACE
        .get_or_init(|| {
            let budget = budget_from(std::env::var("RIPTIDE_XMEM_PROFILE").ok().as_deref());
            let space = AddressSpace::with_budget(budget);
            log_profile(space.usage());
            Mutex::new(space)
        })
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn page_bytes(pages: u64) -> usize {
    usize::try_from(pages.saturating_mul(PAGE as u64)).unwrap_or(usize::MAX)
}

fn working_set(usage: MemoryUsage) -> WorkingSet {
    let limit = page_bytes(usage.physical_pages.cap);
    let used = page_bytes(usage.physical_pages.in_use);
    WorkingSet {
        title_limit: limit.min((10usize << 30) + (3usize << 29)),
        title_used: used,
        gpu_optimal_limit: limit.min(10usize << 30),
        gpu_optimal_used: used,
        physical_pages: u32::try_from(usage.physical_pages.in_use).unwrap_or(u32::MAX),
        ..WorkingSet::default()
    }
}

/// The state of the page containing `address`, for the resource policy. The
/// page table is the source of truth; callers only read it.
pub fn query_page(address: u64) -> riptide_mem::PageState {
    space().query(address)
}

/// Bytes of title pages that carry a backing (committed or mapped to physical
/// memory), for the memory profile.
pub(crate) fn backed_bytes() -> u64 {
    space().backed_bytes()
}

/// The backing and byte offset of the page containing `address`, when the page
/// is committed or mapped; `None` for a free or reserved page.
pub fn query_backing(address: u64) -> Option<(riptide_mem::Backing, u64)> {
    // Hold one guard for both lookups: the Mapped arm used to call `space()`
    // again while the match scrutinee's guard was still alive, which
    // self-deadlocked a non-reentrant mutex on every mapped GPU VA.
    let space = space();
    match space.query(address) {
        riptide_mem::PageState::Committed { backing, offset } => Some((backing, offset)),
        riptide_mem::PageState::Mapped { physical } => space.physical_backing(physical),
        riptide_mem::PageState::Free | riptide_mem::PageState::Reserved => None,
    }
}

/// Copy `out.len()` bytes of title memory at `address` from the page table's
/// backing. This reaches model-only pages that are not host-mapped at the
/// console VA, which a direct pointer read cannot. Returns false when the range
/// is not fully committed/mapped.
pub fn read(address: u64, out: &mut [u8]) -> bool {
    space().read(address, out).is_ok()
}

/// Write `bytes` into title memory through the page table's backing. The
/// console `Map` shadow writes back here; a plain pointer store cannot reach a
/// model-only page.
pub fn write(address: u64, bytes: &[u8]) -> bool {
    space().write(address, bytes).is_ok()
}

/// Test-only: commit a model shadow page over `address` and fill it with
/// `bytes`, without any host mapping. Used to prove the IA source falls back to
/// the page table when the title VA is not host-readable.
#[cfg(test)]
pub(crate) fn test_commit_shadow(address: u64, bytes: &[u8]) {
    let page = riptide_mem::PAGE_SIZE;
    let start = address & !(page - 1);
    let end = address
        .saturating_add(bytes.len() as u64)
        .next_multiple_of(page);
    let mut space = space();
    // A parallel test may already own the same page; the shadow bytes are all
    // the test needs, so an existing reservation/commit is fine.
    let _ = space.reserve(start..end);
    let _ = space.commit(start..end);
    space.write(address, bytes).expect("test shadow write");
}

/// The state of the page containing `address` (read-only, for diagnostics).
pub(crate) fn page_state(address: u64) -> riptide_mem::PageState {
    query_page(address)
}

/// Every virtual page base whose backing is `(backing, offset)`; a mapped
/// physical page shared by several VAs returns all of them. Read-only.
pub(crate) fn backing_alias_pages(backing: usize, offset: u64) -> Vec<u64> {
    space().aliases_of_backing(backing, offset)
}

/// One successful host mapping/commit that can produce title pages. Recorded
/// only under `RIPTIDE_IA_TRACE`; used after the fact by the IA range sample.
#[derive(Clone, Copy)]
pub(crate) struct MappingEvent {
    pub kind: &'static str,
    pub address: u64,
    pub bytes: u64,
    pub host: u64,
    pub frame: u64,
}

const MAPPING_EVENTS_MAX: usize = 8192;

static MAPPING_EVENTS: OnceLock<Mutex<Vec<MappingEvent>>> = OnceLock::new();

fn mapping_trace() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RIPTIDE_IA_TRACE").is_some())
}

pub(crate) fn note_mapping(kind: &'static str, address: u64, bytes: u64, host: u64) {
    // Every host mapping invalidates the committed-range cache; a committed
    // range also becomes cacheable (a reserve is not readable yet).
    crate::hle::region_cache::bump();
    if kind != "XMemVirtualAlloc.reserve" {
        crate::hle::region_cache::note_owned(host, bytes);
    }
    if !mapping_trace() || address == 0 {
        return;
    }
    let frame = super::d3d12_xs::frame_count();
    let mut events = MAPPING_EVENTS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if events.len() == MAPPING_EVENTS_MAX {
        events.remove(0);
    }
    events.push(MappingEvent {
        kind,
        address,
        bytes,
        host,
        frame,
    });
}

/// Every recorded mapping event that overlaps `[start, end)`, oldest first.
pub(crate) fn mapping_events_overlapping(start: u64, end: u64) -> Vec<MappingEvent> {
    if !mapping_trace() {
        return Vec::new();
    }
    let events = MAPPING_EVENTS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    events
        .iter()
        .copied()
        .filter(|event| event.address < end && start < event.address.saturating_add(event.bytes))
        .collect()
}

/// The host base of the 0x283 pool, once the title has allocated it.
pub fn pool_283_base() -> usize {
    POOL_283_BASE.load(Ordering::Acquire)
}

/// The title's registered mapping callback (`+0x56a2a60`) expects a chain
/// record: `{func, arg, pad, next}`. Our next handler returns the block base.
#[repr(C)]
struct PoolNext {
    func: usize,
    arg: usize,
    pad: usize,
    next: usize,
}

unsafe extern "system" fn pool_next(
    _size: usize,
    _status: u32,
    base: usize,
    _next: *const PoolNext,
) -> usize {
    base
}

/// The translator probe measured the trace block at `+0x2010000` inside the
/// 114 MiB host block of the 0x283 pool (`0x21d02000000` -> `0x21d04010000`).
/// This is the measured offset, not a 64 MiB assumption.
const TRACE_BLOCK_OFFSET: usize = 0x201_0000;
/// The title callback aligns its cursor with `add rcx,0xffff; and rcx,~0xffff`.
const POOL_CURSOR_UNIT: usize = 0x1_0000;

static POOL_CURSOR_RANGES: AtomicUsize = AtomicUsize::new(0);
static POOL_CURSOR_CALLS: AtomicUsize = AtomicUsize::new(0);

/// Maps the title's registered trace range through the 0x283 pool sub-block.
/// The title callback itself writes `[0x75e6ff0]` and advances its cursor; we
/// only supply the real block base through the chain's next handler.
pub fn map_pool_range(callback: usize, arg: usize, context: usize) {
    let pool = pool_283_base();
    if pool == 0 {
        eprintln!("POOL-CURSOR no 0x283 pool base; callback not dispatched");
        return;
    }
    if arg == 0 {
        eprintln!("POOL-CURSOR null arg; callback not dispatched");
        return;
    }
    // SAFETY: the arg is the title's live range struct at registration.
    let (cursor, size) = unsafe {
        (
            std::ptr::read_volatile(arg as *const u64),
            std::ptr::read_volatile((arg + 8) as *const u64),
        )
    };
    let size = size as usize;
    if size == 0 || size > 0x1000_0000 {
        eprintln!("POOL-CURSOR arg={arg:#x} size={size:#x} is not a trace range");
        return;
    }
    let block = pool + TRACE_BLOCK_OFFSET;
    if block + size > pool + 0x8970_0000 {
        eprintln!("POOL-CURSOR block={block:#x} size={size:#x} outside pool {pool:#x}+0x89700000");
        return;
    }
    let title = MAIN_BASE.load(Ordering::Acquire);
    // The title registers once; a second dispatch would advance a cursor that
    // is already at the end and trip the callback's own overflow check.
    if title != 0 {
        // SAFETY: the title image stays mapped.
        let global = unsafe { std::ptr::read_volatile((title + 0x75e6ff0) as *const u64) };
        if global != 0 {
            eprintln!("POOL-CURSOR already mapped global={global:#x}; no second dispatch");
            return;
        }
    }
    let next = PoolNext {
        func: pool_next as *const () as usize,
        arg: block,
        pad: 0,
        next: 0,
    };
    // SAFETY: the title registered this callback address; its signature is the
    // one the register/filter pair uses.
    let filter: unsafe extern "system" fn(usize, u32, usize, *const PoolNext) -> usize =
        unsafe { std::mem::transmute(callback) };
    eprintln!(
        "POOL-CURSOR start pool={pool:#x} block={block:#x} offset={TRACE_BLOCK_OFFSET:#x} size={size:#x} arg={arg:#x} cursor={cursor:#x} context={context:#x} unit={POOL_CURSOR_UNIT:#x} callback={callback:#x}"
    );
    let mut count = 0usize;
    for boundary in (0..size).step_by(POOL_CURSOR_UNIT) {
        // The title's memory manager passes the commit size in rcx; the
        // callback adds it to the live cursor. The absolute boundary is
        // `boundary`, logged on the first/last lines only.
        // SAFETY: the range and pool block are live; the title callback is the
        // registered one and writes its own global/cursor.
        let ret = unsafe { filter(POOL_CURSOR_UNIT, 0x8000, arg, &next) };
        count += 1;
        if count <= 4 || boundary + POOL_CURSOR_UNIT >= size {
            // SAFETY: the arg is title stack memory and the global is title .data.
            let (now, global) = unsafe {
                (
                    std::ptr::read_volatile(arg as *const u64),
                    std::ptr::read_volatile((title + 0x75e6ff0) as *const u64),
                )
            };
            eprintln!(
                "POOL-CURSOR i={count} boundary={boundary:#x} chunk={POOL_CURSOR_UNIT:#x} block={block:#x} size={size:#x} context={context:#x} arg={arg:#x} status=0x8000 ret={ret:#x} cursor={now:#x} global={global:#x}"
            );
        }
    }
    // SAFETY: the arg is title stack memory and the global is title .data.
    let (final_cursor, global) = unsafe {
        (
            std::ptr::read_volatile(arg as *const u64),
            std::ptr::read_volatile((title + 0x75e6ff0) as *const u64),
        )
    };
    let ranges = POOL_CURSOR_RANGES.fetch_add(1, Ordering::Relaxed) + 1;
    let calls = POOL_CURSOR_CALLS.fetch_add(count, Ordering::Relaxed) + count;
    eprintln!(
        "POOL-CURSOR summary ranges={ranges} calls={calls} this={count} block={block:#x} size={size:#x} final_cursor={final_cursor:#x} global={global:#x}"
    );
}

fn reservations() -> std::sync::MutexGuard<'static, HashMap<usize, Reservation>> {
    RESERVATIONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// The loader calls this once the main image is mapped, so `XMemAlloc` can
/// find the title's own `__XMemAllocationHooks__` export.
pub fn set_main_base(base: usize) {
    MAIN_BASE.store(base, Ordering::Release);
}

/// Records a reservation. Overlap is not an error here: the title may call
/// `XMemVirtualAlloc` again over a range it already reserved (a placeholder
/// replacement), and the model keeps the first reservation.
fn model_reserve(start: usize, size: usize, placeholder: bool) -> bool {
    let end = start.saturating_add(size);
    if end > MAX_ADDRESS as usize || size == 0 {
        return false;
    }
    let mut space = space();
    do_reserve(&mut space, start as u64..end as u64);
    drop(space);
    reservations().insert(start, Reservation { size, placeholder });
    true
}

fn do_reserve(space: &mut AddressSpace, range: std::ops::Range<u64>) {
    if let Err(error) = space.reserve(range.clone()) {
        // A second call over the same reservation is the normal placeholder
        // path. Anything else is a real model disagreement and gets logged.
        if !matches!(error, riptide_mem::MemError::OverlappingReservation { .. }) {
            tracing::error!(?error, ?range, "xmem: reserve rejected");
        }
    }
}

fn model_commit(start: usize, size: usize) {
    let end = start.saturating_add(size);
    if start >= end {
        return;
    }
    let mut space = space();
    if let Err(error) = space.commit(start as u64..end as u64) {
        // Already committed or already mapped is the expected repeat.
        if !matches!(
            error,
            riptide_mem::MemError::AlreadyCommitted(_) | riptide_mem::MemError::AlreadyMapped(_)
        ) {
            tracing::error!(?error, start, size, "xmem: commit rejected");
        }
    }
}

fn model_release(start: usize, size: usize) {
    let end = start.saturating_add(size);
    if start >= end {
        return;
    }
    let mut space = space();
    if let Err(error) = space.release(start as u64..end as u64) {
        tracing::error!(?error, start, size, "xmem: release rejected");
    }
    drop(space);
    reservations().remove(&start);
}

/// Mirrors a host mapping into the model. Any committed anonymous pages in the
/// target range are decommitted first: mapping physical pages replaces them.
fn model_map(address: usize, pages: &[PageNumber]) -> bool {
    if pages.is_empty() {
        return true;
    }
    let start = address as u64;
    let end = start.saturating_add(pages.len() as u64 * PAGE_SIZE);
    if end > MAX_ADDRESS {
        return false;
    }
    let mut space = space();
    do_reserve(&mut space, start..end);
    for page in (start..end).step_by(PAGE_SIZE as usize) {
        if matches!(space.query(page), riptide_mem::PageState::Committed { .. }) {
            let _ = space.decommit(page..page + PAGE_SIZE);
        }
    }
    match space.map(start, pages) {
        Ok(()) => true,
        Err(error) => {
            tracing::error!(?error, address, count = pages.len(), "xmem: map rejected");
            false
        }
    }
}

fn address_range(flags: u64) -> (usize, usize) {
    let bits = match (flags & ADDRESS_32BIT, flags >> 12 & 7) {
        (0, 0) => 40,
        (0, field) => 47 - field,
        _ => return (0, u32::MAX as usize),
    };
    (1 << 32, (1 << bits) - 1)
}

/// The smallest modeled VA width (32/40/41..47 bits) that wholly contains
/// `[start, end)`. `RegisterPagePool` uses it so a pool outside the spaces the
/// loader models fails at registration, not at the title's later assert.
pub(crate) fn modeled_range(start: u64, end: u64) -> Option<u16> {
    let mut ranges = vec![(0u64, 1u64 << 32, 32u16), (1u64 << 32, 1u64 << 40, 40u16)];
    for bits in 41u16..=47 {
        ranges.push((1u64 << 32, 1u64 << bits, bits));
    }
    ranges
        .into_iter()
        .find(|&(low, high, _)| start >= low && end <= high)
        .map(|(_, _, bits)| bits)
}

fn trace_xmem() -> bool {
    std::env::var_os("RIPTIDE_XMEM_TRACE").is_some_and(|value| value == "1")
}

fn trace_pool() -> bool {
    std::env::var_os("RIPTIDE_POOL_TRACE").is_some_and(|value| value == "1")
}

/// The host state at `address`, or `None` when `VirtualQuery` cannot describe
/// it (the address is outside the host's user space).
fn host_state(address: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain query of our own process address space.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { VirtualQuery(address as *const _, &mut info, size) };
    (n != 0).then_some(info)
}

/// The host state at `address`, for the 0x283 pool sub-block probe.
fn pool_state(address: usize) -> String {
    let Some(info) = host_state(address) else {
        return "unmapped".to_string();
    };
    format!(
        "state={:#x} protect={:#x} type={:#x}",
        info.State, info.Protect, info.Type
    )
}

/// Which backing the `RIPTIDE_LAZY_XMEM` switch selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LazyMode {
    /// Every console page keeps the eager backing (switch unset or unknown).
    Off,
    /// Plain host-chosen `MEM_COMMIT` allocations are lazy, as in lazy-a. A
    /// mapped pool view is committed eagerly, exactly as before this switch.
    Anon,
    /// Both plain allocations and mapped pool views are lazy (lazy-b/c).
    All,
}

fn lazy_mode_from(value: Option<&str>) -> LazyMode {
    match value.map(str::to_ascii_lowercase).as_deref() {
        Some("1" | "anon") => LazyMode::Anon,
        Some("all") => LazyMode::All,
        _ => LazyMode::Off,
    }
}

fn lazy_mode() -> LazyMode {
    static MODE: OnceLock<LazyMode> = OnceLock::new();
    *MODE.get_or_init(|| lazy_mode_from(std::env::var("RIPTIDE_LAZY_XMEM").ok().as_deref()))
}

/// Plain allocations are lazy for `1`, `anon` and `all`.
fn lazy_xmem_enabled() -> bool {
    lazy_mode() != LazyMode::Off
}

/// A mapped pool view is left reserved only under `all`.
fn lazy_mapped_views_reserved(mode: LazyMode) -> bool {
    mode == LazyMode::All
}

fn lazy_mapped_enabled() -> bool {
    lazy_mapped_views_reserved(lazy_mode())
}

/// The console page a fault address belongs to.
fn lazy_page_base(address: u64) -> u64 {
    address & !(PAGE as u64 - 1)
}

/// A title-map read guard for lazy page work. A thread that already holds a
/// read guard is already protected from remaps; a thread that holds the write
/// guard is the only mutator at that moment (e.g. a fault inside `map_pages`'s
/// own critical section). Re-entering either side would deadlock, so skip it.
fn lazy_title_map_read() -> Option<crate::hle::title_map::ReadGuard<'static>> {
    if crate::hle::title_map::held_write() || crate::hle::title_map::held_read() {
        None
    } else {
        Some(crate::hle::title_map::title_map().read())
    }
}

/// Every page a byte span covers, as `[first page, end of the last page)`.
/// `None` for an empty span or one that overflows the address space.
fn lazy_page_span(address: u64, bytes: u64) -> Option<(u64, u64)> {
    if bytes == 0 {
        return None;
    }
    let last = address.checked_add(bytes.checked_sub(1)?)?;
    let end = lazy_page_base(last).checked_add(PAGE as u64)?;
    Some((lazy_page_base(address), end))
}

/// A mapped view of a `SEC_RESERVE` section reports `MEM_RESERVE` with
/// `MEM_MAPPED` until its pages are committed. That is the host state a lazily
/// mapped console page keeps.
fn lazy_mapped_host_page(state: u32, page_type: u32) -> bool {
    state == MEM_RESERVE && page_type == MEM_MAPPED
}

/// What a fault on a reserved section view does for each model state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LazyMappedAction {
    /// Host commit only: the model already gives the page a backing.
    Commit,
    /// Host commit, then make a `Reserved` model name the parked physical page.
    Remap,
    /// The model released the page; a stale view stays a real fault.
    Refuse,
}

fn lazy_mapped_action(model: riptide_mem::PageState) -> LazyMappedAction {
    match model {
        riptide_mem::PageState::Mapped { .. } | riptide_mem::PageState::Committed { .. } => {
            LazyMappedAction::Commit
        }
        riptide_mem::PageState::Reserved => LazyMappedAction::Remap,
        riptide_mem::PageState::Free => LazyMappedAction::Refuse,
    }
}

fn lazy_model_label(model: riptide_mem::PageState) -> &'static str {
    match model {
        riptide_mem::PageState::Mapped { .. } => "mapped",
        riptide_mem::PageState::Committed { .. } => "committed",
        riptide_mem::PageState::Reserved => "reserved",
        riptide_mem::PageState::Free => "free",
    }
}

/// What a write fault on a committed mapped page does about its protection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LazyProtectAction {
    /// The page is committed and mapped but not writable: restore `PAGE_READWRITE`.
    Protect,
    /// The page already carries `PAGE_READWRITE`; a write fault here is not ours.
    AlreadyWritable,
    /// A released model, a non-section host page, or an uncommitted view.
    Refuse,
}

fn lazy_protect_action(
    model: riptide_mem::PageState,
    host_state: u32,
    host_type: u32,
    protect: u32,
) -> LazyProtectAction {
    if matches!(model, riptide_mem::PageState::Free) {
        return LazyProtectAction::Refuse;
    }
    if host_state != MEM_COMMIT || host_type != MEM_MAPPED {
        return LazyProtectAction::Refuse;
    }
    if protect & PAGE_READWRITE == PAGE_READWRITE {
        LazyProtectAction::AlreadyWritable
    } else {
        LazyProtectAction::Protect
    }
}

/// What a write fault on a page that is model-backed and already writable does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LazyStaleAction {
    /// The current mapping is legitimate: the fault was against a replaced view.
    Resume,
    /// A released model, a non-section host page, or a non-writable page.
    Refuse,
}

fn lazy_stale_action(
    model: riptide_mem::PageState,
    host_state: u32,
    host_type: u32,
    protect: u32,
) -> LazyStaleAction {
    if matches!(model, riptide_mem::PageState::Free) {
        return LazyStaleAction::Refuse;
    }
    if host_state != MEM_COMMIT || host_type != MEM_MAPPED {
        return LazyStaleAction::Refuse;
    }
    if protect & PAGE_READWRITE == PAGE_READWRITE {
        LazyStaleAction::Resume
    } else {
        LazyStaleAction::Refuse
    }
}

/// Whether an `XMemVirtualAlloc` request can be backed lazily: a fresh
/// reserve+commit whose base the host chooses, not a placeholder replace and
/// not a commit at a fixed address.
fn lazy_backing_decision(kind: u32, fixed_base: bool, placeholder: bool) -> bool {
    !fixed_base && !placeholder && kind & MEM_COMMIT != 0 && kind & MEM_REPLACE_PLACEHOLDER == 0
}

/// The address ranges whose host pages are reserved but not committed yet.
#[derive(Default)]
struct LazyRanges {
    ranges: Vec<(u64, u64)>,
}

impl LazyRanges {
    fn insert(&mut self, start: u64, size: u64) {
        if size == 0 {
            return;
        }
        self.ranges.push((start, start.saturating_add(size)));
    }

    fn contains(&self, page: u64) -> bool {
        self.ranges
            .iter()
            .any(|&(start, end)| page >= start && page < end)
    }

    fn forget(&mut self, start: u64, size: u64) {
        let end = start.saturating_add(size);
        self.ranges
            .retain(|&(range_start, range_end)| range_end <= start || range_start >= end);
    }
}

static LAZY_RANGES: OnceLock<Mutex<LazyRanges>> = OnceLock::new();

fn lazy_ranges() -> &'static Mutex<LazyRanges> {
    LAZY_RANGES.get_or_init(|| Mutex::new(LazyRanges::default()))
}

/// Page -> physical page for every view the lazy map path placed. The model
/// normally holds the same mapping; this is what lets a fault whose model state
/// was lost name the physical page again.
static LAZY_MAPPED: OnceLock<Mutex<HashMap<u64, PageNumber>>> = OnceLock::new();

fn lazy_mapped() -> &'static Mutex<HashMap<u64, PageNumber>> {
    LAZY_MAPPED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lazy_mapped_forget(start: u64, size: u64) {
    if size == 0 {
        return;
    }
    let end = start.saturating_add(size);
    lazy_mapped()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|&page, _| page < start || page >= end);
    lazy_protect_attempts()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|&page, _| page < start || page >= end);
    lazy_stale_attempts()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|&page, _| page < start || page >= end);
}

/// Protect attempts per page. A page that keeps losing write access stops
/// being repaired after three, so a title protect/flush loop cannot spin here.
static LAZY_PROTECT_ATTEMPTS: OnceLock<Mutex<HashMap<u64, u32>>> = OnceLock::new();

fn lazy_protect_attempts() -> &'static Mutex<HashMap<u64, u32>> {
    LAZY_PROTECT_ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Increments every time `map_pages` replaces a live view or `unmap_frames`
/// removes one. A fault on a page whose current host view is legitimately
/// committed and writable is attributable to such a replacement.
static MAP_GENERATION: AtomicU64 = AtomicU64::new(0);

fn map_generation() -> u64 {
    MAP_GENERATION.load(Ordering::Acquire)
}

static LAST_REMAP: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn note_map_generation(page: u64, bytes: u64) {
    let from = MAP_GENERATION.fetch_add(1, Ordering::AcqRel);
    let to = from + 1;
    let tid = std::thread::current().id();
    *LAST_REMAP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|error| error.into_inner()) =
        Some(format!("{page:#x} {from}->{to} tid={tid:?}"));
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_multiple_of(1024) {
        eprintln!(
            "XMEM-LAZY-REMAP page={page:#x} bytes={bytes} generation={from}->{to} tid={tid:?}"
        );
    }
}

fn last_remap() -> String {
    LAST_REMAP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .unwrap_or_else(|| "none".to_owned())
}

/// Stale resumes per page: a page whose current view is writable resumes the
/// fault at most three times, then declines so a genuine fault cannot loop.
static LAZY_STALE_ATTEMPTS: OnceLock<Mutex<HashMap<u64, u32>>> = OnceLock::new();

fn lazy_stale_attempts() -> &'static Mutex<HashMap<u64, u32>> {
    LAZY_STALE_ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Commit one lazily reserved page: its host page and its model backing, then
/// the same bookkeeping a normal commit gets.
fn commit_lazy_page(page: u64) -> bool {
    let lazy = lazy_ranges()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains(page);
    if !lazy {
        return false;
    }
    // A page outside the model's reservations was released (possibly through
    // the title's own free hook): never resurrect it.
    if matches!(query_page(page), riptide_mem::PageState::Free) {
        return false;
    }
    // SAFETY: `page` is inside a reservation this process made.
    let committed = unsafe { VirtualAlloc(page as *mut c_void, PAGE, MEM_COMMIT, PAGE_READWRITE) };
    if committed.is_null() {
        static LOGGED: OnceLock<()> = OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "XMEM-LAZY host commit failed page={page:#x} error={:?}",
                std::io::Error::last_os_error()
            );
        });
        return false;
    }
    {
        let mut space = space();
        if let Err(error) = space.commit(page..page + PAGE as u64)
            && !matches!(error, riptide_mem::MemError::AlreadyCommitted(_))
        {
            eprintln!("XMEM-LAZY model commit failed page={page:#x} error={error:?}");
            return false;
        }
    }
    note_mapping("XMemVirtualAlloc.commit", page, PAGE as u64, page);
    super::resource_watch::on_mapped(page, PAGE as u64);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 16 || n.is_multiple_of(1024) {
        eprintln!("XMEM-LAZY commit n={n} page={page:#x}");
    }
    true
}

/// Commit one reserved page of a section view in place. The model already maps
/// the page, so only the host view changes.
fn commit_mapped_host_page(page: u64) -> bool {
    // SAFETY: `page` is inside a mapped section view this process placed.
    let committed = unsafe { VirtualAlloc(page as *mut c_void, PAGE, MEM_COMMIT, PAGE_READWRITE) };
    if committed.is_null() {
        static LOGGED: OnceLock<()> = OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "XMEM-LAZY mapped commit failed page={page:#x} error={:?}",
                std::io::Error::last_os_error()
            );
        });
        return false;
    }
    note_mapping("XMemMapPhysicalPages.commit", page, PAGE as u64, page);
    super::resource_watch::on_mapped(page, PAGE as u64);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 16 || n.is_multiple_of(1024) {
        eprintln!("XMEM-LAZY mapped commit n={n} page={page:#x}");
    }
    true
}

/// Make a `Reserved` model agree with a host view we just committed. Prefer
/// re-mapping the physical page parked for this VA; fall back to an ordinary
/// model commit when that page is gone.
fn lazy_agree_model(page: u64) -> &'static str {
    let parked = lazy_mapped()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&page)
        .copied();
    if let Some(number) = parked {
        let present = {
            let map = physical();
            map.pages.contains_key(&(number.frame() as usize))
        };
        if present && model_map(page as usize, &[number]) {
            note_mapping("XMEM-LAZY-MAPPED-RESUME", page, PAGE as u64, page);
            return "remap";
        }
    }
    {
        let mut space = space();
        if let Err(error) = space.commit(page..page + PAGE as u64)
            && !matches!(error, riptide_mem::MemError::AlreadyCommitted(_))
        {
            tracing::error!(?error, page, "xmem: lazy resume commit rejected");
        }
    }
    note_mapping("XMEM-LAZY-MAPPED-RESUME", page, PAGE as u64, page);
    "commit"
}

/// Log the first resumes where the model did not already map the page, then
/// every 1024th, so a model/host split stays visible.
fn note_lazy_mapped_resume(
    model: &'static str,
    host: &MEMORY_BASIC_INFORMATION,
    agreement: &str,
    page: u64,
) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_multiple_of(1024) {
        eprintln!(
            "XMEM-LAZY-MAPPED-RESUME model={model} host_state={:#x} host_type={:#x} protect={:#x} page={page:#x} agreement={agreement} n={n}",
            host.State, host.Type, host.Protect
        );
    }
}

/// Log a fault on a page this layer reserved but could not commit.
fn note_lazy_unhandled(page: u64, generation: u64) {
    if super::resource_watch::watches_page(page) {
        return;
    }
    let anonymous = lazy_ranges()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains(page);
    let parked = lazy_mapped()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains_key(&page);
    let info = host_state(page as usize);
    let mapped_view = info.is_some_and(|host| lazy_mapped_host_page(host.State, host.Type));
    if !(anonymous || parked || mapped_view) {
        return;
    }
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_multiple_of(1024) {
        eprintln!(
            "XMEM-LAZY-UNHANDLED address={page:#x} model={} host_state={:#x} host_type={:#x} protect={:#x} generation={generation} last_remap={} n={n}",
            lazy_model_label(query_page(page)),
            info.map_or(0, |host| host.State),
            info.map_or(0, |host| host.Type),
            info.map_or(0, |host| host.Protect),
            last_remap(),
        );
    }
}

/// Commit a fault on a reserved section view. A `Reserved` model is the case a
/// lost/never-made model mapping leaves behind: the view is live, so the host
/// page must still be committed and the model made to agree. A released
/// (`Free`) page stays a real fault.
fn commit_lazy_mapped_page(page: u64) -> bool {
    let Some(info) = host_state(page as usize) else {
        return false;
    };
    if !lazy_mapped_host_page(info.State, info.Type) {
        return false;
    }
    let model = query_page(page);
    let action = lazy_mapped_action(model);
    if action == LazyMappedAction::Refuse {
        return false;
    }
    if !commit_mapped_host_page(page) {
        return false;
    }
    match action {
        LazyMappedAction::Remap => {
            let agreement = lazy_agree_model(page);
            note_lazy_mapped_resume(lazy_model_label(model), &info, agreement, page);
        }
        // A committed model over a still-reserved view is a split worth naming;
        // a mapped model is the normal path and stays quiet.
        LazyMappedAction::Commit if matches!(model, riptide_mem::PageState::Committed { .. }) => {
            note_lazy_mapped_resume(lazy_model_label(model), &info, "commit", page);
        }
        LazyMappedAction::Commit | LazyMappedAction::Refuse => {}
    }
    true
}

/// Restore write access to a model-backed, committed section view that the
/// title (or a host call) left read-only. Only the page's protection changes.
/// A watched page is left to the watch handler, and a page repaired three times
/// is refused so a protect/flush loop cannot spin.
fn lazy_protect_page(page: u64) -> bool {
    if super::resource_watch::watches_page(page) {
        return false;
    }
    let Some(info) = host_state(page as usize) else {
        return false;
    };
    if lazy_protect_action(query_page(page), info.State, info.Type, info.Protect)
        != LazyProtectAction::Protect
    {
        return false;
    }
    {
        let mut attempts = lazy_protect_attempts()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let count = attempts.entry(page).or_insert(0);
        if *count >= 3 {
            if *count == 3 {
                eprintln!(
                    "XMEM-LAZY-PROTECT-GIVEUP address={page:#x} protect={:#x} attempts={count}",
                    info.Protect
                );
                *count = 4;
            }
            return false;
        }
        *count += 1;
    }
    let mut old = 0u32;
    // SAFETY: `page` is the base of a committed section view this process placed.
    let changed = unsafe { VirtualProtect(page as *mut c_void, PAGE, PAGE_READWRITE, &mut old) };
    crate::hle::region_cache::bump();
    if changed == 0 {
        static LOGGED: OnceLock<()> = OnceLock::new();
        LOGGED.get_or_init(|| {
            eprintln!(
                "XMEM-LAZY-PROTECT failed address={page:#x} protect={:#x} error={:?}",
                info.Protect,
                std::io::Error::last_os_error()
            );
        });
        return false;
    }
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_multiple_of(1024) {
        eprintln!(
            "XMEM-LAZY-PROTECT address={page:#x} protect={:#x} -> 0x04 n={n}",
            old
        );
    }
    true
}

/// Resume a fault whose page is model-backed and whose current host view is a
/// committed, writable section page: the fault was against a view this layer
/// replaced. Bounded per page so a genuine fault cannot loop.
fn lazy_resume_stale(page: u64) -> bool {
    let Some(info) = host_state(page as usize) else {
        return false;
    };
    let model = query_page(page);
    if lazy_stale_action(model, info.State, info.Type, info.Protect) != LazyStaleAction::Resume {
        return false;
    }
    {
        let mut attempts = lazy_stale_attempts()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let count = attempts.entry(page).or_insert(0);
        if *count >= 3 {
            if *count == 3 {
                eprintln!(
                    "XMEM-LAZY-RESUME-STALE-GIVEUP address={page:#x} protect={:#x} generation={} attempts={count}",
                    info.Protect,
                    map_generation()
                );
                *count = 4;
            }
            return false;
        }
        *count += 1;
    }
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_multiple_of(1024) {
        eprintln!(
            "XMEM-LAZY-RESUME-STALE address={page:#x} model={} protect={:#x} generation={} last_remap={} n={n}",
            lazy_model_label(model),
            info.Protect,
            map_generation(),
            last_remap()
        );
    }
    true
}

/// A fault handler entry: commit `address`'s page when it is a lazily reserved
/// anonymous page or a reserved section view. False for every other address, so
/// the default AV behaviour stays.
pub(crate) fn lazy_commit(address: u64) -> bool {
    if !lazy_xmem_enabled() || address == 0 {
        return false;
    }
    // Serialise host page mutation against XMemMap/Unmap/Free and the D3D12
    // commits; the generation is stable while this guard is held.
    let _title_map = lazy_title_map_read();
    let generation = map_generation();
    let page = lazy_page_base(address);
    let mapped = lazy_mapped_enabled();
    if (mapped && commit_lazy_mapped_page(page))
        || commit_lazy_page(page)
        || (mapped && lazy_protect_page(page))
        || (mapped && lazy_resume_stale(page))
    {
        return true;
    }
    note_lazy_unhandled(page, generation);
    false
}

/// Commit every lazily backed page in `[address, address + bytes)`. Used before
/// a host call that reads or writes the title range directly (a placed resource
/// opened over the title's pages), where no CPU fault will happen first.
pub(crate) fn ensure_committed(address: u64, bytes: u64) -> u64 {
    let start = std::time::Instant::now();
    let result = ensure_committed_inner(address, bytes);
    let elapsed = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
    crate::hle::cpu_profile::note_xmem(elapsed);
    result
}

fn ensure_committed_inner(address: u64, bytes: u64) -> u64 {
    if !lazy_xmem_enabled() {
        return 0;
    }
    // A span with no page to commit needs no remap serialisation. Taking the
    // title-map read guard here would invert the lock order: `desc_readable`
    // runs under DESC_WRITE_LOCK, and the mirror path takes DESC_WRITE_LOCK
    // while holding the read guard. With a writer queued (a title page map),
    // this reader waits behind it while the writer waits for the mirror's read
    // guard (tw-a t=55). A page that becomes uncommitted after this check is
    // refused by the caller's read and retried on the next call.
    if lazy_uncommitted_page(address, bytes).is_none() {
        return 0;
    }
    // Same serialisation as a fault: a D3D12 heap must not be committed over
    // pages another thread is remapping.
    let _title_map = lazy_title_map_read();
    let Some((start, end)) = lazy_page_span(address, bytes) else {
        return 0;
    };
    let mut committed = 0;
    let mut page = start;
    while page < end {
        if commit_lazy_page(page) || (lazy_mapped_enabled() && commit_lazy_mapped_page(page)) {
            committed += PAGE as u64;
        }
        page = page.saturating_add(PAGE as u64);
    }
    committed
}

/// The first page in `[address, address + bytes)` that is still reserved on the
/// host although the model gives it a backing. `None` when the whole span is
/// backed, or empty.
fn lazy_uncommitted_page(address: u64, bytes: u64) -> Option<u64> {
    let (start, end) = lazy_page_span(address, bytes)?;
    let mut page = start;
    while page < end {
        let anonymous = lazy_ranges()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(page)
            && matches!(query_page(page), riptide_mem::PageState::Reserved);
        if anonymous {
            return Some(page);
        }
        if let Some(info) = host_state(page as usize)
            && lazy_mapped_host_page(info.State, info.Type)
            && lazy_mapped_action(query_page(page)) != LazyMappedAction::Refuse
        {
            return Some(page);
        }
        page = page.saturating_add(PAGE as u64);
    }
    None
}

/// Called before a host API writes title memory. A `ReadFile`-style write runs
/// in the kernel, so the first-touch violation never reaches the VEH: log the
/// first calls that would hit a reserved page, then commit the whole buffer.
pub(crate) fn host_write_buffer(api: &'static str, address: u64, bytes: u64) {
    if !lazy_xmem_enabled() || address == 0 || bytes == 0 {
        return;
    }
    if let Some(page) = lazy_uncommitted_page(address, bytes) {
        static HITS: AtomicU64 = AtomicU64::new(0);
        let n = HITS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 8 || n.is_multiple_of(1024) {
            eprintln!(
                "XMEM-LAZY-WRITE api={api} buffer={address:#x} bytes={bytes} page={page:#x} n={n}"
            );
        }
    }
    ensure_committed(address, bytes);
    debug_assert!(
        lazy_uncommitted_page(address, bytes).is_none(),
        "host write buffer {api} still has a reserved page"
    );
}

/// Bytes of committed and mapped title pages, for the memory profile.
pub(crate) fn committed_bytes() -> u64 {
    space().committed_bytes()
}

pub(crate) fn mapped_bytes() -> u64 {
    space().mapped_bytes()
}

#[cfg(test)]
mod lazy_tests {
    use super::*;

    #[test]
    fn the_switch_selects_plain_only_or_both() {
        assert_eq!(lazy_mode_from(None), LazyMode::Off);
        assert_eq!(lazy_mode_from(Some("0")), LazyMode::Off);
        assert_eq!(lazy_mode_from(Some("no")), LazyMode::Off);
        assert_eq!(lazy_mode_from(Some("1")), LazyMode::Anon);
        assert_eq!(lazy_mode_from(Some("anon")), LazyMode::Anon);
        assert_eq!(lazy_mode_from(Some("ANON")), LazyMode::Anon);
        assert_eq!(lazy_mode_from(Some("all")), LazyMode::All);
        assert_eq!(lazy_mode_from(Some("ALL")), LazyMode::All);
    }

    #[test]
    fn only_all_leaves_a_mapped_view_reserved() {
        assert!(!lazy_mapped_views_reserved(LazyMode::Off));
        assert!(
            !lazy_mapped_views_reserved(LazyMode::Anon),
            "1/anon commits mapped views eagerly, exactly as before"
        );
        assert!(lazy_mapped_views_reserved(LazyMode::All));
    }

    #[test]
    fn a_stale_mapped_page_resumes_only_with_a_backing_and_rw() {
        let mapped = riptide_mem::PageState::Mapped {
            physical: PageNumber::from_frame(16).unwrap(),
        };
        let committed = riptide_mem::PageState::Committed {
            backing: 7,
            offset: 0,
        };
        for model in [mapped, committed, riptide_mem::PageState::Reserved] {
            assert_eq!(
                lazy_stale_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_READWRITE),
                LazyStaleAction::Resume
            );
            assert_eq!(
                lazy_stale_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_READONLY),
                LazyStaleAction::Refuse
            );
        }
        assert_eq!(
            lazy_stale_action(
                riptide_mem::PageState::Free,
                MEM_COMMIT,
                MEM_MAPPED,
                PAGE_READWRITE
            ),
            LazyStaleAction::Refuse
        );
        assert_eq!(
            lazy_stale_action(mapped, MEM_RESERVE, MEM_MAPPED, PAGE_READWRITE),
            LazyStaleAction::Refuse
        );
        assert_eq!(
            lazy_stale_action(mapped, MEM_COMMIT, MEM_PRIVATE, PAGE_READWRITE),
            LazyStaleAction::Refuse
        );
    }

    #[test]
    fn a_thread_that_holds_the_title_map_write_skips_the_lazy_read_guard() {
        let _write = crate::hle::title_map::title_map().write();
        assert!(crate::hle::title_map::held_write());
        assert!(
            lazy_title_map_read().is_none(),
            "a write holder must not re-enter the read side"
        );
        drop(_write);
        assert!(!crate::hle::title_map::held_write());
    }

    #[test]
    fn a_thread_that_holds_a_title_map_read_skips_a_second_lazy_read_guard() {
        let _read = crate::hle::title_map::title_map().read();
        assert!(crate::hle::title_map::held_read());
        assert!(
            lazy_title_map_read().is_none(),
            "a reader must not queue behind a waiting writer"
        );
        drop(_read);
        assert!(!crate::hle::title_map::held_read());
    }

    #[test]
    fn a_host_span_does_not_wait_for_a_title_map_writer() {
        // `desc_readable` runs under DESC_WRITE_LOCK, and the mirror path takes
        // that lock while holding the title-map read guard. A commit with no
        // page to commit must not take the read guard: with a writer queued it
        // would wait behind it while the writer waits for the mirror's read
        // guard (tw-a t=55: tid 17068 scatter write, tid 18148 mirror read).
        // No other test reads the lazy switch, so this is its one-time value.
        unsafe { std::env::set_var("RIPTIDE_LAZY_XMEM", "1") };
        let writer = std::thread::spawn(|| {
            let _write = crate::hle::title_map::title_map().write();
            std::thread::sleep(std::time::Duration::from_millis(700));
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        // 0x1000 is a committed image page: the model has no lazy page there.
        let start = std::time::Instant::now();
        let committed = ensure_committed(0x1000, 32);
        let elapsed = start.elapsed();
        writer.join().expect("the title-map writer");
        assert_eq!(committed, 0);
        assert!(
            elapsed < std::time::Duration::from_millis(300),
            "ensure_committed waited {elapsed:?} behind the title-map writer"
        );
    }

    #[test]
    fn a_fresh_commit_can_be_backed_lazily() {
        assert!(lazy_backing_decision(0x2000_3000, false, false));
        assert!(lazy_backing_decision(0x2040_3000, false, false));
    }

    #[test]
    fn a_reserve_placeholder_replace_or_fixed_base_is_not_lazy() {
        assert!(!lazy_backing_decision(0x2040_2000, false, true));
        assert!(!lazy_backing_decision(0x2040_6000, false, true));
        assert!(!lazy_backing_decision(0x2000_3000, true, false));
        assert!(!lazy_backing_decision(0x2000_2000, false, false));
    }

    #[test]
    fn the_page_base_is_the_console_page() {
        assert_eq!(lazy_page_base(0x1234_5678), 0x1234_0000);
        assert_eq!(lazy_page_base(0x1234_0000), 0x1234_0000);
    }

    #[test]
    fn a_range_contains_only_its_own_pages_and_can_be_forgotten() {
        let mut ranges = LazyRanges::default();
        ranges.insert(0x10_0000, 0x2_0000);
        assert!(ranges.contains(0x10_0000));
        assert!(ranges.contains(0x11_0000));
        assert!(!ranges.contains(0x12_0000));
        assert!(!ranges.contains(0x0f_0000));
        ranges.forget(0x10_0000, 0x2_0000);
        assert!(!ranges.contains(0x10_0000));
    }

    #[test]
    fn a_byte_span_names_every_page_it_covers() {
        assert_eq!(
            lazy_page_span(0x1234_5678, 1),
            Some((0x1234_0000, 0x1235_0000))
        );
        assert_eq!(
            lazy_page_span(0x1234_0000, PAGE as u64),
            Some((0x1234_0000, 0x1235_0000))
        );
        assert_eq!(
            lazy_page_span(0x1234_ffff, 2),
            Some((0x1234_0000, 0x1236_0000))
        );
        assert_eq!(
            lazy_page_span(0x1234_0000, 3 * PAGE as u64),
            Some((0x1234_0000, 0x1237_0000))
        );
        assert_eq!(lazy_page_span(0x1234_0000, 0), None);
        assert_eq!(lazy_page_span(u64::MAX, 2), None);
    }

    #[test]
    fn only_a_reserved_section_view_is_a_lazy_mapped_host_page() {
        assert!(lazy_mapped_host_page(MEM_RESERVE, MEM_MAPPED));
        assert!(!lazy_mapped_host_page(MEM_COMMIT, MEM_MAPPED));
        assert!(!lazy_mapped_host_page(MEM_RESERVE, 0));
        assert!(!lazy_mapped_host_page(MEM_FREE, 0));
    }

    #[test]
    fn a_mapped_host_page_is_serviced_for_every_model_state_but_free() {
        let mapped = riptide_mem::PageState::Mapped {
            physical: PageNumber::from_frame(16).unwrap(),
        };
        assert_eq!(lazy_mapped_action(mapped), LazyMappedAction::Commit);
        assert_eq!(
            lazy_mapped_action(riptide_mem::PageState::Reserved),
            LazyMappedAction::Remap
        );
        assert_eq!(
            lazy_mapped_action(riptide_mem::PageState::Committed {
                backing: 7,
                offset: 0,
            }),
            LazyMappedAction::Commit
        );
        assert_eq!(
            lazy_mapped_action(riptide_mem::PageState::Free),
            LazyMappedAction::Refuse
        );
    }

    #[test]
    fn a_lazy_mapped_page_is_one_the_model_does_not_free() {
        let mapped = riptide_mem::PageState::Mapped {
            physical: PageNumber::from_frame(16).unwrap(),
        };
        assert_ne!(
            lazy_mapped_action(mapped),
            LazyMappedAction::Refuse,
            "a mapped page is serviced"
        );
        assert_ne!(
            lazy_mapped_action(riptide_mem::PageState::Reserved),
            LazyMappedAction::Refuse,
            "a reserved model is serviced"
        );
        assert_eq!(
            lazy_mapped_action(riptide_mem::PageState::Free),
            LazyMappedAction::Refuse,
            "a released page is a real fault"
        );
    }

    #[test]
    fn a_committed_mapped_page_without_write_access_is_protected() {
        let mapped = riptide_mem::PageState::Mapped {
            physical: PageNumber::from_frame(16).unwrap(),
        };
        let committed = riptide_mem::PageState::Committed {
            backing: 7,
            offset: 0,
        };
        for model in [mapped, committed, riptide_mem::PageState::Reserved] {
            assert_eq!(
                lazy_protect_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_READONLY),
                LazyProtectAction::Protect
            );
            assert_eq!(
                lazy_protect_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_EXECUTE_READ),
                LazyProtectAction::Protect
            );
            assert_eq!(
                lazy_protect_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_NOACCESS),
                LazyProtectAction::Protect
            );
            assert_eq!(
                lazy_protect_action(model, MEM_COMMIT, MEM_MAPPED, PAGE_READWRITE),
                LazyProtectAction::AlreadyWritable
            );
        }
    }

    #[test]
    fn a_free_model_or_a_reserved_host_page_is_not_protected() {
        let mapped = riptide_mem::PageState::Mapped {
            physical: PageNumber::from_frame(16).unwrap(),
        };
        assert_eq!(
            lazy_protect_action(
                riptide_mem::PageState::Free,
                MEM_COMMIT,
                MEM_MAPPED,
                PAGE_READONLY
            ),
            LazyProtectAction::Refuse
        );
        assert_eq!(
            lazy_protect_action(mapped, MEM_COMMIT, MEM_PRIVATE, PAGE_READONLY),
            LazyProtectAction::Refuse
        );
        assert_eq!(
            lazy_protect_action(mapped, MEM_RESERVE, MEM_MAPPED, PAGE_READONLY),
            LazyProtectAction::Refuse
        );
    }
}

extern "system" fn xmem_virtual_alloc(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protect: u32,
) -> *mut c_void {
    // Reserve/commit/release changes the title's page table: no refresh pass
    // may be copying from it while this runs.
    let _title_map = crate::hle::title_map::title_map().write();
    let trace = trace_xmem();
    let caller = crate::thunks::caller();
    if trace {
        eprintln!(
            "XMEM-VIRTUAL request base={base:p} size={size:#x} kind={kind:#x} flags={flags:#x} protect={protect:#x} thread={:?} from={}",
            std::thread::current().id(),
            crate::boot::describe(caller)
        );
    }
    let (lowest, highest) = address_range(flags);
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: lowest as *mut c_void,
        HighestEndingAddress: highest as *mut c_void,
        Alignment: if kind & (PAGES_2M | PAGES_64K_BIT) == PAGES_2M {
            2 << 20
        } else {
            0
        },
    };
    let asked = protect;
    let mut protect = match protect & HOST_PROTECTION {
        0 => PAGE_NOACCESS,
        protection => protection,
    };
    let placeholder = kind & PAGES_64K == PAGES_64K && kind & MEM_COMMIT == 0;
    let lazy = lazy_xmem_enabled() && lazy_backing_decision(kind, !base.is_null(), placeholder);
    if placeholder {
        if kind & MEM_REPLACE_PLACEHOLDER != 0 {
            if !base.is_null() {
                model_reserve(base as usize, size, false);
            }
            if trace {
                eprintln!(
                    "XMEM-VIRTUAL result replace-placeholder -> {base:p} size={size:#x} from={}",
                    crate::boot::describe(caller)
                );
            }
            return base;
        }
        protect = PAGE_NOACCESS;
    }
    let mut kind = kind & !(PAGES_2M | PAGES_64K_BIT);
    if placeholder {
        kind |= MEM_RESERVE | MEM_RESERVE_PLACEHOLDER;
    }
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield =
        windows_sys::Win32::System::Memory::MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    let constrained = base.is_null();
    if constrained {
        kind |= MEM_RESERVE;
        if kind & MEM_RESERVE_PLACEHOLDER == 0 {
            kind |= MEM_WRITE_WATCH;
        }
    }
    if lazy {
        // Reserve only; the first touch commits the page (see `lazy_commit`).
        // The commit runs in the process exception handler, which must exist
        // even when no resource watch was requested.
        super::resource_watch::install_handler();
        kind &= !MEM_COMMIT;
        kind |= MEM_RESERVE;
        protect = PAGE_NOACCESS;
    }
    // SAFETY: the title's own arguments, cleaned of console bits; the
    // parameter points at `requirements`, which outlives the call.
    let at = unsafe {
        VirtualAlloc2(
            GetCurrentProcess(),
            base,
            size,
            kind,
            protect,
            if constrained {
                &mut parameter
            } else {
                std::ptr::null_mut()
            },
            constrained as u32,
        )
    };
    if trace {
        let error = if at.is_null() {
            format!(" last_error={:?}", std::io::Error::last_os_error())
        } else {
            String::new()
        };
        eprintln!(
            "XMEM-VIRTUAL result request base={base:p} size={size:#x} -> {at:p} kind={kind:#x} protect={protect:#x}{error} thread={:?} from={}",
            std::thread::current().id(),
            crate::boot::describe(caller)
        );
    }
    if !at.is_null() {
        let start = at as usize;
        let reserved = model_reserve(start, size, placeholder);
        if reserved && kind & MEM_COMMIT != 0 && !placeholder {
            model_commit(start, size);
        }
        if reserved && lazy {
            lazy_ranges()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(start as u64, size as u64);
        }
        note_mapping(
            if kind & MEM_COMMIT != 0 {
                "XMemVirtualAlloc.commit"
            } else {
                "XMemVirtualAlloc.reserve"
            },
            start as u64,
            size as u64,
            at as u64,
        );
        if trace_pool() && size >= 0x1000_0000 {
            let sub = start.wrapping_add(0x201_0000);
            let expected = start.wrapping_add(0x3ac1_0000);
            eprintln!(
                "POOL-TRACE request base={base:p} size={size:#x} flags={flags:#x} -> at={start:#x} reserve={placeholder} state={} sub={sub:#x} {} expected={expected:#x} {}",
                pool_state(start),
                pool_state(sub),
                pool_state(expected)
            );
        }
        // The 0x283 pool is the 2199 MB 40-bit region; keep its base for the
        // trace cursor's host block. First allocation wins.
        if size == 0x8970_0000 && flags & 0x283 == 0x283 {
            let _ = POOL_283_BASE.compare_exchange(0, start, Ordering::AcqRel, Ordering::Acquire);
        }
    }
    let _ = asked;
    at
}

extern "system" fn xmem_alloc_default(size: usize, attributes: u64) -> *mut c_void {
    let trace = trace_xmem() && size >= 0x100_0000;
    let caller = crate::thunks::caller();
    if trace {
        eprintln!(
            "XMEM-ALLOC request size={size:#x} attributes={attributes:#x} from={}",
            crate::boot::describe(caller)
        );
    }
    if attributes & (1 << 33) != 0 {
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            size,
            MEM_RESERVE | MEM_COMMIT,
            GRAPHICS | ADDRESS_32BIT,
            PAGE_READWRITE,
        );
        if trace {
            eprintln!(
                "XMEM-ALLOC result size={size:#x} -> {at:p} from={}",
                crate::boot::describe(caller)
            );
        }
        return at;
    }
    // SAFETY: our own process heap; a zero size is a request for a valid block.
    let at = unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, size.max(1)) };
    if trace {
        eprintln!(
            "XMEM-ALLOC result size={size:#x} -> {at:p} from={}",
            crate::boot::describe(caller)
        );
    }
    at
}

extern "system" fn xmem_free_default(address: *mut c_void, attributes: u64) {
    if address.is_null() {
        return;
    }
    // A release removes title pages; wait for any copy that holds them.
    let _title_map = crate::hle::title_map::title_map().write();
    crate::hle::region_cache::bump();
    if attributes & (1 << 33) != 0 {
        let reserved = reservations().remove(&(address as usize));
        if let Some(reserved) = reserved {
            model_release(address as usize, reserved.size);
            lazy_ranges()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .forget(address as u64, reserved.size as u64);
            lazy_mapped_forget(address as u64, reserved.size as u64);
            crate::hle::region_cache::forget(address as u64);
            crate::hle::d3d12_xs::title_pages_replaced(
                address as u64,
                (address as u64).saturating_add(reserved.size as u64),
            );
        }
        // SAFETY: a whole reservation from `xmem_virtual_alloc`.
        unsafe { VirtualFree(address, 0, MEM_RELEASE) };
        return;
    }
    // SAFETY: the block came from `xmem_alloc_default`.
    unsafe { HeapFree(GetProcessHeap(), 0, address) };
}

fn hooks() -> Option<(*const usize, *const usize)> {
    let base = MAIN_BASE.load(Ordering::Acquire);
    if base == 0 {
        return None;
    }
    // SAFETY: the mapped image and a NUL-terminated name.
    let export = unsafe { GetProcAddress(base as _, c"__XMemAllocationHooks__".as_ptr().cast()) }?;
    // SAFETY: the export is two routine pointers.
    let hooks = export as *const usize;
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) {
        // SAFETY: the export is two routine pointers, readable while mapped.
        let alloc = unsafe { *hooks };
        let free = unsafe { *hooks.add(1) };
        tracing::info!(
            base,
            export = export as usize,
            alloc,
            free,
            "xmem allocation hooks"
        );
    }
    Some((hooks, hooks.wrapping_add(1)))
}

extern "system" fn xmem_alloc(size: usize, attributes: u64) -> *mut c_void {
    if trace_xmem() {
        eprintln!(
            "XMEM-ALLOC-CALL size={size:#x} attributes={attributes:#x} hook={} thread={:?}",
            hooks().is_some(),
            std::thread::current().id()
        );
    }
    if let Some((alloc, _)) = hooks() {
        // SAFETY: the title's own routine of this type.
        let alloc: extern "system" fn(usize, u64) -> *mut c_void =
            unsafe { std::mem::transmute(*alloc) };
        return alloc(size, attributes);
    }
    xmem_alloc_default(size, attributes)
}

extern "system" fn xmem_free(address: *mut c_void, attributes: u64) {
    crate::hle::region_cache::bump();
    if let Some((_, free)) = hooks() {
        // The title's own free routine removes pages; hold the write guard.
        let _title_map = crate::hle::title_map::title_map().write();
        // SAFETY: the title's own routine of this type.
        let free: extern "system" fn(*mut c_void, u64) = unsafe { std::mem::transmute(*free) };
        free(address, attributes);
        return;
    }
    xmem_free_default(address, attributes);
}

/// Create the pagefile-backed section for `size` bytes. A test build can force
/// the host call to fail, so the reclamation path is exercised deterministically.
fn create_section(size: usize) -> HANDLE {
    #[cfg(test)]
    if section_failure_injected() {
        return std::ptr::null_mut();
    }
    // SAFETY: plain section creation.
    unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE | SEC_RESERVE,
            (size as u64 >> 32) as u32,
            size as u32,
            std::ptr::null(),
        )
    }
}

#[cfg(test)]
static SECTION_FAILURE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
fn section_failure_injected() -> bool {
    SECTION_FAILURE.load(Ordering::Acquire)
}

extern "system" fn xmem_allocate_physical_pages(
    _flags: u64,
    count: *mut usize,
    pages: *mut usize,
) -> i32 {
    if count.is_null() || pages.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let n = unsafe { *count };
    let Some(size) = n.checked_mul(PAGE) else {
        return 0;
    };
    if size == 0 {
        return 0;
    }
    let _ops = physical_ops();
    let numbers = match space().allocate_physical(n) {
        Ok(numbers) => numbers,
        Err(error) => {
            tracing::error!(?error, n, "xmem: physical allocation rejected");
            return 0;
        }
    };
    let handle = create_section(size);
    if handle.is_null() {
        // The model already budgeted the pages; returning here without
        // releasing them leaks the physical budget.
        if let Err(error) = space().free_physical(&numbers) {
            tracing::error!(
                ?error,
                n,
                "xmem: physical reclaim after section failure rejected"
            );
        }
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
        return 0;
    }
    let section = Arc::new(Section { handle });
    let mut map = physical();
    for (index, number) in numbers.iter().enumerate() {
        map.pages
            .insert(number.frame() as usize, (section.clone(), index));
    }
    drop(map);
    for (index, number) in numbers.iter().enumerate() {
        // SAFETY: the title passes room for `n` page numbers.
        unsafe { pages.add(index).write(number.frame() as usize) };
    }
    1
}

extern "system" fn xmem_free_physical_pages(n: usize, pages: *const usize) -> i32 {
    if pages.is_null() {
        return 0;
    }
    if let Err(reason) = title_span(pages as usize, n, std::mem::size_of::<usize>()) {
        eprintln!("XMEM-FREE pages={pages:p} n={n} refused: {reason} -> 0");
        return 0;
    }
    // SAFETY: title_span checked `n` readable page numbers.
    let frames = unsafe { std::slice::from_raw_parts(pages, n) };
    let mut numbers = Vec::with_capacity(frames.len());
    for frame in frames {
        match PageNumber::from_frame(*frame as u64) {
            Ok(page) => numbers.push(page),
            Err(error) => {
                tracing::error!(?error, frame, n, "xmem: physical free rejected");
                return 0;
            }
        }
    }
    let _ops = physical_ops();
    // Validate and free in the model before touching the backing: duplicates,
    // unknown frames and still-mapped pages all reject here, and a rejected
    // free must leave the section in place for the next map.
    if let Err(error) = space().free_physical(&numbers) {
        tracing::error!(?error, n, "xmem: physical free rejected");
        return 0;
    }
    let mut map = physical();
    for frame in frames {
        map.pages.remove(frame);
    }
    1
}

/// One range of a console `CopyPageMappingsBatchX` batch, 64 KiB pages.
/// The console's order is kind, start, count.
#[repr(C)]
pub(crate) struct PageRange {
    kind: u32,
    start: u32,
    count: u32,
}

/// One batch: the destination address and the ranges mapped from it.
#[repr(C)]
pub(crate) struct PageBatch {
    destination: u64,
    count: u32,
    _pad: u32,
    ranges: *const PageRange,
}

/// The pool page at `address` as a physical frame number, or a named reason.
fn source_frame(address: u64) -> Result<usize, String> {
    let state = space().query(address);
    match state {
        riptide_mem::PageState::Mapped { physical } => Ok(physical.frame() as usize),
        other => Err(format!(
            "pool page {address:#x} is {other:?}, not mapped physical memory"
        )),
    }
}

fn source_frames(address: u64, count: u32) -> Result<Vec<usize>, String> {
    let mut frames = Vec::with_capacity(count as usize);
    let guard = space();
    for index in 0..count {
        let offset = u64::from(index)
            .checked_mul(PAGE as u64)
            .ok_or_else(|| format!("page offset overflows at {address:#x}"))?;
        let at = address
            .checked_add(offset)
            .ok_or_else(|| format!("pool address overflows at {address:#x}"))?;
        match guard.query(at) {
            riptide_mem::PageState::Mapped { physical } => frames.push(physical.frame() as usize),
            other => {
                return Err(format!(
                    "pool page {at:#x} is {other:?}, not mapped physical memory"
                ));
            }
        }
    }
    Ok(frames)
}

fn map_frames(address: u64, frames: &[usize]) -> Result<(), String> {
    let view = map_pages(address as *mut c_void, frames.len(), frames.as_ptr());
    if view.is_null() {
        Err(format!(
            "host mapping of {} page(s) at {address:#x} failed",
            frames.len()
        ))
    } else {
        Ok(())
    }
}

fn unmap_frames(address: u64, count: u32) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    if lazy_mapped_enabled() {
        note_map_generation(address, u64::from(count).saturating_mul(PAGE as u64));
    }
    let _ = space().unmap(address, count as usize);
    lazy_mapped_forget(address, u64::from(count).saturating_mul(PAGE as u64));
    crate::hle::region_cache::forget(address);
    crate::hle::d3d12_xs::title_pages_replaced(
        address,
        address.saturating_add(u64::from(count).saturating_mul(PAGE as u64)),
    );
    let view = MEMORY_MAPPED_VIEW_ADDRESS {
        Value: address as *mut c_void,
    };
    // SAFETY: the address is a view this module mapped, or unmapped already.
    let unmapped = unsafe { UnmapViewOfFile2(GetCurrentProcess(), view, MEM_PRESERVE_PLACEHOLDER) };
    if unmapped == 0 {
        // An absent view is not a failure: the model's unmap above is the
        // real state and the console's kind 2 may cover pages never viewed.
        // A live mapped view is a failure, committed or still reserved (the
        // lazy path maps SEC_RESERVE pages uncommitted).
        let Some(info) = host_state(address as usize) else {
            return Ok(());
        };
        if info.Type == MEM_MAPPED {
            return Err(format!(
                "UnmapViewOfFile2 at {address:#x} failed (state={:#x} protect={:#x} type={:#x})",
                info.State, info.Protect, info.Type
            ));
        }
    }
    Ok(())
}

/// Queue slot 31 `CopyPageMappingsBatchX(count, batches, pool, pool_pages,
/// flags)`: maps pages of the title's pool at the batches' destinations, at
/// once. Kinds: 0 map `count` pool pages; 1 map one pool page to `count`
/// destinations; 2 unmap; 3 no-op. The pool pages must be mapped physical
/// memory; anything else fails by name.
pub(crate) fn copy_page_mappings(
    count: u32,
    batches: *const PageBatch,
    pool: u64,
    pool_pages: u32,
    flags: u32,
) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    // Kind 2 unmaps title pages; kind 0/1 replace their backing.
    let _title_map = crate::hle::title_map::title_map().write();
    if batches.is_null() {
        return Err("null batch array".to_owned());
    }
    if flags != 0 {
        eprintln!("D3D12-QUEUE page mappings flags={flags:#x} (ignored)");
    }
    if let Err(reason) = title_span(
        batches as usize,
        count as usize,
        std::mem::size_of::<PageBatch>(),
    ) {
        return Err(format!("batch array refused: {reason}"));
    }
    // SAFETY: title_span checked `count` readable batches.
    let batches = unsafe { std::slice::from_raw_parts(batches, count as usize) };
    for batch in batches {
        if batch.count > 0 && batch.ranges.is_null() {
            return Err(format!("batch at {:#x} has no ranges", batch.destination));
        }
        if batch.count == 0 {
            continue;
        }
        if let Err(reason) = title_span(
            batch.ranges as usize,
            batch.count as usize,
            std::mem::size_of::<PageRange>(),
        ) {
            return Err(format!(
                "batch at {:#x} ranges refused: {reason}",
                batch.destination
            ));
        }
        // SAFETY: title_span checked `count` readable ranges.
        let ranges = unsafe { std::slice::from_raw_parts(batch.ranges, batch.count as usize) };
        let mut at = batch.destination;
        for range in ranges {
            let len = u64::from(range.count)
                .checked_mul(PAGE as u64)
                .ok_or_else(|| format!("range length overflows at {at:#x}"))?;
            match range.kind {
                0 => {
                    let inside = range
                        .start
                        .checked_add(range.count)
                        .is_some_and(|end| end <= pool_pages);
                    if !inside {
                        return Err(format!(
                            "range start={} count={} is outside the {pool_pages}-page pool",
                            range.start, range.count
                        ));
                    }
                    let pool_address = pool
                        .checked_add(
                            u64::from(range.start)
                                .checked_mul(PAGE as u64)
                                .ok_or_else(|| format!("pool offset overflows at {pool:#x}"))?,
                        )
                        .ok_or_else(|| format!("pool address overflows at {pool:#x}"))?;
                    let frames = source_frames(pool_address, range.count)?;
                    map_frames(at, &frames)?;
                }
                1 => {
                    let inside = range.start < pool_pages;
                    if !inside {
                        return Err(format!(
                            "range start={} is outside the {pool_pages}-page pool",
                            range.start
                        ));
                    }
                    let pool_address = pool
                        .checked_add(
                            u64::from(range.start)
                                .checked_mul(PAGE as u64)
                                .ok_or_else(|| format!("pool offset overflows at {pool:#x}"))?,
                        )
                        .ok_or_else(|| format!("pool address overflows at {pool:#x}"))?;
                    let frame = source_frame(pool_address)?;
                    let frames = vec![frame; range.count as usize];
                    map_frames(at, &frames)?;
                }
                2 => unmap_frames(at, range.count)?,
                3 => {}
                other => {
                    return Err(format!(
                        "range kind {other} at {at:#x} is not a page-mapping kind"
                    ));
                }
            }
            crate::hle::d3d12_xs::title_pages_replaced(at, at.saturating_add(len));
            at = at
                .checked_add(len)
                .ok_or_else(|| format!("destination overflow at {at:#x}"))?;
        }
    }
    Ok(())
}

fn map_pages(address: *mut c_void, n: usize, pages: *const usize) -> *mut c_void {
    if pages.is_null() {
        // The reference: a null `pages` array unmaps the range, and the title
        // clears addresses this way (`victory-hle` XMemMapPhysicalPages).
        let Ok(count) = u32::try_from(n) else {
            return std::ptr::null_mut();
        };
        return match unmap_frames(address as u64, count) {
            Ok(()) => address,
            Err(error) => {
                if std::env::var_os("RIPTIDE_XMEM_SCATTER_PROBE").is_some() {
                    eprintln!("XMEM-MAP unmap failed at={address:p} n={n}: {error}");
                }
                std::ptr::null_mut()
            }
        };
    }
    if let Err(reason) = title_span(pages as usize, n, std::mem::size_of::<usize>()) {
        eprintln!("XMEM-MAP pages={pages:p} n={n} refused: {reason} -> null");
        return std::ptr::null_mut();
    }
    let Some(map_bytes) = n.checked_mul(PAGE) else {
        eprintln!("XMEM-MAP n={n} byte span overflows -> null");
        return std::ptr::null_mut();
    };
    if let Some((start, length)) = inside_placement(address as u64, map_bytes as u64) {
        eprintln!(
            "XMEM-MAP refused inside placement address={address:p} n={n} bytes={map_bytes} range={start:#x}+{length:#x}"
        );
        return std::ptr::null_mut();
    }
    // SAFETY: title_span checked `n` readable page numbers.
    let frames = unsafe { std::slice::from_raw_parts(pages, n) };
    let numbers: Vec<PageNumber> = frames
        .iter()
        .filter_map(|frame| PageNumber::from_frame(*frame as u64).ok())
        .collect();
    if numbers.len() != n {
        return std::ptr::null_mut();
    }
    let probe = std::env::var_os("RIPTIDE_XMEM_SCATTER_PROBE").is_some();
    static PROBED: AtomicBool = AtomicBool::new(false);
    static FIRST_FAIL: AtomicBool = AtomicBool::new(false);
    let first = probe && !PROBED.swap(true, Ordering::Relaxed);
    let map = physical();
    if first {
        eprintln!(
            "XMEM-MAP first address={address:p} n={n} frame={:#x} known={} state={}",
            frames[0],
            map.pages.contains_key(&frames[0]),
            pool_state(address as usize)
        );
    }
    let mut index = 0;
    while index < n {
        let Some((section, first_frame)) = map.pages.get(&frames[index]).cloned() else {
            if probe && !FIRST_FAIL.swap(true, Ordering::Relaxed) {
                let Some(offset) = index.checked_mul(PAGE) else {
                    return std::ptr::null_mut();
                };
                let Some(at_address) = (address as usize).checked_add(offset) else {
                    return std::ptr::null_mut();
                };
                eprintln!(
                    "XMEM-MAP unknown frame={:#x} at={address:p} index={index} state={}",
                    frames[index],
                    pool_state(at_address)
                );
            }
            return std::ptr::null_mut();
        };
        let mut run = 1;
        while index + run < n {
            let Some((next_section, next_index)) = map.pages.get(&frames[index + run]) else {
                break;
            };
            if !Arc::ptr_eq(&section, next_section) || *next_index != first_frame + run {
                break;
            }
            run += 1;
        }
        let Some(offset) = index.checked_mul(PAGE) else {
            return std::ptr::null_mut();
        };
        let Some(at_address) = (address as usize).checked_add(offset) else {
            return std::ptr::null_mut();
        };
        let at = at_address as *mut c_void;
        let map_view = || {
            // SAFETY: the title address and a section we own.
            unsafe {
                MapViewOfFile3(
                    section.handle,
                    GetCurrentProcess(),
                    at as *const c_void,
                    (first_frame * PAGE) as u64,
                    run * PAGE,
                    MEM_REPLACE_PLACEHOLDER,
                    PAGE_READWRITE,
                    std::ptr::null_mut(),
                    0,
                )
            }
        };
        let mut view = map_view();
        if view.Value.is_null() || view.Value != at {
            // The range is a subrange of a larger placeholder (the title's
            // 24 GiB graphics reservation): cut it out first, then map.
            if lazy_mapped_enabled() {
                note_map_generation(at as u64, (run * PAGE) as u64);
            }
            // SAFETY: acts on the placeholder holding `at`.
            unsafe { VirtualFree(at, run * PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) };
            view = map_view();
        }
        if view.Value.is_null() || view.Value != at {
            if probe && !FIRST_FAIL.swap(true, Ordering::Relaxed) {
                eprintln!(
                    "XMEM-MAP view failed at={at:p} frame={first_frame:#x} run={run} view={:p} state={} error={:?}",
                    view.Value,
                    pool_state(at as usize),
                    std::io::Error::last_os_error()
                );
            }
            return std::ptr::null_mut();
        }
        // The section is created with SEC_RESERVE; a mapped view is still
        // reserved until its pages are committed. With lazy backing on, leave
        // them reserved: the first CPU touch (or `ensure_committed`) commits the
        // page while the model stays as mapped as it is today. Off, commit the
        // range now because the title writes through it (DirectStorage first).
        if lazy_mapped_enabled() {
            super::resource_watch::install_handler();
            // Park the physical page for each view placed. If `model_map`
            // below fails (or a later unmap loses the model state), the fault
            // handler can name this page again.
            let mut parked = lazy_mapped()
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            for offset in 0..run {
                parked.insert(
                    address as u64 + (index + offset) as u64 * PAGE as u64,
                    numbers[index + offset],
                );
            }
        } else {
            // SAFETY: `at` is the view just mapped, `run * PAGE` bytes long.
            let committed = unsafe { VirtualAlloc(at, run * PAGE, MEM_COMMIT, PAGE_READWRITE) };
            if committed.is_null() {
                if probe && !FIRST_FAIL.swap(true, Ordering::Relaxed) {
                    eprintln!(
                        "XMEM-MAP commit failed at={at:p} run={run} state={} error={:?}",
                        pool_state(at as usize),
                        std::io::Error::last_os_error()
                    );
                }
                return std::ptr::null_mut();
            }
        }
        index += run;
    }
    drop(map);
    crate::hle::gpu_only::on_pages_mapped(
        address as usize,
        (address as usize).saturating_add(map_bytes as usize),
    );
    if !model_map(address as usize, &numbers) {
        return std::ptr::null_mut();
    }
    // Mapping physical pages decommits whatever anonymous pages were there.
    crate::hle::d3d12_xs::title_pages_replaced(
        address as u64,
        (address as u64).saturating_add(map_bytes as u64),
    );
    note_mapping(
        "XMemMapPhysicalPages",
        address as u64,
        map_bytes as u64,
        address as u64,
    );
    super::resource_watch::on_mapped(address as usize as u64, map_bytes as u64);
    address
}

/// Commit the title's placement range for a descriptor heap. The console
/// backs a placed heap with graphics memory; on the host the reservation must
/// be committed before the title's first descriptor write. Try a plain commit
/// first, then a pagefile-backed section over a placeholder.
/// What of a descriptor heap placement the title can actually write.
///
/// The console heap is larger than the title's backing arena: the placement
/// starts at a real allocation, but the next allocation may begin before
/// `logical` bytes (run 33: 10 MiB backed, the 174 MiB constant resource at
/// +11 MiB). Only the contiguous part owned by the placement allocation is
/// writable shadow; counting a foreign region as committed would arm guards on
/// another resource.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlacementShadow {
    pub backed: u64,
    pub logical: u64,
}

pub fn commit_range(address: u64, size: u64) -> PlacementShadow {
    // Committing/replacing title pages must not race a copy from them.
    let _title_map = crate::hle::title_map::title_map().write();
    fn host_mbi(address: usize) -> Option<MEMORY_BASIC_INFORMATION> {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out structure and its size.
        let read = unsafe {
            VirtualQueryEx(
                GetCurrentProcess(),
                address as *const c_void,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        (read != 0).then_some(info)
    }
    let empty = PlacementShadow {
        backed: 0,
        logical: size,
    };
    let start = address as usize;
    if start == 0 || size == 0 || start >= MAX_ADDRESS as usize {
        return empty;
    }
    let end = start.saturating_add(size as usize);
    let record = reservations().get(&start).copied();
    eprintln!("DESC-HEAP-RESERVE va={start:#x} logical={size} record={record:?}");
    let mut at = start;
    let mut backed = 0usize;
    while at < end {
        let Some(info) = host_mbi(at) else {
            break;
        };
        let region_base = info.BaseAddress as usize;
        let region_size = info.RegionSize;
        let allocation = info.AllocationBase as usize;
        let region_end = region_base.saturating_add(region_size);
        let from = at.max(region_base);
        let to = end.min(region_end);
        if to <= from {
            break;
        }
        // Only regions owned by the allocation that starts at the placement
        // are its shadow. The placement's logical tail may overlap another
        // live allocation; that allocation is not descriptor memory.
        if allocation != start {
            eprintln!(
                "DESC-HEAP-SHADOW stop va={region_base:#x} allocation={allocation:#x} state={:#x} protect={:#x} (not the placement allocation)",
                info.State, info.Protect
            );
            break;
        }
        if info.State == MEM_COMMIT {
            backed += to - from;
        } else if info.State == MEM_RESERVE {
            // A mapped section view is MEM_RESERVE too while its pages are
            // uncommitted; it is not a placeholder to release. Commit it in
            // place like a plain reservation.
            let mapped_view = info.Type == MEM_MAPPED;
            let placeholder = record
                .is_some_and(|record| record.placeholder && record.size == region_size)
                && !mapped_view;
            let ok = if placeholder {
                // The console split a placeholder; release this child and
                // re-reserve its exact range as committed private memory.
                // SAFETY: this child placeholder, which this process created.
                let freed = unsafe { VirtualFree(region_base as *mut c_void, 0, MEM_RELEASE) };
                if freed == 0 {
                    eprintln!(
                        "DESC-HEAP-BACKING placeholder release failed base={region_base:#x} size={region_size:#x} error={:?}",
                        std::io::Error::last_os_error().raw_os_error()
                    );
                    false
                } else {
                    // SAFETY: the exact range, now free.
                    let at2 = unsafe {
                        VirtualAlloc2(
                            GetCurrentProcess(),
                            region_base as *const c_void,
                            region_size,
                            MEM_RESERVE | MEM_COMMIT,
                            PAGE_READWRITE,
                            std::ptr::null_mut(),
                            0,
                        )
                    };
                    if at2.is_null() || at2 as usize != region_base {
                        eprintln!(
                            "DESC-HEAP-BACKING placeholder reserve failed base={region_base:#x} size={region_size:#x} at={at2:p} error={:?}",
                            std::io::Error::last_os_error().raw_os_error()
                        );
                        false
                    } else {
                        if let Some(record) = reservations().get_mut(&region_base) {
                            record.placeholder = false;
                        }
                        model_commit(region_base, region_size);
                        true
                    }
                }
            } else {
                // A plain reservation child: commit it in place.
                // SAFETY: this reserved range.
                let at2 = unsafe {
                    VirtualAlloc2(
                        GetCurrentProcess(),
                        region_base as *const c_void,
                        region_size,
                        MEM_COMMIT,
                        PAGE_READWRITE,
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if at2.is_null() || at2 as usize != region_base {
                    eprintln!(
                        "DESC-HEAP-BACKING plain commit failed base={region_base:#x} size={region_size:#x} at={at2:p} error={:?}",
                        std::io::Error::last_os_error().raw_os_error()
                    );
                    false
                } else {
                    model_commit(region_base, region_size);
                    true
                }
            };
            if !ok {
                break;
            }
            backed += to - from;
        } else {
            break;
        }
        if region_end <= at {
            break;
        }
        at = region_end;
    }
    let backed = backed.min(size as usize) as u64;
    eprintln!("DESC-HEAP-SHADOW va={start:#x} logical={size} backed={backed} record={record:?}");
    if backed == 0 {
        return empty;
    }
    super::resource_watch::on_mapped(start as u64, backed);
    PlacementShadow {
        backed,
        logical: size,
    }
}

/// The result of reserving a descriptor heap placement's full logical range.
#[derive(Clone, Debug, Default)]
pub struct PlacementReserve {
    /// Bytes of `[address, address + size)` now owned by a plain reservation.
    pub reserved: u64,
    /// The first region inside the range that was already allocated, named.
    pub collision: Option<String>,
}

static PLACEMENT_RANGES: OnceLock<Mutex<Vec<(u64, u64)>>> = OnceLock::new();

fn placement_ranges() -> &'static Mutex<Vec<(u64, u64)>> {
    PLACEMENT_RANGES.get_or_init(|| Mutex::new(Vec::new()))
}

/// True when `[address, address + size)` lies wholly inside a reserved
/// descriptor-heap placement range.
pub fn inside_placement(address: u64, size: u64) -> Option<(u64, u64)> {
    let end = address.saturating_add(size);
    placement_ranges()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .copied()
        .find(|(start, length)| address >= *start && end <= start.saturating_add(*length))
}

/// Reserve a descriptor heap placement's whole logical range before anything
/// else can take a range inside it. Free regions are reserved
/// (`MEM_RESERVE`, `PAGE_NOACCESS`); an already allocated region is named as a
/// collision and left alone (the caller must not widen the shadow over it).
pub fn reserve_placement(address: u64, size: u64) -> PlacementReserve {
    // Reserving commits or replaces title pages for a placement.
    let _title_map = crate::hle::title_map::title_map().write();
    let mut result = PlacementReserve::default();
    if address == 0 || size == 0 || address >= MAX_ADDRESS {
        result.collision = Some(format!(
            "invalid placement address={address:#x} size={size}"
        ));
        return result;
    }
    let start = address as usize;
    let end = start.saturating_add(size as usize);
    let mut at = start;
    while at < end {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out structure and its size.
        let read = unsafe {
            VirtualQueryEx(
                GetCurrentProcess(),
                at as *const c_void,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if read == 0 {
            result.collision = Some(format!("query failed at={at:#x}"));
            break;
        }
        let region_base = info.BaseAddress as usize;
        let region_size = info.RegionSize;
        let region_end = region_base.saturating_add(region_size).min(end);
        let from = at.max(region_base);
        if region_end <= from {
            break;
        }
        if info.AllocationBase as usize == start {
            // The placement's own reservation/commit: already ours.
            result.reserved += (region_end - from) as u64;
        } else if info.State == MEM_FREE {
            // SAFETY: a queried free range; reserve it at its exact base.
            let reserved = unsafe {
                VirtualAlloc2(
                    GetCurrentProcess(),
                    from as *const c_void,
                    region_end - from,
                    MEM_RESERVE,
                    PAGE_NOACCESS,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if reserved.is_null() || reserved as usize != from {
                result.collision = Some(format!(
                    "reserve failed base={from:#x} size={:#x} at={reserved:p} error={:?}",
                    region_end - from,
                    std::io::Error::last_os_error().raw_os_error()
                ));
                break;
            }
            result.reserved += (region_end - from) as u64;
        } else {
            result.collision = Some(format!(
                "occupied base={region_base:#x} allocation={:#x} size={region_size:#x} state={:#x} protect={:#x}",
                info.AllocationBase as usize, info.State, info.Protect
            ));
            break;
        }
        at = region_end;
    }
    if result.reserved > 0 {
        placement_ranges()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push((address, result.reserved));
    }
    result
}

extern "system" fn xmem_map_physical_pages(
    address: *mut c_void,
    n: usize,
    pages: *const usize,
) -> *mut c_void {
    let _title_map = crate::hle::title_map::title_map().write();
    map_pages(address, n, pages)
}

extern "system" fn xmem_map_physical_pages_scatter(
    addresses: *const *mut c_void,
    n: usize,
    pages: *const usize,
) -> i32 {
    if addresses.is_null() {
        return 0;
    }
    // Page mappings replace or remove title pages.
    let _title_map = crate::hle::title_map::title_map().write();
    let probe = std::env::var_os("RIPTIDE_XMEM_SCATTER_PROBE").is_some();
    if probe {
        for index in 0..n.min(8) {
            // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
            let (address, page) = unsafe {
                (
                    *addresses.add(index),
                    if pages.is_null() {
                        0
                    } else {
                        *pages.add(index)
                    },
                )
            };
            eprintln!(
                "XMEM-SCATTER i={index} address={address:p} page={page:#x} pages_null={}",
                pages.is_null()
            );
        }
        eprintln!("XMEM-SCATTER n={n}");
    }
    for index in 0..n {
        // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
        let (address, page_value) = unsafe {
            (
                *addresses.add(index),
                if pages.is_null() {
                    0
                } else {
                    *pages.add(index)
                },
            )
        };
        // The reference: a null `pages` array or a page number 0 unmaps; the
        // title clears an address by asking for page 0 at it.
        let page = if page_value == 0 {
            std::ptr::null()
        } else {
            // SAFETY: `pages` is non-null and `index < n`.
            unsafe { pages.add(index) }
        };
        if map_pages(address, 1, page).is_null() {
            if probe {
                eprintln!("XMEM-SCATTER failed i={index} address={address:p} page={page_value:#x}");
            }
            return 0;
        }
    }
    1
}

#[repr(C)]
pub struct BasicInformation {
    host: MEMORY_BASIC_INFORMATION,
    flags: u64,
    tag_code: u32,
    tag: [u8; 4],
}

extern "system" fn xmem_virtual_query(
    process: HANDLE,
    address: *const c_void,
    out: *mut BasicInformation,
) -> i32 {
    if out.is_null() {
        return 0;
    }
    let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
    host_write_buffer(
        "XMemVirtualQuery",
        out as u64,
        std::mem::size_of::<BasicInformation>() as u64,
    );
    // SAFETY: the title passes room for the whole structure.
    unsafe {
        if VirtualQueryEx(process, address, out.cast(), size) == 0 {
            return 0;
        }
        let info = &mut *out;
        info.flags = if info.host.State == MEM_COMMIT {
            GRAPHICS
        } else {
            0
        };
        info.tag_code = 0;
        info.tag = [0; 4];
    }
    1
}

#[repr(C)]
#[derive(Default)]
pub struct WorkingSet {
    title_limit: usize,
    title_used: usize,
    tools_limit: usize,
    tools_used: usize,
    stack_used: u32,
    physical_pages: u32,
    gpu_optimal_limit: usize,
    gpu_optimal_used: usize,
    tools_gpu_optimal_limit: usize,
    tools_gpu_optimal_used: usize,
    kernel_pool_used: u32,
    kernel_pool_limit: u32,
}

extern "system" fn xmem_get_working_set_statistics(_which: u32, out: *mut WorkingSet) -> i32 {
    if out.is_null() {
        return 0;
    }
    host_write_buffer(
        "XMemGetWorkingSetStatistics",
        out as u64,
        std::mem::size_of::<WorkingSet>() as u64,
    );
    let stats = working_set(space().usage());
    // SAFETY: checked non-null; the title passes room for the structure.
    unsafe { out.write(stats) };
    1
}

const TWO_MIB: usize = 2 << 20;

fn transfer_rounded(size: usize) -> Option<usize> {
    if size == 0 {
        return Some(0);
    }
    let rounded = size.checked_add(TWO_MIB - 1)? / TWO_MIB * TWO_MIB;
    Some(rounded)
}

extern "system" fn xmem_transfer_memory(kind: u32, size: usize) -> i32 {
    // 0 is title-to-system; there is no tools memory. Round to 2 MiB and keep
    // the hand-back inside the physical span the title actually owns.
    if kind != 0 {
        return 0;
    }
    let Some(rounded) = transfer_rounded(size) else {
        eprintln!("XMEM-TRANSFER kind=0 size={size} rounds past usize -> 0");
        return 0;
    };
    if rounded == 0 {
        return 1;
    }
    let usage = space().usage();
    let used = usage.physical_pages.in_use.saturating_mul(PAGE as u64);
    let cap = usage.physical_pages.cap.saturating_mul(PAGE as u64);
    if rounded as u64 > used.min(cap) {
        eprintln!("XMEM-TRANSFER kind=0 size={size} rounded={rounded} used={used} cap={cap} -> 0");
        return 0;
    }
    eprintln!("XMEM-TRANSFER kind=0 size={size} rounded={rounded} used={used} cap={cap} -> 1");
    1
}

extern "system" fn xmem_is_tools_mem_available() -> i32 {
    0
}

extern "system" fn xmem_virtual_alloc_export(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protect: u32,
) -> *mut c_void {
    xmem_virtual_alloc(base, size, kind, flags, protect)
}

pub fn module() -> HleModule {
    HleModule {
        dlls: &["xmem.dll"],
        exports: vec![
            HleExport {
                name: "XMemAlloc",
                address: xmem_alloc as *const () as usize,
            },
            HleExport {
                name: "XMemFree",
                address: xmem_free as *const () as usize,
            },
            HleExport {
                name: "XMemAllocDefault",
                address: xmem_alloc_default as *const () as usize,
            },
            HleExport {
                name: "XMemFreeDefault",
                address: xmem_free_default as *const () as usize,
            },
            HleExport {
                name: "XMemIsToolsMemAvailable",
                address: xmem_is_tools_mem_available as *const () as usize,
            },
            HleExport {
                name: "XMemAllocatePhysicalPages",
                address: xmem_allocate_physical_pages as *const () as usize,
            },
            HleExport {
                name: "XMemFreePhysicalPages",
                address: xmem_free_physical_pages as *const () as usize,
            },
            HleExport {
                name: "XMemMapPhysicalPages",
                address: xmem_map_physical_pages as *const () as usize,
            },
            HleExport {
                name: "XMemMapPhysicalPagesScatter",
                address: xmem_map_physical_pages_scatter as *const () as usize,
            },
            HleExport {
                name: "XMemVirtualAlloc",
                address: xmem_virtual_alloc_export as *const () as usize,
            },
            HleExport {
                name: "XMemVirtualQuery",
                address: xmem_virtual_query as *const () as usize,
            },
            HleExport {
                name: "XMemGetWorkingSetStatistics",
                address: xmem_get_working_set_statistics as *const () as usize,
            },
            HleExport {
                name: "XMemTransferMemory",
                address: xmem_transfer_memory as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::VirtualAlloc;

    /// Tests that allocate or free physical pages read the process-wide counts,
    /// so they must not interleave. Each starts from an empty model: the host
    /// may reuse an address a previous test reserved, and a stale region makes
    /// the next reservation only partially cover its range.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn setup() -> std::sync::MutexGuard<'static, ()> {
        let guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        *space() = AddressSpace::new();
        physical().pages.clear();
        reservations().clear();
        lazy_mapped()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        lazy_protect_attempts()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        lazy_stale_attempts()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        guard
    }

    #[test]
    fn a_committed_placement_is_fully_backed() {
        let size = PAGE * 2;
        // SAFETY: a fresh private allocation owned by this test.
        let at = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                size,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        assert!(!at.is_null(), "VirtualAlloc failed");
        let shadow = commit_range(at as u64, size as u64);
        assert_eq!(shadow.backed, size as u64);
        assert_eq!(shadow.logical, size as u64);
        // SAFETY: the allocation above, released once.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_placement_reservation_spans_the_full_range_and_refuses_a_later_request() {
        // The two placement tests share placement_ranges() and each clears
        // it; the xmem test lock keeps them from clearing each other's range.
        let _guard = setup();
        let size = PAGE * 32;
        // SAFETY: a probe allocation owned by this test.
        let probe = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!probe.is_null(), "probe VirtualAlloc failed");
        let base = probe as usize;
        // SAFETY: the probe, released once.
        unsafe { VirtualFree(probe, 0, MEM_RELEASE) };
        let result = reserve_placement(base as u64, size as u64);
        assert_eq!(
            result.reserved, size as u64,
            "collision={:?}",
            result.collision
        );
        assert!(result.collision.is_none());
        assert!(inside_placement((base + PAGE * 4) as u64, PAGE as u64).is_some());
        // A later reservation request inside the range must fail.
        // SAFETY: a request inside a range this test now owns.
        let inside = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                (base + PAGE * 4) as *const c_void,
                PAGE,
                MEM_RESERVE,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(
            inside.is_null(),
            "an allocation inside the placement succeeded"
        );
        // SAFETY: the reservation this test made, released once.
        unsafe { VirtualFree(base as *mut c_void, 0, MEM_RELEASE) };
        placement_ranges()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    #[test]
    fn a_placement_reservation_names_an_existing_allocation_as_a_collision() {
        let _guard = setup();
        let size = PAGE * 32;
        // SAFETY: a probe allocation owned by this test.
        let probe = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!probe.is_null());
        let base = probe as usize;
        // SAFETY: the probe, released once.
        unsafe { VirtualFree(probe, 0, MEM_RELEASE) };
        // Occupy the middle with a private commit; the head stays free.
        let mid = base + PAGE * 8;
        // SAFETY: a private allocation owned by this test.
        let occupied = unsafe {
            VirtualAlloc(
                mid as *mut c_void,
                PAGE * 4,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        assert!(!occupied.is_null());
        let result = reserve_placement(base as u64, size as u64);
        assert!(
            result.collision.is_some(),
            "the occupied region was not named"
        );
        assert!(result.reserved < size as u64);
        // SAFETY: the allocations this test made, released once each.
        unsafe {
            VirtualFree(mid as *mut c_void, 0, MEM_RELEASE);
            VirtualFree(base as *mut c_void, 0, MEM_RELEASE);
        }
        placement_ranges()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    #[test]
    fn the_default_range_is_40_bits() {
        assert_eq!(address_range(0), (1 << 32, (1 << 40) - 1));
    }

    #[test]
    fn the_address_32bit_flag_caps_at_four_gibibytes() {
        assert_eq!(address_range(ADDRESS_32BIT), (0, u32::MAX as usize));
    }

    #[test]
    fn a_page_number_is_sixteen_frames() {
        let page = PageNumber::from_index(1).unwrap();
        assert_eq!(page.frame(), 16);
        assert_eq!(FRAMES, 16);
    }

    #[test]
    fn the_export_layer_covers_the_thirteen_xmem_names() {
        let module = module();
        assert_eq!(module.exports.len(), 13);
        for export in &module.exports {
            assert!(
                crate::bind::claim(export.name).is_some(),
                "{} has no claim",
                export.name
            );
        }
    }

    #[test]
    fn statistics_have_the_console_layout() {
        assert_eq!(std::mem::size_of::<WorkingSet>(), 0x50);
        assert_eq!(std::mem::size_of::<BasicInformation>(), 0x40);
        assert_eq!(std::mem::offset_of!(WorkingSet, gpu_optimal_limit), 0x28);
    }

    #[test]
    fn a_mapped_physical_page_is_writeable() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let mapped = xmem_map_physical_pages(at, 1, &frame);
        assert_eq!(mapped, at, "the page maps at the title address");
        // The section is created with SEC_RESERVE; a reserve-only view faults.
        // Writing proves the mapped range was committed, as the title's
        // DirectStorage write does.
        // SAFETY: the mapping above, one page, owned by this test.
        unsafe {
            (at as *mut u8).write(0x5A);
            assert_eq!((at as *const u8).read(), 0x5A);
            VirtualFree(at, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn a_reserved_section_view_is_committed_in_place() {
        let _guard = setup();
        // SAFETY: a one-page placeholder this test owns.
        let at = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                std::ptr::null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(!at.is_null(), "placeholder VirtualAlloc2 failed");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at, "the section page maps at the placeholder");
        // The section is SEC_RESERVE, so the view reports memory reserved but
        // mapped: exactly the host state a lazily mapped console page keeps.
        let before = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(before.State, MEM_RESERVE);
        assert_eq!(before.Type, MEM_MAPPED);
        assert!(commit_mapped_host_page(at as u64));
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_COMMIT);
        // SAFETY: the view just committed, one page this test owns.
        unsafe {
            (at as *mut u8).write(0x5A);
            assert_eq!((at as *const u8).read(), 0x5A);
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_lazily_mapped_page_commits_from_the_model_and_host_state() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at, "the section page maps at the placeholder");
        // The model maps the page before any host page is committed, exactly
        // as the lazy XMemMapPhysicalPages path leaves it.
        assert!(model_map(
            at as usize,
            &[PageNumber::from_frame(frame as u64).unwrap()]
        ));
        let before = host_state(at as usize).expect("VirtualQuery");
        assert!(lazy_mapped_host_page(before.State, before.Type));
        assert_eq!(
            lazy_mapped_action(query_page(at as u64)),
            LazyMappedAction::Commit,
            "a mapped model is serviced by a host commit"
        );
        assert!(commit_lazy_mapped_page(at as u64));
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_COMMIT);
        // SAFETY: the view above, one page this test owns.
        unsafe {
            (at as *mut u8).write(0x5A);
            assert_eq!((at as *const u8).read(), 0x5A);
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_reserved_model_on_a_reserved_mapped_host_is_committed() {
        let _guard = setup();
        // A placeholder with a model reservation but no model mapping: the
        // exact mismatch the frame-1320 write hit.
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        assert_eq!(query_page(at as u64), riptide_mem::PageState::Reserved);
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        let before = host_state(at as usize).expect("VirtualQuery");
        assert!(lazy_mapped_host_page(before.State, before.Type));
        assert!(commit_lazy_mapped_page(at as u64));
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_COMMIT);
        assert!(matches!(
            query_page(at as u64),
            riptide_mem::PageState::Committed { .. }
        ));
        // SAFETY: the view above, one page this test owns.
        unsafe {
            (at as *mut u8).write(0x5A);
            assert_eq!((at as *const u8).read(), 0x5A);
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_reserved_mapped_view_with_a_free_model_is_not_committed() {
        let _guard = setup();
        // SAFETY: a one-page placeholder this test owns.
        let at = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                std::ptr::null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(!at.is_null(), "placeholder VirtualAlloc2 failed");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        assert_eq!(query_page(at as u64), riptide_mem::PageState::Free);
        assert!(!commit_lazy_mapped_page(at as u64));
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_RESERVE, "the free model stays uncommitted");
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_reserved_model_is_remapped_to_its_parked_physical_page() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        let number = PageNumber::from_frame(frame as u64).unwrap();
        lazy_mapped()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(at as u64, number);
        assert_eq!(query_page(at as u64), riptide_mem::PageState::Reserved);
        assert!(commit_lazy_mapped_page(at as u64));
        match query_page(at as u64) {
            riptide_mem::PageState::Mapped { physical } => {
                assert_eq!(physical, number, "the model maps the parked frame");
            }
            other => panic!("model state after resume is {other:?}"),
        }
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_COMMIT);
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_model_mapped_page_made_readonly_is_written_again_but_only_thrice() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        assert!(model_map(
            at as usize,
            &[PageNumber::from_frame(frame as u64).unwrap()]
        ));
        assert!(commit_mapped_host_page(at as u64));
        for expected in 1..=3 {
            let mut old = 0u32;
            // SAFETY: the view above, one page this test owns.
            let changed = unsafe { VirtualProtect(at, PAGE, PAGE_READONLY, &mut old) };
            assert_ne!(changed, 0);
            assert!(
                lazy_protect_page(at as u64),
                "attempt {expected} restores write access"
            );
            let info = host_state(at as usize).expect("VirtualQuery");
            assert_eq!(info.Protect & 0xFF, PAGE_READWRITE);
        }
        let mut old = 0u32;
        // SAFETY: as above; the fourth attempt is refused, not looped.
        let changed = unsafe { VirtualProtect(at, PAGE, PAGE_READONLY, &mut old) };
        assert_ne!(changed, 0);
        assert!(!lazy_protect_page(at as u64), "gives up after three");
        let info = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(info.Protect & 0xFF, PAGE_READONLY);
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_stale_mapped_rw_page_resumes_after_a_generation_bump_but_caps_after_three() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        assert!(model_map(
            at as usize,
            &[PageNumber::from_frame(frame as u64).unwrap()]
        ));
        assert!(commit_mapped_host_page(at as u64));
        let info = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(info.State, MEM_COMMIT);
        assert_eq!(info.Type, MEM_MAPPED);
        assert_eq!(info.Protect & 0xFF, PAGE_READWRITE);
        let before = map_generation();
        note_map_generation(at as u64, PAGE as u64);
        assert_eq!(map_generation(), before + 1);
        for expected in 1..=3 {
            assert!(lazy_resume_stale(at as u64), "resume {expected}");
        }
        assert!(!lazy_resume_stale(at as u64), "gives up after three");
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_free_mapped_rw_page_does_not_resume() {
        let _guard = setup();
        // SAFETY: a one-page placeholder this test owns.
        let at = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                std::ptr::null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(!at.is_null(), "placeholder VirtualAlloc2 failed");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        assert!(commit_mapped_host_page(at as u64));
        assert_eq!(query_page(at as u64), riptide_mem::PageState::Free);
        assert!(!lazy_resume_stale(at as u64));
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_readonly_mapped_view_with_a_free_model_is_not_protected() {
        let _guard = setup();
        // SAFETY: a one-page placeholder this test owns.
        let at = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                std::ptr::null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(!at.is_null(), "placeholder VirtualAlloc2 failed");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        assert!(commit_mapped_host_page(at as u64));
        let mut old = 0u32;
        // SAFETY: the view above, one page this test owns.
        assert_ne!(
            unsafe { VirtualProtect(at, PAGE, PAGE_READONLY, &mut old) },
            0
        );
        assert!(!lazy_protect_page(at as u64));
        let info = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(info.Protect & 0xFF, PAGE_READONLY, "free stays untouched");
        // SAFETY: the view above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn a_reserved_section_view_unmaps_to_a_placeholder() {
        let _guard = setup();
        // SAFETY: a one-page placeholder this test owns.
        let at = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                std::ptr::null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        assert!(!at.is_null(), "placeholder VirtualAlloc2 failed");
        let section = create_section(PAGE);
        assert!(!section.is_null() && section != INVALID_HANDLE_VALUE);
        // SAFETY: the section and the placeholder above.
        let view = unsafe {
            MapViewOfFile3(
                section,
                GetCurrentProcess(),
                at,
                0,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(view.Value, at);
        // SAFETY: the view just mapped, never committed.
        let unmapped = unsafe {
            UnmapViewOfFile2(
                GetCurrentProcess(),
                MEMORY_MAPPED_VIEW_ADDRESS { Value: at },
                MEM_PRESERVE_PLACEHOLDER,
            )
        };
        assert_ne!(unmapped, 0, "an uncommitted view must still unmap");
        let after = host_state(at as usize).expect("VirtualQuery");
        assert_eq!(after.State, MEM_RESERVE);
        assert_ne!(after.Type, MEM_MAPPED, "the section view is gone");
        // SAFETY: the placeholder above and the section handle.
        unsafe {
            VirtualFree(at, 0, MEM_RELEASE);
            CloseHandle(section);
        }
    }

    #[test]
    fn query_backing_on_a_mapped_page_returns_without_relocking() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        assert_eq!(xmem_map_physical_pages(at, 1, &frame), at);
        let address = at as u64;
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = query_backing(address);
            let _ = sender.send(result);
        });
        // The Mapped arm asks `physical_backing` on the same address space. A
        // regression that re-takes the lock while the first guard is alive
        // deadlocks here; fail the run instead of hanging the harness.
        match receiver.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(result) => assert!(result.is_some(), "the mapped page has a backing"),
            Err(_) => {
                eprintln!("query_backing deadlocked on a mapped page");
                std::process::exit(101);
            }
        }
        assert!(worker.join().is_ok());
        // SAFETY: the placeholder above, released once.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    #[test]
    fn write_and_read_round_trip_through_the_page_table() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        assert_eq!(xmem_map_physical_pages(at, 1, &frame), at);
        let data = [0x11u8, 0x22, 0x33, 0x44];
        assert!(write(at as u64, &data));
        let mut out = [0u8; 4];
        assert!(read(at as u64, &mut out));
        assert_eq!(out, data);
        // SAFETY: the placeholder above, released once.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_scatter_with_page_zero_unmaps() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a 64 KiB placeholder");
        let addresses = [at];
        let pages = [frame];
        assert_eq!(
            xmem_map_physical_pages_scatter(addresses.as_ptr(), 1, pages.as_ptr()),
            1
        );
        assert!(matches!(
            space().query(at as u64),
            riptide_mem::PageState::Mapped { .. }
        ));
        // The title clears an address by asking for page number 0 there; the
        // reference unmaps (XMemMapPhysicalPagesScatter's page 0).
        let cleared = [0usize];
        assert_eq!(
            xmem_map_physical_pages_scatter(addresses.as_ptr(), 1, cleared.as_ptr()),
            1
        );
        assert!(!matches!(
            space().query(at as u64),
            riptide_mem::PageState::Mapped { .. }
        ));
        // A null `pages` array unmaps too, and an already-clear page is not a
        // failure.
        assert_eq!(
            xmem_map_physical_pages_scatter(addresses.as_ptr(), 1, std::ptr::null()),
            1
        );
        // SAFETY: the placeholder above, released once.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_live_view_at_a_wrong_address_is_an_error() {
        let _guard = setup();
        let mut count = 2usize;
        let mut frames = [0usize; 2];
        assert_eq!(
            xmem_allocate_physical_pages(0, &mut count, frames.as_mut_ptr()),
            1
        );
        let at = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE * 2,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!at.is_null(), "a two-page placeholder");
        assert_eq!(xmem_map_physical_pages(at, 2, frames.as_ptr()), at);
        // `at + PAGE` is inside the live two-page view, not its base. The
        // host refuses to unmap it, and the view is still there: that is a
        // failure, not an absent view.
        let error = unmap_frames(at as u64 + PAGE as u64, 1).unwrap_err();
        assert!(error.contains("UnmapViewOfFile2"), "{error}");
        assert_eq!(unmap_frames(at as u64, 2), Ok(()));
        // SAFETY: the placeholder above, released once.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    #[test]
    fn unmapping_a_released_range_twice_is_not_a_failure() {
        let _guard = setup();
        // The last modeled page is above the host's highest queryable address,
        // so `VirtualQuery` there fails and the range reads as absent.
        let at = (MAX_ADDRESS - PAGE as u64) as usize;
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        let page = PageNumber::from_frame(frame as u64).unwrap();
        assert!(model_map(at, &[page]));
        assert!(matches!(
            space().query(at as u64),
            riptide_mem::PageState::Mapped { .. }
        ));
        // The first unmap releases the model range; the host has no view.
        assert_eq!(unmap_frames(at as u64, 1), Ok(()));
        assert!(!matches!(
            space().query(at as u64),
            riptide_mem::PageState::Mapped { .. }
        ));
        // The second unmap finds the range fully released and must stay quiet.
        assert_eq!(unmap_frames(at as u64, 1), Ok(()));
    }

    #[test]
    fn only_a_zero_size_title_to_system_transfer_succeeds() {
        let _guard = setup();
        assert_eq!(xmem_transfer_memory(0, 0), 1);
        assert_eq!(xmem_transfer_memory(2, 0), 0);
        assert_eq!(xmem_transfer_memory(0, 4096), 0);
    }

    #[test]
    fn profile_selection_and_stats_use_the_budget_caps() {
        let mut low = AddressSpace::with_budget(budget_from(Some("low-memory")));
        low.allocate_physical(1).expect("one low-memory page");
        let low = working_set(low.usage());
        assert_eq!(low.title_limit, 7 << 30);
        assert_eq!(low.gpu_optimal_limit, 7 << 30);
        assert_eq!(low.physical_pages, 1);
        assert_eq!(low.title_used, PAGE);
        assert_eq!(low.gpu_optimal_used, PAGE);

        let default = working_set(AddressSpace::with_budget(budget_from(None)).usage());
        assert_eq!(default.title_limit, (10 << 30) + (3 << 29));
        assert_eq!(default.gpu_optimal_limit, 10 << 30);
        assert_eq!(default.title_used, 0);
    }

    #[test]
    fn profile_names_select_default_or_low_memory() {
        assert_eq!(
            AddressSpace::with_budget(budget_from(Some("low-memory")))
                .usage()
                .profile
                .name(),
            "LowMemory"
        );
        assert_eq!(
            AddressSpace::with_budget(budget_from(Some("LOW_MEMORY")))
                .usage()
                .profile
                .name(),
            "LowMemory"
        );
        assert_eq!(
            AddressSpace::with_budget(budget_from(Some("default")))
                .usage()
                .profile
                .name(),
            "Default"
        );
        assert_eq!(
            AddressSpace::with_budget(budget_from(None))
                .usage()
                .profile
                .name(),
            "Default"
        );
    }

    #[test]
    fn a_transfer_rounds_to_two_mib_and_stays_within_the_used_span() {
        let _guard = setup();
        let mut frames = vec![0usize; 32];
        let mut count = frames.len();
        assert_eq!(
            xmem_allocate_physical_pages(0, &mut count, frames.as_mut_ptr()),
            1
        );
        assert_eq!(xmem_transfer_memory(0, 4096), 1);
        assert_eq!(xmem_transfer_memory(0, 64 << 20), 0);
        assert_eq!(xmem_free_physical_pages(count, frames.as_ptr()), 1);
    }

    #[test]
    fn a_rejected_free_keeps_the_section_for_a_later_map() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        let first = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!first.is_null(), "a 64 KiB placeholder");
        assert_eq!(xmem_map_physical_pages(first, 1, &frame), first);
        // The page is still mapped, so the model rejects the free. The backing
        // must survive the rejection.
        assert_eq!(xmem_free_physical_pages(1, &frame), 0);
        let second = xmem_virtual_alloc(
            std::ptr::null_mut(),
            PAGE,
            PAGES_64K | MEM_RESERVE,
            0,
            PAGE_READWRITE,
        );
        assert!(!second.is_null(), "a second 64 KiB placeholder");
        assert_eq!(
            xmem_map_physical_pages(second, 1, &frame),
            second,
            "the section survives a rejected free"
        );
        // SAFETY: the two placeholders above, released once each.
        unsafe {
            VirtualFree(first, 0, MEM_RELEASE);
            VirtualFree(second, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn a_valid_free_removes_the_section() {
        let _guard = setup();
        let mut count = 1usize;
        let mut frame = 0usize;
        assert_eq!(xmem_allocate_physical_pages(0, &mut count, &mut frame), 1);
        assert_ne!(frame, 0);
        assert!(physical().pages.contains_key(&frame));
        assert_eq!(xmem_free_physical_pages(1, &frame), 1);
        assert!(
            !physical().pages.contains_key(&frame),
            "a valid free removes the section"
        );
    }

    #[test]
    fn a_failed_section_returns_the_budgeted_pages() {
        let _guard = setup();
        let before = space().usage().physical_pages.in_use;
        SECTION_FAILURE.store(true, Ordering::Release);
        let mut count = 1usize;
        let mut frame = usize::MAX;
        let result = xmem_allocate_physical_pages(0, &mut count, &mut frame);
        SECTION_FAILURE.store(false, Ordering::Release);
        assert_eq!(result, 0, "a failed section reports failure");
        assert_eq!(count, 0);
        assert_eq!(
            space().usage().physical_pages.in_use,
            before,
            "the budgeted pages return when the section cannot be created"
        );
    }
    #[test]
    fn a_free_count_that_overflows_the_span_is_refused() {
        let _guard = setup();
        let frame = 0usize;
        assert_eq!(xmem_free_physical_pages(usize::MAX, &frame), 0);
    }

    #[test]
    fn a_free_pointer_outside_the_readable_range_is_refused() {
        let _guard = setup();
        let page = 0x0000_7000_0000_0000usize;
        assert_eq!(xmem_free_physical_pages(1, &page), 0);
    }

    #[test]
    fn a_copy_batch_count_that_cannot_be_read_is_refused() {
        let _guard = setup();
        let range = PageRange {
            kind: 3,
            start: 0,
            count: 1,
        };
        let batch = PageBatch {
            destination: 0x2000,
            count: 1,
            _pad: 0,
            ranges: &range,
        };
        let error = copy_page_mappings(u32::MAX, &batch, 0, 0, 0).unwrap_err();
        assert!(error.contains("refused"), "{error}");
    }

    #[test]
    fn an_allocate_waits_for_an_in_flight_free() {
        let _guard = setup();
        let free_window = physical_ops();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let mut count = 1usize;
            let mut frame = 0usize;
            let result = xmem_allocate_physical_pages(0, &mut count, &mut frame);
            done_tx.send((result, frame)).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err(),
            "an allocate must not enter the model while a free is between its two steps"
        );
        drop(free_window);
        let (result, frame) = done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the allocate completes after the free closes");
        assert_eq!(result, 1);
        assert_ne!(frame, 0);
        assert_eq!(xmem_free_physical_pages(1, &frame), 1);
        worker.join().unwrap();
    }
}

#[cfg(test)]
mod page_mapping_tests {
    use super::*;

    #[test]
    fn the_batch_decodes_and_fails_by_name() {
        let range = PageRange {
            kind: 0,
            start: 1,
            count: 1,
        };
        let batch = PageBatch {
            destination: 0x1000,
            count: 1,
            _pad: 0,
            ranges: &range,
        };
        // A null batch array is refused.
        assert!(copy_page_mappings(1, std::ptr::null(), 0, 0, 0).is_err());
        // A range outside the pool is refused by name.
        let error = copy_page_mappings(1, &batch, 0, 0, 0).unwrap_err();
        assert!(error.contains("outside the"), "{error}");
        // Kind 3 is the console's no-op and succeeds without touching memory.
        let noop = PageRange {
            kind: 3,
            start: 0,
            count: 4,
        };
        let batch = PageBatch {
            destination: 0x2000,
            count: 1,
            _pad: 0,
            ranges: &noop,
        };
        copy_page_mappings(1, &batch, 0, 0, 0).unwrap();
        // An unknown kind is refused by name.
        let bad = PageRange {
            kind: 9,
            start: 0,
            count: 1,
        };
        let batch = PageBatch {
            destination: 0x3000,
            count: 1,
            _pad: 0,
            ranges: &bad,
        };
        let error = copy_page_mappings(1, &batch, 0, 0, 0).unwrap_err();
        assert!(error.contains("kind 9"), "{error}");
    }
}
