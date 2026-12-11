# Title buffers in L0 write-back system memory

Date: 2026-12-10 (measured 2026-12-11). Slice 1 commit `98029034`, switch
`RIPTIDE_BUFFERS_L0=1` (default off).

## 1. What the reference does (behavior only)

LARP does **not** alias the title's pages. A title buffer that a draw uses gets
its own committed buffer in the PC's memory:

- `shadow.rs:4702-4740` `mirrored`: `size = len.next_multiple_of(1 << 16)`, then
  `host()?.shared_buffer(Pool::Copies, size)`; the comment says "shaders write
  some buffers, so not upload memory". A title GPU address inside the buffer is
  the same offset in the copy, so the CPU refreshes it from title memory.
- `host.rs:17945-18001` `shared_buffer`: `D3D12_HEAP_TYPE_CUSTOM`,
  `CPUPageProperty = D3D12_CPU_PAGE_PROPERTY_WRITE_BACK`,
  `MemoryPoolPreference = D3D12_MEMORY_POOL_L0`, committed (zeroed), CPU-mapped.
- Under `CARD_LEAST = 1 MiB` (`shadow.rs:255`) the copy stays in PC memory only;
  from 1 MiB up it gets a second copy in the card's memory (`card_for`,
  `shadow.rs:295-310`, `CARD_MOST = 1 GiB`).
- The reason for the threshold is measured: every copy in PC memory made the
  card read buffers over the bus, and a skinning dispatch of one group took
  1.8 ms; after moving big copies to the card the BVH skinning list went from
  50.5 to 4.5 ms (`shadow.rs:219-242`).

There is no `OpenExistingHeap*` call anywhere in LARP.

## 2. Can a host resource alias the title's own pages?

The two APIs exist (`ID3D12Device3::OpenExistingHeapFromAddress`,
`OpenExistingHeapFromFileMapping`), and our xmem pages are pagefile-section
views (`xmem.rs:6-8`, `MapViewOfFile3` over a placeholder), which is exactly the
kind of memory `OpenExistingHeapFromAddress` accepts. **Rejected anyway**, for
four reasons:

1. **Sparse pages.** A heap must be committed over its whole range; title ranges
   are mostly `Reserved` until first touched, and a heap cannot grow when the
   title maps more. One heap per mapped span would have to be reopened on every
   map.
2. **Lifetime.** D3D12 takes ownership of the memory for the heap's life. xmem
   can unmap or replace a section page (title release, page-pool eviction) while
   the heap still names it. That is a use-after-free the driver cannot recover
   from, and it is the class of bug that hung the GPU on 2026-12-10.
3. **Re-place.** The title places the same console VA again for a new logical
   resource; overlapping heaps are refused, so the old heap must be released
   before the new one opens, with no GPU work left in flight.
4. **Contract.** The title writes these pages with plain CPU stores, not through
   the heap's mapped pointer, which the API does not support even when the
   memory is physically coherent.

The reference avoids all four by owning the copy; so do we.

## 3. What qualifies

| class | example | placement |
|---|---|---|
| read-only buffer (`dimension == 1`, no write flag) | constants, vertex/index, structured or raw SRV data, copy source | system memory (slice 1) |
| buffer with `ALLOW_UNORDERED_ACCESS`/RT/DS | the 182 MB UAV buffer at boot | local, unchanged |
| texture | any | local, unchanged (the L0 fallback for read-only textures is the existing VRAM-pressure path) |

A buffer written by a shader needs a UAV view, which needs the
`ALLOW_UNORDERED_ACCESS` flag, so the flag test is the whole test in practice.
The existing free-RAM floor (`RIPTIDE_L0_RAM_FLOOR_MB`, default 6144) still
applies: no system-memory copy on a machine without room.

## 4. What it is worth

From today's logs:

- frame 3, OFF: 4 read-only buffers, 1,245,184 bytes of console data (three
  307,200-byte buffers plus small ones), one 182 MB UAV buffer that stays local.
- frame 859: buffers measured **~1.1 GB** (project plan); the duplication note
  at frame 1300 splits it as 0.72 GiB `buffer, RT/DS/UAV` + 0.13 GiB
  `buffer/other` (`2026-12-10-gpu-resource-duplication.md`).
- So the VRAM ceiling for this class is **~1.1 GB**, and it is the part of the
  4.93 GiB duplicate that is cheapest to move: buffers are read by shaders, not
  written every frame.

CPU work is **not** saved by slice 1. Slice 2 (WRITE_BACK + `Map`) is where the
staging upload, the map-upload diff and the page-guard refresh for these buffers
can be replaced by one `memcpy` from the title's mapped pages; that is also
where `map_upload_ms` / `refresh_us` should fall. Slice 1 only changes the
heap the bytes land in.

## 5. Risks

- **Coherency.** Today's L0 heap is `NOT_AVAILABLE` (no CPU view) and is filled
  by GPU copies. Slice 2 needs `WRITE_BACK` and `Map`/`Unmap` around CPU writes;
  a mapped L0 buffer must not be written while the GPU reads it, so the write
  and the submission are ordered exactly as the upload is today.
