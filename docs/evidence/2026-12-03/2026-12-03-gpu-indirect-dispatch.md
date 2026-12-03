# Standalone D3D12 ExecuteIndirect indexed draw (2026-12-03, #422)

The ignored Windows test builds a graphics PSO from the pinned triangle
shaders and creates a command signature with one `DRAW_INDEXED` instruction.
It records four calls in one direct command list. All calls use zero offsets
and `MaxCommandCount=1`. A GPU UAV clear writes the count before each call.
The first three calls pass the count buffer in `INDIRECT_ARGUMENT` state:

- Count `1`, three indices: the image must show the triangle.
- Count `0`, the same argument buffer: the image must show only the clear color.
- Count `1`, a second 20-byte argument buffer with `IndexCountPerInstance=0`:
  the image must show only the clear color.

The fourth call writes `0` but passes a null `pCountBuffer` with the original
argument buffer. The image must show the triangle because D3D12 uses the
maximum instead of reading the count buffer.

The CPU oracle uses the fixture geometry and colors and compares all 4,096
pixels per image. After each call, the list copies the image and the count
into separate readback slots. The test waits for the fence, maps the readback
buffers, and checks the counts `1, 0, 1, 0` in addition to the images.
Both graphics tests use the fixture, pixel oracle, and D3D12 helpers in
`crates/riptide-render/tests/common/`.

The shared upload helper passes the native `D3D12_RESOURCE_STATE_GENERIC_READ`
mask (`0xAC3`) to `CreateCommittedResource`. Microsoft's
[`include/directx/d3d12.h:3249`][state] includes `INDIRECT_ARGUMENT` (`0x200`)
and `COPY_SOURCE` (`0x800`); `0xC3` omits both. The Windows Rust binding
(`windows-0.62.2/src/Windows/Win32/Graphics/Direct3D12/mod.rs:6019`)
also defines the mask as `2755` (`0xAC3`).

[state]: https://github.com/microsoft/DirectX-Headers/blob/v1.616.0/include/directx/d3d12.h#L3249

This test calls D3D12 directly through the test adapter. It does not test the
loader's recorded translation and is not the project's gated run. The test
ran on a real GPU with Wine and the vkd3d-proton and DXVK DLLs from
GE-Proton11-15. There was no native Windows debug-layer run.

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
  wine ./gpu-indirect.exe --ignored --test-threads=1 --nocapture --exact gpu_execute_indirect_indexed_draw_and_count
```

Run ignored GPU tests with `--test-threads=1`. Run separate GPU test binaries
in sequence under the GPU lock.

## Host and device result

Driver data is from
`nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader`.
The excerpts omit Mesa and Xvfb diagnostics. Full transcripts are outside
the repository in `/arboretum/riptide-eidispatch-logs/` (`review-gpu.log`
and `review-argument-red.log`).

```text
resource-queue: ticket gpu-15c2b10d: granted, running
Linux 7.3.6-3-cachyos x86_64
cachyos-x8664
wine-11.23
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE
adapter: NVIDIA GeForce RTX 5070 Ti (10de:2c05)
PSO shader bytes: VS 2892, PS 3112; pack bytes: 6210
DRAW_INDEXED arguments: stride 20, offset 0, [IndexCountPerInstance, InstanceCount, StartIndexLocation, BaseVertexLocation, StartInstanceLocation] = [3, 1, 0, 0, 0] or [0, 1, 0, 0, 0]; count: UINT32 at offset 0
fence 1 passed; copied 16384 bytes per image (64x64, pitch 256)
count=1: differing_pixels=0, expected BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, count readback=1
count=0: differing_pixels=0, expected BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, readback BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, count readback=0
count=1, zero indices: differing_pixels=0, expected BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, readback BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, count readback=1
count=0, null pCountBuffer: differing_pixels=0, expected BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42, count readback=0
ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.90s
```

The shared-helper regression run also passed `gpu_indexed_triangle_draw_and_readback`
on the same device. It reported zero differing pixels.

## Negative control and device skip

Before the third case used the second argument buffer, a run used the
three-index arguments for that case. The first two images still matched.
The third image contained 384 unexpected triangle pixels. The test failed
with exit 101:

```text
count=1, zero indices: differing_pixels=384, expected BLAKE3=d0bdaffd6e62c69f6f3538da9d71bfac7501fea4e32047ad605240084554572c, readback BLAKE3=d4cf328c7927ae5cdde6491e6fe31cc2e8393f1c48ddf74f6fcd01ac03a4ef42
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.91s
```

In the original two-case test, replacing both count pointers with null
pointers also produced 384 unexpected triangle pixels in the zero-count
case (exit 101). The fourth case now checks that behavior in-tree without
changing the first two calls.

In the original device-skip check, `VK_DRIVER_FILES` pointed to a nonexistent
ICD. The test returned before it recorded any commands:

```text
skip gpu_execute_indirect_indexed_draw_and_count: D3D12CreateDevice failed: HRESULT 0x80004005
test gpu_execute_indirect_indexed_draw_and_count ... ok
```
