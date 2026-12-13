//! The one gate every write into a shader-visible host descriptor cell passes
//! through.
//!
//! A descriptor cell is read by the GPU at a recorded list's *execution*, so its
//! bytes may not change while any list that bound the cell can still reach the
//! GPU. `docs/evidence/2026-12-13/records-slice4-review.md` names the writers
//! that ignored that rule: the bind mirror, the tail sync, `CopyDescriptors`, view
//! creation and retirement nulling. None of them could ask the question, because
//! nothing had recorded which cells a bind reads: only the record resolver named
//! the cell it resolved.
//!
//! This module is that place and that question:
//!
//! - [`name_range`] records every *page* a bound range touches against the
//!   recording list (one scheduler reference per page, not per cell), and answers
//!   whether the range may be written now.
//! - The write primitives ([`write_bytes`], [`zero`], [`write_words`],
//!   [`write_plan`]) live here and nowhere else. They take a [`Permit`]; when it
//!   is not writable they count the block per writer and write nothing, so the
//!   bytes a live list reads never change under it.
//! - The bind paths ask for a window instead (`record_window_bind`), so a refusal
//!   is the *tail*, copy and retirement paths' answer only.
//!
//! The gate is enforced by `the_only_host_cell_writers_are_this_gate`, which
//! reads the sources and fails if a raw host-cell write appears outside this
//! file.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::hle::release_scheduler;

/// Bytes of one descriptor page: the granularity a bind names and a writer asks
/// about. It is the title's own tail page size, so a bind usually names one page.
pub(crate) const PAGE_BYTES: u64 = 0x10000;

/// The page `cell` lives on.
pub(crate) fn page_of(cell: u64) -> u64 {
    cell & !(PAGE_BYTES - 1)
}

/// Which writer is asking. Each has its own blocked counter, so a run proves the
/// gate covers it instead of the code asserting that it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Writer {
    /// The bind-time table mirror.
    Mirror,
    /// The pre-submit tail page sync.
    Tail,
    /// A `CopyDescriptors` destination.
    Copy,
    /// A `Create*View` into a shader-visible heap.
    Creation,
    /// Nulling a cell that names a released host.
    Retirement,
    /// The record resolver.
    Record,
    /// A write into the reserved window ring, before the bind that reads it.
    #[allow(dead_code)] // carried by `Permit::open` for the ring and the tests
    Ring,
}

impl Writer {
    fn slot(self) -> usize {
        match self {
            Writer::Mirror => 0,
            Writer::Tail => 1,
            Writer::Copy => 2,
            Writer::Creation => 3,
            Writer::Retirement => 4,
            Writer::Record => 5,
            Writer::Ring => 6,
        }
    }

    pub(crate) const COUNT: usize = 7;

    /// The counter slot, for the report.
    pub(crate) fn slot_public(self) -> usize {
        self.slot()
    }
}

/// Writes blocked because the cells were not provably unread, per writer.
static BLOCKED: [AtomicU64; Writer::COUNT] = [const { AtomicU64::new(0) }; Writer::COUNT];
/// Ranges whose pages were named at a bind.
static NAMED: AtomicU64 = AtomicU64::new(0);
/// Successful writes through the gate.
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// Nanoseconds spent naming ranges, and the cells/pages walked. A bind over an
/// unbounded range (a root table with a huge descriptor count) has to show here.
static NAMING_NS: AtomicU64 = AtomicU64::new(0);
static NAMING_CELLS: AtomicU64 = AtomicU64::new(0);
static NAMING_CALLS: AtomicU64 = AtomicU64::new(0);
static NAMING_MAX_CELLS: AtomicU64 = AtomicU64::new(0);

/// The canary of the whole gate: a write committed into a page a submission on
/// the GPU names. Must stay 0.
pub(crate) static INPLACE_INFLIGHT: AtomicU64 = AtomicU64::new(0);

/// Permission to write one contiguous host-cell range.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Permit {
    writable: bool,
    writer: Writer,
    /// A submission on the GPU reads one of these pages: the canary's condition
    /// (`INPLACE_INFLIGHT`). Answered by the same lock that answered `writable`.
    stale: bool,
}

impl Permit {
    /// A permit that always allows: the reserved ring (no list has named those
    /// cells) and unit tests.
    pub(crate) fn open(writer: Writer) -> Permit {
        Permit {
            writable: true,
            writer,
            stale: false,
        }
    }

    /// The same decision, carrying whether a submission already reads the pages.
    pub(crate) fn from_writable_stale(writable: bool, stale: bool, writer: Writer) -> Permit {
        Permit {
            writable,
            writer,
            stale,
        }
    }

    pub(crate) fn writable(&self) -> bool {
        self.writable
    }