- **Caching.** `WRITE_BACK` is the cacheable choice; the enum offers no
  write-combined L0 for a custom heap, so CPU reads of these pages stay fast.
- **PCIe read bandwidth.** This is the one risk with a measurement behind it:
  LARP's 50.5 → 4.5 ms. Buffers of 1 MiB and up that a frame reads densely must
  keep a local copy (LARP's dual `card_for` model) before this switch is
  defaulted on. Slice 1 is gated off and only proves the placement.
- **Granularity.** 64 KiB: a 307,200-byte buffer occupies 327,680 (5 cells,
  +6.7%) — system RAM, not VRAM.
- **WARP.** WARP accepts custom L0 heaps, but the bench still stops at frame 3
  (heap-indexing JIT); frame time and steady state need the real GPU.

## 6. Slices

1. **Placement** (this commit). `buffer_l0_placement` + `placement_decide`
   force read-only buffers to `SystemL0` behind `RIPTIDE_BUFFERS_L0=1`, before
   the overflow-margin decision, still under the free-RAM floor. Red tests:
   `a_read_only_buffer_moves_to_system_memory_when_the_switch_is_on`,
   `a_write_having_buffer_stays_local_with_the_switch_on`,
   `the_buffer_switch_does_not_move_textures`,
   `the_buffer_switch_is_off_unless_asked_for`,
   `a_buffer_stays_local_when_free_ram_is_below_the_floor`,
   `the_switch_wires_through_the_placement_decision`.
2. **WRITE_BACK + CPU fill** (commit `fec3ed6b`). A separate buffer heap with
   `WRITE_BACK`; the resource is mapped once at creation, refreshed from the
   title's pages by one `xmem::read` copy per submit in both
   `ExecuteCommandLists` entries, and the entry is unmapped in
   `resource_release`. No staging resource and no hash, which is the CPU side
   the upload path spent (benchmark in `2026-12-11-title-buffers-l0-slice-2.md`:
   64 KiB 400 ns vs 50,800 ns, 1 MiB 12,800 ns vs 827,000 ns, best of 200).
   Pooled and unplaced backings keep the plain L0 heap, since they have no
   single console address to refresh from.
3. **Hot-buffer dual copy.** From 1 MiB up keep a local copy fed by changed
   64 KiB pieces, as `card_for` does, if slice 2 shows the bus read in the frame
   time. Only after the real-GPU numbers exist. Not done now: it needs a second
   card resource per buffer, per-piece dirty tracking and a GPU-side compare —
   the reference's `card_for`/`Card` machinery — and its trigger is the frame
   time measurement below, which WARP cannot produce.

## 7. Real-GPU validation plan (user present; not run while away)

Run the default path first; then the switch off/on at each stop. Keep every
cache.

**Environment.** The parity set used by `screen-long-f` (fresh verified pack,
`RIPTIDE_NATIVE_PACK`, `RIPTIDE_CPU_PROFILE=1`, `RIPTIDE_STOP_AT_FRAME`,
`RIPTIDE_MAP_UPLOAD=1`, `RIPTIDE_STORAGE=1`, `RIPTIDE_LAZY_XMEM=1`,
`RIPTIDE_PAGE_POOL=1`, `RIPTIDE_CONSOLE=series-x`, `RIPTIDE_LAZY_PSO=1`,
`RIPTIDE_PRESENT_WINDOW=1`, input/network vars as in `docs/live-runs.md`), with
`RIPTIDE_L0_RAM_FLOOR_MB` at its default 6144. The ON half adds
`RIPTIDE_BUFFERS_L0=1`; nothing else changes between halves.

**Stops.** 600, then 1000, then 1400, each off then on.

**Compare, at each stop:**

- VRAM: `CPU-PROFILE vram_usage` and `D3D12-RESOURCE` live totals, against
  `screen-long-f` at the same frame. Expect the moved class gone: ~1.1 GB by
  859, so a visible drop from 1000 up.
- CPU: `refresh_us`, `map_upload_ms` and the frame delta from `CPU-PROFILE`;
  `L0-REFRESH buffers/bytes/refused/ns`. The pass must stay under ~1 ms at
  steady state (0.9 MB took 0.15-0.21 ms at boot; scale by the live byte count).
- Frames: fps p50/p99 and the last frame reached, against `screen-long-f`.
- `l0_resources`/`l0_bytes` track the read-only buffer set; no `D3D12-RESOURCE
  l0` line names a write-having buffer; `l0_fallbacks=0`; `L0-BUFFER map
  failed` absent; `refused=0` in steady frames.

**Acceptance.** Same last frame and draws/frame per stop, no new debug ids, no
`DEVICE_HUNG`/`DEVICE_REMOVED`; `refused=0`; VRAM lower by the moved class (not
just equal); fps p50/p99 not below `screen-long-f` by more than 1%; private
bytes stay above the free-RAM floor.

**Stop conditions.** Any device removal, `refused>0` at steady state, or an fps
regression on a buffer of 1 MiB or more: keep that size class local (slice 3)
before the switch is defaulted on.
