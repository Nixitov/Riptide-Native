//! When may a host resource whose console range a newer placement covers be
//! released? Only when no list that recorded a reference to it can still reach
//! the GPU, and every submission that named it has completed.
//!
//! This is pure bookkeeping: queue identities are opaque numbers, fence values
//! are the values `GetCompletedValue` reports, and lists are opaque numbers.
//! The caller stamps references at record time, submits with the real fence
//! value, and reports completed values as it observes them. A queue whose fence
//! is never observed leaves its submissions pending, so its hosts are never
//! released: failing closed is the whole point (screen-addr-b8 hung the GPU).
//!
//! Semantics, in order:
//! - a reference `note_reference(list, host)` makes `list` name `host` until it
//!   is submitted (or reset: a reset list still names it, because the reset may
//!   be followed by a submit that the GPU has not seen yet);
//! - `note_submitted(queue, fence, lists, hosts)` moves each named list's hosts
//!   into a submission stamped with the queue's real fence value;
//! - `note_completed(queue, value)` drops the submissions whose fence that
//!   value covers;
//! - `releasable(host)` is true only when no list names it and no submission
//!   that named it is still pending, and at least one completion has been
//!   observed at all.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// One list that can still reach the GPU.
#[derive(Default)]
struct OpenList {
    hosts: HashSet<u64>,
    /// Host descriptor pages this list bound, and how many cells of each. A
    /// bind names every page its range touches, so a writer can ask whether
    /// anything that may still read the page is in flight (`descriptor cells`).
    cells: HashMap<u64, u32>,
}

/// One `ExecuteCommandLists` (or one of our internal copies): the hosts it can
/// reach, and the fence value that proves it finished.
struct Submission {
    queue: u64,
    fence: u64,
    hosts: HashSet<u64>,
    /// Descriptor-cell pages the executed lists bound.
    cells: HashMap<u64, u32>,
}

#[derive(Default)]
pub(crate) struct Scheduler {
    open: HashMap<u64, OpenList>,
    pending: Vec<Submission>,
    /// Highest completed fence value seen per queue (monotonic).
    completed: HashMap<u64, u64>,
    /// A fence value has been observed at all. Until then nothing is provably
    /// finished, so nothing is released.
    observed: bool,
    /// Diagnostics only.
    submissions: u64,
    /// Hosts whose title Release was deferred until their fences complete.
    deferred: HashSet<u64>,

    /// Every descriptor-cell page any open list or pending submission names,
    /// with the number of references to it. A page at 0 is read by nothing that
    /// can still reach the GPU, so its cells may be rewritten in place.
    cell_reads: HashMap<u64, u32>,
}

impl Scheduler {
    /// `list` recorded a reference to `host`.
    pub(crate) fn note_reference(&mut self, list: u64, host: u64) {
        if list == 0 || host == 0 {
            return;
        }
        self.open.entry(list).or_default().hosts.insert(host);
    }

    /// `list` bound descriptor cells on each of `pages` (`count` cells of the
    /// page). The page counts, not the cells: a bind is one range, and a page
    /// is the granularity at which the GPU reads a heap. Naming-only form, used by
    /// tests; production binds use [`name_cell_pages`](Self::name_cell_pages).
    #[cfg(test)]
    pub(crate) fn note_cell_pages(&mut self, list: u64, pages: &[(u64, u32)]) {
        if list == 0 || pages.is_empty() {
            return;
        }
        let open = self.open.entry(list).or_default();
        for &(page, count) in pages {
            if count == 0 {
                continue;
            }
            *open.cells.entry(page).or_insert(0) += count;
            *self.cell_reads.entry(page).or_insert(0) += count;
        }
    }

    /// Nothing that can still reach the GPU names `page`: every cell of it may
    /// be rewritten in place.
    pub(crate) fn cell_unread(&self, page: u64) -> bool {
        self.cell_reads.get(&page).copied().unwrap_or(0) == 0
    }

    /// The same, ignoring `list`'s own open references: a list that is about to
    /// be submitted has not reached the GPU yet, so its own names cannot read
    /// the cell it is about to write. Pending submissions still count.
    pub(crate) fn cell_unread_except(&self, list: u64, page: u64) -> bool {
        let mine = self
            .open
            .get(&list)
            .and_then(|open| open.cells.get(&page).copied())
            .unwrap_or(0);
        let total = self.cell_reads.get(&page).copied().unwrap_or(0);
        total.saturating_sub(mine) == 0
    }

