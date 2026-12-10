//! A process-wide lock over the title's page mappings.
//!
//! A readability check followed by a copy is only sound while no other thread
//! can free, decommit or remap the pages in between. Every copy from title
//! memory that relies on such a check (the constant refresh pass, the
//! descriptor table mirror) holds a read guard for the whole check-plus-copy;
//! every path that can remove or replace title pages (XMem free, page unmaps,
//! page-mapping batches, our own placement commits) takes the write guard.

use std::cell::Cell;
use std::sync::{OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

thread_local! {
    /// Read guards this thread holds. A lazy page operation must not queue a
    /// second read behind a waiting writer, so it skips the guard when this is
    /// non-zero.
    static HELD_READS: Cell<u32> = const { Cell::new(0) };
    /// Whether this thread holds the write guard. A lazy fault inside the
    /// writer's own map/unmap critical section must skip the read guard: the
    /// writer is the only mutator of title mappings at that moment.
    static HELD_WRITE: Cell<bool> = const { Cell::new(false) };
}

/// A read guard that records the read depth for the current thread.
pub(crate) struct ReadGuard<'a> {
    /// `None` for a nested read: the outer guard on this thread (read or
    /// write) already excludes every writer.
    _guard: Option<RwLockReadGuard<'a, ()>>,
    _order: Option<crate::hle::lock_order::Held>,
}

impl Drop for ReadGuard<'_> {
    fn drop(&mut self) {
        HELD_READS.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// A write guard that records the writer for the current thread.
pub(crate) struct WriteGuard<'a> {
    _guard: RwLockWriteGuard<'a, ()>,
    _order: Option<crate::hle::lock_order::Held>,
}

impl Drop for WriteGuard<'_> {
    fn drop(&mut self) {
        HELD_WRITE.with(|held| held.set(false));
    }
}

/// The lock. Poisoning is ignored: a panic elsewhere must not stop the loader
/// from tracking what it still holds.
#[derive(Default)]
pub(crate) struct TitleMap {
    lock: RwLock<()>,
}

/// Whether this thread already holds a read guard.
pub(crate) fn held_read() -> bool {
    HELD_READS.with(|depth| depth.get() > 0)
}

/// Whether this thread already holds the write guard.
pub(crate) fn held_write() -> bool {
    HELD_WRITE.with(|held| held.get())
}

impl TitleMap {
    pub(crate) fn read(&self) -> ReadGuard<'_> {
        // A nested read must not touch the lock: std's RwLock parks a new
        // reader behind a waiting writer, and the writer waits for this
        // thread's outer guard, so the thread would wait on itself.
        if held_read() || held_write() {
            HELD_READS.with(|depth| depth.set(depth.get().saturating_add(1)));
            return ReadGuard {
                _guard: None,
                _order: None,
            };
        }
        let order = crate::hle::lock_order::enter(crate::hle::lock_order::TITLE_MAP);
        let guard = self.lock.read().unwrap_or_else(|error| error.into_inner());
        HELD_READS.with(|depth| depth.set(depth.get().saturating_add(1)));
        ReadGuard {
            _guard: Some(guard),
            _order: order,
        }
    }

    pub(crate) fn write(&self) -> WriteGuard<'_> {
        let order = crate::hle::lock_order::enter(crate::hle::lock_order::TITLE_MAP);
        let guard = self.lock.write().unwrap_or_else(|error| error.into_inner());
        HELD_WRITE.with(|held| held.set(true));
        WriteGuard {
            _guard: guard,
            _order: order,
        }
    }

    /// Test-only: whether a writer could enter now (i.e. no read guard is held).
    #[cfg(test)]
    pub(crate) fn try_write(&self) -> bool {
        self.lock.try_write().is_ok()
    }
}

static TITLE_MAP: OnceLock<TitleMap> = OnceLock::new();

pub(crate) fn title_map() -> &'static TitleMap {
    TITLE_MAP.get_or_init(TitleMap::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_guard_blocks_a_writer_until_it_is_dropped() {
        let map = TitleMap::default();
        let reader = map.read();
        assert!(
            !map.try_write(),
            "a writer entered while a read guard was held"
        );
        drop(reader);
        assert!(
            map.try_write(),
            "a writer cannot enter after the read guard"
        );
    }

    #[test]
    fn two_read_guards_share_the_lock() {
        let map = TitleMap::default();
        let first = map.read();
        let second = map.read();
        assert!(!map.try_write());
        drop(second);
        assert!(!map.try_write());
        drop(first);
        assert!(map.try_write());
    }

    #[test]
    fn a_nested_read_does_not_queue_behind_a_waiting_writer() {
        // screen-budget-2048's dump: mirror_table_range_typed held a read guard,
        // xmem_map_physical_pages_scatter waited for the write guard, and
        // constant_upload on the first thread asked for a second read. The std
        // RwLock parks a new reader behind a waiting writer, so both threads
        // waited until the title's watchdog ended the process.
        use std::sync::mpsc;
        use std::time::Duration;
        let map: &'static TitleMap = Box::leak(Box::default());
        let (outer_held, outer_ready) = mpsc::channel();
        let (go_nested, nested_go) = mpsc::channel::<()>();
        let (nested_done, nested_finished) = mpsc::channel();
        // The reader thread: an outer read, then (once a writer queues) a
        // nested read on the same thread.
        std::thread::spawn(move || {
            let _outer = map.read();
            outer_held.send(()).ok();
            nested_go.recv().ok();
            let _inner = map.read();
            nested_done.send(()).ok();
        });
        outer_ready.recv().unwrap();
        let writer = std::thread::spawn(move || {
            let _write = map.write();
        });
        // Let the writer reach the lock and queue behind the outer read.
        std::thread::sleep(Duration::from_millis(100));
        go_nested.send(()).unwrap();
        assert!(
            nested_finished.recv_timeout(Duration::from_secs(2)).is_ok(),
            "a nested read waited behind the queued writer"
        );
        writer.join().unwrap();
    }
}
