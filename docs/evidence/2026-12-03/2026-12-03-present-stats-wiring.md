# Swapchain present statistics

Refs #367 and #126. The fake COM test starts each case with one timestamp
of 10 ns and passes 123 ns as the time when the host accepted the present.
No window or GPU is needed.

| DXGI result | New timestamps | New intervals | Device reason queries |
| --- | ---: | ---: | ---: |
| `S_OK` | 1 (123 ns) | 1 (113 ns) | 0 |
| `S_OK` with `DXGI_PRESENT_TEST` | 0 | 0 | 0 |
| `DXGI_STATUS_OCCLUDED` | 0 | 0 | 0 |
| `DXGI_ERROR_DEVICE_REMOVED` | 0 | 0 | 1 |
| `DXGI_ERROR_DEVICE_RESET` | 0 | 0 | 1 |
| `E_FAIL` | 0 | 0 | 0 |
| `E_OUTOFMEMORY` | 0 | 0 | 0 |

An occluded present does not submit a frame. The first accepted timestamp in
an empty recorder sets the starting point and does not make an interval.

Before recording was wired in, the `S_OK` case failed because the timestamp
list stayed at `[10]` instead of `[10, 123]`.

```sh
TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-pstat-target CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -q -p riptide-render --target x86_64-pc-windows-gnu --lib swapchain::tests:: -- --skip gpu_swapchain_present_resize_and_release
```