    /// A submission on the GPU names `page` (not merely an open list). Tests use
    /// it to assert the naming; production asks `pages_named_by_submission`.
    #[cfg(test)]
    pub(crate) fn cell_named_by_submission(&self, page: u64) -> bool {
        self.pending
            .iter()
            .any(|submission| submission.cells.contains_key(&page))
    }

    /// `list` was reset. Its recording is destroyed, so nothing it named can be
    /// executed any more: the names are dropped. A *submitted* recording is
    /// already in `pending` and is untouched, which is what keeps a reset list's
    /// earlier work alive.
    pub(crate) fn note_reset(&mut self, list: u64) {
        let Some(open) = self.open.remove(&list) else {
            return;
        };
        for (page, count) in open.cells {
            let entry = self.cell_reads.entry(page).or_insert(0);
            *entry = entry.saturating_sub(count);
            if *entry == 0 {
                self.cell_reads.remove(&page);
            }
        }
    }

    /// One submission on `queue` signalled `fence`; `lists` are the command
    /// lists it executes and `hosts` the resources it names directly (our own
    /// copy/readback/present work).
    pub(crate) fn note_submitted(&mut self, queue: u64, fence: u64, lists: &[u64], hosts: &[u64]) {
        let mut named = HashSet::new();
        let mut cells = HashMap::new();
        for &list in lists {
            if let Some(open) = self.open.remove(&list) {
                named.extend(open.hosts);
                for (page, count) in open.cells {
                    *cells.entry(page).or_insert(0) += count;
                }
            }
        }
        named.extend(hosts.iter().copied().filter(|&host| host != 0));
        if (named.is_empty() && cells.is_empty()) || fence == 0 {
            return;
        }
        self.submissions += 1;
        self.pending.push(Submission {
            queue,
            fence,
            hosts: named,
            cells,
        });
    }

    /// Name `pages` against `list`, then answer both questions the gate asks in
    /// the same lock: may the range be written in place now, and does a submission
    /// already on the GPU read one of its pages? The second answer is the canary's
    /// condition (review 2, §1 F8): one lock acquisition, no extra cost.
    pub(crate) fn name_cell_pages(&mut self, list: u64, pages: &[(u64, u32)]) -> (bool, bool) {
        if list != 0 {
            let open = self.open.entry(list).or_default();
            for &(page, count) in pages {
                if count == 0 {
                    continue;
                }
                *open.cells.entry(page).or_insert(0) += count;
                *self.cell_reads.entry(page).or_insert(0) += count;
            }
        }
        let named = self.pages_named_by_submission(pages);
        let writable = pages.iter().all(|&(page, _)| {
            if list == 0 {
                self.cell_unread(page)
            } else {
                self.cell_unread_except(list, page)
            }
        });
        (writable, named)
    }

    /// Whether any submission on the GPU reads one of `pages`.
    pub(crate) fn pages_named_by_submission(&self, pages: &[(u64, u32)]) -> bool {
        self.pending.iter().any(|submission| {
            pages
                .iter()
                .any(|&(page, _)| submission.cells.contains_key(&page))
        })
    }

    /// `queue`'s submit fence object was created (or re-created after the old one
    /// was destroyed). Its completed-value history restarts with it: a stale high
    /// water mark would retire a submission the new fence has not signalled
    /// (review F9). Submissions already recorded against the old object stay
    /// pending, which keeps what they named alive (fail closed).
    pub(crate) fn forget_queue(&mut self, queue: u64) {
        self.completed.remove(&queue);
    }

    /// `queue`'s completed fence value is now `value`.
    pub(crate) fn note_completed(&mut self, queue: u64, value: u64) {
        if value == 0 {
            return;
        }
        self.observed = true;
        let entry = self.completed.entry(queue).or_insert(0);
        if value > *entry {
            *entry = value;
        }
        let done = *entry;
        let mut dropped = Vec::new();
        self.pending.retain_mut(|submission| {
            let keep = submission.queue != queue || submission.fence > done;
            if !keep {
                dropped.push(std::mem::take(&mut submission.cells));
            }
            keep
        });
        for cells in dropped {
            for (page, count) in cells {
                let entry = self.cell_reads.entry(page).or_insert(0);
                *entry = entry.saturating_sub(count);
                if *entry == 0 {
                    self.cell_reads.remove(&page);
                }
            }
        }
    }

