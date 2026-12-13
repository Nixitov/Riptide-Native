# Second review, items 1/3/4/5 (+6 partial) on WARP; item 2 and the pool work remain

- date: 2026-12-14; branch `research/483-pso-gap`; review: `records-slice4-review-2.md` (`92f0469a`)
- commits: `d5e396d9` (items 1, 3, 4), `36920d58` (item 5, item 6 partial)
- **no real-GPU run**: WARP only (AGENTS.md).

## 1. What changed

| item | state | commit | change |
|---|---|---|---|
| 1 default path | **fixed** | `d5e396d9` | `gate_for_records`: with records off the gate is advisory, so a bind writes exactly what it wrote before slice 4 (a refused bind there has no window to divert to). Applied to the bind mirror and to the `TailBind` answer. |
| 2 F1 bypasses | **not done** | — | `create_host_view_checked`, `write_null_view(_with)` from create paths and the `CopyDescriptors` destination are still ungated; `Writer::Creation` still unused. |
| 3 canaries | **fixed** | `d5e396d9` | `Permit` carries `stale` (a submission names the page), answered in the same lock as `writable` (`Scheduler::name_cell_pages`). `descriptor_record::INPLACE_INFLIGHT` counts a record write that *commits* under a live submission; `host_cells::INPLACE_INFLIGHT` counts the advisory default path doing the same. The `debug_assert` in `write_record_cell` is gone. |
| 4 F6 snapshot | **fixed** | `d5e396d9` | The tail sync re-asks at submit whether a submission named its page after the bind; if so it refuses and prints `DESC-TAIL-STALE-PERMIT`. Legal there: no title-map guard is held. |
| 5 guard scope | **fixed** | `36920d58` | `record_range_needs_window` reads title cells under the guard and asks the key probe, the placement/registry lookup and the scheduler after it. `cell_unread` asserts in tests that the guard is not held — the regression test. |
| 6 pools/id/dup | **partial** | `36920d58` | Duplicate `RESOLVE_NS` add and the stale `EXPERIMENT: tail sync disabled` comment removed. Pool pruning and the 12-bit pool-id wrap are **not** done. |

Also fixed (review 2 §1 F5 leftover): the gate named `host_start + offset` while the writes land
at `host_start + host_offset(...)`; both naming sites now name the pages actually written.

## 2. Gates

```
cargo fmt --all --check                             exit 0
cargo clippy --workspace -- -D warnings             exit 0
cargo test -p riptide-loader --lib                  974 passed, 0 failed
cargo test -p riptide-loader --lib --release        974 passed, 0 failed
```

Red-first tests: `a_default_path_bind_is_never_refused_or_skipped` (red with the advisory
override a no-op: the cell a submission reads was left unwritten),
`the_inplace_canary_counts_committed_stale_writes_only` (red: no counter moved),
`a_tail_sync_refuses_a_page_a_submission_named_after_the_bind` (red: the stale page was
rewritten). Item 5's regression test is the `lock_order::held(TITLE_MAP)` assertion in
`release_scheduler::cell_unread`: the whole suite passes with it, so no bind queries the
scheduler under the guard today; a reintroduction fails the suite.

## 3. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`, lock check on)

Both halves: `commit=36920d58`, `dirty=0`, runner `3FF3BE01…F7EF7E7`, `warp=True (flag file)`,
`RIPTIDE_DESC_LOCK_CHECK=1`, the 2026-12-11 env list.

| run | STOP-AT-FRAME | presents | dump |
|---|---|---|---|
| off (default path, advisory gate) | **n=3** | 2 | none |
| on (`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`) | **n=3** | 2 | none |

ON: `DESC-RECORD … deferred=0 deferred_stale_host=0 inplace_inflight=0`,
`DESC-WINDOW binds=0`, `DESC-CELL-GATE … inplace_inflight=0 … blocked_*=0`, no
`DESC-TAIL-STALE-PERMIT` line.

## 4. What this does not prove

- WARP faults before a table bind, so `DESC-WINDOW binds=0`: item 4's re-check and item 3's
  record canary are unit-proven only (no tail-bound table is bound on this bench). The OFF half
  does exercise the advisory path, but not a refused one.
- `inplace_inflight=0` is now a *real* zero (the counters are wired), and it means "no write
  committed under a live submission in this run" — for both halves.
- **Item 2 is the remaining safety gap** and the review's own go/no-go condition: a
  placed-view create or a `CopyDescriptors` destination on a worker thread can still rewrite a
  cell a submitted list reads. Item 6's pool pruning and id wrap also remain.
