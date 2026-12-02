//! Copy-on-bind for host-format view descriptors (ADRs 0017 and 0018).

#![cfg_attr(not(test), expect(dead_code, reason = "Not wired to a bind yet"))]

use std::collections::HashMap;
use std::ops::Range;

/// Tracks what was copied to the host heap for each named range.
///
/// Use one ID per live shadow/host heap pair. Call [`Self::invalidate_heap`]
/// after host writes outside this cache and before reusing an ID. Shadow-only
/// writes do not need invalidation.
#[derive(Default)]
pub(crate) struct BindRangeCache {
    hashes: HashMap<(u64, u32, u32), blake3::Hash>,
    counters: FrameCounters,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("DESC-SHADOW-BOUNDS first={first} count={count} shadow_slots={shadow_slots}")]
pub(crate) struct BindRangeError {
    pub(crate) first: u32,
    pub(crate) count: u32,
    pub(crate) shadow_slots: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameCounters {
    pub(crate) ranges_copied: u64,
    pub(crate) bytes_copied: u64,
    pub(crate) copies_skipped: u64,
}

const DESCRIPTOR_STRIDE: usize = 32;

fn shadow_bytes(shadow: &[u8], slots: Range<u32>) -> Option<&[u8]> {
    let start = (slots.start as usize).checked_mul(DESCRIPTOR_STRIDE)?;
    let end = (slots.end as usize).checked_mul(DESCRIPTOR_STRIDE)?;
    shadow.get(start..end)
}

impl BindRangeCache {
    /// Copy a changed or new range to the same host indices (ADR 0017).
    ///
    /// `shadow` starts at slot zero and includes only the backed prefix with
    /// host slots. The copy must synchronously write all bytes at `first`.
    pub(crate) fn bind(
        &mut self,
        heap: u64,
        first: u32,
        count: u32,
        shadow: &[u8],
        mut copy: impl FnMut(u32, &[u8]),
    ) -> Result<(), BindRangeError> {
        let error = || BindRangeError {
            first,
            count,
            shadow_slots: shadow.len() / DESCRIPTOR_STRIDE,
        };
        let end = first.checked_add(count).ok_or_else(error)?;
        let bytes = shadow_bytes(shadow, first..end).ok_or_else(error)?;
        if bytes.is_empty() {
            return Ok(());
        }
        let key = (heap, first, count);
        // ADR 0018 defines live host-format bytes. The ADR 0017 watch counts
        // first touches, not later writes to the same page, so hash the bytes.
        let hash = blake3::hash(bytes);
        if self.hashes.get(&key) == Some(&hash) {
            self.counters.copies_skipped += 1;
            return Ok(());
        }

        // A copy can overwrite another cached range. A matching digest for
        // its full range proves the overlap will not change its host bytes.
        // Otherwise drop the entry, even if the difference is outside the overlap.
        self.hashes.retain(|&(id, start, len), cached| {
            let stop = start + len; // This range passed the overflow check on insertion.
            id != heap
                || stop <= first
                || end <= start
                || shadow_bytes(shadow, start..stop).is_some_and(|s| blake3::hash(s) == *cached)
        });
        copy(first, bytes);
        self.hashes.insert(key, hash);
        self.counters.ranges_copied += 1;
        self.counters.bytes_copied += bytes.len() as u64;
        Ok(())
    }

    /// Return and reset this frame's totals without dropping cached ranges.
    pub(crate) fn take_frame_counters(&mut self) -> FrameCounters {
        std::mem::take(&mut self.counters)
    }

