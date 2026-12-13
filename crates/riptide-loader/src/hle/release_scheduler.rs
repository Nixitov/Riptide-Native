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
    /// `Reset` was called and no submission has consumed it since. It still
    /// names its hosts: the next `ExecuteCommandLists` may submit it.
    _reset_pending: bool,
    hosts: HashSet<u64>,
}

/// One `ExecuteCommandLists` (or one of our internal copies): the hosts it can
/// reach, and the fence value that proves it finished.
struct Submission {
    queue: u64,
    fence: u64,
    hosts: HashSet<u64>,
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
}

impl Scheduler {
    /// `list` recorded a reference to `host`.
    pub(crate) fn note_reference(&mut self, list: u64, host: u64) {
        if list == 0 || host == 0 {
            return;
        }
        self.open.entry(list).or_default().hosts.insert(host);
    }

    /// `list` was reset. Its references stay named until a submission consumes
    /// it; a reset list that is never submitted blocks its hosts forever.
    pub(crate) fn note_reset(&mut self, list: u64) {
        if let Some(open) = self.open.get_mut(&list) {
            open._reset_pending = true;
        }
    }

    /// One submission on `queue` signalled `fence`; `lists` are the command
    /// lists it executes and `hosts` the resources it names directly (our own
    /// copy/readback/present work).
    pub(crate) fn note_submitted(&mut self, queue: u64, fence: u64, lists: &[u64], hosts: &[u64]) {
        let mut named = HashSet::new();
        for &list in lists {
            if let Some(open) = self.open.remove(&list) {
                named.extend(open.hosts);
            }
        }
        named.extend(hosts.iter().copied().filter(|&host| host != 0));
        if named.is_empty() || fence == 0 {
            return;
        }
        self.submissions += 1;
        self.pending.push(Submission {
            queue,
            fence,
            hosts: named,
        });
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
        self.pending
            .retain(|submission| submission.queue != queue || submission.fence > done);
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

/// A title Release: true when the host may be freed now, false when it is
/// deferred (`take_released_hosts` returns it after its fences complete).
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
        // A reset list may be submitted later, and that submit may read the cell.
        let mut scheduler = Scheduler::default();
        scheduler.note_reference(0x31, HOST);
        scheduler.note_reset(0x31);
        assert!(!scheduler.unread(HOST));
        scheduler.note_submitted(1, 3, &[0x31], &[]);
        scheduler.note_completed(1, 3);
        assert!(scheduler.unread(HOST));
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
    fn a_list_reset_without_being_submitted_keeps_naming_its_host() {
        let mut scheduler = ready();
        scheduler.note_reference(0x31, HOST);
        scheduler.note_reset(0x31);
        assert!(!scheduler.releasable(HOST), "reset-pending list");
        // The later submit consumes the list and its references.
        scheduler.note_submitted(1, 3, &[0x31], &[]);
        assert!(!scheduler.releasable(HOST), "pending submission");
        scheduler.note_completed(1, 3);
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
