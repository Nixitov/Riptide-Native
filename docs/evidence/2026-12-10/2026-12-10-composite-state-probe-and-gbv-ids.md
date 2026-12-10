# Composite draw: the GBV ids, the state probe and the fixed-VS switch

command: `rg -n 'id=527|id=1003|id=709|id=822|id=645|id=646|id=745' C:\Users\Nix\AppData\Local\Temp\opencode\gbv-k\stderr.log`; `cargo test -p riptide-loader --lib`; `cargo clippy -p riptide-loader --all-targets -- -D warnings`; `cargo build --release -p riptide-loader --example run`; `cargo build --release -p riptide-cmd`
date: 2026-12-10
host: Windows 11 Pro 10.0.26200 (DESKTOP-6E325B7); AMD Ryzen 7 7800X3D 8-Core Processor; NVIDIA GeForce RTX 5080; Rust 1.98.1 (x86_64-pc-windows-msvc)
result: no game run (the user is playing another build); the composite's fixed-function state is complete and correct, the two probes are ready, and LARP's rect-list path differs from ours (geometry shader, title's three vertices)

## The GBV debug-layer ids

```text
[1003] DrawInstanced: Resource(0x00000159E19E3630) (subresource : 0) is bound as
       DATA_STATIC_WHILE_SET_AT_EXECUTE on this command list, and had a change to a
       writable state ... required to be rebound ... before the next (this) Draw/Dispatch
[527]  ExecuteCommandLists: ResourceBarrier ... Before state (0x0 COMMON|PRESENT) of
       resource (0x00000159EF4D0EA0) ... does not match the state (0x4 RENDER_TARGET)
       specified in preceding ResourceBarrier or as InitialState
[709]  SetGraphicsRoot32BitConstants: The currently set root signature declares
       parameter [0] with type SRV, so it is invalid to set root constants here
[822]  Map: ... CPU page properties D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE (DEFAULT heap)
[645]  CreateDescriptorHeap: NumDescriptors 1245184, but the limit for shader visible
       view heaps is 1000000
[646]  GetDescriptorHandleIncrementSize: Invalid descriptor heap type
[745]  GetGPUVirtualAddress returns NULL for non-buffer resources (WARNING, x64)
```

1003 and 527 name resource `0x159E19E3630`, the upload that holds the
composite's vertex data (`ROOT-SRV-UPLOAD resource=0x159e19e3630 title=0x3ad30000
offset=0x5ff80`, `IASetVertexBuffers address=0x3ad8ef30`). 709 is a root-constant
call while an SRV root signature is bound: a pass-through (untranslated) PSO,
not the composite's translated b0 parameter. 822 is a readback path, 645/646 the
1,245,184-descriptor heap the loader clamps, 745 a texture address query. Only
1003/527 concern the composite draw, and both are execution-state errors on a
static upload, not a sampling or RTV error.

## The state as drawn (gbv-k, frame 3)

```text
DRAW-STATE kind=UI indexed=false vertices=3 instances=1 first=0 pso_rtv=28 pso_dsv=0
blend=true write_mask=15 src=2 dest=6 op=1 src_a=2 dest_a=6 op_a=1 a2c=false depth=false
primitive=3 fill=3 cull=1 front_ccw=true depth_clip=true root=0x15c60175180
targets=1 handle=0x159ef450fc0 resource=0x159ef4d0ea0 view_format=28
viewport=[0.0, 0.0, 3840.0, 2160.0, 0.0, 1.0] scissor=[0, 0, 3840, 2160] topology=4
input_layout=[("POSITION", 0, 0, 0), ("COLOR", 0, 0, 12), ("TEXCOORD", 0, 0, 16)]
first_mismatch=none
```

Every fixed-function field matches: RTV format 28 = view format 28, no DSV,
sample 1, full viewport/scissor, triangle list, blend write mask 15, cull NONE
(`cull=1` = D3D12_CULL_MODE_NONE). The geometry that reaches it is pixels
(`IA-REALITY ... points=[(0,0,0),(0,2160,0),(3840,2160,0)] can_cover=true`) and
`m352` is the screen-to-clip scale (`UI-WINDING ... screen=[(0,0),(0,2160),(3840,2160)]`).
The draw is `rect_expand`ed to six vertices before the host call
(`draw_rectangles`, `d3d12_xs.rs`).

## LARP (the oracle) and rect lists

- `crates/larp-shader/src/emit/rect.rs:1-30`: a console rectangle list (topology
  17, pipeline topology type 19) arrives as three vertices; LARP emits a
  geometry shader that completes the rectangle, and the draw keeps the title's
  vertex count (`.../emit/mod.rs:89-97`).
- `crates/larp-gpu/src/draw.rs:7862-7876`: `RECTANGLES` is set as host topology 4
  (triangle list); `prepare_for` (`:3264`) checks the rectangle pipeline.
- Ours instead rewrites the IA vertex buffer from three vertices to six
  (`expand_rects`, `crates/riptide-loader/src/hle/d3d12_xs.rs:26086`; the call is
  `d3d12_xs.rs:26107-26111`) and draws six. If the title's VS indexes a raw SRV
  by `SV_VertexID`, the two draws are not the same geometry.

## Ready to run (not run: one game instance)

- `RIPTIDE_COMPOSITE_STATE=1`: one line set at the composite draw with viewport,
  scissor, console/host topology, PSO RTV/DSV/sample/blend/depth/cull/fill,
  RTV handle/resource/format/size, roots, `b0`, and the CBV (cell 2) and raw SRV
  (cell 0) GPU memory: `m0` first row and all of `m352`, first 16 bytes of the
  SRV. An UPLOAD heap is CPU-coherent, so the read is the memory the VS reads.
- `RIPTIDE_COMPOSITE_FIXED_VS=1`: swaps a host-authored fullscreen-triangle VS
  (`assets/plane-pass/fullscreen_vs.hlsl`, dxc `vs_6_0`, no embedded root
  signature) in for the title's VS, with the solid-red PS and no input layout.
  Red appears: the title's VS inputs/constants. Nothing: fixed-function state
  (the state line names which field).

## Gates

`cargo fmt --all -- --check` clean; `cargo clippy -p riptide-loader --all-targets
-- -D warnings` clean; 793 loader lib tests pass; release `examples/run` and
`riptide-cmd` build. Red-green: `the_composite_switches_are_off_unless_they_are_one`
fails with `composite_fixed_vs_enabled` forced false, then passes.

## Runs at `de0fb6cc` (pack-new-13, STOP_AT_FRAME=100)

**screen-n, `RIPTIDE_COMPOSITE_STATE=1`**: the one-shot state is complete and
matches:

```text
COMPOSITE-STATE frame=3 draw=vertices:3 instances:1 first:0 expanded:6 stride:24
viewport=[0.0, 0.0, 3840.0, 2160.0, 0.0, 1.0] scissor=[0, 0, 3840, 2160]
topology=console:17 host:4 pso_rtv:28 num_rt:1 dsv:0 sample:1q0 blend:true write_mask:15
src:2 dst:6 op:1 a2c:false depth:false depth_func:8 stencil:false cull:1 fill:3
front_ccw:true depth_clip:true primitive:3 rtv_view_fmt:28 rtv_desc:dim=3 fmt=28 3840x2160
roots=[Some(Table { offset: 11919008 })] b0=[00,00,00,00,00,00,00,00,b5dea0,00,00,00]
COMPOSITE-STATE CBV cell=2 src=record bytes_src=upload base=0x1fd7b000 bytes=512
  m0=[1.0, 0.0, 0.0, 0.0]
  m352=[0.00052083336,0,0,0, 0,-0.0009259259,0,0, 0,0,-1,0, -1,1,0,1]
COMPOSITE-STATE SRV cell=0 ... base=0x1fd7a000 ... unreadable
```

`m0` and `m352` are read from the UPLOAD heap's persistent mapping at the CBV's
GPU address (`0x1fd7b000`), i.e. the bytes the VS reads, and are correct. The
plane stays black (`PLANE-AFTER nonzero=0`).

**screen-o, `RIPTIDE_COMPOSITE_FIXED_VS=1`**: `COMPOSITE-FIXED-VS pso=... first_frame=3`;
`D3D12-PLANE-AFTER frame=100 nonzero=16588800 red=8294400 first=[255, 0, 0, 255]`
— the full 3840x2160 plane, every pixel red. Fixed-function state is good.

**screen-q, `RIPTIDE_COMPOSITE_RED=1` (the title's own VS + red PS)**:
`COMPOSITE-RED pso=...`; `PLANE-AFTER ... red=8294400 first=[255,0,0,255]` — also
the full plane. The title's VS is *not* the cause; the earlier "a solid-red PS
writes nothing" is not reproducible at `de0fb6cc`.

**screen-p, `RIPTIDE_COMPOSITE_RED=1 RIPTIDE_RECT_SCREEN_SPACE=1`**: the rect
vertices are pixels (`IA-REALITY ... (0,0),(0,2160),(3840,2160)`); the inverse
viewport collapses them to `(-1,1)..(1,1)` before the VS, and the VS applies
`m352` again: `red=1`, one pixel. The VS already applies the screen-to-clip
matrix; the rect expansion must not.

**screen-r, `RIPTIDE_READBACK_OFFSCREEN=1` (the normal PS)**: the composite
samples cell 1 (title `0xd5cd70000`, 3840x2160 format 28) and that resource reads
back **all zero** at every present (`nonzero=0`, `first_rgba=None`,
`covered=[0,0,0,0]`, `uncovered=[0,0,0,0]`); the offscreen producer draws twice
per frame with no clear (`OFFSCREEN-PRODUCER frame=100 title=0xd5cd70000
rtv_draws=2 clears=0`). The plane is black because the scene texture it samples
is black, not because the composite is dropped.

## Cause and next target

The composite draw is correct: six-vertex expansion (`d3d12_xs.rs:26086-26111`),
full state (`maybe_composite_state`, `d3d12_xs.rs:24733`), `m0`/`m352` correct,
the fixed VS and the title's VS both write the full plane with the red PS. The
black plane comes from the sampled offscreen: `d3d12_xs.rs:19293` reads it all
zero, and the two `OFFSCREEN-PRODUCER` draws write nothing. The next slice is
the offscreen producer pass. No behavioural fix is in this commit.

## screen-s / screen-t: the present-offscreen and cell 1 are the same resource

At `17c30927`, pack-new-13, `STOP_AT_FRAME=100`, with
`RIPTIDE_PRESENT_OFFSCREEN=1 RIPTIDE_COMPOSITE_VA=1 RIPTIDE_READBACK_VA=0xd5cd70000
RIPTIDE_READBACK_OFFSCREEN=1` (screen-s) and `RIPTIDE_READBACK_PRODUCER=1`
(screen-t):

```text
COMPOSITE-VA frame=2 present_off=host=0x2953414dcc0 title=0xd5cd70000 gpu=0x0
  reg=61/107 dim=3 fmt=28 3840x2160 flags=0x300001
COMPOSITE-VA cell1 words=[eea00000,...] record_host=0x2953414dcc0 record_title=0x0
  host_title=0xd5cd70000 record_reg=Some(61) newest_at_title=Some(61)
  wrappers_at_title=1 current=Some((...,0xd5cd70000)) present_is_record=true
  record_is_newest=true
D3D12-POST-DRAW-ARM resource=0x2953414dcc0 ...            (after the producer's list)
D3D12-POST-DRAW source=0x2953414dcc0 nonzero=8294400 rgb_nonzero=0
  max_rgb=[0,0,0] first_rgba=[0,0,0,255] uv=[0,0,0,255] x3
D3D12-READBACK-VA resource=0x2953414dcc0 nonzero=0 first_rgba=None
D3D12-PRESENT offscreen resource=0x2953414dcc0 nonzero=0 first_rgba=None
```

Verdict:

- **(a) refuted.** The stopgap target and cell 1's srv-key host are the same
  pointer (`present_is_record=true`), the record is the newest and only wrapper
  at title `0xd5cd70000` (`record_is_newest=true`, `wrappers_at_title=1`). The
  record is not stale in this run. `0x1062120000` is not created in this run.
- **(b) holds for the readback.** The same host reads `[0,0,0,255]` everywhere
  when copied after the producer's list (`POST-DRAW`, `arm_post_draw_readback`
  `d3d12_xs.rs:26148`) and all zero at present (`D3D12-READBACK-VA`
  `:19351`, present copy `:19293`). The present copy (`PRESENT-ORDER ...
  composite_submit=200 present_submit=200 waited=200`) does not reflect the
  producer's final state; it is not the composite's input time.
- **(c) the producer's content is black.** The draw does execute; after it the
  target is fully opaque black (`alpha=255`, `rgb_nonzero=0`). The composite's
  blend is `ONE / INV_SRC_ALPHA` (`src=2 dst=6`, COMPOSITE-STATE), so a source
  of `[0,0,0,1]` yields `0 + dst*(1-1) = black`. The composite and its blend
  are correct; the scene producer writes RGB 0.

LARP keeps a generation word in its cell record and makes the host view at bind
(`larp-notes/2026-12-10-composite-vs-larp.md`: `descriptor.rs:1200-1232`,
`:185-206`, `host.rs:1661`), so a reused placed VA cannot serve an old view. Our
`SrvRecord` has no generation and `resource_at` (`d3d12_xs.rs:35000`) returns the
first wrapper at a title VA; release invalidates by host pointer
(`null_cells_naming` `:8211`). The class is possible if a new placed resource
takes a VA while the old wrapper stays registered, but it is not this run's
cause.

No behavioural fix is committed: the black is the producer's output, not the
composite path.

## screen-u/v/w/x: the 600-frame window is the title's black boot

At `b7b396af`, pack-new-13. Producer readback every 50 frames
(`RIPTIDE_PRODUCER_EVERY=50`, the first depth-target draw, copied after its
list) plus the plane after the composite:

```text
POST-DRAW frame=50  source=0x20012eb2690 nonzero=8294400 rgb_nonzero=0 first_rgba=[0,0,0,255]
POST-DRAW frame=100 source=0x20012eb2690 nonzero=8294400 rgb_nonzero=0 first_rgba=[0,0,0,255]
POST-DRAW frame=150 source=0x20012eb2690 nonzero=8294400 rgb_nonzero=0 first_rgba=[0,0,0,255]
POST-DRAW frame=200 nonzero=0 first_rgba=None
POST-DRAW frame=250 nonzero=8294400 first_rgba=[0,0,0,255]
POST-DRAW frame=300..400 nonzero=0 first_rgba=None
PLANE-AFTER frame=586 nonzero=0 red=0 first=[0,0,0,0]   (screen-u, STOP 600)
```

No producer or plane sample in the window is non-black. The documented black
boot is ~80-100 s (`2026-12-08-black-phase-is-the-title-drawing-black.md`); at
the measured 10-16 fps, 600 frames is 37-61 s, inside it.

Producer PSO at that window (`RIPTIDE_PRODUCER_SRV=1`):

```text
PRODUCER-PROBE rtv=28 dsv=20 vs=3035 ps=1983 blend=false src=2 dst=1 write_mask=15
  target=0xd5cd70000 b0=[] ps_srvs=[] vs_srvs=[0]
PRODUCER-ROOT slot=0 address=0x1463ff80 title=0x3ca20000 offset=0x3ff80 readable=true
  title_nonzero=28
ROOT-SRV-VERT offset=0x3ff80 positions=[(-1,1,0),(-1,-3,0),(3,1,0)]
  second=[[0,0,0,1],[0,0,0,1],[0,0,0,1]]
```

The producer is a fullscreen rectangle (`vs=3035`, `ps=1983`, one root SRV, no
`b0`, no PS SRVs) whose vertex colour is `[0,0,0,1]`: black in, black out. It is
the title's boot background, not a pass that loses colour.

Old content windows, for comparison: `diag-b`/`diag-d`/`diag-e` offscreen
`[32,32,44,255]` at frames 60-75 (warm-cache builds); `slot57-run-541`..`564`
`TARGET-READBACK label=B/present` `[32,32,44,255]`. Their frame numbering is not
comparable to this build's runtime-translated boot.

No first black-from-non-black pass exists in the 600-frame window, so no fix is
committed. The content window needs a later frame cap (or wall-time stop).
