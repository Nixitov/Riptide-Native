# F1 root cause: `DESC_WRITE_LOCK` entered twice on the submit path (a self-deadlock)

- date: 2026-12-13, session 4; branch `records-f1-gate` (merged into
  `research/483-pso-gap` as the F1 commit)
- the fault in `gate-warp-on-3` / `f1-warp-a|b` is the **title's watchdog fail-fast**
  (`+0x2215c35`, `mov dword [0],0`), ~41 s after start: a thread stalled past the
  heartbeat deadline. The dump's blocked threads resolve to `run!Condvar::wait+0x33`
  (`hle::xasync`), no loader mutex frame.

## The measurement that named it

`host_cells` gained naming counters (`CELL-NAME`, `DESC-CELL-GATE
naming_calls/naming_cells/naming_max_cells/naming_ms`). On the crashing build:
**11 naming calls, 4 cells each, 1 page, 0-400 ns, `naming_ms=0`** — the "F1 is slow over
unbounded ranges" model is refuted; the loop stops after 11 binds.

Isolation then pinned the place: `sync_tail_binds` disabled → **STOP 3**. Everything else
(refusals off, windows off, reset restored, scheduler out of the title-map guard) still
stalled. Inside `sync_tail_binds` the only thing that can block a thread is a lock.

## The cause

`write_tail_cell` runs its locked half as
`with_descriptor_write(|| write_tail_cell_locked(...))`, and F1's gated plan writer
(`apply_plan_to_cell`) entered `with_descriptor_write` again. `DESC_WRITE_LOCK` is a
`std::sync::Mutex`: **re-entering it on one thread is a self-deadlock**. The submitting
thread never returned, the title's heartbeat stopped, the watchdog killed the process
~30 s later. It is deterministic and it only appears once a tail page has a plan to apply
— which is why every logical variant still stalled.

## The fix

- `write_tail_cell_locked` applies the plan directly (it already holds the lock) and asks
  `permit.writable()` itself; `apply_plan_to_cell` stays the locking form for every other
  caller.
- `with_descriptor_write` now counts its thread-local depth and panics on re-entry when
  `RIPTIDE_DESC_LOCK_CHECK=1` (tests legitimately nest through helpers, so the check is
  opt-in). The run below had it on.
- Also kept from this session: `name_range` runs before the title-map read guard, the
  canary is a pure counter, the pre-submit tail sync takes no scheduler mutex
  (`without_cell_queries`), and a refused bind of any cell kind is diverted to a window.

## WARP pair (`pack-warp-4`, STOP 3, `VICTORY_VIEW_HEAP_LIMIT=802815`)

| run | result |
|---|---|
| `f1final-warp-a` (records on, lock check on) | **STOP-AT-FRAME n=3**, no dump, presents=2 |
| baseline `base-warp-1|2`, revert `revert-warp-on-3` | STOP 3, presents=2 |

```
DESC-RECORD  writes=37 ... resolves=9 rebuilds=3 stale=0 window=0 deferred=0
             deferred_stale_host=0 inplace_inflight=0
DESC-CELL-GATE named=12 written=27 naming_calls=144 naming_cells=198
             naming_max_cells=4 naming_ms=0 blocked_*=0
```

`rebuilds=3` is the gate doing real work (the earlier attempts reported 0 because every
write was deferred); `inplace_inflight=0`.

## Gates

fmt 0; clippy `-D warnings` 0; 962 tests debug and release.
