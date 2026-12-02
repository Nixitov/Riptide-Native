# Offline device-removal diagnostics for Present

Refs #136 and #135. Base: `41a86ec`.

`Swapchain::present` returns `PresentError::DeviceRemoved` when DXGI reports
`DXGI_ERROR_DEVICE_REMOVED` or `DXGI_ERROR_DEVICE_RESET`. The error contains the
original HRESULT and the result of one `ID3D12Device::GetDeviceRemovedReason`
call. A reason of `S_OK` is kept as returned. Other failures keep their
original HRESULT in `PresentError::Other` and do not query the device.
Callers can read the codes through `present_hr()` and `reason_hr()`.

`Swapchain::new` already takes a device and requires it to stay live until the
swapchain drops. The swapchain keeps that pointer without taking a new COM
reference. The constructor signature and successful `Present` results did not
change.

## Verification

Rust 1.98.1 on Linux with Wine 11.23. The new tests use fake COM objects.
No title was run. The real GPU test stayed ignored.

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-render --target x86_64-pc-windows-gnu
```

- RED: With the `swapchain::tests::` filter, the removal and reset tests first
  found zero queries instead of one. With the typed error in place but no
  query, both found `Other` instead of `DeviceRemoved`. The control test passed.
- GREEN: The full Wine command passed 51 tests with one ignored. Both failure
  tests check the two HRESULTs and one device query. The control test checks
  that success and occlusion retain their status, `E_FAIL` retains its code,
  and none of these cases query the device. The next accepted present has the
  next pacing token after each type of failure.
- A C compile-time check against MinGW `d3d12.h` confirmed that
  `ID3D12DeviceVtbl::GetDeviceRemovedReason` is slot 37, starting at zero.
- `cargo test -p riptide-render` passed 48 native tests.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
  and `cargo clippy -p riptide-render --all-targets -- -D warnings` passed.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.
- Regenerated the evidence index with `tools/evidence-index.ps1`. A second run
  with `-Check` passed.
