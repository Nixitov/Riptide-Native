## Descriptor records slice 3c: bound RTV/DSV handles resolve the current resource

Commit `7e4a8080`. Switch `RIPTIDE_DESC_RECORDS=1`, `RIPTIDE_DESC_WINDOW=0`.

- `ViewDesc` now keeps the console VA the RTV/DSV named (`title_address`).
- `resolve_target_view(handle)` looks up the description, finds the resource
  current at that VA, and compares its host with the handle's recorded host.
  Same host: nothing. Different host: rebuild the same view in the same host
  cell against the current host (creation during recording), after
  `revive_view_allowed` guards the format/flags; an incompatible resource keeps
  the old mapping and counts stale. No `create_host_backing` resurrection.
- `OMSetRenderTargets` (each RTV) and `ClearRenderTargetView` call it first when
  the switch is on; `DESC-RECORD-TARGET resolves=/rebuilds=/stale=` reports it.
- Hot path: one hashmap probe per bound target handle; unchanged host is a
  pointer compare, no create.

Red-green: `a_target_view_rebuilds_only_when_the_current_backing_differs`
(fails with the predicate forced true). fmt/clippy clean, 925 tests.

WARP pair, STOP 3:

| switch | end | draws_frame | counters | ids |
|---|---|---|---|---|
| off | STOP 3 | 4 | absent | 0 |
| on | STOP 3 | 4 | `DESC-RECORD-TARGET resolves=2 rebuilds=0 stale=4`; `DESC-RECORD-ENTRY writes=30`; `DESC-RECORD ... ns=5027800` | 0 |

`rebuilds=0` because no re-placement happens in three frames; `stale=4` are
targets whose current resource is absent or format-incompatible, kept on their
old mapping. DSV clears and UAVs are not in this slice (the DSV clear handler
and a `CellKind::Uav` are the remaining work).

## Descriptor records release slice: record cells stop naming hosts

Commit `75aa32b6`. Same switch.

- `NamedCells::forget(cell)` and `forget_named_cell(handle)`: both record writers
  drop the cell's host-name entry once a record replaces the host bytes, so a
  superseded host is no longer held by a cell that now names a description. The
  release scheduler stays the only lifetime authority.
- Simulation over the pure parts (`a_record_cell_never_resolves_a_released_host_and_does_not_leak`):
  create at X (list names H1) → re-place X to H2 (the record is unchanged) →
  release H1 after its fence (never resolved) → the next list names H2, its
  release defers and completes. No released host is returned; no leak.
- `a_cell_that_now_holds_a_record_stops_naming_its_host` covers the forget.

fmt/clippy clean, 927 tests. WARP pair, STOP 3:

| switch | end | draws_frame | counters | retire-deferred | release-violation | ids |
|---|---|---|---|---|---|---|
| off | STOP 3 | 4 | absent | 0 | 0 | 0 |
| on | STOP 3 | 4 | same as 3c | 0 | 0 | 0 |

Only the real GPU (user present, frames >= 4) can show the effect this slice is
for: `retire-deferred` retries and live VRAM after real re-placements, and the
steady-state `ns` per frame. WARP stops before the first heap-indexing draw.
