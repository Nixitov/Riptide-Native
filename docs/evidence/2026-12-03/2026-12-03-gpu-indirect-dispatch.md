# Standalone D3D12 ExecuteIndirect indexed draw (2026-12-03, #422)

The ignored Windows test builds a graphics PSO from the pinned triangle
shaders and creates a command signature with one `DRAW_INDEXED` instruction.
It records both calls in one direct command list. Both calls use the same
argument buffer, count buffer, offsets, and `MaxCommandCount=1`. A GPU UAV
clear writes `1` before the first call and `0` before the second. The test
transitions the count buffer to `INDIRECT_ARGUMENT` after each write. It
copies each result to a separate readback buffer and waits for the fence
before it maps either buffer.

The CPU computes both expected images from the fixture geometry, draw color,
clear color, and input count. The test compares all 4,096 pixels per image.
The first image must show the triangle. The second image must show only the
clear color.

This test calls D3D12 directly through the test adapter. It does not test the
loader's recorded translation and is not the project's gated run. Wine used
the vkd3d-proton and DXVK DLLs from GE-Proton11-15. This is a real GPU run
through a Vulkan-backed D3D12 implementation, not native Windows D3D12.

## Reproduce

Build with the pinned Rust 1.98.1 toolchain. Set `TMPDIR=/arboretum`,
`CARGO_TARGET_DIR=/arboretum/riptide-eidispatch-target`, and
`CARGO_NET_OFFLINE=true`.

```sh
cargo test --locked -p riptide-render --test gpu_indirect --target x86_64-pc-windows-gnu --no-run
```

Outside the repository, stage the executable as `gpu-indirect.exe` with
`d3d12.dll`, `d3d12core.dll`, and `dxgi.dll` beside it. The DLLs come from
GE-Proton11-15's `files/lib/wine/{vkd3d-proton,dxvk}/x86_64-windows/`
directories. Run from the stage directory and use a dedicated Wine prefix:

```sh
resource-queue run --resource gpu --holder riptide-eidispatch --max-hold 90 \
  --purpose 'indexed indirect draw readback' -- xvfb-run -a env \
  WINEPREFIX="$WORKDIR/wineprefix" WINEDEBUG=-all \
  VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
  WINEDLLOVERRIDES='d3d12,d3d12core,dxgi=n;mscoree,mshtml=' \
  DXVK_CONFIG='dxgi.hideNvidiaGpu = False' VKD3D_DEBUG=none DXVK_LOG_LEVEL=none \
  wine ./gpu-indirect.exe --ignored --nocapture --exact gpu_execute_indirect_indexed_draw_and_count
```

## Host and device result

Driver data is from
`nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader`.
The excerpts omit Mesa and Xvfb diagnostics. Full transcripts are outside
the repository in `/arboretum/riptide-eidispatch-logs/`.

```text
resource-queue: ticket gpu-a7202c99: granted, running
Linux 7.3.6-3-cachyos x86_64
cachyos-x8664
wine-11.23
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE
adapter: NVIDIA GeForce RTX 5070 Ti (10de:2c05)
PSO shader bytes: VS 2892, PS 3112; pack bytes: 6210
DRAW_INDEXED arguments: stride 20, offset 0, [IndexCountPerInstance, InstanceCount, StartIndexLocation, BaseVertexLocation, StartInstanceLocation] = [3, 1, 0, 0, 0]; count: UINT32 at offset 0
count subresource 0: 0x008 -> 0x200
ExecuteIndirect(max=1): UAV count write 1
target subresource 0: 0x004 -> 0x800
count subresource 0: 0x200 -> 0x008
count subresource 0: 0x008 -> 0x200
target subresource 0: 0x800 -> 0x004
ExecuteIndirect(max=1): UAV count write 0
target subresource 0: 0x004 -> 0x800
fence 1 passed; copied 16384 bytes per image (64x64, pitch 256)
count=1: differing_pixels=0, expected BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42
count=0: differing_pixels=0, expected BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, readback BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c
test gpu_execute_indirect_indexed_draw_and_count ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.75s
```

## Negative control and device skip

With a null count-buffer pointer passed to both `ExecuteIndirect` calls, the
positive image still matched. The zero-count image contained 384 unexpected
triangle pixels. The test failed with exit 101:

```text
count=1: differing_pixels=0, expected BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42
count=0: differing_pixels=384, expected BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42
test gpu_execute_indirect_indexed_draw_and_count ... FAILED
```

With `VK_DRIVER_FILES` set to a nonexistent ICD, the test returned before
it recorded any commands:

```text
skip gpu_execute_indirect_indexed_draw_and_count: D3D12CreateDevice failed: HRESULT 0x80004005
test gpu_execute_indirect_indexed_draw_and_count ... ok
```
