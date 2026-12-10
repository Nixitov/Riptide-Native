# GPU-only pages: eligible cohort measured (2.875 GiB), release not shipped

Date: 2026-12-10. Commit `<code>`; run `l0-gate-i` (parity env, STOP 1300),
compare `l0-gate-h`.

Status: **confirmed** for the measured cohort; the release itself is **not
implemented** (instrument only).

## What landed

- `gpu_only_shape` / `page_is_live` (d3d12_xs.rs): a texture with
  RT/DS/UAV flags whose title page is Committed or Mapped is eligible; a
  read-only texture, a buffer, and a Reserved page are not. 4 unit tests.
- `note_gpu_only_eligible` at the create site; counters printed each profile
  as `GPU-ONLY ... eligible_bytes= ... eligible= ... decommits=0
  faultbacks=0 faultback_ms=0`.
- `RIPTIDE_GPU_ONLY_DECOMMIT=0` disables the decision.

`cargo test -p riptide-loader --lib`: 801 passed, 0 failed.

## Measured

`GPU-ONLY frame=1300 eligible_bytes=3087429632 eligible=547` — **2.875 GiB**,
within 0.02 GiB of the 2.86 GiB row from `2026-12-10-gpu-resource-duplication.md`.
The count is stable from frame 1080 to 1300, so the cohort is not transient.

| frame | private GB (this run) | private GB (l0-gate-h) | VRAM GB |
|---|---|---|---|
| 600 | 20.57 | 20.58 | 6.70 |
| 960/1000 | 21.45 | ~21.7 | 7.23 |
| 1300 | 22.82 | 23.01 | 8.25 |

No new exceptions, no TITLE-CRASH-REPORT. `decommits=0`, so private is
unchanged: the acceptance (≥2 GiB lower at 1300) is **not met**.

## Why the release is not shipped

The slice cannot be finished with a decommit alone. The title pages are
`MEM_MAPPED` section views: `VirtualFree(MEM_DECOMMIT)` is invalid on them and
`DiscardVirtualMemory` zero-fills while keeping the pages committed and
readable, so it would free physical RAM but neither release commit nor produce
a fault. To fault (and therefore to repopulate rather than return zeros) the
view must be unmapped back to its placeholder and re-mapped on first touch —
and the handler must then fill it from a GPU readback of the host resource,
which requires a copy queue and fence wait from inside the VEH. Without that
fill the slice would return zeros, which the brief forbids. The next step is
therefore the fault-back provider (readback heap, `d3d12_xs.rs` present
readback path), tested against a mock before the switch is turned on.
