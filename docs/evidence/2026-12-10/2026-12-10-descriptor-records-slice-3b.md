# Descriptor records slice 3b: texture SRVs from the stored description

Date: 2026-12-10 (run window 2026-12-11). Commits `9b3882fc` (slice) and
`b45674c2` (six-word console form). Switch `RIPTIDE_DESC_RECORDS=1` (default
off), `RIPTIDE_DESC_WINDOW=0` for the pair.

## What it does

- `ViewDesc::View { base, role: Srv, words: [u32; 12] }` stores the host D3D12
  SRV description the create built. The description names no resource, so it is
  recreated unchanged against whatever resource lives at the console VA `base`
  when a list binds the cell.
- `CreateShaderResourceView` for a non-buffer view registers the entry and
  writes the entry record into the title cell (shadowed heaps; in-place heaps
  keep the slice-2b CopyDescriptors resolution).
- `record_plan` resolves `View` to `HostCellPlan::EntrySrv { pointer, words }`;
  `apply_console_plan` calls the same `create_host_view_staged(Srv, host,
  words, ...)` the create used. A suballocated offset is refused (null), never
  read elsewhere.
- A re-created description bumps its generation (same table as 3a), so old
  records resolve null.
- Hot path unchanged: one `(record key, kind, epoch)` compare per unchanged
  cell; the table lookup and resource walk happen only on a miss.

UAV and RTV/DSV roles are not in this slice: the table has no UAV register type
(`CellKind` has Cbv/Srv/Other) and the handle classes need the console-handle
resolution of slice 3c.

## Tests and gates

`a_texture_view_description_is_its_own_entry` (distinct descriptions get
distinct entries; lookup is generation-checked) plus the 3a table tests. Red:
the variant did not exist; the generation test also fails with the bump
removed. fmt clean, clippy `-D warnings` clean, 924 tests debug + release.

## WARP pair, STOP 3

| switch | end | frames | draws_frame | counters | ids |
|---|---|---|---|---|---|
| off | STOP 3 | 3 | 4 | absent | 0 |
| on | STOP 3 | 3 | 4 | `DESC-RECORD writes=37 refused=1 resolves=9 stale=3 ns=4354200`; `DESC-RECORD-ENTRY writes=30 resolves=0 stale=0 entries=30` | 0 |

The pair caught a wiring error: the texture branch required 9 words, but the
plain console form is six, so `entries` stayed at 2; with the gate fixed the
boot records 28 texture entries (30 with the two buffers). `resolves=0` on the
entry side because no table is bound before the WARP heap-indexing limit. The 9
constant resolves are first-time creates, so `ns` is creation-dominated; the
steady-state one-compare cost needs frames >= 4 on the real GPU, with the user
present.
