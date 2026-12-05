`	ext
command: target\release\examples\run.exe --exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe --cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-wall-50\cache --runner-hash A71CB6FDC6EE073448EB0202675E6459C599B8D6E939624AAF8119DCE1FCD7C4
date: 2026-12-03
host: Windows, NVIDIA RTX 5070, real D3D12 device (RIPTIDE_D3D12_REAL=1)
result: The host draw executes with real state, root views and DrawInstanced; run 50 ends at exit 3221225477 (0xC0000005), see Run 50 result.
```n
# The host draw executes: state, root views and DrawInstanced

**Run 50, 2026-12-03.** Pack `%TEMP%\opencode\riptide-native-graphics-release.hsh`
(328,829,676 bytes, the #53 compute entries plus the 1,983 graphics VS/PS
entries). No title data in the repository; the pack and the run logs stay under
`%TEMP%\opencode`.

## The gap was the draw path, not slot 57

Run 35 already showed the title creating real graphics PSOs from the written
stream (device slot 86) and binding them with `SetPipelineState`. The console
list then called `DrawInstanced` on every frame, but the loader's
`list_draw`/`list_draw_indexed` were stubs returning `E_NOTIMPL`
(`d3d12_xs.rs` `list_draw`, `list_draw_indexed` before this run). The console
state setters were probes too:

```text
slot 44 = 720 calls   root view (the VS root SRV)
slot 47 = 720 calls   IASetIndexBuffer
slot 48 = 1440 calls  IASetVertexBuffers
slot 50 = 2160 calls  OMSetRenderTargets
```

Slot 57 stayed `E_NOTIMPL`, but it is not the draw gate in this title: the
draws bind the PSOs registered by slot 86. The slot-57 attempt (`LAST_GRAPHICS`
reuse) reports `no match` because its 512-byte pairs are raw GFX10 ISA, not the
DXBC container the AOT pack keys on; the matching evidence is in
`2026-12-03-native-pso57-description.md`.

## What was implemented

- Console list slot 47 -> host `IASetIndexBuffer` (`IA_SET_INDEX_BUFFER = 43`),
  slot 48 -> host `IASetVertexBuffers` (44), slot 50 -> host
  `OMSetRenderTargets` (46). The console view layouts are the host layouts;
  buffer addresses go through `host_buffer_address` (a placed resource's title
  range or an already-host `GetGPUVirtualAddress`), and target CPU handles go
  through `view_handle`.
- `list_draw`/`list_draw_indexed` now call the host `DrawInstanced` (12) /
  `DrawIndexedInstanced` (13) when the bound pipeline is graphics. A draw
  without a bound pipeline or with a compute pipeline still fails by name.
- Root CBV/SRV/UAV (console slots 42/44/46) now call the host
  `SetGraphicsRootConstantBufferView` (38), `SetGraphicsRootShaderResourceView`
  (40) and `SetGraphicsRootUnorderedAccessView` (42). `TranslatedPipeline` now
  keeps the VS as well as the PS, because the combined root signature's
  descriptors come from both stages (`native_bind::TranslatedPipeline::vs`,
  `translated_root_descriptors`, `has_user_data`).
- The shader-visible heap start is kept on the list (`ListObject::heap_start`)
  because the title sets the heap before `SetPipelineState`; the binding is
  seeded from it when the pipeline is bound. Without this the table record
  failed with *"title table at root 0 before any shader-visible heap was
  bound"*.
- A render target bound for a draw is transitioned to `RENDER_TARGET` once per
  resource (`transition_target_to_render_target`), the same barrier the clear
  path already recorded; the title's own `ResourceBarrier` is still a stub.

## The hang the first draw caused, and the root SRV

The first version executed the draw without binding the VS root SRV. The
device was removed on the second frame with `DXGI_ERROR_DEVICE_HUNG`
(`0x887A0006`) and the present copy's fence never completed:

```text
D3D12-PRESENT image copy failed: present copy wait timed out at 1 < 2 (named; present continues)
D3D12: Removing Device.
D3D12-PRESENT frame=2 ... Present failed (0x887a0005); device removal reason: 0x887a0006
```

The shader probe showed why:

```text
D3D12-PSO graphics shader VS user_data=[] dwords=0 cbvs=[] srvs=[0] uavs=[] indexed=[]
D3D12-PSO graphics shader PS user_data=[] dwords=0 cbvs=[] srvs=[] uavs=[] indexed=[]
```

The UI VS reads a **root SRV** (`space 1, s0`); the title sets it at console
slot 44 with `(root parameter 0, GPU address)`, which the loader had left as a
probe. Binding it at host root parameter 0 removes the hang. A control run with
`RIPTIDE_SKIP_DRAW=1` reached 82 presents without a removal, confirming the
draw was the cause.

## Run 50 result

```text
presents=96
draws=97
SetPipelineState=134
translated=2686
native_refused=3
graphics shader misses=0
present: nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325
first DEVICE-REMOVED: absent
Game State: Game Init
result: exit 3221225477 (0xC0000005)
```

The 97 host draws are the console's `DrawInstanced(3, 1, 0, 0)` UI draws. The
bound PSO has `rtv=28 dsv=0 targets=1 topology=Triangle`, and the viewport and
scissor are 3840x2160. The draw writes to an offscreen format-28 render target
(`OMSetRenderTargets barrier resource=0x...`), not to the present texture the
harness clears and copies; the title is still in `Game Init` (it created 54,076
graphics PSOs from the 494 unique VS and 1,489 unique PS containers), so the
present image stays the zero clear. The persistent `0x40` access violation
(#483/#490) ends the bounded run at frame 97, as it did before.

## What is not done

- Slot 57 `CreateGraphicsPipelineStateX` still returns `E_NOTIMPL`; its pairs do
  not match the stream containers, and the draws use slot 86's PSOs.
- The root-view parameter index is positional: the title's console root
  parameter `slot` indexes the translated descriptor list after the b0 block.
  The UI pipeline has one VS root SRV at root 0, so the mapping is exact there;
  a pipeline with several interleaved VS/PS root views needs the console root
  signature's real parameter order, which is not decoded yet.
- The title's own `ResourceBarrier` (slot 26) is still not forwarded; the
  render-target transition is local to `OMSetRenderTargets`.
- The present texture is not the UI draw's target, so the visible frame and
  PSNR are not reachable in these frames; that is the next slice.
- Depth views that the loader skipped (format 53) are passed as no depth
  (named deviation) and the `skipped_views` registry keeps them from being
  bound as a null descriptor.

## Rules kept

- No runtime translation: the AOT pack is the only shader source.
- A PSO is created only from the console stream and translated shaders; a
  missing/untranslated shader still fails by name.
- The 3 residual `(Cs)` containers (`22338086ea4c5364`, `02384a60fda6f2d0`
  code-46 `bad record`; `dbdbf36298727135` GFX10 lane mask) stay open.
- The depth-53 UAV skip, slot 25, identity, pack/profile and phase guard are
  unchanged. `#490` stays draft for the Game Init return branch.
