# Compute dispatch and UAV readback

Refs #349. Base: `a5af688`.

`gpu::gpu_compute_dispatch_and_uav_readback` in
[`gpu_barrier_readback.rs`](../../../crates/riptide-render/tests/gpu_barrier_readback.rs)
creates a compute PSO from one pack entry. It reuses the synthetic
[`half2-minmax.dxbc` fixture](../../../crates/riptide-verify/tests/fixtures/f16/README.md)
(SHA-256 `986d3d95f516dd2b56c08703281bcdf3b6520e94cfe540980a34273b9d91e527`).
No shader was generated for this test.

The root signature binds a raw SRV at `t0` and a raw UAV at `u0`, both in
space 0. The test uploads two packed binary16 pairs, `(1, 3)` and `(4, 2)`,
and seeds the UAV with eight `0xa5` bytes. It dispatches one group of one
thread. The tracker transitions the UAV from copy destination to unordered
access, then to copy source. The test copies the UAV to readback and waits
for fence value 1 before mapping it. The CPU computes the expected lane
minima and maxima from the input values. The test checks every byte and
compares both BLAKE3 hashes.

## Real GPU run

Linux x86-64, Wine 11.23, Xvfb, and GE-Proton11-15's vkd3d-proton and DXVK.
The NVIDIA Vulkan ICD selects the RTX 5070 Ti. This is a local synthetic
test, not the gated run. It does not use the loader adapter or title data.

Build from the repository root. Set `TMPDIR` and `CARGO_TARGET_DIR` to
directories under `/arboretum`. Use the same DLLs as
[the PSO creation test](../2026-12-02/2026-12-02-gpu-pso.md#host-and-commands)
and stage the test binary beside them as `compute-dispatch.exe`.

```sh
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_barrier_readback --no-run
resource-queue run --resource gpu --holder cdisp-green --max-hold 45 \
    --purpose 'compute dispatch and UAV readback verification' -- \
    bash -ec 'nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader
        cd "$1/bin"
        exec xvfb-run -a env WINEPREFIX="$1/wineprefix" WINEDEBUG=-all \
            VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
            WINEDLLOVERRIDES="d3d12,d3d12core,dxgi=n;mscoree,mshtml=" \
            DXVK_CONFIG="dxgi.hideNvidiaGpu = False" VKD3D_DEBUG=info DXVK_LOG_LEVEL=info \
            wine ./compute-dispatch.exe --ignored --nocapture \
            --exact gpu::gpu_compute_dispatch_and_uav_readback' bash "$WORKDIR"
```

Actual output, with unrelated diagnostics omitted:

```text
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE

running 1 test
info:  Found device: NVIDIA GeForce RTX 5070 Ti (NVIDIA 620.73.4)
UAV (resource 1) subresource 0: 0x400 -> 0x008, flags None
Dispatch(1, 1, 1), threads per group [1, 1, 1], root SRV t0 and UAV u0
UAV (resource 1) subresource 0: 0x008 -> 0x800, flags None
fence 1 passed
expected BLAKE3: 595c02bb4f6ca6a39e808599c070cb1cb888d9a435a39cd1212747e42c695b0c
readback BLAKE3: 595c02bb4f6ca6a39e808599c070cb1cb888d9a435a39cd1212747e42c695b0c
test gpu::gpu_compute_dispatch_and_uav_readback ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.81s
```

Without `Dispatch`, the fence still reached 1, but the test exited 101:

```text
expected BLAKE3: 595c02bb4f6ca6a39e808599c070cb1cb888d9a435a39cd1212747e42c695b0c
readback BLAKE3: 3aa5d0b5834e2f03ca97e952e8cc5066e0c5d4046527f214459cbaa6211f4cf2
UAV still contains seed bytes: [a5, a5, a5, a5, a5, a5, a5, a5]
```

Full local logs: `/arboretum/riptide-cdisp-logs/green-gpu.log` and
`/arboretum/riptide-cdisp-logs/red-gpu.log`. Both existing GPU texture
readback tests also passed with the shared helpers
(`/arboretum/riptide-cdisp-logs/copy-regression.log`). The launcher released
the GPU lock after each run.

## Offline checks

- `cargo test -p riptide-render`: 78 passed on Linux. The GPU test is Windows-only.
- `cargo clippy -p riptide-render --all-targets -- -D warnings`: exit 0.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`: exit 0.
- `cargo fmt --all -- --check`: exit 0, no output.
- `cargo build --locked`: exit 0.
- `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check`: exit 0.