    /// Nothing that could still reach the GPU names `id`: no open list, no
    /// pending submission. Unlike [`releasable`](Self::releasable) an unobserved
    /// fence does not block: nothing named it, so nothing can read it. This is
    /// the question a shared shader-visible buffer asks before it is rewritten
    /// (`descriptor_record::cell_unread`), not the question a free asks.
    pub(crate) fn unread(&self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        if self.open.values().any(|list| list.hosts.contains(&id)) {
            return false;
        }
        !self
            .pending
            .iter()
            .any(|submission| submission.hosts.contains(&id))
    }

    /// No list names `host` and every submission that named it has completed.
    pub(crate) fn releasable(&self, host: u64) -> bool {
        if host == 0 {
            return false;
        }
        if !self.observed {
            return false;
        }
        if self.open.values().any(|list| list.hosts.contains(&host)) {
            return false;
        }
        !self
            .pending
            .iter()
            .any(|submission| submission.hosts.contains(&host))
    }

    /// A title Release of `host`: true when it may be freed now, false when it
    /// is deferred until every submission that named it completes.
    pub(crate) fn release_or_defer(&mut self, host: u64) -> bool {
        if host == 0 {
            return true;
        }
        if self.releasable(host) {
            return true;
        }
        self.deferred.insert(host);
        false
    }

    /// Deferred hosts whose fences have now completed, in ascending order.
    pub(crate) fn take_released(&mut self) -> Vec<u64> {
        let hosts: Vec<u64> = self.deferred.iter().copied().collect();
        let mut released: Vec<u64> = hosts
            .into_iter()
            .filter(|&host| self.releasable(host))
            .collect();
        for host in &released {
            self.deferred.remove(host);
        }
        released.sort_unstable();
        released
    }

    /// Open lists (any state), pending submissions, and the highest completed
    /// value seen on `queue`.
    pub(crate) fn pending_counts(&self) -> (usize, usize) {
        (self.open.len(), self.pending.len())
    }
}

static SCHEDULER: OnceLock<Mutex<Scheduler>> = OnceLock::new();

fn scheduler() -> &'static Mutex<Scheduler> {
    SCHEDULER.get_or_init(|| Mutex::new(Scheduler::default()))
}

pub(crate) fn note_reference(list: usize, host: usize) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .note_reference(list as u64, host as u64);
}

/// `list` bound descriptor cells on each of `pages`; `count` is the cells of
/// that page the range covers.
#[cfg(test)]
pub(crate) fn note_cell_pages(list: usize, pages: &[(u64, u32)]) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .note_cell_pages(list as u64, pages);
}

/// Name `pages` against `list` and answer, under one lock, whether they may be
/// written in place now and whether a submission on the GPU already reads one of
/// them (the gate's canary). Empty pages answer writable and unnamed.
pub(crate) fn name_pages(list: usize, pages: &[(u64, u32)]) -> (bool, bool) {
    if pages.is_empty() {
        return (true, false);
    }
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .name_cell_pages(list as u64, pages)
}

/// Whether any submission on the GPU reads one of `pages`. Safe to call from the
/// submit path: it takes nothing else (no title-map guard is held there).
pub(crate) fn pages_named_by_submission(pages: &[(u64, u32)]) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .pages_named_by_submission(pages)
}

/// Whether a cell may be rewritten in place. The pre-submit tail sync does not
/// ask: it inherits the bind's answer ([`crate::hle::host_cells::Permit`]), because
/// taking this mutex from the submit path is what stalled the 2026-12-13 boot.
pub(crate) fn cell_unread(page: u64) -> bool {
    // The scheduler mutex may not be taken under the title-map guard (the
    // 2026-12-13 stall; review 2 §2.3). Tests enforce the invariant here.
    #[cfg(test)]
    assert!(
        !crate::hle::lock_order::held(crate::hle::lock_order::TITLE_MAP),
        "the scheduler mutex was taken under the title-map guard"
    );
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .cell_unread(page)
}

/// The same, ignoring `list`'s own not-yet-submitted recording.
pub(crate) fn cell_unread_except(list: usize, page: u64) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .cell_unread_except(list as u64, page)
}

/// A submission on the GPU reads `page`.
#[cfg(test)]
pub(crate) fn cell_named_by_submission(page: u64) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .cell_named_by_submission(page)
}

pub(crate) fn note_reset(list: usize) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .note_reset(list as u64);
}

pub(crate) fn note_submitted(queue: usize, fence: u64, lists: &[usize], hosts: &[usize]) {
    let lists: Vec<u64> = lists.iter().map(|&list| list as u64).collect();
    let hosts: Vec<u64> = hosts.iter().map(|&host| host as u64).collect();
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .note_submitted(queue as u64, fence, &lists, &hosts);
}

