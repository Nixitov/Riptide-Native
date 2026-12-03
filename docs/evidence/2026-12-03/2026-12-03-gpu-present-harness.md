command: bash /arboretum/riptide-gpres-logs/run-present.sh gpu-present-final
date: 2026-12-03
host: Linux 7.3.6-3-cachyos x86_64; NVIDIA GeForce RTX 5070 Ti (10de:2c05), driver 620.73.04; Wine 11.23, Xvfb
result: Local GPU validation passed; 10 accepted presents and exact full-buffer RGBA readback after Present.

# Real D3D12 swapchain clear, present, and readback (#363)

Build the ignored Windows test from the repository. Set `TMPDIR=/arboretum`
and `CARGO_TARGET_DIR=/arboretum/riptide-gpres-target`.

```sh
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_present --lib --no-run
```

The local runner stages the test executable beside the D3D12 and DXGI DLLs
from GE-Proton11-15, selects the NVIDIA Vulkan ICD, and runs this command under
the GPU resource lock:

```sh
xvfb-run -a wine bin/gpu_present.exe --ignored --nocapture gpu_clear_present_and_read_back
```

The 256x256 top-level window stayed hidden. `CreateSwapChainForHwnd` created
two 3840x2160 RGBA8 back buffers. Each clear completed on the direct queue
before `Present(1, 0)`. The test copied the first accepted frame after `Present`
returned and checked all 8,294,400 pixels. The intervals are times between
accepted host submissions, not scanout times. The first interval also includes
the readback and CPU comparison.

The full transcript is `/arboretum/riptide-gpres-logs/gpu-present-final.log`.
This filter selects the adapter, swapchain, and test result lines below:

```sh
grep -E 'DXVK: v|Found device:|vkd3d-proton - build:|Creating swapchain|^hidden HWND|^present[ _s0-9]|^post-Present|^presents=|^test ' /arboretum/riptide-gpres-logs/gpu-present-final.log
```

```text
info:  DXVK: v3.2-GE-Proton(dirty)
info:  Found device: NVIDIA GeForce RTX 5070 Ti (NVIDIA 620.73.4)
325958.580:0020:00ec:info:vkd3d-proton:vkd3d_instance_init: vkd3d-proton - build: 71cae091b06571e+ (v3.1-97-g71cae091b-GE-Proton(dirty)+).
325959.018:0020:00ec:info:vkd3d-proton:dxgi_vk_swap_chain_init: Creating swapchain (3840 x 2160), BufferCount = 2.
hidden HWND swapchain: 3840x2160, DXGI_FORMAT 28, buffers=2
present 1: buffer=0 status=0x00000000, queue fence passed
post-Present readback: present 1, buffer=0, status=0x00000000, exact RGBA=[255, 0, 0, 255]
present 2: buffer=1 status=0x00000000, queue fence passed
present 3: buffer=0 status=0x00000000, queue fence passed
present 4: buffer=1 status=0x00000000, queue fence passed
present 5: buffer=0 status=0x00000000, queue fence passed
present 6: buffer=1 status=0x00000000, queue fence passed
present 7: buffer=0 status=0x00000000, queue fence passed
present 8: buffer=1 status=0x00000000, queue fence passed
present 9: buffer=0 status=0x00000000, queue fence passed
present 10: buffer=1 status=0x00000000, queue fence passed
presents=10 accepted=10 occluded=0 back-buffer indices=[0, 1, 0, 1, 0, 1, 0, 1, 0, 1]
present_stats intervals=9 min_ns=1064800 p10_ns=1064800 p50_ns=1161600 p90_ns=93317900 max_ns=93317900 mean_ns=15247777 histogram=[7,0,0,0,1,1]
test gpu_clear_present_and_read_back ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.07s
```

The initial zero-sized hidden window also created the swapchain, but it
returned `DXGI_STATUS_OCCLUDED` on all 10 calls and recorded no pacing samples.
This filter selects the readback and summary from that run:

```sh
grep -E '^post-Present|^presents=|^present_stats' /arboretum/riptide-gpres-logs/post-present.log
```

```text
post-Present readback: present 10, buffer=0, status=0x087a0001, exact RGBA=[255, 0, 0, 255]
presents=10 accepted=0 occluded=10 back-buffer indices=[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
present_stats intervals=0: no present timestamps
```

No physical device removal occurred. The existing swapchain unit tests use
injected HRESULTs and check that `GetDeviceRemovedReason` runs once on removal
or reset and not on other results, and that failed presents do not add samples.

```sh
xvfb-run -a wine bin/riptide_render.exe --skip gpu_swapchain swapchain::tests
```

```text
test swapchain::tests::failed_present_does_not_record_pacing_or_stats_sample ... ok
test swapchain::tests::occluded_swapchain_present_is_not_a_stats_interval_sample ... ok
test swapchain::tests::removed_present_queries_device_once ... ok
test swapchain::tests::present_result_table_pins_error_variants_and_reason_queries ... ok
test swapchain::tests::reset_present_queries_device_once ... ok
test swapchain::tests::success_occlusion_and_other_failure_do_not_query_device ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 13 filtered out; finished in 0.00s
```

This was a local Wine/vkd3d-proton run, not the project's gated run. Native
Windows DXGI does not guarantee that flip-discard preserves back-buffer
contents after `Present`. A matching post-Present readback under vkd3d-proton
does not establish that guarantee or prove display scanout.
