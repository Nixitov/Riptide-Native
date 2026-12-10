# GPU-only census (dry run): trigger wired at submit, 0 promotions observed

Date: 2026-12-10. Run `l0-gate-p` (parity env, STOP 1300), dry run default.

Status: **confirmed** counts; the census is inconclusive because nothing was
promoted.

## Change

`execute_lists` (d3d12_xs.rs:18040) now promotes, at submit, the last bound
targets of every submitted list: `ListObject.target_resources[0..target_count]`
→ `ResourceObject.title_address` → `gpu_only::mark_gpu_written`. In dry run that
is `VirtualProtect(PAGE_NOACCESS)` only. UAV and copy-destination writers are
**not** recorded in this slice (no per-list UAV/copy set; skipped as the brief
allowed).

## Run (l0-gate-p)

```
GPU-ONLY frame=1300 eligible=545 decommits=0 bytes=0 faultbacks=0
        first_touch_cpu=32 first_touch_bytes=53825536 first_title=13
        first_other=19 tracked_bytes=2616860672
```

- `decommits=0` (dry run by design), `tracked_bytes` 2.62 GB armed.
- `first_touch_cpu=32` = 53.8 MB touched, 13 by the title image, 19 by other
  modules (VCRUNTIME/memset plus our own paths).
- **No promotion happened**: no `GPU-ONLY dryrun-touch` line was printed, so
  `mark_gpu_written` never found an armed range from the submit path. The 32
  touches are creation-armed ranges being touched, not post-promotion ones.
- WS 14.56 GB at 1300 vs 14.37 GB in `l0-gate-i`; private 23.05 GB. No crash,
  no guard; the launcher now kept the dump dir (`DUMPS removed=0`).

## Why no promotion (next)

`target_resources` is not a `ResourceObject` pointer set at submit in this path:
either the array is cleared by `Reset` before the submit reads it, or it holds
title VAs/handles. The census needs that field verified (log `target_count` and
one entry at submit) before the read/write decision rule can be applied. No
discard was enabled.
