# Architecture

What the parts are, what owns what, and how a title call becomes pixels. This is the
map; ADRs carry the decisions and `docs/PLAN.md` carries the order.

Status: design for N0-N2, direction for N3-N6. Anything not marked otherwise is a
decision, not a measurement. Measurements live in `docs/evidence/`.

## The shape in ten lines

1. The title's original x86-64 code runs natively in our process (N0).
2. An in-process runtime implements the Xbox platform surface it calls, and the Xbox
   D3D12 calls become real host D3D12 objects behind a switch.
3. The difference from the translator is memory placement and shader compilation, not
   the API surface: from N3 the port is a D3D12 implementation with a real memory model
   and AOT shaders, not a translator rewriting another API.
4. The graphics calls also become a typed command IR, recorded once, not re-translated
   per frame.
5. Title memory is a 40-bit address space of 64 KiB pages that we allocate and map
   (N1).
6. The ring heap the title submits through is placed by us at the addresses and
   lifetimes it expects (N2).
7. Shaders and pipeline state are compiled offline into a content-addressed pack (N3).
8. The renderer executes the IR on host D3D12 with those PSOs and our descriptors (N4).
9. Offline mode replays a captured frame to an image with zero errors (N4).
10. Live mode presents the running title through our swapchain (N5).
11. N6 is tuning, memory caps, visual fixes and a settings UI.

## Process and trust boundary

One process. The user supplies the title; we never ship it. The title's code is mapped
by our loader, its imports are bound by us, and its threads run natively. The runtime
is not a driver and not a hypervisor: it is the platform library the title links
against, plus a renderer behind it.

```
 user-supplied title image (.exe + sibling DLLs)
        |
        v
 riptide-loader  (prepare, map, bind imports, TLS, entry, crash reporting)
        |
        v
 title x86-64 code  --- calls --->  riptide-loader hle (Xbox platform surface)
        |                                   |
        |                                   +--> files/threads/time/xgameruntime (HLE)
        |                                   |
        |                                   +--> Xbox D3D12 surface --> riptide-cmd
        |                                                                  |
        |                                                                  v
        |                                                          riptide-render
        |                                                                  |
        |                                                                  v
        |                                                            host D3D12
        v
 riptide-mem : title address space (40-bit, 64 KiB pages, arenas, ring heap)
```

## Components and ownership

| component | owns | does not own |
|---|---|---|
| `riptide-loader` | mapping the title image and sibling DLLs, import binding, TLS, entry, crash reports | graphics, title memory policy |
| `crates/riptide-loader/src/hle/` | the Xbox platform API surface: xmem, kernel, xg/xgameruntime/xasync, files, audio/input, DirectStorage, and the Xbox D3D12 entry points; answers a title call with a platform answer or a host object | the command IR's execution, renderer resource policy |
| `riptide-cmd` | the typed command IR; the only place that knows both guest handles and host handles | allocation policy, shader compilation |
| `riptide-mem` | the 40-bit title address space, page directory, continuing allocator, arena backing, ring heap placement | D3D12 resources, descriptors |
| `riptide-dump` | reading an offline capture (`pages.txt`, `arena-*.bin`) | live allocation |
| `riptide-shader` | Xbox shader container -> IR -> DXIL; pure, no device | PSO serialization, cache policy |
| `riptide-pack` | the `.hsh` AOT pack: content keys, manifest, D3D12PipelineLibrary blobs | runtime execution |
| `riptide-render` | host D3D12 resources, heaps, descriptors, PSOs, command lists, ExecuteIndirect, mesh shaders, UAVs, detiling, swapchain | title addresses, title allocation policy |
| `riptide-pe`, `riptide-texture`, `riptide-dxbc`, `riptide-dxil`, `riptide-dxil-writer`, `riptide-bcpack`, `riptide-verify` | PE import analysis, GFX10.3 texture layouts and detiling, DXBC/DXIL containers and bitcode, BCPack decode, DXBC-vs-DXIL checks; pure libraries used by the loader, shader and renderer paths | title mapping policy, device state |
| entry points | `riptide-loader` example `run` starts a title and `prepare` checks one; the workspace binaries `pack-build`, `native_pack`, `native_pack_coverage`, `shader-census`, `translate`, `inspect` and `riptide-verify` build and check offline artifacts | everything above |

**Entry points.** The live runner is
`cargo run -p riptide-loader --example run -- --exe <user path> --cache <dir outside the repo>`;
the offline check is `cargo run -p riptide-loader --example prepare -- <exe>`. The canonical
bounded launch is `tools/run-bounded.ps1`, which adds a release build, a hash check, the
game lock and a timeout. The other binaries work offline on files and open no title.

