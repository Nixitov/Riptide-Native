# GPU fence handoff across two queues (#393)

Base: `329ae10`. The Windows-only, ignored
[`gpu_two_queue_fence_handoff`](../../../crates/riptide-render/tests/gpu_fence_handoff.rs)
uses two direct command queues from the same D3D12 device. It uses the existing
[`half2-minmax.dxbc` fixture](../../../crates/riptide-verify/tests/fixtures/f16/README.md)
(SHA-256 `986d3d95f516dd2b56c08703281bcdf3b6520e94cfe540980a34273b9d91e527`).
The CPU calculates the expected lane minima and maxima from the binary16
inputs `(1, 3)` and `(4, 2)`, then compares all eight output bytes.

In both variants, the producer first copies the seed to the output buffer
and signals fence value 1. The test waits for this initialization and submits
the consumer copy before it submits the producer dispatch.

- **No wait:** The test requires the consumer to finish and reads all eight
  seed bytes before it submits the producer dispatch. The dispatch cannot
  race the copy, so the control proves that the copy can complete without the
  producer's new bytes when there is no queue dependency.
- **Queue wait:** The consumer calls `ID3D12CommandQueue::Wait` for producer
  fence value 2 before it submits the copy. Its completion fence stays at 0
  during the one-second check with the dispatch withheld. The producer then
  dispatches the shader and signals value 2. The consumer finishes and the
  readback matches the CPU result.

The GPU-side queue wait enforces the producer-to-consumer order.
`ID3D12Fence::SetEventOnCompletion` lets the CPU observe initialization and
completion; the CPU never waits for producer fence value 2 before it
submits the consumer copy.

## Real GPU run

Use `TMPDIR=/arboretum`, `CARGO_TARGET_DIR=/arboretum/riptide-gfence-target`,
and `CARGO_NET_OFFLINE=true`. Stage the executable as `gpu-fence-handoff.exe`
beside the GE-Proton11-15 D3D12 and DXGI DLLs. Use a separate Wine prefix
under `/arboretum` and select the NVIDIA Vulkan ICD.

```sh
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_fence_handoff --no-run
resource-queue run --resource gpu --holder gfence-green-final --max-hold 60 \
    --purpose '#393 real GPU two-queue fence handoff' -- \
    xvfb-run -a env WINEPREFIX="$WINEPREFIX" WINEDEBUG=-all \
        VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
        WINEDLLOVERRIDES='d3d12,d3d12core,dxgi=n;mscoree,mshtml=' \
        DXVK_CONFIG='dxgi.hideNvidiaGpu = False' VKD3D_DEBUG=info DXVK_LOG_LEVEL=info \
        wine "$WORKDIR/bin/gpu-fence-handoff.exe" --ignored --nocapture --exact gpu_two_queue_fence_handoff
```

Selected raw lines from the local run:

```text
resource-queue: ticket gpu-6670c9ab: granted, running
Linux 7.3.6-3-cachyos x86_64
wine-11.23
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE
info:  Found device: NVIDIA GeForce RTX 5070 Ti (NVIDIA 620.73.4)
329909.642:0020:00ec:info:vkd3d-proton:vkd3d_instance_init: vkd3d-proton - build: 71cae091b06571e+ (v3.1-97-g71cae091b-GE-Proton(dirty)+).
adapter: NVIDIA GeForce RTX 5070 Ti (10de:2c05)
CPU expected bytes: [00, 3c, 00, 40, 00, 44, 00, 42]
no-wait control: producer fence 1, consumer fence 1 before producer dispatch submission (consumer finished: true)
no-wait control: producer fence 2, consumer fence 1, readback [a5, a5, a5, a5, a5, a5, a5, a5]
queue wait: producer fence 1, consumer fence 0 before producer dispatch submission (consumer finished: false)
queue wait: producer fence 2, consumer fence 1, readback [00, 3c, 00, 40, 00, 44, 00, 42]
test gpu_two_queue_fence_handoff ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.87s
```

With `Wait` omitted from the queue-wait variant, the executable returned 101:

```text
queue wait: producer fence 1, consumer fence 1 before producer dispatch submission (consumer finished: true)
queue wait: producer fence 2, consumer fence 1, readback [a5, a5, a5, a5, a5, a5, a5, a5]
assertion `left == right` failed: consumer must see the producer's bytes
  left: [165, 165, 165, 165, 165, 165, 165, 165]
 right: [0, 60, 0, 64, 0, 68, 0, 66]
```

With the Vulkan ICD unavailable, the test skipped:

```text
skip gpu_two_queue_fence_handoff: D3D12CreateDevice failed: HRESULT 0x80004005
test gpu_two_queue_fence_handoff ... ok
```

Full local logs: `/arboretum/riptide-gfence-logs/green-gpu.log`,
`/arboretum/riptide-gfence-logs/red-gpu.log`, and
`/arboretum/riptide-gfence-logs/no-device.log`.

This was a local test on a physical GPU through Wine, vkd3d-proton, and DXVK,
not the gated run. It shows ordering between two D3D12 queues on this stack.
It does not establish that they map to separate hardware engines or that the
test passes under native Windows D3D12.
