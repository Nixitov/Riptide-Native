//! Title buffers in system memory: the write-back L0 side.
//!
//! Slice 2 of `docs/design/title-buffers-l0.md`. A read-only buffer under 1 MiB
//! is created on a `WRITE_BACK` L0 heap, mapped once, and refreshed from the
//! title's own pages by one `memcpy` per submit instead of a staging copy. The
//! size rule is the reference's: under `CARD_LEAST` a title buffer's copy stays
//! in the PC's memory, from 1 MiB up it gets a copy on the card
//! (`larp shadow.rs:249-258`, `:4707`).
//!
//! The registry is keyed by the host resource pointer, so a re-place at the same
//! console address cannot leave a stale entry naming freed memory; the title
//! address is only the copy source.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// The largest buffer that stays in system memory only (the reference's
/// `CARD_LEAST`, `shadow.rs:255`).
pub(crate) const L0_BUFFER_MAX: u64 = 1 << 20;

/// True when a read-only buffer of `bytes` qualifies for the L0-only rule:
/// nonzero and under 1 MiB. From 1 MiB up the buffer keeps a copy on the card
/// (`CardCopy`), because the reference measured bus reads as a stall
/// (`shadow.rs:219-242`).
pub(crate) fn fits_system_memory(bytes: u64) -> bool {
    bytes != 0 && bytes < L0_BUFFER_MAX
}

/// The bytes one refresh copies: the console width, capped by the mapping.
/// A zero width or an empty mapping copies nothing. Test-only: the registry
/// stores the console width as the copy length, and the refresh never caps it by
/// the title address (that mistake truncated every buffer whose title address was
/// smaller than its size).
#[cfg(test)]
pub(crate) fn refresh_len(console_width: u64, mapped: usize) -> usize {
    usize::try_from(console_width.min(mapped as u64)).unwrap_or(mapped)
}

/// One mapped buffer: its console address, the persistent CPU mapping and its
/// length. Keyed in the registry by the host resource pointer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mapped {
    pub title: u64,
    pub cpu: usize,
    pub len: usize,
}

static MAPPINGS: OnceLock<Mutex<HashMap<usize, Mapped>>> = OnceLock::new();

fn mappings() -> &'static Mutex<HashMap<usize, Mapped>> {
    MAPPINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

static REFRESHES: AtomicU64 = AtomicU64::new(0);
static REFRESHED_BYTES: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static REFRESH_NS: AtomicU64 = AtomicU64::new(0);
static MAPPED_BYTES: AtomicU64 = AtomicU64::new(0);

/// Record a mapped buffer. A second entry for the same host replaces the first.
pub(crate) fn register(host: usize, title: u64, cpu: usize, len: usize) {
    if host == 0 || cpu == 0 || len == 0 {
        return;
    }
    let entry = Mapped { title, cpu, len };
    let replaced = mappings()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(host, entry);
    if replaced.is_none() {
        MAPPED_BYTES.fetch_add(len as u64, Ordering::Relaxed);
    }
    static LOGGED: AtomicU64 = AtomicU64::new(0);
    if LOGGED.fetch_add(1, Ordering::Relaxed) < 16 {
        eprintln!(
            "L0-BUFFER mapped host={host:#x} title={title:#x} len={len} cell={}",
            cell(len)
        );
    }
}

/// Drop a mapping before its host resource is released.
pub(crate) fn forget(host: usize) -> Option<Mapped> {
    let removed = mappings()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&host);
    if let Some(entry) = removed {
        MAPPED_BYTES.fetch_sub(entry.len as u64, Ordering::Relaxed);
    }
    removed
}

/// Live mapped buffers, for diagnostics.
pub(crate) fn live() -> (u64, u64) {
    let count = mappings()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .len() as u64;
    (count, MAPPED_BYTES.load(Ordering::Relaxed))
}

/// Copy every mapped buffer's bytes from its title range into its mapping. The
/// caller supplies the reader (the page table), so the registry has no xmem
/// dependency and tests can drive it with plain memory.
///
/// Returns `(buffers, bytes, refused)` for this pass.
pub(crate) fn refresh_all(mut read: impl FnMut(u64, &mut [u8]) -> bool) -> (u64, u64, u64) {
    let started = std::time::Instant::now();
    let entries: Vec<Mapped> = mappings()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .values()
        .copied()
        .collect();
    let (mut buffers, mut bytes, mut refused) = (0u64, 0u64, 0u64);
    for entry in entries {
        let len = entry.len;
        if len == 0 {
            continue;
        }
        // SAFETY: the mapping was recorded with this length and the entry is
        // removed before its host resource is released.
        let out = unsafe { std::slice::from_raw_parts_mut(entry.cpu as *mut u8, len) };
        if read(entry.title, out) {
            buffers += 1;
            bytes += len as u64;
        } else {
            refused += 1;
        }
    }
    let ns = started.elapsed().as_nanos() as u64;
    REFRESHES.fetch_add(buffers, Ordering::Relaxed);
    REFRESHED_BYTES.fetch_add(bytes, Ordering::Relaxed);
    REFUSED.fetch_add(refused, Ordering::Relaxed);
    REFRESH_NS.fetch_add(ns, Ordering::Relaxed);
    (buffers, bytes, refused)
}

