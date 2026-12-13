# Review F1: the gate for all host-cell writers — attempted, failed the WARP gate, reverted

- date: 2026-12-13, session 2
- branch `research/483-pso-gap`: `16e5de45` (F1), reverted by `7901878e`
- review: `records-slice4-review.md` (F1-F10)
- outcome: **F1 does not ship.** It passed fmt/clippy/961 debug+release tests but the
  WARP pair crashed at frame 2 (`gate-warp-on-3`: `EXCEPTION frame 2`,
  `DUMPS kept_newest=…dmp`). After the revert the same pair stops cleanly
  (`revert-warp-on-3`: STOP-AT-FRAME n=3, presents=2, no dump, the slice-4
  `DESC-RECORD` line unchanged). The cause was not found inside this session, so the
  change is reverted rather than left on the branch.

## What was built (and why it is kept in history)

`16e5de45` implemented the review's F1 shape:

- `release_scheduler`: a bind names the host **pages** of its range (one reference per
  page, counted per open list, moved into the submission at submit, dropped on
  completion; a reset drops the destroyed recording). Queries `cell_unread`,
  `cell_unread_except` (F6's shape, a not-yet-submitted recording is not executed),
  `cell_named_by_submission` (the canary).
- `hle/host_cells`: `name_range` names a bind's pages and answers writability; `permit`
  answers for non-bind writers; the raw primitives (`write_bytes`, `zero`,
  `write_words`) exist only there; one blocked counter per writer; `inplace_inflight`
  canary.
- Writers converted: bind mirror (copy, retired redirect, zero, translate), tail sync,
  CopyDescriptors destination, record resolver, retirement nulling (with the host
  pinned on refusal), ring copies. `apply_console_plan` reduced to one caller.
- `the_only_host_cell_writers_are_this_gate`: a source test that fails if a raw write
  through the bind/tail destination (` to as *mut …`, `host_cell as *mut …`) reappears
  or if `apply_console_plan` gains a second caller. It caught one (a title-cell copy
  in `copy_record_cells`, renamed `title_to`).
- New tests: the gate's permit against a submitted list, the scheduler's page counts,
  `cell_unread_except`, and the existing incident test re-expressed on pages. 961
  tests, debug and release.

## Why the WARP run matters more than the tests

All 961 tests are single-threaded and drive the gate through explicit permits; the
WARP boot exercises the real bind/tail/copy paths with the title's own threading. It
crashed at frame 2 with no panic line and no unknown device id logged before the fault,
so the failure is in the new code path under real ordering, not in a unit's logic. That
is exactly the class the pair exists to catch.

## Candidates for the next session (in the order they should be tried)

1. `name_range`'s page count for a *window* bind: a window bind passes
   `Permit::open(Mirror)`, but the range it names (`host_start + window`) is still
   within the heap; if the ring overlaps a title-named page, the tail/copy paths that
   use `permit(list, …)` can see a page the current list named and refuse a needed
   write (wrong pixels, not a crash) — or, worse, `host_named_by_cell` is called on a
   refused cell whose bytes are the *title's*, not a host descriptor.
2. `check_after` runs under `DESC_WRITE_LOCK` (through `apply_plan_to_cell`) and takes
   the scheduler mutex: a lock-order inversion with `lock_order`'s ranks that no test
   covers; move the canary outside the write lock.
3. `host_increment(record.kind)` before the device's increment is probed returns 0/1 on
   some heaps: `name_range`'s stride then names the wrong pages (or none).
4. The retirement null now pins a host when refused; `pin` is permanent, so the VRAM
   guard can fire earlier than before — measure `live_resources`/`vram_usage` at 600
   before trusting it.

## The rest of the review

F2-F10 are **not implemented**. They are independent of the F1 crash and should land in
their own commits, in the review's risk order, with the tests the review names:
window pool keyed by the heap with host-unit offsets (F2/F5, test with increment 64),
signature over the produced bytes plus epoch/generation/buffer kind and entry records
naming their base in `Placements` (F4), deferred writes keeping the old host (F3, the
`pin` added in `16e5de45` is a starting point), the smaller items F6-F10, and detection
for the cross-thread RTV resolve-vs-record race.

## Gates

- `cargo fmt --all --check` 0; `cargo clippy -p riptide-loader --lib --release --
  -D warnings` 0; `cargo test -p riptide-loader --lib` 953 (post-revert, debug and
  release).
- WARP pair, `pack-warp-4`, STOP 3, `VICTORY_VIEW_HEAP_LIMIT=802815`:
  `revert-warp-on-3` STOP-AT-FRAME n=3, presents=2, no dump,
  `DESC-RECORD … window=0 deferred=0 inplace_inflight=0`.
- No real-GPU run.