Rules:

- **One owner per fact.** Only `riptide-mem` resolves a title address. Only
  `riptide-cmd` maps a guest handle to a host handle. Only `riptide-pack` decides
  whether a PSO is in the pack.
- **No per-frame translation.** If a command needs work every frame, that work lives
  in `riptide-render` and is measured, not hidden in `riptide-cmd`.
- **Pure where possible.** `riptide-shader` and `riptide-dump` take bytes and return
  data; they do not open a device. This is what makes offline work and contributor
  tests possible without the title.
- **No game material crosses the repo boundary.** `riptide-dump` reads a path the user
  gives it; nothing it reads is copied into the tree.

## The command IR

**The port is a D3D12 implementation, not a translator.** Runs 13-14 showed the title
issuing its own device, queue, fence and allocator calls; the runtime answers with real
host D3D12 objects. What separates us from the translator is no longer the API surface
(both are D3D12) but the memory model (placed 40-bit pages in `riptide-mem`) and the
shader path (the AOT pack from `riptide-shader`). The command IR remains the frame and
replay record, not the definition of the API.

The translator's evidence is that the title issues D3D12 calls and the layer records
them (`foxhound-polish/crates/victory-gpu/src/replay/record.rs:2036-2042` records
`Cmd::Dispatch`; the play side resubmits). The native path keeps the same fact but
changes the execution model:

- A title call that creates or changes state is applied to the loader's HLE object
  model and, where it matters for a frame, appended to the IR as a typed command.
- A draw/dispatch is recorded with resolved resource handles, not with a guest address
  to re-resolve later.
- The IR is the unit of replay (N4) and the unit of live submission (N5). It is not
  the translator's `Cmd` enum and does not share its host-D3D12 assumptions.

A translator capture cannot be that source. Its recorder hooks the host
`ID3D12Device` the translator created and records the calls the translator emits; the
title's inline packet writer is disabled
(`docs/evidence/2026-12-02/2026-12-02-translator-replay-detiling.md:14-38`). It is a
reference for the frame model, memory snapshot and player, not a reconstruction of
what the title submitted. **N4 must not depend on it**; issue #25 replay work stays
translator-only, because anything rebuilt from the capture inherits the translator's
decisions.

**UNVERIFIED:** whether our runtime can record the title's D3D12 calls with resolved
handles at acceptable cost, or whether resolution has to stay lazy. No command-stream
or PM4 decoder exists in the reference tree (`.../2026-12-02-translator-replay-detiling.md:97-121`),
so the API boundary is the only proven source today. If N2's ring trace exposes a
packet stream, that becomes a second front end, not a rewrite of `riptide-mem`.

## Title memory

Title addresses are 40-bit; the dump's page directory is one entry per 64 KiB page
(`public-v082/docs/rt-m0-gate.md:49-60`). The title's x86-64 runs in our process, so a
title pointer is a process VA; the page directory exists for shaders that read raw
40-bit addresses, not for CPU address translation
(`docs/evidence/2026-12-02/2026-12-02-translator-loader-memory.md:65-70`). The
translator's model maps a page to a host copy and mirrors buffers; that is the copy
model we are replacing (`foxhound-polish/crates/victory-gpu/src/memory.rs:1-63`).

Our model:

- `riptide-mem` implements the `XMem*` ABI the title imports: 64 KiB pages, 4 KiB page
  numbers, placeholder reservation, lazy commit, continued runs and aliases. It owns a
  sparse 40-bit page table for shader reads. The ABI-versus-invention split is ADR
  0002; the page table is authoritative, and the shader directory is a snapshot of it.
- A page is either absent, backed by an arena, or backed by a window into a title
  buffer.
- An arena is a contiguous host allocation with a stable identity.
- Continuing an allocation preserves page contents even when the backing is not
  physically contiguous; the page table is the indirection.
- The ring heap is the 2,259.1 MiB virtual run at `0xe1fe00000`, backed by 6,345
  physical pages (396.6 MiB) with 29,801 aliases, mapped in one frame (ADR 0003). N2
  owns its placement, aliases and fences. Placement is core; there is no copy-based
  fallback (ADR 0004). Whether the pool is temporally reused or a static aliased pool
  needs a read/write trace.

The translator has no guest allocator or ring heap to port; N1 and N2 are new
(`.../2026-12-02-translator-loader-memory.md:148-160`).

## Shaders and the AOT pack

