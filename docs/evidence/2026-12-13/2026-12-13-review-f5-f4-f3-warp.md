# Review fixes F5, F4, F3 on WARP: the window is host-addressed, the window is named by its bytes, a refusal names its host

- date: 2026-12-13 (session 5); branch `research/483-pso-gap`
- commits: `8e3b4c20` (re-entry panic is part of the build), `b91a6fa0` (F5), `1de6835e` (F4),
  `b5e91cf0` (F3). The pair below ran on `b5e91cf0`, `dirty=0`.
- reviewer findings: `records-slice4-review.md` F3, F4, F5 (F1/F2/F10 landed earlier;
  F7 and F8 are already in the tree — see §4).
- **no real-GPU run**: WARP only (the descriptor-records path hung the real GPU on
  2026-12-13; AGENTS.md keeps it off the device until review passes).

## 1. What changed

| commit | finding | change |
|---|---|---|
| `8e3b4c20` | item 0 | `with_descriptor_write` panics on re-entry in every debug and test build (`RIPTIDE_DESC_LOCK_CHECK=1` still forces it in release). The depth is thread-local and unwinds through the frame, so a caught re-entry does not make every later write look nested. |
| `b91a6fa0` | F5 | A record window's base and step, its reset, its fill, the host probe length and both window diagnostics are host bytes (`host_increment`), not console strides. `table_window_offset` (the `RIPTIDE_DESC_WINDOW` path) follows the same arithmetic. |
| `1de6835e` | F4 | The window signature hashes `PLACEMENT_EPOCH`, `DESC_GENERATION` (it moves on every translate-map edit and on retire/revive) and the per-cell declared buffer kind. An entry view names its base in `Placements` at creation, so a re-placement there bumps the epoch. |
| `b5e91cf0` | F3 | A refused `write_record_cell` queues `(list, cell)`; `pin_deferred_record_hosts` drains it after the bind drops the title-map guard and names the host the cell still holds against the reading list. The dead `pinned`/`_pin_note` placeholder is gone. |

Lock order is unchanged: title-map (10) then `DESC_WRITE_LOCK` (20); the scheduler mutex is
never taken under the title-map guard (the deferred-host flush runs after `drop(_title_map)`).

## 2. Gates

```
cargo fmt --all --check                                      exit 0
cargo clippy --workspace -- -D warnings                      exit 0
cargo test -p riptide-loader --lib                           969 passed, 0 failed
cargo test -p riptide-loader --lib --release                 969 passed, 0 failed
cargo test --workspace --lib                                 all green (before the F3 commit)
```

New tests (each watched red first):

- `descriptor_race_tests::re_entering_the_descriptor_write_lock_panics` — red was a **hang**
  (the nested call deadlocked, exactly the 2026-12-13 fault); green panics and the next write
  on the same thread is admitted.
- `descriptor_record_tests::a_record_window_starts_at_the_ring_in_host_units` (red: 3072 vs
  6144) and `::a_record_window_steps_its_cells_by_the_host_increment` (red: reset cleared the
  high half of cell 0 as if it were cell 1). `TEST_INCREMENT` is process-global, so the tests
  that force it now share `with_test_increment`; without the lock the first version of these
  two was flaky under `--test-threads=4` (reproduced twice, then 3 clean runs).
- `descriptor_record_tests::a_window_signature_changes_when_a_placement_or_the_declared_kind_does`
  (red: `Raw` and undeclared had the same signature) and
  `::an_entry_view_names_its_base_for_the_placement_epoch` (red: the base was not named).
- `descriptor_record_tests::a_refused_record_write_keeps_the_host_its_cell_names_alive`
  (red with the queue push removed: the host stayed unnamed; green: named, then free after the
  list's fence).

## 3. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`, lock check on)

Both halves: `commit=b5e91cf0`, `dirty=0`, runner `448C183C…9D074A`, `warp=True (flag file)`,
`RIPTIDE_DESC_LOCK_CHECK=1` and the 2026-12-11 env list (`run-env.txt` in each cache).
Caches `fixes-warp-off-3`, `fixes-warp-on-3`.

| run | STOP-AT-FRAME | presents | dump | notes |
|---|---|---|---|---|
| off | **n=3** | 2 | none | no `DESC-RECORD` line (switch off) |
| on (`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`) | **n=3** | 2 | none | see below |

ON, last report of the run:

```
DESC-RECORD  writes=37 inline=0 no_shadow=0 refused=1 refuse_encode=1 refuse_stride=0
             refuse_unreadable=0 resolves=9 cache_hits=0 rebuilds=0 stale=3 window=0
             deferred=0 deferred_stale_host=0 inplace_inflight=0 ns=4837600
DESC-WINDOW  binds=0 reused=0 filled=0 freed=0 exhausted=0
DESC-CELL-GATE named=12 written=24 inplace_inflight=0 naming_calls=144 naming_cells=198
             naming_max_cells=4 naming_ms=0 blocked_mirror=0 blocked_tail=0 blocked_copy=0
             blocked_creation=0 blocked_retirement=0 blocked_record=0
DESC-RECORD-ENTRY writes=30 resolves=0 stale=0 entries=30
DESC-RECORD-TARGET resolves=8 rebuilds=0 stale=4
```

Acceptance read: both halves reach STOP 3 with the same present count, no device loss, no
minidump; **ON reports `inplace_inflight=0`** and `deferred=0`, `deferred_stale_host=0`, every
`blocked_*` 0. `refused=1` is the pre-existing `DESC-RECORD-REFUSE` on an unreadable cell
(`start=0x1e7b0000`, `readable=false`), the same one the F1 pair reported.

## 4. What this pair does not prove, and what remains

- WARP faults before a table bind (AGENTS.md), so `DESC-WINDOW binds=0`: F5/F4 are exercised
  by unit tests only, not by a real bind. F5's arithmetic is now covered at a host increment of
  64; the real-device claim still needs a run with the user present.
- F7 and F8 were already in the tree when this session started: `note_reset` removes the whole
  `OpenList` (hosts and pages, `release_scheduler.rs:123-134`, from `50d8b356`; test
  `a_list_reset_without_being_submitted_drops_its_names`), and the post-write canary is
  `cell_named_by_submission` (pending submissions only, `write_record_cell`'s `debug_assert`,
  from `e0a6edf2`). Both are ancestors of `fa693d3c`.
- **F6 is not done**: `sync_tail_binds` runs under `without_cell_queries`, which answers
  "writable" for every page, so the pre-submit tail sync can rewrite a cell a *pending
  submission* reads (the review's own hazard, narrowed to pages a bind mirrored in place).
  The fix is the one the review and `Permit::from_writable` name: `TailBind` carries the
  bind's permit answer, the tail passes that `Permit` into `mirror_table_range_typed` instead
  of letting it call `name_range`, and the `without_cell_queries` wrapper goes away. This is a
  signature change at five call sites, so it wants its own commit and its own pair.
- **F9 is not done**: `completed` is still keyed by `queue as usize`, so a re-created
  queue/fence at the same address starts with the old high water mark. Fix: clear
  `completed[queue]` when a submit fence is created (keep `pending`, which is still pinned).
- Limits of the measurement: free physical RAM was 18.0 GB (above the 17.5 GB gate); no
  minidumps were kept (`-DeleteDumps`); the OFF half reported no `DESC-RECORD` line at all,
  which is the switch being off, not a missing counter.
