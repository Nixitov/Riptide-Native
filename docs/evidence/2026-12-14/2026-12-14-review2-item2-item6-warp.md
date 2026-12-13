# Review 2 item 2 (the three driver-written families) and item 6 (pool ids): gated, red-tested, WARP pair

- date: 2026-12-14; branch `research/483-pso-gap`; commit `9917fb98`, `dirty=0`
- review: `records-slice4-review-2.md` §1 F1, §1 F2 residual, §1 F8, §2.1/§2.4
- **no real-GPU run**: WARP only (AGENTS.md).

## 1. Item 2: the writers the driver performs

`Create*View`, the null write and the two `CopyDescriptors` calls write the destination cell
*inside the driver*, so a `Permit` taken before the call is the only place to ask.

| site | change |
|---|---|
| `view_destination_permit(handle)` | the gate question for a cell a create or copy is about to write; `None` when no heap owns it (the CPU-only staging cell). |
| `create_host_view_checked` | destination not writable → create into the staging cell and copy the finished descriptor with `host_cells::write_bytes`; `create_host_view_staged` no longer calls the driver's `CopyDescriptorsSimple`. |
| `write_null_view_with` | the host memset is `host_cells::zero` under the same permit; a refused cell keeps its bytes and counts `blocked_creation`. The title shadow's memset stays raw (not a shader-visible cell). |
| `CopyDescriptors` / `CopyDescriptorsSimple` | any refused destination range sends the call down the CPU copy, which writes through the gate per range; the `Simple` arms' raw `copy_nonoverlapping` is gone. |
| writer | `Writer::Creation` is issued by all three; `gate_for_records` keeps records-off byte-identical to before. |

The source test (`every_host_cell_writer_goes_through_the_gate`) now checks **structure**: no
`host_start`/`host_handle`-derived address reaches `ptr::copy`/`write_bytes` outside
`host_cells`, `Writer::Creation` is issued at least four times, and each of the three sites
calls the gate before writing. It caught the null write's memset on its first run.

## 2. Item 6: pools and ids

`WindowPool::reclaimable` (served a bind, every window free) + `RecordPools::prune` (runs on each
bind, counted as `WINDOW_POOLS_PRUNED`); `RecordPools::allocate_id` never returns an id a live
pool holds and is bounded by the 12-bit field `window_guard` carries (no id → no window, the
in-place path). The old `next_id` wrapped into live ids.

## 3. Gates

```
cargo fmt --all --check                             exit 0
cargo clippy --workspace -- -D warnings             exit 0
cargo test -p riptide-loader --lib                  976 passed, 0 failed
cargo test -p riptide-loader --lib --release        976 passed, 0 failed
```

Red first: `a_creation_or_copy_destination_a_submission_reads_is_not_writable` (staging cell has
no question; a submitted page refuses with `stale`; writable after the fence),
`a_pool_id_is_not_reused_while_its_pool_lives_and_empty_pools_are_pruned` (red with the old
cursor: it returned the live id 1 again), and the structure test.

## 4. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`, lock check on)

Both halves: `commit=9917fb98`, `dirty=0`, runner `21537079…2631F9F4`, `warp=True (flag file)`,
`RIPTIDE_DESC_LOCK_CHECK=1`, the 2026-12-11 env list.

| run | STOP-AT-FRAME | presents | dump |
|---|---|---|---|
| off (default path) | **n=3** | 2 | none |
| on (`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`) | **n=3** | 2 | none |

ON: `DESC-RECORD … rebuilds=3 deferred=0 deferred_stale_host=0 inplace_inflight=0`;
`DESC-WINDOW binds=0`; `DESC-CELL-GATE named=6 written=48 inplace_inflight=0 naming_calls=29
blocked_*=0`; `DESC-NULL-WRITTEN` lines now pass through the gate (`written` 24 → 48).

## 5. Limits

- WARP cannot bind a table, so `DESC-WINDOW binds=0`: item 6's pruning runs but no ring is
  exercised beyond the unit test, and item 2's gate decisions were never *refused* in this pair
  (`blocked_creation=0`). The refusal paths are unit-proven only.
- The gate question for a copy uses `Writer::Creation` (per the review's instruction), so
  `blocked_copy` only counts the deferred CPU-copy arm.
- Records-off still writes without the gate by design (`gate_for_records`): the default path is
  unchanged, and its write under a live submission is counted by `inplace_inflight`.
