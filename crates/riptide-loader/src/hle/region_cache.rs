//! Committed-range cache for the D3D12 layer's `VirtualQuery` calls.
//!
//! A positive answer (a committed, readable region) is cached per host
//! allocation and reused until the generation moves. The generation moves on
//! every change to title mappings or protections this loader performs:
//! `XMemVirtualAlloc`/`XMemFree`/`XMemMapPhysicalPages`, the resource-watch
//! guard, and our own `VirtualAlloc`/`VirtualFree`/`VirtualProtect` calls.
//! Only regions inside an allocation recorded by `note_owned` are cached, so a
//! page the title manages behind our back is queried every time.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The current mapping/protection generation.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Invalidate every cached region. Called by every path that changes a title
/// mapping or protection.
pub(crate) fn bump() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    end: u64,
    state: u32,
    protect: u32,
    generation: u64,
}

/// Regions keyed by their base address.
#[derive(Default, Debug)]
pub(crate) struct RegionCache {
    regions: BTreeMap<u64, Region>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CachedRegion {
    pub(crate) base: u64,
    pub(crate) end: u64,
    pub(crate) state: u32,
    pub(crate) protect: u32,
}

impl RegionCache {
    /// Record one `VirtualQuery` region: `[base, base+size)` has `state` and
    /// `protect` as of `generation`.
    pub(crate) fn insert(
        &mut self,
        base: u64,
        size: u64,
        state: u32,
        protect: u32,
        generation: u64,
    ) {
        if size == 0 {
            return;
        }
        self.regions.insert(
            base,
            Region {
                end: base.saturating_add(size),
                state,
                protect,
                generation,
            },
        );
    }

    /// The region that covers `[address, address+len)`, with its bounds, when
    /// it belongs to the given generation.
    pub(crate) fn lookup_region(
        &self,
        address: u64,
        len: usize,
        generation: u64,
    ) -> Option<CachedRegion> {
        let end = address.checked_add(len as u64)?;
        let (base, region) = self.regions.range(..=address).next_back()?;
        (region.generation == generation && address >= *base && end <= region.end).then_some(
            CachedRegion {
                base: *base,
                end: region.end,
                state: region.state,
                protect: region.protect,
            },
        )
    }

    /// Drop regions cached before the current generation.
    pub(crate) fn prune(&mut self, generation: u64) {
        self.regions
            .retain(|_, region| region.generation == generation);
    }

    pub(crate) fn len(&self) -> usize {
        self.regions.len()
    }
}

static CACHE: OnceLock<Mutex<RegionCache>> = OnceLock::new();
static OWNED: OnceLock<Mutex<BTreeMap<u64, u64>>> = OnceLock::new();

fn cache() -> &'static Mutex<RegionCache> {
    CACHE.get_or_init(|| Mutex::new(RegionCache::default()))
}

fn owned() -> &'static Mutex<BTreeMap<u64, u64>> {
    OWNED.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Record a host allocation this loader created: `[base, base+bytes)` may be
/// cached.
pub(crate) fn note_owned(base: u64, bytes: u64) {
    if base == 0 || bytes == 0 {
        return;
    }
    owned()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(base, base.saturating_add(bytes));
}

/// True when `address` lies in an allocation this loader created.
pub(crate) fn owns(address: u64) -> bool {
    if address == 0 {
        return false;
    }
    let ranges = owned().lock().unwrap_or_else(|error| error.into_inner());
    ranges
        .range(..=address)
        .next_back()
        .is_some_and(|(_, end)| address < *end)
}

/// The cached state/protect for a committed query, when current.
pub(crate) fn lookup(address: u64, len: usize) -> Option<CachedRegion> {
    cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .lookup_region(address, len, generation())
}

/// A host allocation this loader created is gone; drop its cached regions.
pub(crate) fn forget(base: u64) {
    if base == 0 {
        return;
    }
    owned()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&base);
    bump();
}

/// Remember a committed, readable `VirtualQuery` region that belongs to one of
/// our allocations. Anything else is not cached.
pub(crate) fn remember(allocation_base: u64, base: u64, size: u64, state: u32, protect: u32) {
    // Only a positive answer is cached: a committed, unguarded region. A stale
    // "unreadable" would be wrong after an external commit, and re-querying a
    // miss costs one call.
    const MEM_COMMIT_STATE: u32 = 0x1000;
    const PAGE_NOACCESS_PROTECT: u32 = 0x01;
    const PAGE_GUARD_PROTECT: u32 = 0x100;
    if state != MEM_COMMIT_STATE || protect & (PAGE_NOACCESS_PROTECT | PAGE_GUARD_PROTECT) != 0 {
        return;
    }
    if !owns(allocation_base) {
        return;
    }
    let generation = generation();
    let mut regions = cache().lock().unwrap_or_else(|error| error.into_inner());
    if regions.len() > 4096 {
        regions.prune(generation);
    }
    regions.insert(base, size, state, protect, generation);
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMITTED: u32 = 0x1000;
    const READWRITE: u32 = 0x04;

    fn cache_with_region(generation: u64) -> RegionCache {
        let mut cache = RegionCache::default();
        cache.insert(0x1000, 0x3000, COMMITTED, READWRITE, generation);
        cache
    }

    fn state_of(
        cache: &RegionCache,
        address: u64,
        len: usize,
        generation: u64,
    ) -> Option<(u32, u32)> {
        cache
            .lookup_region(address, len, generation)
            .map(|region| (region.state, region.protect))
    }

    #[test]
    fn a_lookup_inside_a_cached_region_hits() {
        let cache = cache_with_region(7);
        assert_eq!(
            state_of(&cache, 0x1800, 0x100, 7),
            Some((COMMITTED, READWRITE))
        );
    }

    #[test]
    fn a_lookup_outside_every_region_misses() {
        let cache = cache_with_region(7);
        assert_eq!(state_of(&cache, 0x5000, 8, 7), None);
        assert_eq!(state_of(&cache, 0x0, 8, 7), None);
    }

    #[test]
    fn a_lookup_from_an_older_generation_misses() {
        let cache = cache_with_region(7);
        assert_eq!(state_of(&cache, 0x1800, 0x100, 8), None);
    }

    #[test]
    fn a_range_that_starts_before_or_ends_after_the_region_misses() {
        let cache = cache_with_region(7);
        // Starts before the region base.
        assert_eq!(state_of(&cache, 0x0f00, 0x200, 7), None);
        // Ends past the region end.
        assert_eq!(state_of(&cache, 0x3f00, 0x200, 7), None);
        // Ends exactly at the region end.
        assert_eq!(
            state_of(&cache, 0x3f00, 0x100, 7),
            Some((COMMITTED, READWRITE))
        );
    }

    #[test]
    fn a_lookup_returns_the_cached_region_bounds() {
        let cache = cache_with_region(7);
        let hit = cache.lookup_region(0x1800, 0x100, 7).unwrap();
        assert_eq!(hit.base, 0x1000);
        assert_eq!(hit.end, 0x4000);
        assert_eq!(hit.state, COMMITTED);
        assert_eq!(hit.protect, READWRITE);
    }

    #[test]
    fn a_prune_drops_older_regions() {
        let mut cache = cache_with_region(7);
        cache.insert(0x9000, 0x1000, COMMITTED, READWRITE, 8);
        cache.prune(8);
        assert_eq!(cache.len(), 1);
        assert_eq!(state_of(&cache, 0x1800, 1, 8), None);
        assert_eq!(state_of(&cache, 0x9000, 1, 8), Some((COMMITTED, READWRITE)));
    }
}