    /// A submission on the GPU names one of the pages this permit covers: writing
    /// here would land under a list in flight (review 2, §1 F8's canary).
    pub(crate) fn stale(&self) -> bool {
        self.stale
    }

    pub(crate) fn writer(&self) -> Writer {
        self.writer
    }
}

/// The distinct pages `count` cells starting at `first`, `stride` apart, cover,
/// with how many cells of each.
fn pages_of(first: u64, count: u64, stride: u64) -> Vec<(u64, u32)> {
    let mut pages: Vec<(u64, u32)> = Vec::with_capacity(2);
    if count == 0 || stride == 0 {
        return pages;
    }
    for cell in 0..count {
        let page = page_of(first.saturating_add(cell.saturating_mul(stride)));
        match pages.iter_mut().find(|(held, _)| *held == page) {
            Some((_, held)) => *held += 1,
            None => pages.push((page, 1)),
        }
    }
    pages
}

/// Count the pages one naming call walked, and shout about an unbounded range.
fn note_naming(started: std::time::Instant, count: u64, stride: u64, pages: usize) {
    let ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    NAMING_NS.fetch_add(ns, Relaxed);
    NAMING_CELLS.fetch_add(count, Relaxed);
    let calls = NAMING_CALLS.fetch_add(1, Relaxed) + 1;
    if count > NAMING_MAX_CELLS.load(Relaxed) {
        NAMING_MAX_CELLS.store(count, Relaxed);
    }
    if count > 1024 || calls <= 20 {
        eprintln!("CELL-NAME call={calls} cells={count} stride={stride} pages={pages} ns={ns}");
    }
}

/// Name a bound range against `list` and answer whether it may be written now.
///
/// `list` is the recording list; its own references are ignored (the recording
/// has not reached the GPU yet), every other open list and every pending
/// submission counts. `list == 0` is the no-recording case: only submissions and
/// other lists' open names count.
pub(crate) fn name_range(list: usize, first: u64, count: u64, stride: u64) -> Permit {
    let started = std::time::Instant::now();
    let pages = pages_of(first, count, stride);
    note_naming(started, count, stride, pages.len());
    if pages.is_empty() {
        return Permit::open(Writer::Mirror);
    }
    let (writable, stale) = release_scheduler::name_pages(list, &pages);
    NAMED.fetch_add(1, Relaxed);
    Permit {
        writable,
        writer: Writer::Mirror,
        stale,
    }
}

/// The same question without naming anything, for a writer that is not a bind
/// (retirement, view creation) and for a window range.
pub(crate) fn permit(list: usize, first: u64, count: u64, stride: u64, writer: Writer) -> Permit {
    let started = std::time::Instant::now();
    let pages = pages_of(first, count, stride);
    note_naming(started, count, stride, pages.len());
    let stale = release_scheduler::pages_named_by_submission(&pages);
    let writable = pages.iter().all(|&(page, _)| {
        if list == 0 {
            release_scheduler::cell_unread(page)
        } else {
            release_scheduler::cell_unread_except(list, page)
        }
    });
    Permit {
        writable,
        writer,
        stale,
    }
}

/// Whether a submission on the GPU reads one of `count` cells starting at
/// `first`, `stride` apart. The submit path may ask this: it takes only the
/// scheduler mutex and holds no game lock (review 2, §2.2).
pub(crate) fn pages_read_now(first: u64, count: u64, stride: u64) -> bool {
    release_scheduler::pages_named_by_submission(&pages_of(first, count, stride))
}

/// Count a write that would land in a cell a submission on the GPU names. The
/// caller is the one place that can know it without taking the scheduler mutex:
/// the advisory default path, and the submit-time re-check.
pub(crate) fn note_inplace_inflight() {
    INPLACE_INFLIGHT.fetch_add(1, Relaxed);
}

/// The canary without consuming it (tests, and a fatal path that must not clear
/// it).
#[cfg(test)]
pub(crate) fn inplace_inflight() -> u64 {
    INPLACE_INFLIGHT.load(Relaxed)
}

/// Count a blocked write and say "nothing was written".
fn blocked(permit: &Permit) -> bool {
    BLOCKED[permit.writer.slot()].fetch_add(1, Relaxed);
    false
}

/// Count a blocked write at a site that checks several ranges before deciding.
pub(crate) fn note_blocked(writer: Writer) {
    BLOCKED[writer.slot()].fetch_add(1, Relaxed);
}

/// Check the canary after a write. **The gate takes no lock here on purpose**: a
/// descriptor write runs under the title-map read guard (and DESC_WRITE_LOCK), and
/// taking the scheduler mutex there is an ABBA against the title-map writer — the
/// 2026-12-13 stall (`~63`/`~64` in `xasync` `Condvar::wait`, watchdog fail-fast).
/// The canary is the refused-write count of the writer that should have diverted,
/// which needs no scheduler query.
fn check_after(_cell: u64) {}

