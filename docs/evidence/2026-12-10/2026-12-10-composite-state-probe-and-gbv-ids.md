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
