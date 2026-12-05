`	ext
command: target\release\examples\run.exe --exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe --cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-wall-59\cache --runner-hash A71CB6FDC6EE073448EB0202675E6459C599B8D6E939624AAF8119DCE1FCD7C4
date: 2026-12-03
host: Windows, NVIDIA RTX 5070, real D3D12 device (RIPTIDE_D3D12_REAL=1)
result: Kind 24 (mesh) with no vertex shader creates mesh pipelines; runs 54-59 end at exit 3221225477 (0xC0000005), see Run 59 result.
```n
# Mesh pipelines: the stream names a mesh shader, not a vertex shader

**Runs 54-59, 2026-12-03.** Pack work is under `%TEMP%\opencode`; the title's
containers are not in the repository.

## The failing stream

Run 53 dumped the stream that `Device.CreateStream` refused
(`+0x2479a8d`, size 688, readable):

```text
kinds=[(0,16), (24,24), (2,24), (3,24), (4,24), (5,24), (8,336), (9,8),
       (10,48), (21,64), (17,16), (12,24), (14,8), (15,40), (16,8)]
```

Kind 24 is the **mesh shader**; there is no kind 1 (vertex). The handler
required a VS (`let (Some(vs), Some(ps)) = ...`), so every mesh pipeline
returned `E_INVALIDARG`. Run 54 then dumped the mesh containers
(`stage=Ms`) and the offline merge added them.

## What was implemented

- `stream_pipeline` parses kind 24 (mesh) and kind 23 (amplification). A stream
  with a mesh shader and no vertex shader creates a mesh PSO; a stream with
  both, or an amplification shader, fails by name.
- Mesh PSOs are created with a `D3D12_PIPELINE_STATE_STREAM_DESC`
  (`ID3D12Device2::CreatePipelineState`, device slot 47), because
  `D3D12_GRAPHICS_PIPELINE_STATE_DESC` has no mesh stage. The stream carries
  `MS`, `PS`, root signature, blend, sample mask, rasterizer, depth-stencil,
  RT formats, DSV format, sample desc and a triangle topology.
- A depth-only pass has no PS; `ps` is now optional in both the legacy and the
  stream PSO paths, and the mesh/vertex shader becomes the binding's primary
  shader.
- `TranslatedPipeline` keeps the mesh shader as well as the VS and PS
  (`native_bind::TranslatedPipeline::ms`), so the root descriptors and the
  `b0` union see all stages.
- Console topology types 19 (rectangles) and 32 (quads), and the family the
  list topology already mapped, draw as triangles in the PSO.
- Console depth formats 118-120 (16-bit depth with 8-bit stencil) map to host
  45-47 (`pc_format`) for the resource, the views and the PSO.

Pack merge (run 54 manifest): 4508 unique graphics containers, **2525 merged**
(1127 `Ms`), failed=0, duplicate=1983, pack
`%TEMP%\opencode\riptide-native-mesh-release.hsh` (357,141,242 bytes).

## Run 59 result

```text
presents=86
draws=259
SetPipelineState=299
graphics PSO creations: 2417 mesh, 54480 vertex
D3D12-PSO graphics failed: 0
present: nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325
Game State: Game Init
result: exit 3221225477 (0xC0000005)
```

The mesh PSOs are the world pipelines (`stage=Ms first=9710 ps=6044 rtv=87
dsv=20 targets=2`). The remaining `Device.CreateStream` failures are
`E_NOTIMPL` pack misses for new VS containers (`1e67a508...`, `a4c37136...`,
`b3efed9d...`, ...); they were not in the run-54 dump.

## The present is still the zero clear

The title presents one plane (the two swapchain backbuffers,
`PresentX planes=1`). The draw targets a third offscreen format-28 resource;
the backbuffers are only cleared. The `0x40` access violation at `Game Init`
still ends the bounded run, so the title does not reach the frame that would
draw to the presented texture.

## Next

1. Dump and merge the new VS containers from run 59 (the `E_NOTIMPL` stream
   misses).
2. Find the title-side trigger that returns `main` at `Game Init` (the
   `0x40` AV is the CRT teardown after the return, not a GPU fault).
3. Then the present path: whether the offscreen UI target is composited to the
   backbuffer, or the title expects a display-plane path.

## Rules kept

- No runtime translation; the AOT pack is the only shader source.
- A PSO is created only from the console stream and translated shaders.
- Slot 57 stays a documented `E_NOTIMPL`.
- The 3 residual Cs, the depth-53 UAV skip, slot 25, identity, pack/profile
  and the phase guard are unchanged. #490 stays draft.
