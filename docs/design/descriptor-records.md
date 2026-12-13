# Descriptor records: cells that describe a view, host views resolved at bind

- date: 2026-12-10
- status: design chosen; slice 1 committed (record type, encode/decode, recognition); slice 2 committed (constant records, resolution, per-cell key, placement epoch, counters); slice 3a/3b/3c committed (buffer SRVs, texture SRVs, RTV/DSV bind resolution); UAV cells and the release slice committed; **slice 4 committed 2026-12-13 (`923fbd6a`)**: a changed cell is served from a per-list window and the guard refuses any in-place write into a cell a live list may read (`docs/evidence/2026-12-13/2026-12-13-descriptor-records-slice-4.md`); real-GPU plan in §10
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- reference: LARP `C:\Users\Nix\Desktop\VIctory-research\repos\larp` @ `0f50bf7` (GPL-3.0; behaviour only, no code copied)
- labels: **confirmed** = read in the code at the cited lines; **probable** = follows from confirmed code; **hypothesis** = not measured
- line numbers are as of `6d3a67a0`; `d3d12_xs.rs` is ~49k lines and every edit moves them
- companions: `docs/evidence/2026-12-10/2026-12-10-address-copy.md`,
  `...-host-backing-retirement.md`, `...-lazy-backing.md`, `...-gpu-resource-duplication.md`,
  and the two comparison notes `larp-notes/2026-12-10-composite-vs-larp.md`,
  `larp-notes/2026-12-10-gpu-memory-model.md`.

---

## 1. The invariant we are buying

**A host descriptor must never be the only thing that names a host resource.**

Today it is. Every `Create*View` writes a host descriptor into our own host heap and copies
the same 32 bytes into the title's cell (`copy_view_to_shadow`, `d3d12_xs.rs:14545`); the
title then copies those cells around (`CopyDescriptors`, its own `memcpy` into a table) and
we mirror the 32-byte cells into the host heap the GPU reads (`mirror_table_range_typed`,
`:6874`, the copy at `:6961`; `sync_tail_page`/`write_tail_cell`, `:7490`, `:7598`). A cell
therefore names a specific host `ID3D12Resource` **for the rest of the process**: re-bound
views, recorded lists, mirrored cells and GPU VAs all keep naming it. When the title
re-places a streamed resource over the same console address, the old host backing cannot be
freed: `retire` waits for "no cell names it", and cells never stop naming it (404 480
`retire-deferred` retries and 1.28 GB held,
`docs/evidence/2026-12-10/2026-12-10-address-copy.md:86-100`). Measured result: ~4.7 GB of
duplicated backings, the VRAM guard at frame ~1470, never past the black boot.

LARP's invariant is the opposite: the title's cell holds **LARP's own record**, a
description rather than a host object, and the host view is made from the record when a list
that reads it is recorded. A re-placement produces *no* new cell content; the resolver finds
the resource that is current at that console address at that moment, so a dead copy is never
reachable (`larp/.../descriptor.rs:185-206` `mirror`, `:1200-1232` `record`/`write_words`;
`crates/larp-gpu/src/descriptor/host.rs:1661` `mirror_by` -> `:1680` `make_from`).

This document specifies the same shape for our loader, with two deliberate differences
forced by our architecture:

1. **Our shader indexes the host heap by console address**
   (`crates/riptide-shader/src/emit/mod.rs:13-21`: "at the index the console address gives,
   so the host heaps keep the title's descriptor order"), where LARP rewrites the shader to
   read a per-bind list of host slots (`emit/mod.rs:12-40`, `draw.rs:5693` `Built::stand`,
   `:7380` `entry_kind`). We keep the address-indexed shader for now and pay for it with
   per-list descriptor *windows* (§5).
2. **Our record layout is arranged so it is structurally impossible for a record to decode
   as an RDNA V#/T#** (§2.3), because we still decode title-built descriptors on the same
   cells and must never confuse the two.

---

## 2. The record

### 2.1 Words

A view record is 32 bytes (`VIEW_BYTES`), a sampler record 16 (`SAMPLER_BYTES`). The stride
is not ours to choose: the title copies whole cells and the console's descriptor sizes are
32/16 (`larp descriptor.rs:1-6`, `:1223-1237`; our `record.stride` is already honoured at
`d3d12_xs.rs:6932`, `:7500`).

| word | bits | view record | sampler record |
|---|---|---|---|
| w0 | 31:0 | tag `rVID` (`0x4449_5672`) | tag |
| w1 | 31:0 | entry index, or a constant view's payload low 32 bits | same |
| w2 | 29:0 | entry generation (>= 1), or a constant view's payload high bits | same |
| w2 | 31:30 | **must be 0** | must be 0 |
| w3 | 31:29 | kind: 0 entry, 1 constant, 2 placed (reserved), 3 mip/handle (reserved) | kind |
| w3 | 28:12 | **must be 0** (an RDNA buffer's `format` lives at 18:12) | must be 0 |
| w3 | 11:0 | carried[0] | carried[0] |
| w4..w7 | | carried[1..4] (the layer's alone; zero in slices 1-2) | -- (16 bytes only) |

`Record::key()` is `generation << 32 | index`: the unit of the per-cell cache compare.
Generations start at 1 (`Record::entry` refuses 0, so a zeroed cell is never an entry) and
stay below `1 << 30`; a wrapped generation is clamped to 1, exactly as LARP does
(`descriptor.rs:543-548`, `.max(1)` at `:1468`). A constant record is named whole, so its two
payload words *are* its key; an address of 0 is a null view and is not encoded at all (an
empty cell classifies as `Empty`).

### 2.2 Kinds

- **Entry (0)**: `index` names a `ViewDesc` in the view-record table and `generation` must
  match the entry's current generation. The table holds the description *as the title
  described it*: `Cbv { address, size }`, `Buffer { base, stride, records, format }`,
  `Image(ImageDesc)`, `Placed { resource, view }`, `Sampler { words }`. The console's own 32
  bytes are kept with the entry so they can be re-emitted (risk 1, §8). **No writer until
  slice 3.**
- **Constant (1)**: the constant-buffer view is named whole in the payload: 47 address bits
  + 15 size-code bits across w1/w2 (62 bits), the same packing LARP uses
  (`descriptor.rs:692-717`): `code = size` below 16 KiB, else `0x4000 | size >> 8` for a
  multiple of 256 below 4 MiB. This keeps the hot class out of a table: LARP measured
  14 000 CBVs a frame and 2.45 M table entries before naming them whole
  (`descriptor.rs:496-508`). Ours has the same shape of traffic (`constant_upload` per CBV,
  `d3d12_xs.rs:14214`). **Written by slice 2.**
- **Placed (2)**, **mip (3)**: reserved; recognition accepts them, resolution refuses them
  until slice 3. Encoding exists (the words are the words) but nothing writes them.

### 2.3 Why a record cannot be mistaken for an RDNA descriptor

This is a property of the layout, not a probability argument, and it is what makes it safe to
mix records and title-built descriptors in the same heap:

- `decode_image` requires `resource_level == 1`, i.e. **w2 bit 31 set** (`rdna_desc.rs:85`).
  A record's w2 is a 30-bit generation or payload, so bit 31 is 0. Every record is rejected.
- `decode_xbox_image` requires `w3 >> 24 == 0x30` (`rdna_desc.rs:158`). A record's kind sits
  at w3 bits 31:29 and the rest of w3 above the carried 12 bits is zero, so `w3 >> 24` is
  0x00, 0x20, 0x40 or 0x60, never 0x30.
- `decode_buffer` takes `format = (w3 >> 12) & 0x7F` and rejects `format == 0`
  (`rdna_desc.rs:257`). Those are exactly w3 bits 18:12, which a record holds at zero.
- `decode_image`'s image type is `(w3 >> 28) & 0xF`: a title T# has 8..=15, a record has
  0, 2, 4 or 6 (`kind << 1`), so even without the w2 check it would not be read as an image.

The remaining direction is the one that matters for us: a title-built V#/T# has no tag in
w0, so `is_record` is false and the cell takes today's decode order (slice 1's tests pin one
logged cell of each layout from `rdna_desc.rs`'s own vectors).

The consequences we rely on:

- **A false negative is impossible** for our own records: we wrote the tag.
- **A false positive is harmless by construction**: recognition only yields an index; the
  resolver then requires `table[index].generation == record.generation`, so a forged or
  stale record resolves to **null**, never to another view. This asymmetry is the reason
  recognition can be a single compare on the hot path.

Native (NVIDIA) descriptor bytes are opaque; we do not parse them. A cell holding them has
no tag and is classified `Foreign` (or decodes as an image/buffer when it happens to be one
of the console layouts we do decode), which is exactly today's behaviour.

### 2.4 What each writer does

- **Our `Create*View`** (device slots 17..22) writes a record **into the title's own cell**,
  through the title's CPU handle: the handle must stay the title's
  (`view_handle`, `d3d12_xs.rs:6256`; glossary: "the CPU handle is where the title writes and
  reads descriptors", `docs/glossary.md:413`, issue #1087). Slice 2 does this for
  `CreateConstantBufferView` (`write_constant_record`, `:10278`); the host view it also
  creates stays as today's fallback for consumers that still read host bytes.
  **A heap with no console shadow (`start == host_start`) is refused and counted**
  (`no_shadow`): its cells *are* the host descriptors a `CopyDescriptors` hands to the GPU,
  so a record there would be read as a descriptor. The measured boot path has 11 such heaps
  of 3,128 cells and one shadowed shader-visible heap of 802,816
  (`docs/evidence/2026-12-10/2026-12-10-address-copy.md`, "Why those counters are zero").
- **`CopyDescriptors` / `CopyDescriptorsSimple`** (`:15597`, `:15812`) keep their host-side
  copy and additionally copy the **records** title to title (`copy_record_cells`), exactly
  what the console API does and what `larp descriptor.rs:1758-1781` does. Without that, a
  later mirror of the destination would translate stale title bytes over the copied host
  descriptor.
- **The title's own `memcpy`** of a cell needs no hook: whole records move, which is why the
  stride is 32/16. LARP relies on the same fact (`descriptor.rs:1-6`).
- **Retirement** no longer needs to rewrite cells. A record names a console address and a
  description; when the resource at that address is re-placed, the resolver finds the new
  one. `redirect_retired_words` (`:8306`) and `retired_views` (`:8481`) become unnecessary
  (delete in slice 5, §7.3).

---

## 3. Resolution

One contract, used by every consumer:

```
resolve(cell, declared_kind, list) -> Resolution { HostView(bytes | cached), Null }
```

1. **Which cell content?** If the cell holds a record (`descriptor_record::Record::decode`),
   the record is the input. Otherwise the cell is title bytes: today's order stays,
   recorded translation, Xbox image, GFX10 image, buffer, null (`translate_console_cell`,
   `d3d12_xs.rs:10474`). A record never falls through to that order, and title bytes never
   fall through to the record table.
2. **Record to description.** `Entry`: `desc = table[index]` and `desc.generation` must
   equal the record's, else `Null` (a copied record of a released view; LARP's `Ended`).
   `Constant` decodes address+size directly. `Placed`/`mip` are refused until slice 3.
3. **Description to current resource.** The address is a console VA. Look it up now, not at
   creation: `resource_for_console_gpu` (`:38574`) answers "what lives at this console VA
   now", through the GPU range, the title range and the page table. A re-placement changes
   the answer without touching a single cell.
4. **Current resource to host view.** The resolution key is
   `(record key, declared kind, host resource)` and the measured placement epoch, *not* the
   cell bytes. A re-placement that leaves the 32 record bytes bit-identical still changes the
   host resource, so the epoch is what invalidates. This is the key our current caches lack,
   and the direct cause of the duplication: today the only invalidation is
   `DESC_GENERATION`, bumped by map edits, not by "the resource under this descriptor
   changed".
5. **Name it for the list.** `release_scheduler::note_reference(list, host)` for the list
   being recorded (or `note_submitted(..., hosts, ...)` for our own internal submissions),
   so the host stays alive until that list's fence (`release_scheduler.rs:59`, `:77`, `:112`).
   Slice 2 names it inside `create_constant_record_view`.
6. **Null is a real answer.** A stale generation, an unmapped address, or a resource kind the
   host cannot serve writes the null view of the declared kind (`write_null_cbv`/
   `write_null_srv`, `:7298`) and counts.

### 3.1 Consumers

- **Table mirror** (`mirror_bound_table`, `:7856`) resolves each cell of the declared range
  before any byte copy, and skips the copy for a record (`RecordCell::NotOurs` is the only
  case that reaches the copy).
- **Tail pages** (`sync_tail_page`, `:7490`) resolve a record before the per-cell byte
  compare, because a record's bytes do not change when its resource moves; only its answer
  does.
- **Root descriptors** (root CBV/SRV): the console VA is in user data, not in a heap; the
  translation is already done at bind. A root CBV created through `CreateConstantBufferView`
  is a `Constant` record, so slice 3 can decode it there; slice 2 leaves root descriptors on
  today's path.
- **`OMSetRenderTargets`, `ClearRenderTargetView`, `ClearDepthStencilView`** take CPU
  descriptor handles (glossary Clear entry, `docs/glossary.md:287`) and resolve them at
  record time through `view_handle`, not through a cell: slice 2 is unaffected, slice 3
  routes them through the resolver so a clear follows a re-place.
- **Console-VA to resource lookups** (`resource_at` `:38444`, `resource_containing` `:38476`,
  `resource_containing_gpu` `:38520`, `resource_for_console_gpu` `:38574`,
  `resource_covering_gpu` `:38634`) are the single authority for step 3. They are O(n) over
  the registry, which is why the resolver keeps `Placements` (§4).

---

## 4. Caching: what the hot path compares, and what it skips

Target: >= 30 fps, so the per-cell path must be a handful of loads and probes.

- **Per cell, steady state:** one probe in `RECORD_CELL_KEYS` (host cell -> `CellKey`) plus
  one load of `PLACEMENT_EPOCH`. Equal key and equal epoch means "the cell already shows
  this record's view of this resource", and nothing is decoded, created or copied. That is
  the requirement the first WARP pair measures (`cache_hits / resolves`, `ns / resolves`).
- **Per cell, after a placement anywhere:** the epoch moved, so the cell asks `Placements`
  for the host covering its address (BTreeMap, O(log n)). If it is the same host the key
  matches and only the stored epoch is refreshed: no rebuild. Only a different host
  rebuilds.
- **Per placement:** `finish_resource` (`:40641`) notes `(address, address + bytes) -> host`
  in `Placements`, which removes the ranges it overlaps. If the placement lands on an
  address some resolved cell names (`names_in`), `PLACEMENT_EPOCH` and `DESC_GENERATION` are
  bumped, so the page and range caches re-walk that page once and the per-cell key decides
  what actually rebuilds. Placements that no cell names invalidate nothing.
- **Per table bind:** the page hash + `DESC_GENERATION` skip stays (`mirror_range_unchanged`,
  `:6813`, `tail_page_unchanged`, `:7471`); the generation bump above is what makes a
  re-placement visible without re-hashing title bytes that did not change.
- **Per entry (slice 3):** `table[index]` is a `Vec` with a `HashMap<ViewDesc, u32>` index,
  exactly LARP's shape (`descriptor.rs:488-523`, `:896-959`), with the generation bump on
  release (`:1446-1479`).

No new lock is taken under `DESC_WRITE_LOCK`: resolution (keys, placements, resource lookup)
happens before it, exactly as the existing `plan`-then-`apply` path already orders it
(`:7368-7370`). Lock order stays title-map (10) -> DESC (20).

---

## 5. The address-indexed shader: per-list windows

### 5.1 Why windows are needed

Our shader reads `ResourceDescriptorHeap[console_address_index]`. A host cell is therefore
read **at list execution**, and two lists in flight cannot share a cell whose content
changes between them. That is measured, not theoretical: nulling an RTV cell breaks a list
recorded earlier, "it reads the descriptor heap at execution and finds the zeroed RTV"
(`docs/evidence/2026-12-10/2026-12-10-address-copy.md:371-380`), and the title rebinds
handles, so per-handle nulling is not safe either (`:401-409`). LARP does not have the
problem because its heap cells are never the title's and its per-bind slot lists are stable
while a list can run (`descriptor/host.rs:1680` `make_from`, the `made` key at `:1725-1735`).

### 5.2 The mechanism we already have

`table_window_offset` (`:6395`) already rebases a table's `b0` offset to a reserved window of
our host heap and copies the table's cells there. A window is exactly the run of cells one
recorded bind reads. Generalise it in slice 4:

- **Window = (list, root slot, content signature) -> run of host cells.** Filled by
  `CopyDescriptors` from canonical cells (the host view built once per `(record, resource,
  kind)`), so per cell there is no create.
- **Interned:** the same list re-recorded with the same records and resources reuses the
  window; steady state pays one signature compare per bind.
- **Bounded:** released when the list's fence completes
  (`release_scheduler::note_completed`, `:97`); its cells return to the pool.
- **In-place fast path:** when a cell's resolved host bytes are identical to what is already
  there, write nothing and skip the window entirely.

Descriptor cost: a table is 4..32 cells (`:7999`), a few thousand binds a frame; a 2-4 MB
host heap covers three frames of windows. That is affordable against 4.7 GB.

### 5.3 Root/OM/Clear

`OMSetRenderTargets` and the two clears take one handle each; they get a one-cell window per
list in slice 4 (or the in-place fast path). Root descriptors need nothing: their value is
user data, translated at record time.

### 5.4 What this does *not* change

The shader emitter is untouched in this design. If windows turn out to cost more than they
save, the next step is LARP's own: per-bind lists of host slots in a buffer the shader reads
(`emit/mod.rs:12-40`), which removes windows entirely. That is deliberately out of scope.

### 5.5 Failure modes of an in-place cell, and what each costs

The cell is shared by every list that reads the same console address, and the GPU reads it at
execution. Named, with the slice that closes each:

| # | failure mode | now (slice 2) | closed by |
|---|---|---|---|
| 1 | a table bound twice in one list, with a re-placement between the binds: bind 2 rewrites the cell list 1 will read | `rewrite` returns `NeedsWindow`; the cell is rewritten and `window=` counts it (`descriptor_record_tests::a_changed_key_while_recording_needs_a_window`) | **closed, slice 4**: the bind is served from a window (`record_window_bind`); the console cells are not written |
| 2 | two lists in flight naming different generations of the same entry | same: the second bind's `next` differs while a list is recording; counted | **closed, slice 4**: `cell_unread` (fence) decides, not the recording flag; a second bind gets its own window or is refused (`deferred=`) |
| 3 | a `CopyDescriptors` destination later re-mirrored from stale title bytes | the record bytes are copied title-to-title at the copy (`copy_record_cells`), so the destination mirror sees the same record | done in slice 2 |
| 4 | a cell whose bytes do not change but whose resource was re-placed (the silent one) | placement epoch + descriptor generation are bumped when a placement lands on an address a cell names; the page re-walks and the key misses | done in slice 2; the *free* is slice 5 |
| 5 | a root descriptor, `OMSetRenderTargets` or a clear naming a record cell | those paths still take the host cell the view API wrote at creation (slice 2 writes records only for CBVs in heaps) | slice 3 |
| 6 | a sampler cell (16-byte stride) | no record is written there (`write_constant_record` requires stride 32; `copy_record_cells` refuses) | slice 3 |
| 7 | the reserved-window path copying a record verbatim into the host heap | `RIPTIDE_DESC_RECORDS` refuses to turn on while `RIPTIDE_DESC_WINDOW` is set | slice 4 (record-aware windows) |

Modes 1 and 2 are the reason windows exist; slice 2 *detects* them instead of hiding them, so
the first WARP pair shows whether they happen at all (`window=` in the `DESC-RECORD` line).
If `window=` is 0 across a session, slice 4 can be a pure optimisation rather than a
correctness fix.

### 5.6 What slice 2 measures

`DESC-RECORD writes= no_shadow= refused= resolves= cache_hits= rebuilds= stale= window= ns=`
per report (`cpu_profile::report`), printed only when the switch is on.

- `writes` and `no_shadow` answer "is the class here, and in which heap": a record written
  into a shadowed heap will be resolved when a table is bound; a `no_shadow` cell is one the
  title copies to the GPU and needs slice 4.
- `resolves / cache_hits / rebuilds` are the resolution side; `ns / resolves` is the
  hot-path cost. Target: `cache_hits` the overwhelming majority, `rebuilds` proportional to
  real re-placements, `window=0` if the title re-creates its views.

The first pair read all zeros because the bench binds nothing; `writes` was missing from the
line, which is why it could not be told from "the switch did nothing". It now can.

**Measured on the WARP bench (2026-12-11, `slice2b4-records600`).** With the switch on,
`writes=578 inline=578 refused=0` over the last 60 frames, boot parity at STOP 600 and the
same 62,857 misses. Two things that measurement settled:

- **The host descriptor stride is 64 in these heaps, not 32.** The record occupies the low
  32 bytes of the cell; the guard that required exactly 32 refused every view until it was
  widened (`refuse_stride` is the counter that named it).
- **Almost every constant view is created into a heap with `start == host_start`**
  (`inline`): its cells are the host descriptors `CopyDescriptors` hands to the GPU. Those
  heaps now hold records too, and `CopyDescriptors` must resolve a record source into the
  destination (`resolve_copied_records`); a view it cannot make leaves a null cell, never a
  record.

`resolves` stays 0 on this bench because no table is bound (see the evidence note), so the
copy path and the bind path are still unproven; boot parity at 600 with records in the
in-place heaps is the part this pair does show.

---

## 6. Title-built RDNA descriptors

Unchanged, and they must stay that way: the composite's cells are a hand-built V#
(`1dffde20,3,1f,504f6c02`, cell 0) and a hand-built Xbox T# (`f6a00000,2,...`, cell 1), and
the VS/PS read them without any `Create*View` ever seeing them
(`docs/evidence/2026-12-10/2026-12-10-strict-host-bytes.md`). For those cells:

- `classify` reports `Buffer`/`Image`, not `Record`;
- the existing order and the shader-declared buffer kind still decide the host view
  (`cell_kind_for`, `:10629`; `buffer_kinds` from the pipeline metadata, `:6988`);
- the resolver's resource lookup is the same one records use, so a re-place is found for
  both kinds of cell.

The `declared_kind` in the cache key is that same per-cell shader kind, so a cell the shader
reads as raw and as structured gets two host views under one description, which is what the
current `rebuild_buffer_plan` (`:10650`) does by hand.

---

## 7. Migration

Each slice is behind its own switch, adds counters, and is accepted on tests first, then WARP
(with a pack built for WARP's caps; the NVIDIA pack is rejected or misses ~168k shaders
there), then a real GPU **with the user present**; no real-GPU run while the user is away
(AGENTS.md).

### 7.1 Slices

| slice | switch | content | acceptance |
|---|---|---|---|
| **1 (committed)** | none (module unused) | `descriptor_record`: `Record`, `RecordKind`, encode/decode (view 32B, sampler 16B), `classify` (record / image / buffer / empty / foreign), `key`, constant packing. Pure functions, no wiring. | unit tests only |
| **2 (committed)** | `RIPTIDE_DESC_RECORDS=1` | **constant records only.** `CreateConstantBufferView` writes `Constant` at the title cell (shadowed heaps only; `no_shadow` counted); `translate_console_cell` resolves a record to `HostCellPlan::Constant` and the same create the API path makes; the table mirror and tail page resolve before any byte copy; per-cell key + placement epoch; `CopyDescriptors(Simple)` copies records title-to-title; a placement on a named address invalidates. | `DESC-RECORD writes=/no_shadow=/refused=/resolves=/cache_hits=/rebuilds=/stale=/window=/ns=`; a table of constant cells renders identically on WARP; `cache_hits` dominates, `ns/resolves` is tens of nanoseconds. **First WARP pair (2026-12-11): writes non-zero expected, resolves zero, because the pack misses every graphics PSO and no table is bound** |
| **2b (next)** | same switch | the heaps with `start == host_start`: `CopyDescriptors` resolves a record source into the destination instead of copying its bytes (LARP `copy_simple` plus a per-destination mirror), so the constant class can hold records there too. | `no_shadow` falls by the share those heaps carry; a copied constant cell still renders |
| **3** | same switch | view-record table (`ViewDesc` + generations) for **API-created SRV/UAV/RTV/DSV** views, `Placed` records, root descriptors, `OMSetRenderTargets`/clears through the resolver, sampler records (16-byte). | clear/bind counters; a re-placed target after a clear stays black instead of reading freed memory |
| **4 (committed 2026-12-13)** | implied by `RIPTIDE_DESC_RECORDS=1` (no separate switch: the guard is a correctness rule) | per-list windows of the reserved tail ring, named by the bytes they hold (`WindowPool`); `cell_unread`/`unread` is the fence proof and `write_record_cell` refuses any write it cannot prove unread; the bind rebases `b0` to the window; windows recycle only when unread. RTV/DSV rebuilds stay in place: D3D12 copies the descriptor at the `OMSetRenderTargets`/`Clear*View` call (`larp host.rs:46-55`). | `DESC-RECORD … window=/deferred=/inplace_inflight=` (the last must stay 0), `DESC-WINDOW binds/reused/filled/freed/exhausted`; no cell rewritten while a list naming it is in flight (`d3d12_xs::descriptor_record_tests::a_record_cell_a_live_list_reads_is_not_rewritten_in_place`) |
| **5** | `RIPTIDE_DESC_RELEASE=1` | generation bump on `Release`; host copies retired when no window/canonical cell names them; the scheduler is the only lifetime authority. | live GB and VRAM at the guard frame; `D3D12-RELEASE-VIOLATION=0`; `retire-deferred` retries -> 0 |

**Decision (slice 2, 2026-12-10).** Slice 2 ships the *constant* class only, and the
view-record table waits for slice 3. Two reasons: a table with no writer is dead code, and
re-creating an API-created SRV/UAV needs the D3D12 description kept per entry plus the create
path factored out of `create_view_impl`, a refactor that would put the first WARP pair at
risk for no gain on the failure we are chasing. The constant class is the hottest (one
`CreateConstantBufferView` per CBV, the composite's `m352` among them) and it exercises every
mechanism: write, copy, resolve, cache hit, re-place, rebuild. Root descriptors,
`OMSetRenderTargets` and clears are untouched in slice 2 because they never take a host
descriptor *from a cell*: they resolve the handle at record time.

### 7.2 What each slice must not regress

Every slice keeps the fallback: a cell that is not a record takes today's path. The switch
turns record *writing* off as well as resolution, so a failed slice is one flag away from the
current behaviour.

### 7.3 What can be deleted afterwards

Only the parts whose sole purpose is host-byte bookkeeping; each is named with the slice that
removes it.

- Slice 3: `HostCellPlan::HostBytes` and its arm in `translate_console_cell`/
  `translate_mirrored_cell`; the "host bytes copy only on exact match" rule and its
  `host_cell_known`/`srv_descriptors` lookups (`:6983-6993`, `:9028`); `note_console_descriptor`
  (`:9155`) shrinks to "intern the description"; `copy_view_to_shadow`'s host bytes
  (`:14545`) disappear for views that hold records.
- Slice 4: `tail_page_shadow`'s byte cache (`:7458`) and `mirror_ranges`' title hash
  (`:6781`) reduce to a "page unchanged" bit.
- Slice 5: `redirect_retired_words` (`:8306`), `retired_views`/`note_retired_words`
  (`:8481`), `note_shadow_cell`/`NamedCells` and `note_named_cell` for the retirement purpose
  (`:6759-6791`, `:9155-9180`), `SRV_DESCRIPTORS` (`:8099`), `cell_kind_for`'s range
  heuristic (the declared kind is in the resolve key), and `srv_upload_states`'
  rewrite-detection where the record key now answers the same question.

None of this is deleted before the slice that proves its replacement on WARP and a real GPU.

---

## 8. Risks

1. **The title may read descriptor bytes back (CPU-side).** Confirmed that the CPU handle is
   where the title "writes and reads descriptors" (`docs/glossary.md:413`), which is why the
   handle cannot be moved to a private shadow (issue #1087). What we have no evidence for is
   that the title *parses* a cell's content: the observed uses are writes, whole-cell copies,
   and passing handles. Two mitigations (hypothesis until measured): (a) every entry keeps
   the console 32 bytes, so the original descriptor can be re-emitted at any time; (b) the
   placement/resolution counters make a cell we wrote that never resolves visible. If the
   title does read a constant record as a CBV description, it would see `rVID` where it
   expects an address; slice 2 turns on for CBV heaps only, so the blast radius is that
   class, and the switch reverts it.
2. **Descriptor sizes and strides.** Views 32, samplers 16; a heap's stride is the title's,
   and a sampler record must not write past 16 bytes (`encode_sampler` yields 4 words;
   `copy_record_cells` refuses non-32 strides). Covered by tests.
3. **Sampler heaps.** Slice 3. Until then sampler cells keep today's path (no records).
4. **Performance.** Added on the steady path: one hashmap probe and one atomic load per
   record cell; removed: descriptor decode and host-view creation per unchanged cell, and the
   title-to-host copy for unchanged pages. Measured by `DESC-RECORD`; a hot-path regression
   shows up as `ns/resolves` in the tens-to-hundreds.
5. **Index space and table growth (slice 3).** `index` is a u32 and the table must be
   bounded: CBVs are named whole, placed views get shapes, and only views of resource objects
   occupy entries, the same split LARP had to make after 2.45 M entries
   (`descriptor.rs:496-508`).
6. **A failed create is retried.** `resolve_record_cell` stores the per-cell key only when
   the create succeeded or the record resolved to null, so an uncommitted title page does not
   suppress the next attempt.
7. **Two writers, one cell.** The title writes cells and we write records; a title `memcpy`
   can overwrite our record with a console descriptor (legitimate, `classify` handles it), and
   our `Create*View` can overwrite the title's bytes at a handle the title still reads. The
   second is risk 1; the first is the fallback path.

---

## 9. Open questions (to answer with counters, not guesses)

1. Does the title ever read a cell's content (not just copy it)? `DESC-RECORD stale=` and the
   foreign-cell counts for CBV heaps (slice 2), then the same for SRV/UAV heaps (slice 3).
2. How many distinct CBVs per frame? If it matches LARP's 14 000, `Constant` records are
   mandatory; if it is small, the table could hold them. `constant_upload` already counts.
3. How often does a table bind resolve to a different resource than last time (the re-place
   rate)? That is `rebuilds / resolves` and the window-fill rate.
4. Which cells are bound by more than one list in flight? Those must go through a window even
   in the in-place fast path; `window=` answers whether any exist.

---

## 10. Real-GPU validation plan (user present; not run while away)

Run in order; stop at the first failure and keep the cache.

1. **Default path first** (no record/release switches): STOP 600, then 1000,
   then 1400. This is the AGENTS.md gate for the away-time default changes
   (console sizes, host_offset, tail kind, null VA-0, release deferral, heap cap).
   Acceptance: last frame reached, no DEVICE_HUNG/DEVICE_REMOVED, GBV ids only
   the known 646/527/822/1003/709/1016, `retire-deferred` retries not growing,
   VRAM at 600/1000/1400 no worse than `screen-long-f`.
2. **Records pair**: `RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`, STOP 600,
   then 1000/1400. Acceptance:
   - `DESC-RECORD` `writes`/`inline` non-zero; `refused` small and named;
     `cache_hits / resolves` >= 0.9 in steady frames; `rebuilds` tracks real
     re-placements, not every bind; `stale` small (each is a named refusal);
     `window=0` unless a real session proves two in-flight generations.
   - `DESC-RECORD-ENTRY writes>0`, `entries` bounded (thousands, not millions);
     `resolves` non-zero once a table binds; `ns` per frame reported from the
     counter delta over measured frames (target: not above the off run by more
     than ~1 ms/frame).
   - `DESC-RECORD-TARGET resolves>0`, `rebuilds` only after a real re-place,
     `stale` small.
   - `RELEASE-VIOLATION=0`; `retire-deferred` retries -> 0 or bounded; live VRAM
     and `D3D12-RESOURCE` released bytes at 600/1000/1400 compared with
     `screen-long-f` (the goal is the ~4.7 GB duplication gone, not just equal).
   - Frames >= 4 are the real test: WARP faults on the first shader using
     `ResourceDescriptorHeap` indexing, so it only validates boot parity.
3. **Switch off vs on** at the same STOP values, same draws/frame; no new debug
   ids; record the `DESC-RECORD*` lines and the last frame for both.
4. **Title buffers in L0** (`docs/design/title-buffers-l0.md`):
   `RIPTIDE_BUFFERS_L0=1`, STOP 600, then 1000/1400, off vs on. The exact
   environment, comparisons and acceptance criteria are §7 of that note
   (VRAM, `CPU-PROFILE` refresh ns, fps p50/p99 at each stop, against
   `screen-long-f`).

Windows (slice 4) are committed (`923fbd6a`): with `RIPTIDE_DESC_RECORDS=1` they are not
optional, because the guard that refuses an in-place write into a cell a live list may
read is what makes the resolver safe (`DESC-RECORD … deferred= inplace_inflight=`,
`DESC-WINDOW …`). The 2026-12-13 real-GPU run is why: it reached frame 900 with
`window=105 rebuilds=289` and then hung the driver. WARP cannot bind a table, so windows
were exercised only by unit tests until a real-GPU session with the user present reaches
a table bind; the acceptance is `inplace_inflight=0`, `window=`/`DESC-WINDOW binds>0` and
no `DEVICE_HUNG`.

### 10.4 Default-path audit items for the first real-GPU run

- **Host increments**: read the `D3D12-DESC increment console kind=N -> console
  C (host size=H)` lines for kinds 0-3. NVIDIA should report 32 for views and
  samplers and its own value for RTV/DSV (WARP reports 8 for DSV). `host_offset`
  and `host_stride` use H per heap kind; the title is told C (32/16/128/128).
  Any kind whose H != C is the one to watch.
- **Title shadow write**: `copy_view_to_shadow` now copies `min(H, C)` bytes
  (`shadow_copy_bytes`), never C from an H-wide host cell (RTV/DSV C=128, WARP
  DSV H=8). A pre-fix build over-read 96-120 bytes per RTV/DSV view create; the
  fix is `af6b2cc2`. Check no `TITLE-CELL-WRITE` line names a cell beyond its
  heap's last cell.
- **CopyDescriptors**: source and destination are the same heap kind, so their
  host increments are equal; the CPU fallback for a shader-visible source copies
  `count * H` contiguously, which is correct then. The per-record host stride is
  used everywhere else. Verify a DSV copy does not touch a neighbour.
- **Release deferral**: a host named by an open list that never submits stays
  live (fail closed). Watch `release-scheduled`/`release-probe` counts and VRAM
  at 600/1000/1400; `retire-deferred` should not grow past the pre-records run.
- **Heap cap**: NVIDIA already refused 1,245,184, so the cap only removes one
  failed create at boot; the heap is 1,000,000 cells on both devices.
- **Per-frame CPU cost**: the default path gained one integer division plus one
  atomic increment load per host cell (`host_offset`) on mirror/tail/copy paths,
  and the release scheduler on releases. Compare the `CPU-PROFILE` frame delta
  with `screen-long-f`; if the division shows, replace it with a shift table
  (console strides are powers of two).