    /// Forget a heap's cached ranges without changing the frame totals.
    pub(crate) fn invalidate_heap(&mut self, heap: u64) {
        self.hashes.retain(|&(id, _, _), _| id != heap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_exact_shadow_bytes_to_the_identity_slot() {
        let mut cache = BindRangeCache::default();
        let mut shadow = [0x11; 96];
        shadow[32..64].fill(0x22);
        let mut host = [0x33; 96];
        let mut calls = 0;

        cache
            .bind(1, 1, 1, &shadow, |dst, bytes| {
                calls += 1;
                assert_eq!(dst, 1);
                assert_eq!(bytes.len(), 32);
                host[32..64].copy_from_slice(bytes);
            })
            .unwrap();

        assert_eq!(calls, 1);
        assert_eq!(host[32..64], [0x22; 32]);
        assert_eq!(host[..32], [0x33; 32]);
        assert_eq!(host[64..], [0x33; 32]);
    }

    #[test]
    fn skips_unchanged_bytes_and_copies_after_a_change() {
        let mut cache = BindRangeCache::default();
        let mut shadow = [0x11; 96];

        cache.bind(1, 1, 2, &shadow, |_, _| {}).unwrap();
        shadow[0] = 0x22; // Outside the named range.
        cache
            .bind(1, 1, 2, &shadow, |_, _| panic!("unchanged range copied"))
            .unwrap();

        shadow[95] = 0x33;
        let mut copied = None;
        cache
            .bind(1, 1, 2, &shadow, |dst, bytes| {
                copied = Some((dst, bytes.to_vec()));
            })
            .unwrap();
        assert_eq!(copied, Some((1, shadow[32..96].to_vec())));
    }

    #[test]
    fn overlapping_copy_cannot_leave_a_stale_hit_after_a_revert() {
        let mut cache = BindRangeCache::default();
        let mut shadow = [0x11; 96];
        let mut host = [0x00; 96];
        let mut copy = |dst: u32, bytes: &[u8]| {
            let start = dst as usize * 32;
            host[start..start + bytes.len()].copy_from_slice(bytes);
        };

        cache.bind(1, 0, 2, &shadow, &mut copy).unwrap();
        cache.bind(1, 1, 2, &shadow, &mut copy).unwrap();
        cache
            .bind(1, 0, 2, &shadow, |_, _| panic!("unchanged overlap copied"))
            .unwrap();

        shadow[32] = 0x22;
        cache.bind(1, 1, 2, &shadow, &mut copy).unwrap();
        shadow[32] = 0x11;
        cache.bind(1, 0, 2, &shadow, &mut copy).unwrap();
        assert_eq!(host, shadow);

        // The last copy also dirtied B. Its bytes now match its old hash again,
        // but it must not skip based on old cache state.
        shadow[32] = 0x22;
        let mut copied = false;
        cache.bind(1, 1, 2, &shadow, |_, _| copied = true).unwrap();
        assert!(copied);
    }

    #[test]
    fn takes_frame_counters_without_discarding_cached_ranges() {
        let mut cache = BindRangeCache::default();
        let mut shadow = [0x11; 64];

        cache.bind(1, 0, 2, &shadow, |_, _| {}).unwrap();
        cache.bind(1, 0, 2, &shadow, |_, _| {}).unwrap();
        shadow[0] = 0x22;
        cache.bind(1, 0, 2, &shadow, |_, _| {}).unwrap();
        assert_eq!(
            cache.take_frame_counters(),
            FrameCounters {
                ranges_copied: 2,
                bytes_copied: 128,
                copies_skipped: 1,
            }
        );
        assert_eq!(cache.take_frame_counters(), FrameCounters::default());

        cache
            .bind(1, 0, 2, &shadow, |_, _| panic!("frame reset lost cache"))
            .unwrap();
        assert_eq!(
            cache.take_frame_counters(),
            FrameCounters {
                copies_skipped: 1,
                ..FrameCounters::default()
            }
        );
    }

    #[test]
    fn heap_invalidation_forces_one_heap_to_copy_again() {
        let mut cache = BindRangeCache::default();
        let shadow = [0x11; 32];
        cache.bind(1, 0, 1, &shadow, |_, _| {}).unwrap();
        let mut calls = 0;
        cache.bind(2, 0, 1, &shadow, |_, _| calls += 1).unwrap();
        cache.invalidate_heap(1);

        cache
            .bind(2, 0, 1, &shadow, |_, _| panic!("wrong heap invalidated"))
            .unwrap();
        cache.bind(1, 0, 1, &shadow, |_, _| calls += 1).unwrap();
        assert_eq!(calls, 2);
    }

    #[test]
    fn rejects_short_and_overflowing_ranges_without_copying() {
        let mut cache = BindRangeCache::default();
        let shadow = [0x11; 63]; // One complete descriptor and 31 extra bytes.

        for (first, count) in [(0, 2), (2, 0), (u32::MAX, 1)] {
            let error = cache
                .bind(1, first, count, &shadow, |_, _| {
                    panic!("out-of-bounds range copied")
                })
                .unwrap_err();
            assert_eq!(
                error,
                BindRangeError {
                    first,
                    count,
                    shadow_slots: 1,
                },
            );
        }
        cache
            .bind(1, 1, 0, &shadow, |_, _| panic!("empty range copied"))
            .unwrap();
        assert_eq!(cache.take_frame_counters(), FrameCounters::default());
    }
}
