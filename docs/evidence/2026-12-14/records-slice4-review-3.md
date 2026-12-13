# Third pass: the remaining host-cell writers, the new create-time lock, and the run

- date: 2026-12-14; branch `research/483-pso-gap` @ `a5d41454`; read-only, no run
- fixes reviewed: `d5e396d9` (default path, canaries, tail recheck), `36920d58` (guard scope),
  `9917fb98` (creation/copy/null gated, pools pruned, ids not reused)

## 1. Writes into a shader-visible host cell outside `host_cells`

Effectively none. `create_host_view_checked` asks `view_destination_permit` (`:12570`) and on a
refusal creates into the CPU-only staging cell and copies through `host_cells::write_bytes`
(`:12508-12513`); `write_null_view_with` zeroes through `host_cells::zero` (`:18738`) and keeps the
title-shadow memset at `:18735`; both copy APIs refuse a destination into the gated CPU copy
(`:20047`, `:20267`). Two raw writes remain inside `d3d12_xs` — `write_host_cell_locked` (`:13488`)
and `copy_host_bytes` (`:13993`) — reachable only from `apply_console_plan`, whose callers are the
two gated paths (pinned by `host_cells.rs:453-462`). One **debug-only bypass**: `verify_view_equality`
writes `host_handle` at `:18839`, under `RIPTIDE_VIEW_EQUALITY=1`, which no run sets.

## 2. `view_destination_permit` lock cost

It takes the heap registry (`heap_for_handle`) and then the scheduler mutex, via `permit`
(`:12523-12531`). It is reached from `apply_console_plan`, i.e. **under `DESC_WRITE_LOCK`**, and from
the bind mirror under the **title-map read guard**. The scheduler is never *held* across another
acquisition, so there is no cycle; it is a bounded wait, not a deadlock, and no fence is waited on
while holding a lock. It is, however, the hottest new lock: one heap probe plus one scheduler probe
on every `Create*View` and both copies. `36920d58`'s test assert covers `cell_unread` only, and this
path is not exercised under the guard by the suite, so that ordering is unproven.

## 3. Records off

Every new refusal point is wrapped in `gate_for_records` (`:13461`), which returns an open permit
when `RIPTIDE_DESC_RECORDS` is off, so the writes, their order and the range cache are the pre-slice-4
ones. Byte-identical at the code level; the only new work is the permit probes and counters.

## 4. Go / no-go

**GO** for one run, `RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`, STOP 300, with
`RIPTIDE_DESC_LOCK_CHECK=1`; read `DESC-RECORD`/`DESC-WINDOW`/`DESC-CELL-GATE` at the first report
and stop if `deferred_stale_host`, `exhausted` or `blocked_*` is non-zero before the first bind.
Residual risk: an extra scheduler/heap probe under `DESC_WRITE_LOCK` on the create path can stall a
recording thread (watchdog, not GPU), and a refused create leaves a stale descriptor.
