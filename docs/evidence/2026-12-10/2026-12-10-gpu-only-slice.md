# GPU-only slice: VEH + discard shipped; only 17 MB released because the pages are not committed at creation

Date: 2026-12-10. Commit `<code>`. Run `l0-gate-j` (parity env, STOP 1300) vs
`l0-gate-i`.

Status: **confirmed** for the counts; slice **not effective** yet.

## What landed

`crates/riptide-loader/src/hle/gpu_only.rs`:

- `track(start, end, host, protect)` — records the range (BTreeMap, `RANK=250`,
  taken only by the handler; the handler never waits on a submit lock), installs
  `AddVectoredExceptionHandler(first=1)` **before** the first
  `DiscardVirtualMemory`, discards and sets `PAGE_NOACCESS`.
- VEH `handler` — on `EXCEPTION_ACCESS_VIOLATION` inside a tracked range:
  `PAGE_READWRITE`, fill (provider or zero-fill with one loud line), restore the
  title's protection, untrack, `EXCEPTION_CONTINUE_EXECUTION`.
- `untrack(start, end)` restores protection for a released/re-placed resource.
- Counters printed per profile.

Tests (7, all pass; 801 lib tests): tracked range rebuilt from the mock readback
and untracked; release restores protection; untracked address not ours; plus the
four eligibility tests from `1ec62423`.

## Run

```
GPU-ONLY frame=1300 eligible_bytes=3087167488 eligible=546 decommits=120
        bytes=17084416 faultbacks=13 faultback_ms=0
```

Only **120 of 546** ranges were discarded: **17.1 MB**, not 2.9 GiB. No crash,
13 faultbacks, 0 ms total.

| frame | private GB | WS GB | VRAM GB |
|---|---|---|---|
| 600 | 20.57 | 13.82 | 6.70 |
| 960 | 21.33 | 14.09 | 7.15 |
| 1300 | 23.22 | 14.92 | 8.42 |

No new exception, no TITLE-CRASH-REPORT. Acceptance (≥2 GiB available RAM at
1300) is **not met**; private is 0.4 GB *higher* than `l0-gate-i` (noise plus the
extra tracking).

## Root cause of the small take-up

`track` discards immediately after the host resource is created, but at that
moment most of the eligible resource's pages are still `Reserved`: the title
maps its pool pages afterwards (`XMemMapPhysicalPages`). `DiscardVirtualMemory`
and `VirtualProtect` fail on uncommitted pages, so `track` returns false and the
range is dropped (120 succeeded because those pages happened to be committed
already).

Fix: hook the map event — when `XMemMapPhysicalPages` commits pages that belong
to a tracked-eligible host resource, discard the newly committed interior then.
That is the next slice; the VEH and counters are ready for it.
