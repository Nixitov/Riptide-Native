//! A process-wide lock over the title's page mappings.
//!
//! A readability check followed by a copy is only sound while no other thread
//! can free, decommit or remap the pages in between. Every copy from title
//! memory that relies on such a check (the constant refresh pass, the
//! descriptor table mirror) holds a read guard for the whole check-plus-copy;
//! every path that can remove or replace title pages (XMem free, page unmaps,
//! page-mapping batches, our own placement commits) takes the write guard.

use std::sync::{OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The lock. Poisoning is ignored: a panic elsewhere must not stop the loader
/// from tracking what it still holds.
#[derive(Default)]
pub(crate) struct TitleMap {
    lock: RwLock<()>,
}

impl TitleMap {
    pub(crate) fn read(&self) -> RwLockReadGuard<'_, ()> {
        self.lock.read().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn write(&self) -> RwLockWriteGuard<'_, ()> {
        self.lock.write().unwrap_or_else(|error| error.into_inner())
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
}