`riptide-shader` is the ported front end: container -> SSA IR -> structured IR ->
DXIL, with resource/address tracing (`public-v082/docs/architecture.md:84-99`).
The translator already caches translated shaders and builds a host
`D3D12PipelineLibrary` keyed by a hash of the translation
(`foxhound-polish/crates/victory-gpu/src/shader_cache.rs:1-11`,
`.../pipeline/library.rs:1-40`). That library is adapter/driver-bound, about 1.3 GB,
and some pipelines bypass it, so it cannot ship
(`docs/evidence/2026-12-02/2026-12-02-translator-shader-compile.md`). N3 turns the
cache into the only path:

- Coverage is VS/PS/CS/MS today; HS/DS/GS and amplification are a miss list, not a
  silent gap.
- Key = content hash of the console shader container + the pipeline state descriptor
  + a pack format/build version. Not the translator's source hash.
- Value = DXIL, root signature, and the serialized PSO/library entry.
- The pack is deterministic and content-addressed; a miss is a build error in offline
  mode and a counted fallback in live mode.
- `.hsh` is our container; a `D3D12PipelineLibrary` blob may sit inside it as a host
  acceleration, never as the source of truth.

## The renderer

`riptide-render` is a native D3D12 renderer on the host:

- Resources and heaps are created from the IR's declarations, not mirrored per draw.
- Descriptors are stable host objects; a draw names a range, it does not rebuild a
  table.
- PSOs come from the pack; a miss is explicit.
- Indirect work uses `ExecuteIndirect`; mesh shaders and UAVs are first-class.
- Xbox texture layouts are detiled on upload using `riptide-texture` (ported from
  `foxhound-polish/crates/victory-formats/src/texture.rs:3-16`).
- The swapchain is ours in live mode; offline mode renders to a texture and reads it
  back for comparison.

Named console deviations are tracked in ADR 0028: the newer-list slot 85
`CopyTextureRegionX`, the type-5 copy `0x89` page-remainder and `0x20` sentinel
policy, and the present-source diagnostic. The title's plane is the default
present source; `RIPTIDE_PRESENT_OFFSCREEN=1` selects the last drawn target for
comparison, and `RIPTIDE_PRESENT_SOURCE_LOG=1` logs the chosen source. The ADR
is proposed; its code citations are checked at master `40ad7460` and are
rechecked after loader changes. See
[ADR 0028](decisions/0028-slot-85-copy-size-present-offscreen.md).

## Data flow: one frame, offline (N4)

```
capture (our runtime's command IR + title pages/arenas + shader/PSO inputs)
  -> riptide-dump / riptide-mem   restore title memory
  -> riptide-cmd                  load the frame's commands
  -> riptide-pack                 resolve every PSO
  -> riptide-render               create resources, detile, execute
  -> host D3D12                   GPU
  -> readback + image compare     evidence
```

A translator capture is a reference and a prototype input only: it holds
post-translation host calls and host-layout memory
(`docs/evidence/2026-12-02/2026-12-02-translator-replay-detiling.md:14-38`,
`:220-222`).

## Data flow: one frame, live (N5)

```
title thread -> Xbox D3D12 call -> riptide-loader hle -> riptide-cmd
                                                         -> riptide-render -> host D3D12 -> present
```

The live path must not rebuild what the offline path can precompute. The pack, the
page table and the ring placement are built before or during load; the per-frame path
is submission, not translation.

## Open questions

1. Which Xbox D3D12 entry points does the title actually use? The import census names
   all 12 `XMem*`, `D3D12ConfigureVirtualMemoryX`, and the graphics entry points
   (`docs/evidence/2026-12-02/2026-12-02-exe-import-census.md`); the call trace is the
   first N0 artifact.
2. Can the command IR be recorded with resolved handles at acceptable cost, or does
   resolution have to stay lazy? Measure in N4.
3. Is the ring a temporal ring or a static aliased pool? ADR 0003's trace shows the
   placement (2,259.1 MiB virtual, 6,345 physical pages, 29,801 aliases, one frame); a
   read/write trace is needed to prove temporal reuse. Snapshots are optional.
4. Does the host `D3D12PipelineLibrary` accept our pack entries across driver
   versions, or do we need our own PSO blob plus a library warm-up? N3.
5. Is the API boundary sufficient for mesh shaders and ExecuteIndirect arguments the
   title builds in memory? N4, with a fail-fast test.
6. Does `D3D12ConfigureVirtualMemoryX` expect the range we own, or a host range? ADR
   0002 says ours; verify at N0 with the logged inputs/outputs.
