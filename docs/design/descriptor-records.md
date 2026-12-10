# Descriptor records: cells that describe a view, host views resolved at bind

- date: 2026-12-10
- status: design chosen; slice 1 implemented (record type, encode/decode, recognition; no wiring)
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- reference: LARP `C:\Users\Nix\Desktop\VIctory-research\repos\larp` @ `0f50bf7` (GPL-3.0; behaviour only, no code copied)
- labels: **confirmed** = read in the code at the cited lines; **probable** = follows from confirmed code; **hypothesis** = not measured
- companions: `docs/evidence/2026-12-10/2026-12-10-address-copy.md`,
  `…-host-backing-retirement.md`,
  `…-lazy-backing.md`, `…-gpu-resource-duplication.md`, and the two comparison notes
  `larp-notes/2026-12-10-composite-vs-larp.md`, `larp-notes/2026-12-10-gpu-memory-model.md`.

---

## 1. The invariant we are buying

**A host descriptor must never be the only thing that names a host resource.**

Today it is. Every `Create*View` writes a host descriptor into our own host heap and the
same 32 bytes into a bookkeeping map; the title then copies those console cells around
(`CopyDescriptors`, its own `memcpy` into a table) and we mirror the 32-byte cells into the
host heap the GPU reads (`mirror_table_range_typed`, `d3d12_xs.rs:6640`, the copy at `:6727`;
`sync_tail_page`/`write_tail_cell`, `:7232`, `:7351`). A cell therefore names a specific
host `ID3D12Resource` **for the rest of the process**: re-bound views, recorded lists,
mirrored cells and GPU VAs all keep naming it. When the title re-places a streamed resource
over the same console address, the old host backing cannot be freed — `retire` waits for
"no cell names it", and cells never stop naming it (404 480 `retire-deferred` retries and
1.28 GB held, `docs/evidence/2026-12-10/2026-12-10-address-copy.md:86-100`). Measured
result: ~4.7 GB of duplicated backings, the VRAM guard at frame ~1470, never past the black
boot.

LARP's invariant is the opposite: the title's cell holds **LARP's own record** — a
description, not a host object — and the host view is made from the record when a list that
reads it is recorded. A re-placement produces *no* new cell content; the resolver finds the
resource that is current at that console address at that moment, so a dead copy is never
reachable (`larp/…/descriptor.rs:185-206` `mirror`, `:1200-1232` `record`/`write_words`;
`crates/larp-gpu/src/descriptor/host.rs:1661` `mirror_by` → `:1680` `make_from`).

This document specifies the same shape for our loader, with two deliberate differences
forced by our architecture:

