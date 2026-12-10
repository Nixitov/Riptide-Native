# L0 RAM gate: parity reached, gate measured, failure moves from RAM to VRAM

Date: 2026-12-10. Code `ad0d38ae` (gate), `537ba5f0` (run-env.txt).
Runs: `l0-gate-g` (STOP 1300), `l0-gate-h` (STOP 2200), both fresh caches,
exact screen-long-b environment (25 `RIPTIDE_*` + `VICTORY_VIEW_HEAP_LIMIT`,
`pack-new-13.hsh` `fingerprint=verified`).

Status: **confirmed** for every number; the older divergence was the missing
`RIPTIDE_STORAGE=1` and `RIPTIDE_MAP_UPLOAD=1` (with the full env the run
reaches 22,669 resources at 1320, against 22,048 in screen-long-b).

## Numbers (GiB, CPU-PROFILE)

| frame | private (gate) | private (screen-long-b) | live (gate) | VRAM GB (gate) | l0_bytes |
|---|---|---|---|---|---|
| 600  | 19.16 | 19.39 | 5.68 | 6.70 | 0 |
| 1300 | 21.43 | 21.63 (1320) | 7.02 | 8.25 | 0 |
| 1380 | **22.46** | **24.22** | 7.85 | 9.12 | **0** (was 2.70 GB) |

At 1300 the gate cannot act: VRAM 8.25 GB against a 10.91 GB budget leaves
2.66 GB, more than the 3 GiB overflow margin, so both runs have `l0_bytes=0`.
The gate first bites at ~1380, where screen-long-b moved 2.70 GB to L0: this
run keeps it in VRAM, so `l0_attempts=0`, private is **1.76 GiB lower**, and
VRAM is 0.59 GB higher.

## Outcome

The run then trips `VRAM-GUARD usage=10090647552 budget=11485569024
frame=1431 source=present` — **7 frames earlier** than screen-long-b's
`MEMORY-GUARD` at 1438. The total footprint is unchanged; the gate only
re-partitions it. Acceptance "L0 ≈ 0 while VRAM has >1.5 GB headroom" holds at
1300 (2.66 GB headroom, `l0_resources=0`), but the ≥2 GiB private reduction at
1300 is **not** met (21.43 vs 21.63 GiB; the reduction appears at 1380, after
the requested frame).

## Next

Step (2) is not a win on its own. Steps (3) free-deferred-at-refs==0 and (1)
release-unbound-host-PSOs were not started: with VRAM now the binding limit at
1431, they must be measured together with a VRAM accounting line (host PSO
bytes are not in any counter today).