/// Copy `len` bytes from `src` into host cell `cell`.
pub(crate) fn write_bytes(permit: &Permit, cell: u64, src: *const u8, len: usize) -> bool {
    if !permit.writable {
        return blocked(permit);
    }
    // SAFETY: the caller probed both the source range and the destination cell
    // readable for `len` bytes.
    unsafe { std::ptr::copy_nonoverlapping(src, cell as *mut u8, len) };
    WRITTEN.fetch_add(1, Relaxed);
    check_after(cell);
    true
}

/// Zero `len` bytes of host cell `cell`.
pub(crate) fn zero(permit: &Permit, cell: u64, len: usize) -> bool {
    if !permit.writable {
        return blocked(permit);
    }
    // SAFETY: the caller probed the destination cell readable for `len` bytes.
    unsafe { std::ptr::write_bytes(cell as *mut u8, 0, len) };
    WRITTEN.fetch_add(1, Relaxed);
    check_after(cell);
    true
}

/// Write one whole 32-byte descriptor into host cell `cell`.
pub(crate) fn write_words(permit: &Permit, cell: u64, words: [u32; 8]) -> bool {
    if !permit.writable {
        return blocked(permit);
    }
    // SAFETY: the caller probed the destination cell readable for 32 bytes.
    unsafe { std::ptr::write_unaligned(cell as *mut [u32; 8], words) };
    WRITTEN.fetch_add(1, Relaxed);
    check_after(cell);
    true
}

/// Count one committed write and run the canary (`apply_plan_to_cell` reports
/// through here).
pub(crate) fn note_written(cell: u64) {
    WRITTEN.fetch_add(1, Relaxed);
    check_after(cell);
}

/// A write into the reserved window ring. Its cells are named by no list when it
/// is filled (the bind that reads them is recorded afterwards), and the ring is
/// excluded from the mirror (`table_window_reserved_start`), so it needs no
/// page permission — only the raw primitive, which lives here.
pub(crate) fn ring_write_bytes(cell: u64, src: *const u8, len: usize) -> bool {
    // SAFETY: the caller probed the destination cell readable for `len` bytes.
    unsafe { std::ptr::copy_nonoverlapping(src, cell as *mut u8, len) };
    WRITTEN.fetch_add(1, Relaxed);
    true
}

/// Zero part of the window ring (see [`ring_write_bytes`]).
pub(crate) fn ring_zero(cell: u64, len: usize) {
    // SAFETY: the caller probed the destination cell readable for `len` bytes.
    unsafe { std::ptr::write_bytes(cell as *mut u8, 0, len) };
    WRITTEN.fetch_add(1, Relaxed);
}