1. **Our shader indexes the host heap by console address** (`crates/riptide-shader/src/emit/mod.rs:13-21`:
   "at the index the console address gives, so the host heaps keep the title's descriptor
   order"), where LARP rewrites the shader to read a per-bind list of host slots
   (`emit/mod.rs:12-40`, `draw.rs:5693` `Built::stand`, `:7380` `entry_kind`). We keep the
   address-indexed shader for now and pay for it with per-list descriptor *windows* (§5.4).
2. **Our record layout is arranged so it is structurally impossible for a record to
   decode as an RDNA V#/T#** (§2.3), because we still decode title-built descriptors on the
   same cells and must never confuse the two.

---

## 2. The record

### 2.1 Words

A view record is 32 bytes (`RECORD_BYTES`), a sampler record 16 (`SAMPLER_RECORD_BYTES`).
The stride is not ours to choose: the title copies whole cells and the console's descriptor
sizes are 32/16 (`larp descriptor.rs:1-6`, `:1223-1237`; our `record.stride` is already
honoured at `d3d12_xs.rs:6660`, `:7233`).

| word | bits | view record | sampler record |
|---|---|---|---|
| w0 | 31:0 | tag `rVID` (`0x4449_5672`) | tag |
| w1 | 31:0 | entry index, or a constant view's payload low 32 bits | same |
| w2 | 29:0 | entry generation (≥ 1), or a constant view's payload high bits | same |
| w2 | 31:30 | **must be 0** | must be 0 |
| w3 | 31:29 | kind: 0 entry, 1 constant, 2 placed (reserved), 3 mip/handle (reserved) | kind |
| w3 | 28:12 | **must be 0** (an RDNA buffer's `format` lives at 18:12) | must be 0 |
| w3 | 11:0 | carried[0] | carried[0] |
| w4..w7 | | carried[1..4] (the layer's alone; zero in slice 1) | — (16 bytes only) |

`Record::key()` is `generation << 32 | index`: the unit of the per-cell cache compare.
Generations start at 1 (`Record::entry` refuses 0, so a zeroed cell is never an entry) and
stay below `1 << 30`; a wrapped generation is clamped to 1, exactly as LARP does
(`descriptor.rs:543-548`, `.max(1)` at `:1468`). A constant record is named whole, so its
two payload words *are* its key; an address of 0 is a null view and is not encoded at all
(an empty cell classifies as `Empty`).

### 2.2 Kinds

- **Entry (0)** — `index` names a `ViewDesc` in the view-record table and `generation` must
  match the entry's current generation. The table holds the description *as the title
  described it*: `Cbv { address, size }`, `Buffer { base, stride, records, format }`,
  `Image(ImageDesc)`, `Placed { resource, view }`, `Sampler { words }`. The console's own 32
  bytes are kept with the entry so they can be re-emitted (risk 1, §8).
- **Constant (1)** — the constant-buffer view is named whole in the payload:
  47 address bits + 15 size-code bits across w1/w2 (62 bits), the same packing LARP uses
  (`descriptor.rs:692-717`): `code = size` below 16 KiB, else `0x4000 | size >> 8` for a
  multiple of 256 below 4 MiB. This keeps the hot class out of the table: LARP measured
  14 000 CBVs a frame and 2.45 M table entries before naming them whole
  (`descriptor.rs:496-508`). Ours has the same shape of traffic (`constant_upload` per CBV,
  `d3d12_xs.rs:15116`).
- **Placed (2)**, **mip (3)** — reserved; recognition accepts them, resolution refuses them
  until slice 3. Slice 1 only encodes 0 and 1.

### 2.3 Why a record cannot be mistaken for an RDNA descriptor

This is a property of the layout, not a probability argument, and it is what makes it safe to
mix records and title-built descriptors in the same heap:

- `decode_image` requires `resource_level == 1`, i.e. **w2 bit 31 set** (`rdna_desc.rs:85`).
  A record's w2 is a 30-bit generation or payload, so bit 31 is 0. Every record is rejected.
- `decode_xbox_image` requires `w3 >> 24 == 0x30` (`rdna_desc.rs:158`). A record's kind sits
  at w3 bits 31:29 and the rest of w3 above the carried 12 bits is zero, so `w3 >> 24` is
  0x00, 0x20, 0x40 or 0x60 — never 0x30.
- `decode_buffer` takes `format = (w3 >> 12) & 0x7F` and rejects `format == 0`
  (`rdna_desc.rs:257`). Those are exactly w3 bits 18:12, which a record holds at zero.
- `decode_image`'s image type is `(w3 >> 28) & 0xF`: a title T# has 8..=15, a record has
  0..=6 (`kind << 1`), so even without the w2 check it would not be read as an image.

The remaining direction is the one that matters for us: a title-built V#/T# has no tag in
w0, so `is_record` is false and the cell takes today's decode order (slice 1's tests pin one
logged cell of each layout, `rdna_desc.rs`'s own vectors).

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

- **Our `Create*View`** (device slots 17..22; `create_constant_buffer_view`,
  `d3d12_xs.rs:15070`; `create_view_impl` behind `:15199`) encodes a record **into the
  title's own cell**, through the title's CPU handle: the handle must stay the title's
  (`view_handle`, `:6256`; glossary: "the CPU handle is where the title writes and reads
  descriptors", `docs/glossary.md:413`, issue #1087), so we write 32 bytes there and stop
  writing host bytes into it. It does **not** create a host view at that point; it interns
  the `ViewDesc` and bumps the entry generation, and it still returns success/failure the
  same way. Slice 2.
- **`CopyDescriptors` / `CopyDescriptorsSimple`** (`:15597`, `:15812`) become a **byte copy
  of records** in title memory — direction-aware, 32 or 16 bytes each, exactly what
  `larp descriptor.rs:1758-1781` does — followed by nothing. This deletes today's
  "a shader-visible heap cannot be a copy source, so copy the host bytes instead" branch
  (`:15678-15706`): there are no host bytes to copy.
- **The title's own `memcpy`** of a cell needs no hook: whole records move, which is why the
  stride is 32/16. LARP relies on the same fact (`descriptor.rs:1-6`).
- **Retirement** no longer rewrites cells. A record names a console address and a
  description; when the resource at that address is re-placed, the resolver finds the new
  one. `redirect_retired_words` (`:8306`) and `retired_views` (`:8481`) become unnecessary
  (delete in slice 5, §7.3).

---

## 3. Resolution

One contract, used by every consumer:

```
resolve(cell, declared_kind, list) -> Resolution { HostView(cell_bytes | cached), Null }
```

1. **Which cell content?** If the cell holds a record (`descriptor_record::classify`), the
   record is the input. Otherwise the cell is title bytes: today's order stays — recorded
   translation, Xbox image, GFX10 image, buffer, null (`translate_console_cell`,
   `d3d12_xs.rs:10474`). A record never falls through to that order, and title bytes never
   fall through to the table.
2. **Record → description.** `Entry`: `desc = table[index]` and `desc.generation` must equal
   the record's, else `Null` (a copied record of a released view; LARP's `Ended`). The
   `Constant` kind decodes address+size directly. `Placed`/`mip` are refused until slice 3.
3. **Description → current resource.** The address is a console VA. Look it up now, not at
   creation: `resource_containing_gpu` (`:36299`) / `resource_for_console_gpu` (`:36350`) /
   `resource_covering_gpu` (`:36406`) already answer "what lives at this console VA now".
   A re-place changes the answer without touching a single cell.
4. **Current resource → host view.** Key the host-view cache by
   `(desc, resource identity, resource epoch, declared_kind)` — *not* by the cell. The
   resource epoch is bumped when a wrapper at that VA is replaced or retired, so a re-place
   that leaves the 32 record bytes bit-identical still invalidates the host view. This is the
   key our current caches lack, and the direct cause of the duplication: today the only
   invalidation is `DESC_GENERATION`, bumped by map edits, not by "the resource under this
   descriptor changed".
5. **Name it for the list.** `release_scheduler::note_reference(list, host)` for the list
   being recorded (or `note_submitted(…, hosts…)` for our own internal submissions), so the
   host stays alive until that list's fence (`release_scheduler.rs:59`, `:77`, `:112`).
   Nothing else names the host: no cell does.
6. **Null is a real answer.** A stale generation, an unmapped address, or a resource kind
   the host cannot serve writes the null view of the declared kind
   (`write_null_cbv`/`write_null_srv`, `:7298`) and counts.

### 3.1 Consumers

- **Table mirror** (`mirror_bound_table`, `:7589`) — iterate the declared range, resolve
  each cell, write the result into the run of host cells the bind owns (or reuse the run
  unchanged, §4).
- **Tail pages** (`sync_tail_page`, `:7232`) — the page is the title's *table* memory; a
  record makes the page compare meaningful again: a page whose records are unchanged but
  whose resources moved still needs a rebuild, which is why the per-cell key includes the
  resource epoch and the page-level hash does not.
- **Root descriptors** (root CBV/SRV) — the console VA is in user data, not in a heap; the
  translation is already done at bind (`riptide-shader` root spaces). A root CBV that the
  title created through `CreateConstantBufferView` is a `Constant` record: decode the
  address, resolve, write the 8-byte root descriptor. No host cell is involved.
- **`OMSetRenderTargets`, `ClearRenderTargetView`, `ClearDepthStencilView`** — they take CPU
  descriptor handles (glossary Clear entry, `docs/glossary.md:287`; `view_handle` at `:9019`
  in that entry's numbering). Resolve the record at the handle, pick the current resource,
  and bind/clear *that*. A clear therefore follows a re-place without any cell rewrite.
- **Console-VA → resource lookups** (`resource_at` `:36234`, `resource_containing`
  `:36263`, `resource_containing_gpu` `:36299`, `resource_for_console_gpu` `:36350`,
  `resource_covering_gpu` `:36406`) are the single authority for step 3; the resolver uses
  them and nothing else.

---

## 4. Caching: what the hot path compares, and what it skips

Target: ≥30 fps, so the per-cell path must be a handful of loads and one probe.

- **Per cell:** `key = (kind, index|payload, generation, resource_epoch, declared_kind)`.
  If it equals the previous key for that host cell, do nothing (no create, no copy, no
  name). Today's per-cell path decodes the descriptor again and may create a view
  (`translate_console_cell` → `apply_console_plan`), which is the expensive part.
- **Per table bind:** the page hash + `DESC_GENERATION` skip already exists
  (`mirror_range_unchanged`, `:6579`, `tail_page_unchanged`, `:7224`). Keep the page-level
  skip (title writes are bursty); replace the *cell-level* cache with the record key so a
  re-place is visible even when bytes are identical.
- **Per entry:** `table[index]` is a `Vec` with a `HashMap<ViewDesc, u32>` index, exactly
  LARP's shape (`descriptor.rs:488-523`, `:896-959`), with the generation bump on release
  (`:1446-1479`). Lookups are by description, so equal views share a host view.
- **Per bind signature (windows, §5.4):** a re-recorded list with the same content reuses
  its window: one hash compare per table bind, zero create/copy per cell.

No new global lock: the table lives behind one mutex taken once per resolution batch, the
record decode itself is lock-free (3 loads). The existing lock order
(`title_map` 10 before `DESC` 20, `d3d12_xs.rs:7368-7370`) is preserved: the resolver
commits cells after resolution, never under the title-map guard.

---

## 5. The address-indexed shader: per-list windows

### 5.1 Why windows are needed

Our shader reads `ResourceDescriptorHeap[console_address_index]`. A host cell is therefore
read **at list execution**, and two lists in flight cannot share a cell whose content
changes between them. That is measured, not theoretical: nulling an RTV cell breaks a list
recorded earlier — "it reads the descriptor heap at execution and finds the zeroed RTV"
(`docs/evidence/2026-12-10/2026-12-10-address-copy.md:371-380`), and the title rebinds
handles, so per-handle nulling is not safe either (`:401-409`). LARP does not have the
problem because its heap cells are never the title's and its per-bind slot lists are stable
while a list can run (`descriptor/host.rs:1680` `make_from`, the `made` key at `:1725-1735`).

### 5.2 The mechanism we already have

`table_window_offset` already rebases a table's `b0` offset to a reserved window of our host
heap and copies the table's cells there (`d3d12_xs.rs:7677-7700`). A window is exactly the
run of cells a single recorded bind reads. Generalise it:

- **Window = (list, root slot, content signature) → run of host cells.** Filled by
  `CopyDescriptors` from canonical cells (the host view built once per
  `(desc, resource, epoch, declared_kind)`), so per cell there is no create.
- **Interned:** the same list re-recorded with the same records and the same resolved
  resources reuses the window; steady state pays one signature compare per bind.
- **Bounded:** a window is released when the list's fence completes
  (`release_scheduler::note_completed`, `:97`); its cells return to the pool.
- **In-place fast path:** when a cell's resolved host bytes are identical to what is already
  in the shared host cell (the common case: same resource, same view), write nothing and
  skip the window entirely. Windows are for the cells that actually changed.

Descriptor cost: a table is 4..32 cells (`:7644`), a few thousand binds a frame; a 2–4 MB
host heap covers three frames of windows. That is affordable against 4.7 GB.

### 5.3 Root/OM/Clear

`OMSetRenderTargets` and the two clears take one handle each; they get a one-cell window per
list (or the in-place fast path). Root descriptors need nothing: their value is user data,
translated at record time.

### 5.4 What this does *not* change

The shader emitter is untouched in this design. If windows turn out to cost more than they
save, the next step is LARP's own: per-bind lists of host slots in a buffer the shader reads
(`emit/mod.rs:12-40`), which removes windows entirely. That is deliberately out of scope.

---

## 6. Title-built RDNA descriptors

Unchanged, and they must stay that way: the composite's cells are a hand-built V#
(`1dffde20,3,1f,504f6c02`, cell 0) and a hand-built Xbox T# (`f6a00000,2,…`, cell 1), and
the VS/PS read them without any `Create*View` ever seeing them
(`docs/evidence/2026-12-10/2026-12-10-strict-host-bytes.md`). For those cells:

- `classify` reports `Buffer`/`Image`, not `Record`;
- the existing order and the shader-declared buffer kind still decide the host view
  (`cell_kind_for`, `:10396`; `buffer_kinds` from the pipeline metadata, `:6809-6814`);
- the resolver's resource lookup is the same one records use, so a re-place is found for
  both kinds of cell.

The `declared_kind` in the cache key is that same per-cell shader kind, so a cell the shader
reads as raw and as structured gets two host views under one description — which is what the
current `rebuild_buffer_plan` (`:10418`) does by hand.

---

## 7. Migration

Each slice is behind its own switch, adds counters, and is accepted on tests first, then
WARP (with a pack built for WARP's caps; the NVIDIA pack is rejected or misses ~168k
shaders there, `docs/evidence/2026-12-10/…`), then a real GPU **with the user present** —
no real-GPU run while the user is away (AGENTS.md).

### 7.1 Slices

| slice | switch | content | acceptance |
|---|---|---|---|
| **1 (this commit)** | none (module unused) | `descriptor_record`: `Record`, `RecordKind`, encode/decode (view 32B, sampler 16B), `classify` (record / image / buffer / empty / foreign), `key`, constant packing. Pure functions, no wiring. | unit tests only |
| **2** | `RIPTIDE_DESC_RECORDS=1` | view-record table (`ViewDesc` + generations), `Create*View` writes records, resolver in the table mirror and tail page, `Constant` kind for CBVs, host-view cache keyed by resource epoch. Host heap still written in place. | counter `DESC-RECORD written/resolved/stale/null`; a table whose cells are records renders identically to today on WARP; `DESC_RECORD_FOREIGN` (a cell we wrote that now classifies as foreign) must stay 0 |
| **3** | same switch | `Placed` records (views of placed memory without a resource object), root descriptors, `OMSetRenderTargets`/clears through the resolver, sampler records (16-byte). | clear/bind counters; a re-placed target after a clear stays black instead of reading freed memory |
| **4** | `RIPTIDE_DESC_WINDOWS=1` | canonical host cells + per-list windows + `CopyDescriptors` fills; in-place fast path retained. | `DESC-WINDOW reused/filled/freed`, `cpu_profile` per-frame cost ≤ today's mirror; no cell rewritten while a list naming it is in flight |
| **5** | `RIPTIDE_DESC_RELEASE=1` | generation bump on `Release`; host copies retired when no window/canonical cell names them; the scheduler is the only lifetime authority. | live GB and VRAM at the guard frame; `D3D12-RELEASE-VIOLATION=0`; `retire-deferred` retries → 0 |

### 7.2 What each slice must not regress

Every slice keeps the fallback: a cell that is not a record takes today's path. The switch
turns record *writing* off as well as resolution, so a failed slice is one flag away from the
current behaviour.

### 7.3 What can be deleted afterwards

Only the parts whose sole purpose is host-byte bookkeeping; each is named with the slice
that removes it.

- Slice 2: `HostCellPlan::HostBytes` and its arm in `translate_console_cell`/
  `translate_mirrored_cell`; the "host bytes copy only on exact match" rule and its
  `host_cell_known`/`srv_descriptors` lookups (`:6749-6759`, `:9028`).
- Slice 3: `translate_console_cell`'s `translated_cell` fast path (`:10500-10518`) becomes
  the record lookup; `note_console_descriptor` (`:9155`) shrinks to "intern the description".
- Slice 4: `tail_page_shadow`'s byte cache (`:7224`) and `mirror_ranges`' title hash
  (`:6579`) reduce to a "page unchanged" bit; `copy_view_to_shadow`'s host bytes
  (`:14545`) disappear.
- Slice 5: `redirect_retired_words` (`:8306`), `retired_views`/`note_retired_words`
  (`:8481`), `note_shadow_cell`/`NamedCells` and `note_named_cell` for the retirement
  purpose (`:6759-6791`, `:9155-9180`), `SRV_DESCRIPTORS` (`:8099`), `cell_kind_for`'s
  range heuristic (the declared kind is in the resolve key), and `srv_upload_states`'
  rewrite-detection where the record key now answers the same question.

`None of this is deleted before the slice that proves its replacement on WARP and a real
GPU.

---

## 8. Risks

1. **The title may read descriptor bytes back (CPU-side).** Confirmed that the CPU handle is
   where the title "writes and reads descriptors" (`docs/glossary.md:413`), which is why the
   handle cannot be moved to a private shadow (issue #1087). What we have no evidence for is
   that the title *parses* a cell's content: the observed uses are writes, whole-cell
   copies, and passing handles. Two mitigations (hypothesis until measured): (a) every entry
   keeps the console 32 bytes, so the original descriptor can be re-emitted at any time;
   (b) slice 2 counts `DESC-RECORD-FOREIGN` — a cell at a handle we wrote that no longer
   classifies as our record and is not a valid RDNA descriptor — which is what a title-side
   parser corrupting the cell would look like. If the counter moves, the slice is reverted
   and the design falls back to writing records only into a *side* copy of the heap.
2. **Descriptor sizes and strides.** Views 32, samplers 16; a heap's stride is the title's,
   and a sampler record must not write past 16 bytes (`encode_sampler` yields 4 words).
   Covered by tests; the resolver must never treat a 16-byte cell as a view.
3. **Sampler heaps.** Samplers get records in the same table (a `Sampler` `ViewDesc`), but
   their host views differ per stage (`HostShader::samplers`, `emit/mod.rs:24`). Slice 3.
   Until then sampler cells keep today's path (no records written there).
4. **Performance.** Added: one key compare per cell and one probe per resolution; removed:
   descriptor decode and host-view creation per unchanged cell, and the 32-byte
   title→host copy for unchanged pages. Expected net win (hypothesis); measured with
   `cpu_profile`'s tail/mirror counters and `DESC-WINDOW` reuse rate. Windows add one
   `CopyDescriptors` per changed cell; if that is the bottleneck, slice 4 is where it is
   visible.
5. **Index space and table growth.** `index` is a u32 and the table must be bounded: CBVs
   are named whole (`Constant`), placed views get shapes, and only views of resource objects
   occupy entries — the same split LARP had to make after 2.45 M entries
   (`descriptor.rs:496-508`).
6. **Stale-by-generation is a real behaviour change.** A record copied into a table and kept
   across the `Release` of its resource resolves to null. On the console that descriptor
   would be dangling; if the title relies on it surviving, the counter shows `stale` and the
   entry generation can be kept alive one release cycle. Do not "fix" this by reviving.
7. **Two writers, one cell.** The title writes cells and we write records; a title `memcpy`
   can overwrite our record with a console descriptor (that is legitimate and handled by
   `classify`), and our `Create*View` can overwrite the title's bytes at a handle the title
   still reads. The second is risk 1; the first is the fallback path.

---

## 9. Open questions (to answer with counters, not guesses)

1. Does the title ever read a cell's content (not just copy it)? `DESC-RECORD-FOREIGN` and a
   scan of cells we wrote but never re-wrote (slice 2).
2. How many distinct CBVs per frame? If it matches LARP's 14 000, `Constant` records are
   mandatory; if it is small, the table can hold them. `constant_upload` already counts.
3. How often does a table bind resolve to a *different* resource than the last time (the
   re-place rate)? That is the window-fill rate and decides slice 4's size.
4. Which cells are bound by more than one list in flight? Those are the ones that must go
   through a window even in the in-place fast path.