pub(crate) fn note_completed(queue: usize, value: u64) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .note_completed(queue as u64, value);
}

/// `queue`'s submit fence object is new (created, or re-created at an address an
/// old one had): its completion history starts again. Called where the fence is
/// created, before the first signal and submission of the new object.
pub(crate) fn forget_queue(queue: usize) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .forget_queue(queue as u64);
}

/// Whether a release is provably safe. False when the scheduler has no record
/// of a completion, an open list still names the host, or a submission that
/// named it is pending (including a queue whose fence was never observed).
pub(crate) fn releasable(host: usize) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .releasable(host as u64)
}

/// Whether no list and no pending submission names `id`: nothing that could read
/// it can still reach the GPU.
pub(crate) fn unread(id: u64) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .unread(id)
}

/// A host a refused write still names must not be freed: the deferred-write
/// path pins it (F3), once it has a lock order that does not take this mutex
/// under the title-map guard (the 2026-12-13 stall).
/// A host a refused write still names must not be freed: the deferred-write path
/// names it against the list that reads the cell (`note_reference`), from
/// `hle::d3d12_xs::pin_deferred_record_hosts`, which runs **without** the
/// title-map guard — this mutex may not be taken under it (the 2026-12-13 stall).
pub(crate) fn release_or_defer(host: usize) -> bool {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .release_or_defer(host as u64)
}

/// Deferred hosts whose fences have completed.
pub(crate) fn take_released_hosts() -> Vec<usize> {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take_released()
        .into_iter()
        .map(|host| host as usize)
        .collect()
}

pub(crate) fn pending_counts() -> (usize, usize) {
    scheduler()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .pending_counts()
}

#[cfg(test)]
mod tests {
    use super::Scheduler;

    const HOST: u64 = 0x1000;
    const OTHER: u64 = 0x2000;

    fn ready() -> Scheduler {
        let mut scheduler = Scheduler::default();
        // A completion must have been observed before anything is releasable.
        scheduler.note_completed(7, 1);
        scheduler
    }