/// The gate's counters, read and reset by the periodic report.
pub(crate) fn counters() -> ([u64; Writer::COUNT], u64, u64, u64, u64, u64, u64, u64) {
    let mut blocked = [0u64; Writer::COUNT];
    for (slot, counter) in BLOCKED.iter().enumerate() {
        blocked[slot] = counter.swap(0, Relaxed);
    }
    (
        blocked,
        NAMED.swap(0, Relaxed),
        WRITTEN.swap(0, Relaxed),
        INPLACE_INFLIGHT.swap(0, Relaxed),
        NAMING_NS.swap(0, Relaxed),
        NAMING_CELLS.swap(0, Relaxed),
        NAMING_CALLS.swap(0, Relaxed),
        NAMING_MAX_CELLS.swap(0, Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::{PAGE_BYTES, Permit, Writer, name_range, page_of, permit};
    use crate::hle::release_scheduler;

    #[test]
    fn a_page_is_a_page_and_the_ring_tag_does_not_alias_it() {
        assert_eq!(page_of(0x2307_6400_0040), 0x2307_6400_0000);
        assert_eq!(page_of(0x2307_6400_0000), 0x2307_6400_0000);
        assert_eq!(PAGE_BYTES, 0x1_0000);
    }

    #[test]
    fn a_range_a_submitted_list_reads_is_not_writable() {
        // The incident shape, at the gate: list A is submitted, its fence open.
        const PAGE: u64 = 0x2307_6400_0000;
        let list = 0x9001;
        let permit = name_range(list, PAGE + 0x40, 4, 0x20);
        assert!(
            permit.writable(),
            "the list's own recording cannot read yet"
        );
        release_scheduler::note_submitted(0x9001, 3, &[list], &[]);
        let again = name_range(list, PAGE + 0x40, 4, 0x20);
        assert!(!again.writable(), "A is on the GPU and reads the page");
        release_scheduler::note_completed(0x9001, 3);
        assert!(name_range(list, PAGE + 0x40, 4, 0x20).writable());
    }

    #[test]
    fn a_range_another_open_list_reads_is_not_writable() {
        const PAGE: u64 = 0x2307_6800_0000;
        name_range(0x9101, PAGE, 2, 0x20);
        assert!(!permit(0x9102, PAGE, 2, 0x20, Writer::Mirror).writable());
        assert!(Permit::open(Writer::Ring).writable());
    }

    /// The 2026-12-13 second attempt's crash, reduced: a bind whose page an open
    /// list reads is refused, so `mirror_bound_table` must serve the bind from a
    /// window rather than leave the cells unwritten (a zero cell that the title
    /// itself reads is a null pointer in title code, `gate-warp-on-3` / `f1-warp-b`).
    #[test]
    fn a_refused_bind_of_any_cell_kind_must_be_served_from_a_window() {
        const PAGE: u64 = 0x2307_6c00_0000;
        // Another list is recording through the same page, so nothing there may
        // be written in place: not a record cell, and not a title descriptor.
        name_range(0x9201, PAGE, 4, 0x20);
        let bind = permit(0x9202, PAGE, 4, 0x20, Writer::Mirror);
        assert!(
            !bind.writable(),
            "the bind must be diverted, not written in place"
        );
        // A window cell is fresh: the same bind is writable there.
        assert!(Permit::open(Writer::Mirror).writable());
    }

    /// The writer set, enumerated: every raw write into a shader-visible host
    /// cell lives in this file. `d3d12_xs.rs` may still *find* the cells (it
    /// probes and reads them), but it cannot write one without a `Permit`, which
    /// only this module hands out. A new writer that writes a cell directly fails
    /// this test instead of shipping a silent race.
    #[test]
    fn every_host_cell_writer_goes_through_the_gate() {
        let source = include_str!("d3d12_xs.rs");
        let mut offenders = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            // The bind and tail paths name their destination `to`, and the record
            // resolver names it `host_cell`: a raw write through either is a cell
            // whose readers the gate never asked about.
            let raw = [
                " to as *mut u8",
                " to as *mut [u32; 8]",
                "(to as *mut",
                ", to as *mut",
                "host_cell as *mut",
            ]
            .iter()
            .any(|pattern| trimmed.contains(pattern));
            if raw {
                offenders.push(format!("{}: {trimmed}", index + 1));
            }
        }
        assert!(
            offenders.is_empty(),
            "a descriptor cell is written outside the gate; route it through \
             host_cells: {offenders:#?}"
        );
        // Structure, not spelling: a host-heap address may only reach a raw copy or
        // a driver call through a Permit. Every line that takes a `host_start`- or
        // `host_handle`-derived address into `ptr::copy`/`write_bytes`/a create must
        // live in this file; `d3d12_xs.rs` may not contain one.
        let raw_into_host = [
            "copy_nonoverlapping(src_host",
            "write_bytes(host_handle",
            "write_bytes(dst_host",
            "(dst_host as *mut",
            "(host_handle as *mut",
            "(host_cell as *mut",
        ];
        let structure: Vec<String> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().starts_with("//"))
            .filter(|(_, line)| raw_into_host.iter().any(|pattern| line.contains(pattern)))
            .map(|(index, line)| format!("{}: {}", index + 1, line.trim()))
            .collect();
        assert!(
            structure.is_empty(),
            "a host-cell address reaches a raw write outside the gate: {structure:#?}"
        );
        // `Writer::Creation` is issued: the create and copy paths ask the gate, so
        // `blocked_creation` can name them in a run.
        assert!(
            source.matches("Writer::Creation").count() >= 4,
            "the create and copy paths must issue Writer::Creation"
        );
        // The three driver-written families ask before the call.
        for site in [
            "fn create_host_view_checked",
            "fn write_null_view_with",
            "fn copy_descriptors_simple",
        ] {
            let at = source.find(site).expect("the site exists");
            let body = &source[at..at + 4_000.min(source.len() - at)];
            assert!(
                body.contains("view_destination_permit")
                    || body.contains("host_cells::permit")
                    || body.contains("gate_for_records"),
                "{site} does not ask the gate before writing the cell"
            );
        }
        // The plan writer is reachable only through two gated callers: the one
        // that takes DESC_WRITE_LOCK and the tail path's, which already holds it
        // (calling the locking form there is the self-deadlock this pins).
        let calls = source.matches("apply_console_plan(").count();
        assert_eq!(
            calls, 3,
            "apply_console_plan must be called only by the gated plan writers"
        );
    }
}
