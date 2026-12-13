# Review fixes F6 and F9 on WARP: the submit path asks the gate nothing, and a new fence starts clean

- date: 2026-12-13 (session 5, continued); branch `research/483-pso-gap`
- commits: `e6082291` (F6), `01b430b6` (F9). The pair below ran on `01b430b6`, `dirty=0`.
- findings: `records-slice4-review.md` F6, F9. Earlier fixes (F1/F2/F10, then F5/F4/F3):
  `2026-12-13-review-f1-root-cause.md`, `2026-12-13-review-f5-f4-f3-warp.md`.
- **no real-GPU run**: WARP only (AGENTS.md).

## 1. What changed

**F6 (`e6082291`).** The pre-submit tail sync ran under `without_cell_queries`, which
answered "writable" for every page so the submit path never took the scheduler mutex. That
hid the 2026-12-13 stall and reopened the hazard: a page a pending submission reads could be
rewritten at submit time.

- `TailBind` carries the `Permit` the bind took (`Permit::from_writable` over the same
  page-granular `cell_unread_except` answer `name_range` gives).
- `sync_tail_binds` retags it for the tail's blocked counter and passes it to
  `mirror_table_range_typed` (new `permit: Option<Permit>` argument: `Some` = use it, `None`
  = a bind that names its range itself) and to `sync_tail_page`. The skipped-cell zeroing uses
  the same permit. Nothing on the submit path queries the gate.
- `without_cell_queries`, `CELL_QUERIES_OFF` and their three checks are deleted;
  `Permit::from_writable` loses its `#[allow(dead_code)]`.
- A refused mirror no longer calls `mirror_range_remember`: caching a refusal as "up to date"
  would make every later bind skip cells that still hold the old bytes.

**F9 (`01b430b6`).** `completed` is a monotonic maximum keyed by `queue as usize`. A queue and
its submit fence can be destroyed and re-created at the same address; the new fence numbers its
submissions from 1, so the old high-water mark made the first completion drop every new
submission with `fence <= done` — including one on the GPU — and release what it reads.
`Scheduler::forget_queue` clears the entry, called where the submit fence is created (before
the first signal and `note_submitted`). Submissions recorded against the old object stay
pending (fail closed).

## 2. Gates

```
cargo fmt --all --check                                      exit 0
cargo clippy --workspace -- -D warnings                      exit 0
cargo test -p riptide-loader --lib                           971 passed, 0 failed
cargo test -p riptide-loader --lib --release                 971 passed, 0 failed
```

New tests, each watched red first:

- `d3d12_xs::descriptor_record_tests::a_tail_sync_writes_only_what_its_bind_was_allowed_to_write`
  — a `TailBind` with `Permit::from_writable(false, Tail)` must stay unwritten at submit, and
  the same bind with `true` must be written (so the assertion is not vacuous). Red proof: with
  the inherited answer replaced by `Permit::from_writable(true, …)` (the old
  `without_cell_queries` behaviour) the refused bind was written.
- `release_scheduler::tests::a_recreated_fence_starts_its_queue_history_again` — old queue at
  fence 40 and completed; `forget_queue(1)`; a new fence-2 submission; a report of 1 must not
  retire it. Red proof: with `forget_queue` as a no-op the fence-2 submission was retired by
  the old 40.

## 3. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`, lock check on)

Both halves: `commit=01b430b6`, `dirty=0`, runner `ABFD2467…3673A2`, `warp=True (flag file)`,
`RIPTIDE_DESC_LOCK_CHECK=1` and the 2026-12-11 env list (`run-env.txt` in each cache).
Caches `fixes-warp-off-3`, `fixes-warp-on-3` (re-created for this pair).

| run | STOP-AT-FRAME | presents | dump | notes |
|---|---|---|---|---|
| off | **n=3** | 2 | none | no `DESC-RECORD` line (switch off) |
| on (`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`) | **n=3** | 2 | none | see below |

ON, last report of the run:

```
DESC-RECORD  writes=37 inline=0 no_shadow=0 refused=1 refuse_encode=1 refuse_stride=0
             refuse_unreadable=0 resolves=9 cache_hits=0 rebuilds=0 stale=3 window=0
             deferred=0 deferred_stale_host=0 inplace_inflight=0 ns=3946200
DESC-WINDOW  binds=0 reused=0 filled=0 freed=0 exhausted=0
DESC-CELL-GATE named=6 written=24 inplace_inflight=0 naming_calls=18 naming_cells=72
             naming_max_cells=4 naming_ms=0 blocked_mirror=0 blocked_tail=0 blocked_copy=0
             blocked_creation=0 blocked_retirement=0 blocked_record=0
```

Acceptance read: both halves reach STOP 3 with the same present count, no device loss, no
minidump, and **ON reports `inplace_inflight=0`** with `deferred=0`, `deferred_stale_host=0` and
every `blocked_*` 0. `refused=1` is the pre-existing `DESC-RECORD-REFUSE` on an unreadable
cell, the same one the F1 and F5/F4/F3 pairs reported.

**F6 is visible in the counters**: `DESC-CELL-GATE naming_calls` fell from 144 (the F5/F4/F3
pair) to 18, because the submit-time sync no longer names pages — only binds do. `named` fell
from 12 to 6 with it.

## 4. Limits

- WARP faults before a table bind, so `DESC-WINDOW binds=0` and no tail-bound table was
  exercised: F6's unit test is the evidence for the refusal, not a real bind. A real-GPU
  session with the user present is still the gate for both.
- F6 keeps the fail-closed shape: a refused tail sync leaves the old bytes and does not cache
  the range, so later binds retry. `blocked_tail` is the counter to watch on a real run; it is
  0 here because the bench binds no tail table.
- F9 clears the history at fence creation only. A completion value reported *late* by an
  already-destroyed fence object is still applied to the queue address; D3D12 allows the old
  object to be destroyed only after its work completes, so the value it reports is not
  speculative, and this is the fix the review names.