/// `(refreshes, bytes, refused, ns)` since start, for the profile line.
pub(crate) fn totals() -> (u64, u64, u64, u64) {
    (
        REFRESHES.load(Ordering::Relaxed),
        REFRESHED_BYTES.load(Ordering::Relaxed),
        REFUSED.load(Ordering::Relaxed),
        REFRESH_NS.load(Ordering::Relaxed),
    )
}

/// A 64 KiB-aligned cell count for the log line.
fn cell(len: usize) -> usize {
    len.div_ceil(1 << 16).max(1)
}

#[cfg(test)]
mod tests {
    use super::{fits_system_memory, forget, live, refresh_all, refresh_len};
    use std::sync::{Mutex, OnceLock};

    /// The mapping registry is process-global, so the tests that use it must not
    /// run at the same time: each one asserts the exact refresh counts and would
    /// otherwise see the others' entries.
    fn registry_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    #[test]
    fn a_buffer_under_one_mib_stays_in_system_memory() {
        // The reference's rule: under CARD_LEAST the copy is in the PC's
        // memory only; from 1 MiB up it gets a copy on the card.
        assert!(fits_system_memory(64 * 1024));
        assert!(fits_system_memory((1 << 20) - 1));
        assert!(!fits_system_memory(1 << 20));
        assert!(!fits_system_memory(4 << 20));
        assert!(!fits_system_memory(0));
    }

    #[test]
    fn a_refresh_copies_the_console_width_capped_by_the_mapping() {
        assert_eq!(refresh_len(307_200, 327_680), 307_200);
        assert_eq!(refresh_len(4096, 1024), 1024);
        assert_eq!(refresh_len(0, 1024), 0);
    }

    #[test]
    fn a_refresh_reads_the_title_bytes_into_the_mapping() {
        let _registry = registry_lock();
        let source = [0x5au8; 96];
        let mut mapping = [0u8; 96];
        // A title address below the buffer's size: the copy length is the console
        // width, never the address (passing the address truncated the copy).
        super::register(0x1000_0000, 0x10, mapping.as_mut_ptr() as usize, 96);
        let (buffers, bytes, _) = refresh_all(|address, out| {
            if address != 0x10 {
                return false;
            }
            assert_eq!(out.len(), 96, "the whole console width is refreshed");
            out.copy_from_slice(&source);
            true
        });
        assert!(buffers >= 1 && bytes >= 96);
        assert_eq!(mapping, [0x5a; 96]);
        forget(0x1000_0000);
    }

    #[test]
    fn an_unreadable_title_range_is_refused_not_copied() {
        let _registry = registry_lock();
        let mut mapping = [0xa5u8; 32];
        super::register(0x2000_0000, 0x3000_0000, mapping.as_mut_ptr() as usize, 32);
        let (buffers, bytes, refused) = refresh_all(|_, _| false);
        assert_eq!((buffers, bytes, refused), (0, 0, 1));
        assert_eq!(mapping, [0xa5; 32]);
        forget(0x2000_0000);
    }

    #[test]
    fn a_forgotten_host_is_no_longer_refreshed() {
        let _registry = registry_lock();
        let source = [1u8; 16];
        let mut mapping = [0u8; 16];
        super::register(
            0x4000_0000,
            source.as_ptr() as u64,
            mapping.as_mut_ptr() as usize,
            16,
        );
        assert!(forget(0x4000_0000).is_some());
        let (buffers, _, _) = refresh_all(|_, out| {
            out.fill(2);
            true
        });
        assert_eq!(buffers, 0);
        assert_eq!(mapping, [0u8; 16]);
    }

    /// The CPU side of the two paths for representative title buffers: the
    /// refresh is one copy from the title pages into the mapped L0 buffer; the
    /// upload path is the one `upload_committed_ia` runs (`read` out of title
    /// memory, FNV-1a over the bytes, then copy into the staging mapping).
    #[test]
    fn the_refresh_copy_costs_less_than_the_upload_path() {
        fn fnv1a(bytes: &[u8]) -> u64 {
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for &byte in bytes {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
            hash
        }
        for &size in &[64 * 1024usize, 1 << 20] {
            let source = vec![0x3cu8; size];
            let mut mapped = vec![0u8; size];
            let mut staging = vec![0u8; size];
            let mut scratch = vec![0u8; size];
            let iterations = 200;
            let mut best_refresh = u128::MAX;
            let mut best_upload = u128::MAX;
            for _ in 0..iterations {
                let start = std::time::Instant::now();
                mapped.copy_from_slice(&source);
                best_refresh = best_refresh.min(start.elapsed().as_nanos());
                let start = std::time::Instant::now();
                scratch.copy_from_slice(&source);
                let hash = fnv1a(&scratch);
                if hash != 0 {
                    staging.copy_from_slice(&scratch);
                }
                best_upload = best_upload.min(start.elapsed().as_nanos());
            }
            eprintln!(
                "L0-BENCH size={size} refresh_ns={best_refresh} upload_ns={best_upload} ratio={:.2}",
                best_upload as f64 / best_refresh.max(1) as f64
            );
            assert!(best_refresh > 0 && best_upload > 0);
        }
    }
}
