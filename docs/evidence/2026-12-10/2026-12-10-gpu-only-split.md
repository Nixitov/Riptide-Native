# GPU-only v3: range split at VirtualQuery boundaries releases 2.79 GiB of physical pages

Date: 2026-12-10. Commit `<code>`. Run `l0-gate-m` (parity env, STOP 1300) vs
`l0-gate-i`.

Status: **confirmed** for the released bytes; acceptance **not confirmed**
(available RAM is not in the profile line).

## Change

- `track` now walks `VirtualQuery` across the range and discards/protects each
  committed region separately (`gpu_only.rs`), so a range crossing the title's
  per-view allocation boundary no longer fails as a whole. Each sub-range is
  tracked on its own; a refusal logs `api`, `GetLastError` and the first four
  `AllocationBase/RegionSize` pairs (first 8 only).
- `untrack` restores every sub-range inside the released span.
- Creation now calls **both** `note_pending` (pages still Reserved) and `track`
  (pages already Mapped); the map event covers late maps.
- `first_touch_cpu` printed in the GPU-ONLY line.

## Run

```
GPU-ONLY frame=1300 eligible_bytes=3087429632 eligible=547
        decommits=45525 bytes=2991857664 faultbacks=0 faultback_ms=0
        first_touch_cpu=561
```

**2.79 GiB** of physical pages released, 45 525 sub-ranges, 561 first touches,
0 faultbacks, no exception, no MEMORY/VRAM-GUARD, no TITLE-CRASH-REPORT.

| frame | private GB | WS GB | VRAM GB |
|---|---|---|---|
| 600 | 20.71 | 13.81 | 6.70 |
| 960 | 21.44 | 14.17 | 7.20 |
| 1300 | 23.12 | 14.62 | 8.34 |

`private` and `working_set` are flat against l0-gate-i (22.82 / 14.37 at 1300):
as expected the commit charge does not fall (the pages stay committed), and the
working-set counter did not move either. **Available physical RAM is not on the
CPU-PROFILE line**, so the acceptance metric cannot be read from this log; only
the MEMORY-GUARD line would show it, and it did not trip. The 2.79 GiB is real
(the discard counter is the same call the probe measured at +513 MB for 512 MiB)
but its effect on the number the guard polls is unmeasured. Next: add
`avail_phys` to the profile and repeat.
