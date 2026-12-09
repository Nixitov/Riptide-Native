//! The lock order, in one place.
//!
//! Ranks, lowest first. A thread takes ranks in increasing order and releases
//! them in reverse. [`enter`] records the rank on a thread-local stack; the
//! checker (tests, debug builds, or `RIPTIDE_LOCK_ORDER=1`) asserts the order
//! and names both locks when it fails.
//!
//! ```text
//!  10  title-map RwLock (read or write)          title_map.rs
//!  20  DESC_WRITE_LOCK                          d3d12_xs.rs
//!  30  CONSTANT_REFRESH                         d3d12_xs.rs
//!  40  constant-upload book (CONSTANT_UPLOADS)  d3d12_xs.rs
//!  50  DESC_TRANSLATIONS (content map)          d3d12_xs.rs
//!  60  DESC_NAMED_CELLS                         d3d12_xs.rs
//!  70  tail shadows: TAIL_BINDS, TAIL_CELLS,
//!      TAIL_PAGE_SHADOW, TAIL_TABLE_CBV         d3d12_xs.rs
//!  80  RESOURCE_WIDTH_CACHE (GetDesc width)     d3d12_xs.rs
//!  90  MIRROR_RANGES, MIRROR_CACHE              d3d12_xs.rs
//! ```
//!
//! The rule tw-a broke: nothing under `DESC_WRITE_LOCK` may take the title-map
//! guard. The commit or readability check runs first, then the lock section
//! only writes host cells. `write_tail_cell` commits its cell before taking the
//! lock for exactly this reason.

use std::cell::RefCell;
use std::sync::OnceLock;

pub(crate) const TITLE_MAP: u8 = 10;
pub(crate) const DESC_WRITE: u8 = 20;
pub(crate) const CONSTANT_REFRESH: u8 = 30;
pub(crate) const CONSTANT_BOOK: u8 = 40;
pub(crate) const DESC_TRANSLATIONS: u8 = 50;
pub(crate) const DESC_NAMED_CELLS: u8 = 60;
pub(crate) const TAIL_SHADOWS: u8 = 70;
pub(crate) const WIDTH_CACHE: u8 = 80;
pub(crate) const MIRROR: u8 = 90;

fn name(rank: u8) -> &'static str {
    match rank {
        TITLE_MAP => "title-map",
        DESC_WRITE => "DESC_WRITE_LOCK",
        CONSTANT_REFRESH => "CONSTANT_REFRESH",
        CONSTANT_BOOK => "constant-upload book",
        DESC_TRANSLATIONS => "DESC_TRANSLATIONS",
        DESC_NAMED_CELLS => "DESC_NAMED_CELLS",
        TAIL_SHADOWS => "tail shadows",
        WIDTH_CACHE => "RESOURCE_WIDTH_CACHE",
        MIRROR => "MIRROR_RANGES/MIRROR_CACHE",
        _ => "unknown lock",
    }
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(debug_assertions) || cfg!(test) || std::env::var_os("RIPTIDE_LOCK_ORDER").is_some()
    })
}

thread_local! {
    static RANKS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// One held rank; drops the rank from the thread's stack.
pub(crate) struct Held {
    rank: u8,
}

impl Drop for Held {
    fn drop(&mut self) {
        if !enabled() {
            return;
        }
        RANKS.with(|ranks| {
            let mut ranks = ranks.borrow_mut();
            if ranks.last() == Some(&self.rank) {
                ranks.pop();
            }
        });
    }
}

/// Records `rank` for this thread, asserting it is above every rank the thread
/// already holds. Returns `None` when the checker is off.
pub(crate) fn enter(rank: u8) -> Option<Held> {
    if !enabled() {
        return None;
    }
    RANKS.with(|ranks| {
        let mut ranks = ranks.borrow_mut();
        if let Some(&last) = ranks.last() {
            // Non-decreasing: the title-map read guard is the one lock whose
            // guard nests (a second read is granted by the RwLock and is
            // legal). A lock of a lower rank is the violation.
            assert!(
                rank >= last,
                "lock order violated: {} (rank {rank}) taken after {} (rank {last})",
                name(rank),
                name(last)
            );
        }
        ranks.push(rank);
    });
    Some(Held { rank })
}

/// Whether this thread holds `rank`. Tests use it to prove a section runs
/// without the title-map guard.
#[cfg(test)]
pub(crate) fn held(rank: u8) -> bool {
    if !enabled() {
        return false;
    }
    RANKS.with(|ranks| ranks.borrow().contains(&rank))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_map_under_desc_is_a_violation() {
        let result = std::panic::catch_unwind(|| {
            let _desc = enter(DESC_WRITE);
            let _title = enter(TITLE_MAP);
        });
        assert!(
            result.is_err(),
            "the checker must reject the title map under DESC"
        );
    }

    #[test]
    fn title_map_then_desc_is_the_order() {
        let result = std::panic::catch_unwind(|| {
            let _title = enter(TITLE_MAP);
            let _desc = enter(DESC_WRITE);
            assert!(held(TITLE_MAP) && held(DESC_WRITE));
        });
        assert!(
            result.is_ok(),
            "title map then DESC is the documented order"
        );
        assert!(
            !held(TITLE_MAP) && !held(DESC_WRITE),
            "the ranks pop on drop"
        );
    }
}
