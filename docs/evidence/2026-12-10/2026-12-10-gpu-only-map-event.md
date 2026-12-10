# GPU-only v2: discard on the map event — 973 ranges, 64 MB, no crash; take-up still small

Date: 2026-12-10. Commit `<code>`. Run `l0-gate-k` (parity env, STOP 1300) vs
`l0-gate-i`/`j`.

Status: **confirmed** for the counts; acceptance **not met**.

## What changed

- `gpu_only::note_pending(start, end, host)` at host-resource creation (the
  pages are Reserved then) instead of an immediate track.
- `gpu_only::on_pages_mapped(start, end)` called from `xmem::map_pages` after
  the commit, which tracks and discards the intersection.
- `mark_gpu_written(address)` exists; a fault on a range with no GPU write is
  the title's first touch: restore protection, untrack, `FIRST_TOUCH_CPU += 1`,
  no readback (a write-fault would otherwise get zeros over the CPU's own data).
- Release/re-place: `untrack` restores protection (unchanged).

Tests: 806 lib tests pass, including `a_pending_range_is_tracked_when_its_pages_are_mapped`
and `a_first_touch_is_not_rebuilt_from_the_gpu`.

## Run

```
GPU-ONLY frame=1300 eligible=546 decommits=973 bytes=63766528
        faultbacks=0 faultback_ms=0
```

| frame | private GB | WS GB | VRAM GB |
|---|---|---|---|
| 600 | 20.55 | 13.83 | 6.70 |
| 960 | 21.42 | 14.10 | 7.19 |
| 1300 | 23.21 | 14.95 | 8.40 |

No new exception, no TITLE-CRASH-REPORT, no MEMORY/VRAM-GUARD.

## Why only 64 MB of 3.09 GiB

1. **Most pool pages are mapped at boot.** `xmem_mapped` is 10.7 GB by frame 60,
   before any eligible resource exists, so `on_pages_mapped` never sees them.
2. **In-place tracking at creation still fails for 426 of 546 ranges**: with
   `gpu_only_eligible` true (pages Mapped), `DiscardVirtualMemory` or
   `VirtualProtect(PAGE_NOACCESS)` is refused on those views. The probe used a
   `CreateFileMappingW` view; the title's views come from
   `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)`, which is the difference to test
   next (`examples/section_discard_probe.rs` can take the placeholder path).

So the release must (a) be attempted at creation for already-mapped ranges and
(b) work on placeholder-backed views. `first_touch_cpu` is counted but not yet
printed; that is a one-line addition to the GPU-ONLY line.