    #[test]
    fn a_list_that_bound_an_rtv_keeps_the_host_until_its_fence() {
        let mut scheduler = ready();
        // OMSetRenderTargets named the host for this list.
        scheduler.note_reference(0x51, HOST);
        // Retirement happens before the list is submitted.
        assert!(!scheduler.releasable(HOST));
        scheduler.note_submitted(1, 21, &[0x51], &[]);
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(1, 21);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn a_barrier_naming_the_host_also_keeps_it() {
        let mut scheduler = ready();
        scheduler.note_reference(0x61, HOST);
        scheduler.note_submitted(1, 33, &[0x61], &[]);
        scheduler.note_completed(1, 32);
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(1, 33);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn nothing_is_released_before_a_fence_was_ever_observed() {
        let scheduler = Scheduler::default();
        assert!(!scheduler.releasable(HOST), "no fence read yet");
        assert!(!scheduler.releasable(0));
    }

    #[test]
    fn an_id_nothing_named_is_unread_even_before_a_fence_is_observed() {
        // A cell no list ever bound can be rewritten at any time: no fence is
        // needed to prove that nothing reads it.
        let scheduler = Scheduler::default();
        assert!(scheduler.unread(HOST));
        assert!(!scheduler.unread(0));
    }

    #[test]
    fn an_id_an_open_list_named_is_read_until_its_submission_completes() {
        let mut scheduler = Scheduler::default();
        scheduler.note_reference(0x51, HOST);
        assert!(!scheduler.unread(HOST), "a list recorded it");
        scheduler.note_submitted(1, 4, &[0x51], &[]);
        assert!(!scheduler.unread(HOST), "submitted, fence not completed");
        scheduler.note_completed(1, 3);
        assert!(!scheduler.unread(HOST), "its own fence is 4");
        scheduler.note_completed(1, 4);
        assert!(scheduler.unread(HOST), "the fence proves it is retired");
    }

    #[test]
    fn a_reset_list_still_makes_its_ids_read() {
        // A recording that was submitted before the reset is in `pending`, and
        // that is what keeps the id named until the fence.
        let mut scheduler = Scheduler::default();
        scheduler.note_reference(0x31, HOST);
        scheduler.note_submitted(1, 3, &[0x31], &[]);
        scheduler.note_reset(0x31);
        assert!(!scheduler.unread(HOST));
        scheduler.note_completed(1, 3);
        assert!(scheduler.unread(HOST));
    }

    const PAGE: u64 = 0x2307_6400_0000;

    #[test]
    fn a_reset_list_drops_the_pages_of_the_recording_it_destroyed() {
        // Reset destroys the recording: it can never be executed, so its pages
        // are not read. A recording that *was* submitted is in `pending`.
        let mut scheduler = Scheduler::default();
        scheduler.note_cell_pages(0x31, &[(PAGE, 4)]);
        assert!(!scheduler.cell_unread(PAGE));
        scheduler.note_reset(0x31);
        assert!(
            scheduler.cell_unread(PAGE),
            "the destroyed recording read nothing"
        );
    }

    #[test]
    fn a_bound_page_is_read_until_its_list_is_submitted_and_fenced() {
        let mut scheduler = Scheduler::default();
        assert!(scheduler.cell_unread(PAGE), "nothing named it");
        scheduler.note_cell_pages(0x51, &[(PAGE, 4)]);
        assert!(!scheduler.cell_unread(PAGE), "an open list bound it");
        scheduler.note_submitted(9, 4, &[0x51], &[]);
        assert!(
            !scheduler.cell_unread(PAGE),
            "submitted, fence not completed"
        );
        assert!(scheduler.cell_named_by_submission(PAGE));
        scheduler.note_completed(9, 4);
        assert!(scheduler.cell_unread(PAGE));
        assert!(!scheduler.cell_named_by_submission(PAGE));
    }

    #[test]
    fn cell_unread_except_ignores_only_that_lists_own_recording() {
        let mut scheduler = Scheduler::default();
        scheduler.note_cell_pages(0x61, &[(PAGE, 2)]);
        scheduler.note_cell_pages(0x62, &[(PAGE, 3)]);
        // Another open list reads the page, so even its own reader is blocked.
        assert!(!scheduler.cell_unread_except(0x61, PAGE));
        // Once only 0x61's own recording names the page, it may write over it.
        scheduler.note_submitted(9, 5, &[0x62], &[]);
        assert!(
            !scheduler.cell_unread_except(0x61, PAGE),
            "0x62's submission is still on the GPU"
        );
        scheduler.note_completed(9, 5);
        assert!(scheduler.cell_unread_except(0x61, PAGE));
        // A submission on the GPU is never ignored.
        scheduler.note_submitted(9, 6, &[0x61], &[]);
        assert!(!scheduler.cell_unread_except(0x64, PAGE));
        assert!(
            !scheduler.cell_unread_except(0x61, PAGE),
            "its own submission"
        );
        scheduler.note_completed(9, 6);
        assert!(scheduler.cell_unread_except(0x61, PAGE));
    }

    #[test]
    fn two_lists_reading_one_page_both_have_to_finish() {
        let mut scheduler = Scheduler::default();
        scheduler.note_cell_pages(0x71, &[(PAGE, 1)]);
        scheduler.note_cell_pages(0x72, &[(PAGE, 1)]);
        scheduler.note_submitted(9, 6, &[0x71], &[]);
        scheduler.note_submitted(9, 7, &[0x72], &[]);
        scheduler.note_completed(9, 6);
        assert!(
            !scheduler.cell_unread(PAGE),
            "list 0x72 is still on the GPU"
        );
        scheduler.note_completed(9, 7);
        assert!(scheduler.cell_unread(PAGE));
    }

    #[test]
    fn a_list_recorded_before_retirement_and_submitted_after_blocks_until_its_fence() {
        let mut scheduler = ready();
        scheduler.note_reference(0x11, HOST);
        assert!(!scheduler.releasable(HOST), "recorded, not submitted");
        // The retirement queues the host here; the list is submitted later.
        scheduler.note_submitted(1, 7, &[0x11], &[]);
        assert!(!scheduler.releasable(HOST), "pending submission");
        scheduler.note_completed(1, 6);
        assert!(!scheduler.releasable(HOST), "its fence is 7, not 6");
        scheduler.note_completed(1, 7);
        assert!(scheduler.releasable(HOST), "its own fence completed");
    }

    #[test]
    fn two_queues_each_must_complete_their_own_submission() {
        let mut scheduler = ready();
        scheduler.note_reference(0x21, HOST);
        scheduler.note_submitted(1, 4, &[0x21], &[]);
        // Another queue naming the same host, on a later fence.
        scheduler.note_submitted(2, 9, &[], &[HOST]);
        scheduler.note_completed(1, 4);
        assert!(!scheduler.releasable(HOST), "queue 2 still pending");
        scheduler.note_completed(2, 9);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn a_present_readback_is_its_own_submission() {
        let mut scheduler = ready();
        // A readback copy names the source host directly, no list.
        scheduler.note_submitted(3, 12, &[], &[HOST]);
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(3, 11);
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(3, 12);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn a_list_reset_without_being_submitted_drops_its_names() {
        // The recording is destroyed, so nothing it named can be executed: the
        // host is free. (A *submitted* recording is in `pending`, see the test
        // above.)
        let mut scheduler = ready();
        scheduler.note_reference(0x31, HOST);
        scheduler.note_reset(0x31);
        assert!(
            scheduler.releasable(HOST),
            "a reset recording cannot reach the GPU"
        );
        scheduler.note_submitted(1, 3, &[0x31], &[]);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn a_title_release_of_an_in_flight_host_defers() {
        // The title's own Release, while a list that named the host is
        // submitted but its fence has not completed: the host must not be
        // freed; the scheduler hands it back once the fence completes.
        let mut scheduler = ready();
        scheduler.note_reference(0x71, HOST);
        scheduler.note_submitted(1, 9, &[0x71], &[]);
        scheduler.note_completed(1, 8);
        assert!(!scheduler.release_or_defer(HOST), "release must defer");
        assert!(scheduler.take_released().is_empty());
        scheduler.note_completed(1, 9);
        assert_eq!(scheduler.take_released(), vec![HOST]);
    }

    /// A queue and its submit fence can be destroyed and re-created at the same
    /// address. The new fence numbers its submissions from 1 again, so the old
    /// object's high-water mark must not retire them: a report of 1 would
    /// otherwise mark a fence-2 submission that is still on the GPU complete and
    /// release what it reads (review F9).
    #[test]
    fn a_recreated_fence_starts_its_queue_history_again() {
        let mut scheduler = ready();
        // The old queue/fence pair reached a high value and its work completed.
        scheduler.note_submitted(1, 40, &[], &[OTHER]);
        scheduler.note_completed(1, 40);
        assert!(scheduler.releasable(OTHER));
        // The queue and its fence object are destroyed; the new fence at the same
        // address numbers its first submissions from 1.
        scheduler.forget_queue(1);
        scheduler.note_submitted(1, 2, &[], &[HOST]);
        // The new fence reports 1: its fence-2 submission is still on the GPU.
        scheduler.note_completed(1, 1);
        assert!(
            !scheduler.releasable(HOST),
            "the old high-water mark retired a submission that is on the GPU"
        );
        scheduler.note_completed(1, 2);
        assert!(scheduler.releasable(HOST), "its own fence completed");
    }

    #[test]
    fn a_title_release_with_no_named_list_is_immediate() {
        let mut scheduler = ready();
        assert!(scheduler.release_or_defer(HOST));
        assert!(scheduler.take_released().is_empty());
    }

    #[test]
    fn a_fence_that_never_advances_never_releases() {
        let mut scheduler = ready();
        scheduler.note_submitted(1, 100, &[], &[HOST]);
        for value in 1..100 {
            scheduler.note_completed(1, value);
        }
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(1, 100);
        assert!(scheduler.releasable(HOST));
    }

    #[test]
    fn a_host_another_hosts_submission_does_not_free() {
        let mut scheduler = ready();
        scheduler.note_submitted(1, 5, &[], &[OTHER]);
        assert!(scheduler.releasable(HOST));
        assert!(!scheduler.releasable(OTHER));
    }

    #[test]
    fn the_b8_shape_a_retired_host_named_by_a_later_submit_is_kept() {
        // Frame N: a target host is retired. The title's worker recorded a list
        // naming it before retirement; the submit comes after.
        let mut scheduler = ready();
        scheduler.note_reference(0x41, HOST);
        assert!(!scheduler.releasable(HOST));
        // Present observes a completed fence for other work; that must not
        // release a host an open list names.
        scheduler.note_completed(9, 500);
        assert!(!scheduler.releasable(HOST));
        // The submit arrives with a real fence value on the direct queue.
        scheduler.note_submitted(1, 501, &[0x41], &[]);
        scheduler.note_completed(1, 500);
        assert!(!scheduler.releasable(HOST));
        scheduler.note_completed(1, 501);
        assert!(scheduler.releasable(HOST));
    }
}
