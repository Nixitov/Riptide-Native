# Address-copy (one host copy per console address): measured split and first result

Date: 2026-12-10. Commits `01ace894` (feature, default off),
`9d4624c7`+ this note. Analysis only for the split; no extra game run.

## Split of overlapped backings at the guard (screen-lazy-b, frame 1432)

59 561 placements parsed in order (eager `backing`, lazy `deferred`/`created`).

| rule | backings | bytes | buffer | texture | target |
|---|---|---|---|---|---|
| a same VA + same desc | 9 | 1.5 MB | 1.5 MB | 0 | 0 |
| b same VA, diff desc | 1 300 | 766 MB | 124 MB | 251 MB | 390 MB |
| c partial overlap, diff VA | 24 754 | 4.69 GB | 647 MB | 2.53 GB | 1.51 GB |

Case (a) is already served by `existing_placement`; the lever is (b)+(c):
retire the older backing when a newer placement overlaps its range.

## Implementation (`RIPTIDE_ADDRESS_COPY=1`, default off)

- `retire_overlapped_on_placement` (d3d12_xs.rs ~35340): on every committed
  placement, retire older title-owned backings whose range overlaps the new
  range, through the existing two-submit aging queue (release waits for the
  last submit that used them). 
- Buffer borrow: `buffer_cover_for`/`buffer_cover_offset` (~35390) gives a
  buffer placement inside an older buffer a wrapper over the owner's host at
  `owner.gpu + (va - owner.title)`; `HOST_REFS` (`share_host`/`release_host_share`,
  ~33220, ~36935) keeps the host until the last wrapper goes. Tests in
  `address_copy_tests` (~35760).
- Retired host references: `resource_at`/`resource_containing*`/
  `resource_for_console_gpu`/`resource_covering_gpu` redirect to
  `newest_covering*` (never revive); `host_view_resource`/placed views use
  `redirect_decision`: outside recording revive, inside recording substitute the
  newest at VA or a null view (`REVIVED_IN_LIST`), removing the screen-long-e
  revival-during-recording crash. Counters `ADDRESS-COPY
  reused/retired/retired_bytes/newest_redirects/revived_in_list`.

## A/B (`screen-long-f` env, STOP 2400, dumps every 100)

Reports every 60 frames; 1020 is nearest to 1000 (no 1400/2000 report reached).

| run | 600 live/VRAM | 1020 | 1320 | last | guard/crash |
|---|---|---|---|---|---|
| A off | 6.10/6.70 GB | 6.68/7.35 | 7.76/8.47 | 1322 | crashed at 1322, no guard (C++ `0xe06d7363`) |
| B both | — | — | — | <60 | **crashed before frame 60**: 7 retirements, 0 reused, `ERASE-FAULT node=0xffffffff00000000`, title `+0x2474400`; minidump kept |

B counters never printed (no CPU-PROFILE). B dumps: none. A dump files from
earlier runs were cleared before B; none produced.

**Result:** the split says retire-on-overlap targets ~5.4 GB, but retiring a
backing at placement time in this code triggers the title's resource-erase path
before frame 60. The switch stays default off. Next step: defer the actual
retire/erase to after the placement's own submit (LARP `host::retire` per-list
`HeldResource`), rather than clearing cells synchronously at creation.

## 2026-12-10 (later): what the faults actually were, and the fix

Runs at `7156ac15` (side-table state, no `bits` writes).

- `screen-addr-a3` (both flags off, control): 600 → 6.10/6.70 GB,
  1020 → 6.64/7.31, 1380 → 7.76/8.47; `VRAM-GUARD` at 1490.
- `screen-addr-b2` (both on): fault before frame 60 at title `+0x2474400`
  (`mov eax,[rdi+r9]`), the title's own lazy table resolve. Dump: `r9` = table
  base, `rdx` = index word `0xd9ee0410`, table read at base + index*8. The
  earlier `screen-addr-b` dump is the same instruction with a different index
  (`0xda050410`): the index is not our `bits` residue, and the site is reached
  with a table base our change left behind.
- `screen-addr-iso` (address copy only, lazy off, 500 s): fault at 6 s in
  **our** `list_targets` → `D3D12Core!OMSetRenderTargets` → `nvwgf2umx`
  `mov rdx,[rax]` with `rax=0`: a bound render-target cell named nothing.
  `note_shadow_cell` records every view cell in `NamedCells`, and
  `retire_title_backing` nulled that cell (`null_cell_words`) and dropped the
  view in the placement path; the title still binds it.

Fix, `b58f3335`: retirement only marks the wrapper for redirection. The
destructive part (drop views, null cells, clear `host`, release) runs at the
submit boundary, and only when no recorded cell still holds the host's
descriptor (`still_named_in`); otherwise the item waits at the next boundary.
Unit test: a cell the title has not rewritten keeps the host, a rewritten one
frees it. Gates: 838 tests debug+release, clippy, fmt.

- `screen-addr-b3` (both on, `b58f3335`, 2400 s): **no fault**, frame 921.
  600 → 5.95/6.53 GB, 840 → 7.01/7.65; `retired=589`,
  `retired_bytes=1.28 GB`, `reused=0`, `newest_redirects=0`,
  `revived_in_list=418`. But 404 480 `retire-deferred` retries (589 items ×
  ~686 boundaries) and a 678 ms frame spike: the title's persistent views
  keep naming the retired copy, so the bytes are held, not saved.

**Conclusion.** Retiring a copy that a persistent descriptor names cannot free
anything, and re-creating it breaks descriptor stability. The oracle's rule is
the opposite: the copy belongs to the console range, and a re-placement finds
the same host resource (`shadow.rs:3421-3434`, `lookup:4495`; note §2). Next
slice is takeover at the same VA (`reusable_existing`, note §5.4/A), not
retirement. Address copy stays default off.
