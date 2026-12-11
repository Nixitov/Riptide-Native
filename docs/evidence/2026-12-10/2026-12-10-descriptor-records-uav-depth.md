# Descriptor records: UAV cells, depth-target resolution, window decision

Date: 2026-12-10 (run window 2026-12-11). Commit `d021ef40`. Switch
`RIPTIDE_DESC_RECORDS=1` (default off), `RIPTIDE_DESC_WINDOW=0` for the pair.

## What landed

- **`CellKind::Uav`**, derived from the root signature's UAV ranges
  (`range_type == 2`, `TableRangeInfo::uav_cells`). It is passed only while the
  records switch is on, so the off path is byte-identical. UAV cells are no
  longer treated as CBVs.
- **API-created UAVs**: `CreateUnorderedAccessView` registers an entry with
  `ViewRole::Uav`; `record_plan` resolves it to `HostCellPlan::EntryUav` and
  applies the stored description with `HostViewKind::Uav` against the resource
  current at the console VA.
- **Null UAV**: `write_null_uav` (buffer dimension, zero elements) for a
  UAV-range cell that cannot be served; `NullView::Uav`/`TailCell::NullUav`
  added. A title-built UAV V# cell resolves to that null (counted), never to an
  SRV.
- **Depth targets**: `OMSetRenderTargets` resolves the DSV handle through
  `resolve_target_view` before binding, so a re-bound depth view follows the
  current resource. `ClearDepthStencilView` and `ClearUnorderedAccessView*` have
  **no console vtable handler** (the clear slot wired is `list_clear_rtv`) and
  were never observed in the logs; when a slot is identified they use the same
  resolver.

## Tests and gates

Red-green: the UAV assertion in `the_shader_declared_role_beats_the_table_range`
fails with the UAV range check disabled, passes restored. fmt clean, clippy
`-D warnings` clean, 927 tests debug + release.

## WARP pair, STOP 3

| switch | end | draws_frame | counters | ids |
|---|---|---|---|---|
| off | STOP 3 | 4 | absent | 0 |
| on | STOP 3 | 4 | `DESC-RECORD-TARGET resolves=8 rebuilds=0 stale=4`; `DESC-RECORD-ENTRY writes=30 entries=30`; `DESC-RECORD … ns=2155300` | 0 |

`resolves` rose from 2 to 8 because the six depth binds now resolve (2 RTV + 6
DSV); `rebuilds=0` (no re-placements in three frames); `stale=4` are absent or
format-incompatible targets kept on their old mapping. Entry resolves are still
0 (no table bind before the WARP heap-indexing limit). Steady-state ns/frame
needs the real GPU.

## Slice 4 (windows): not needed yet

Every pair reads `window=0`; `descriptor_record::rewrite` already detects the
two failure modes and returns `NeedsWindow` (tests
`a_changed_key_while_recording_needs_a_window`,
`a_changed_key_outside_recording_is_rewritten_in_place`). Implement windows only
if a real session shows `window>0`.

## Real-GPU plan

Added as §10 of `docs/design/descriptor-records.md`: default path first
(STOP 600/1000/1400, compare with `screen-long-f`), then the records pair with
the counter thresholds and acceptance criteria, frames >= 4 only on the real GPU.
