# Descriptor records slice 3a: API-created buffer views through the view table

Date: 2026-12-10 (run window 2026-12-11). Commit `aa068222`. Switch
`RIPTIDE_DESC_RECORDS=1` (default off), with `RIPTIDE_DESC_WINDOW=0` for the
pair. Design: `docs/design/descriptor-records.md`, slice 3.

## What it does

- `descriptor_record::ViewDesc::Buffer { base, count, element, stride, format,
  raw }` is the description an entry record names.
- `ViewTable` maps a description to a stable entry index and a generation.
  Re-creating the same description bumps the generation, so an old record
  resolves to **null** (a released view), never to the new resource; a forged
  index never resolves. `Record::entry(index, generation)` writes it.
- `CreateShaderResourceView` for a buffer (dimension 1, `host_count >= 9`)
  registers the entry and writes the 32-byte record into the title's cell
  (shadowed heaps only; in-place heaps use the slice-2b CopyDescriptors
  resolution; `no_shadow`/`refused` counted).
- `record_plan` resolves an `Entry` record: table lookup by (index, generation),
  then `resource_for_console_gpu(base)` **now**, then the existing
  `HostCellPlan::Buffer` create over the current host GPU VA. A re-placement is
  therefore found without touching a cell.
- Hot path unchanged: `resolve_record_cell` compares `(record key, kind, epoch)`
  per host cell first; the table lookup and resource walk happen only on a miss.

## Tests and gates

New: `a_re_created_view_bumps_its_generation_and_stales_old_records`,
`distinct_view_descriptions_get_distinct_entries`,
`a_record_of_another_kind_never_resolves_through_the_table`. Red-green: with the
generation bump removed the first fails, then passes. `cargo fmt --all --check`
clean; `cargo clippy -p riptide-loader --lib --release -- -D warnings` clean;
`cargo test -p riptide-loader --lib` 923 passed (debug and `--release`).

## WARP pair, STOP 3 (`pack-warp-3`, `VICTORY_VIEW_HEAP_LIMIT=802815`)

| switch | end | frames | draws_frame | DESC-RECORD | DESC-RECORD-ENTRY | new ids |
|---|---|---|---|---|---|---|
| off | STOP 3 | 3 | 4 | absent | absent | none |
| on | STOP 3 | 3 | 4 | `writes=9 inline=0 no_shadow=0 refused=1 refuse_encode=1 resolves=6 cache_hits=0 rebuilds=0 stale=0 window=0 ns=4140800` | `writes=2 resolves=0 stale=0 entries=2` | none |

Both runs stop cleanly at frame 3 with the same frame/draw counts; the entry
class is present at boot (two API-created buffer SRVs) and the write side is
exercised. `resolves=0` on the entry side because no table is bound before the
WARP limit (the first sampling draw uses `ResourceDescriptorHeap` indexing, which
WARP's JIT faults on — AGENTS.md). The 6 constant resolves are first-time
creates, so `ns=4,140,800` is creation-dominated (~690 µs/resolve); the steady
state (one key compare, `cache_hits`) needs frames the WARP bench cannot reach.
**Frames >= 4 must be validated on the real GPU, with the user present.**
