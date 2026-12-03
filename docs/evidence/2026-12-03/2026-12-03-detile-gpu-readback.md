# Detiled texture upload and GPU readback

Refs #312. Base: `57cffed`.

The test generates a 65 x 32 RGBA8 texture in the 256 B S layout. It writes
the expected pixels in row order directly from the generator, without the
detiler or its address functions. The CPU detiler writes into rows 512 bytes
apart, as required by the D3D12 placed footprint. Each row has 260 bytes of
pixels. The shared copy path uploads to texture A, copies A to B, and copies
B to the readback buffer. It waits for fence value 1 before it maps readback.
The comparison excludes row padding.

## GPU run

Linux x86-64, Rust 1.98.1, Wine 11.23, GE-Proton 11-15 vkd3d-proton and DXVK.
The NVIDIA Vulkan ICD selects the RTX 5070 Ti. The launch holds the GPU
through `resource-queue`. This test does not use the Windows debug layer,
run a title, or verify the full N4 milestone.

Build the Windows GNU test. Stage the binary and the same DLLs as in
[the original readback run](../2026-12-02/2026-12-02-gpu-readback.md#commands).

```sh
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_barrier_readback --no-run
resource-queue run --resource gpu --holder detile-gpu-readback \
    --max-hold 60 --purpose 'Run the D3D12 readback test on the RTX 5070 Ti' -- \
    bash -c 'nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader &&
        exec xvfb-run -a env WINEPREFIX="$1/wineprefix" WINEDEBUG=-all \
            VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
            WINEDLLOVERRIDES="d3d12,d3d12core,dxgi=n;mscoree,mshtml=" \
            DXVK_CONFIG="dxgi.hideNvidiaGpu = False" VKD3D_DEBUG=none DXVK_LOG_LEVEL=none \
            wine "$1/bin/gpu_barrier_readback.exe" --ignored --nocapture \
            --exact gpu::gpu_detiled_texture_upload_and_readback' bash "$WORKDIR"
```

Output from the forced run, with Xvfb and EGL diagnostics omitted:

```text
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE

running 1 test
texture A (resource 1) subresource 0: 0x400 -> 0x800, flags None
texture B (resource 2) subresource 0: 0x400 -> 0x800, flags None
65x32 RGBA8; expected pitch 260, GPU pitch 512, fence 1 passed
expected BLAKE3: 8761fdbf4ac8795030a485b1546d768f48150bf87a185d9556e16e9dba0d375e
readback BLAKE3: 8761fdbf4ac8795030a485b1546d768f48150bf87a185d9556e16e9dba0d375e
exact: true
test gpu::gpu_detiled_texture_upload_and_readback ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.90s
```

The negative control passed a 260-byte pitch to the detiler but used the same
512-byte D3D12 footprint. The fence reached 1, but the comparison reported
`exact: false` and 2,015 different pixels. Restoring the 512-byte detile
pitch made the hashes equal. The GPU lock was released after each run.
The original linear upload test also passed on the same GPU.

## Local checks

- `cargo test -p riptide-render`: 78 passed, 0 ignored on Linux. The GPU tests
  are Windows-only.
- Windows GNU `gpu_barrier_readback.exe` under Wine without `--ignored`:
  1 passed, 2 ignored.
- `cargo clippy -p riptide-render --all-targets -- -D warnings`: passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`: passed.
- `cargo fmt --all -- --check`: exit 0, no output.
- `cargo build --locked`: passed.

The full GPU log is in `/arboretum/riptide-detilegpu-logs/green-final-gpu.log`.
