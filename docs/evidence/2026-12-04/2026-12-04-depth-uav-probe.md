command: cargo test --locked -p riptide-render --test gpu_depth_uav_probe -- --ignored --nocapture
date: 2026-12-04
host: Windows 11 Pro 10.0.26200 x64; NVIDIA GeForce RTX 5080 (10DE:2C02); driver 32.0.15.9649
result: Case C rejected with 0x887A0001 and the device did not survive (0x887A0005); the colour view control and the depth resource without a view survived; a mismatched view format and the depth resource's missing UAV access are each sufficient.
title: Fresh-device bisect of the run-224 depth-UAV rejection (#448, claim #732)

# Fresh-device bisect: the run-224 depth UAV is rejected with 0x887A0001, and two invalid fields are named

**2026-12-04, claim #732, issue #448.** The D3D12 debug layer is unavailable on
this machine, so this is the issue's fresh-device bisect. The new device-gated
test `crates/riptide-render/tests/gpu_depth_uav_probe.rs` replays the recorded
run-224 view on a real NVIDIA RTX 5080. Case C is rejected with `0x887A0001`
(`DXGI_ERROR_INVALID_CALL`); the next valid creation returns `0x887A0005`
(`DXGI_ERROR_DEVICE_REMOVED`). The view shape (`ViewDimension=5`, array 6) is
accepted on a colour resource, so it is not the invalid field. The invalid
combination is the depth resource that cannot carry `ALLOW_UNORDERED_ACCESS`
plus the mismatched view `Format=0x38`, which is outside the resource's
`D32_FLOAT` (0x28) typeless family.

## Recorded run-224 shape

From [the run-224 evidence](../2026-12-03/2026-12-03-native-uav-descriptor-and-depth-wall.md)
and `docs/STATUS.md:197`:

| field | recorded value |
|---|---|
| console resource format | 53 (depth typeless) |
| host resource format | `D32_FLOAT` (0x28), `host_res_fmt=0x28` |
| host resource flags | 0x2 (`ALLOW_DEPTH_STENCIL`) |
| resource shape | 768 x 768 x 6 array, 1 mip, `TEXTURE2D` |
| UAV words | `[0x38, 5, 0, 0, 6, 0]` |
| UAV view format | 0x38 (`R16_UNORM`) |
| UAV view dimension | 5 (`D3D12_UAV_DIMENSION_TEXTURE2DARRAY`) |
| UAV array size | 6 |
| host result | `GetDeviceRemovedReason` `0x887A0001`; host slot stays zero |

The recorded console descriptor is a colour view format on a depth resource
that the host hosted as `D32_FLOAT` with `ALLOW_DEPTH_STENCIL` only.

## Environment and device identity

| item | value |
|---|---|
| OS | Windows 11 Pro 10.0.26200, 64-bit |
| GPU | NVIDIA GeForce RTX 5080, `10DE:2C02`, LUID `00000000:0001266C` |
| driver | 32.0.15.9649 |
| Rust | rustc 1.98.1 (48a229cea 2026-09-01), cargo 1.98.1 |
| base commit | `6bab40ce2ee87fa9cb529e597fc609f8fed8a036` (`upstream/master` at start) |
| probe checkout | `research/448-depth-uav-bisect`, the single commit carrying this evidence |
| debug layer | unavailable on this machine; this is the bisect alternative |

Every case gets a fresh `ID3D12Device` from the default adapter. A software
adapter would be skipped; the probe ran on the hardware adapter above.

## Method

For each case with a view the test creates a committed synthetic texture with
the recorded 768 x 768 x 6 shape, creates a one-slot CBV/SRV/UAV descriptor
heap, and calls `ID3D12Device::CreateUnorderedAccessView`. B stops after
resource creation. D and E stop when resource creation fails, before the heap
and the view. `CreateUnorderedAccessView` returns `void`, so the probe records
the `GetDeviceRemovedReason` HRESULT immediately after the call and then
creates a valid 256-byte upload buffer as the device-survived check. A removed
device fails that check with `DXGI_ERROR_DEVICE_REMOVED`.

Cases A and B are the controls. Case C is the exact run-224 shape. Cases D to G
run only because C was rejected, and each isolates one field on a fresh device.

## Native D3D12 table

Command:

```pwsh
cargo test --locked -p riptide-render --test gpu_depth_uav_probe -- --ignored --nocapture
```

Output on 2026-12-04:

```text
running 1 test
A colour UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
B depth no view: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
C depth + recorded UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
D depth + flag + recorded UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
E depth + flag + R32_FLOAT UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
F colour + R32_FLOAT UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)
G depth + R32_FLOAT UAV: adapter NVIDIA GeForce RTX 5080 (10DE:2C02, luid 00000000:0001266C)

| case | resource HRESULT | UAV view | device reason after UAV | survival HRESULT | survived |
|---|---|---|---|---|---|
| A colour UAV | 0x00000000 (S_OK) | format 0x38, dimension 5 (TEXTURE2DARRAY), array 6 | 0x00000000 (S_OK) | 0x00000000 (S_OK) | yes |
| B depth no view | 0x00000000 (S_OK) | none | 0x00000000 (S_OK) | 0x00000000 (S_OK) | yes |
| C depth + recorded UAV | 0x00000000 (S_OK) | format 0x38, dimension 5 (TEXTURE2DARRAY), array 6 | 0x887A0001 | 0x887A0005 | no |
| D depth + flag + recorded UAV | 0x80070057 | not attempted | not queried | not attempted | n/a |
| E depth + flag + R32_FLOAT UAV | 0x80070057 | not attempted | not queried | not attempted | n/a |
| F colour + R32_FLOAT UAV | 0x00000000 (S_OK) | format 0x29, dimension 5 (TEXTURE2DARRAY), array 6 | 0x887A0001 | 0x887A0005 | no |
| G depth + R32_FLOAT UAV | 0x00000000 (S_OK) | format 0x29, dimension 5 (TEXTURE2DARRAY), array 6 | 0x887A0001 | 0x887A0005 | no |
case C: rejected; the device did not survive the recorded UAV view
test gpu_depth_uav_probe ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.96s
```

`0x80070057` is `E_INVALIDARG`, `0x887A0001` is `DXGI_ERROR_INVALID_CALL`, and
`0x887A0005` is `DXGI_ERROR_DEVICE_REMOVED`. For D and E the resource creation
failed, so the UAV call and the survival check were never reached; `n/a` marks
that in the last column.

## What each row isolates

- **A, colour control:** the exact recorded view (`Format=0x38`,
  `ViewDimension=5`, array 6) on a colour `R16_UNORM` resource with
  `ALLOW_UNORDERED_ACCESS` is accepted. The format 0x38 as a UAV view format,
  dimension 5, and array 6 are valid, and the resource shape matches.
- **B, depth control:** the recorded `D32_FLOAT` depth resource is created
  successfully without the UAV view. The resource alone is valid.
- **C, recorded case:** the depth resource plus the recorded view is rejected.
  The view call leaves the device removed with `0x887A0001`, and the next valid
  creation returns `0x887A0005`. The run-224 rejection reproduces on a fresh
  device.
- **D and E, flag isolation:** creating the depth resource with
  `ALLOW_DEPTH_STENCIL | ALLOW_UNORDERED_ACCESS` fails with `E_INVALIDARG` for
  both view formats. D3D12 does not let this depth resource carry
  `ALLOW_UNORDERED_ACCESS` at all, so the recorded resource cannot legally be a
  UAV target.
- **F, format isolation:** a mismatched view format (`0x29`, `R32_FLOAT`) on a
  legal colour `R16_UNORM` UAV resource also removes the device with the same
  `0x887A0001`. A UAV view format outside the resource's format family is
  independently sufficient to remove the device.
- **G, depth plus compatible format:** the recorded depth resource with an
  `R32_FLOAT` view (`0x29`, the R32 family that contains `D32_FLOAT`) still
  removes the device with the same `0x887A0001`. The missing UAV flag, which
  this resource cannot add, is independently sufficient.

## Named invalid combination

The rejected descriptor has two invalid fields:

1. **Resource and view formats do not match.** The view asks for `Format=0x38`
   (`R16_UNORM`) on a resource created as `0x28` (`D32_FLOAT`). That is outside
   the resource's R32 typeless family. Row F proves a mismatched UAV view
   format alone removes the device with the same HRESULT.
2. **The depth resource has no UAV access, and cannot get it.** The resource is
   created with `ALLOW_DEPTH_STENCIL` only; adding `ALLOW_UNORDERED_ACCESS`
   fails resource creation with `E_INVALIDARG` (rows D and E). Row G proves a
   format-compatible view on that resource still removes the device with the
   same HRESULT.

`ViewDimension=5` and `ArraySize=6` are not invalid. Row A accepts both on a
colour resource with the same array shape.

## Proven versus inferred

Proven by this probe:

- The exact recorded C descriptor is rejected on a fresh RTX 5080 device with
  `0x887A0001`, and the device does not survive (`0x887A0005`).
- The same view shape is accepted on a colour UAV resource (A).
- The same depth resource is accepted without a view (B).
- Creating this `D32_FLOAT` resource with
  `ALLOW_DEPTH_STENCIL | ALLOW_UNORDERED_ACCESS` fails with `E_INVALIDARG`
  (D, E) on this runtime.
- A mismatched UAV view format alone (F) and the UAV request on the
  flag-restricted depth resource alone (G) each remove the device with the same
  `0x887A0001`.

Inferred, not proven by this probe:

- Which of the two invalid fields the driver checks first in C. F and G show
  that either one is sufficient on this driver, so the single host HRESULT does
  not order them.
- That the run-224 removal is the same event. The descriptor values and shape
  match and the fresh device reproduces the outcome, but the probe does not
  replay the title's preceding device state.
- The debug-layer text. The layer is unavailable on this machine, so no
  `D3D12-INFOQUEUE` message was obtained. The HRESULTs are the evidence.

The probe uses synthetic resources only. No title, game data, capture, or
production code was used or changed.

## Offline gates

```text
cargo fmt --all -- --check
FMT_EXIT=0 (no output)

cargo clippy -p riptide-render --all-targets -- -D warnings
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.21s
CLIPPY_EXIT=0

cargo test --locked -p riptide-render
127 passed; 0 failed; 17 ignored across the lib, bin and test binaries
TEST_EXIT=0

pwsh -NoProfile -File tools/evidence-check.ps1 -Changed 6bab40c -Strict
checked 1 evidence files in strict mode (changed since 6bab40c); 0 missing
EVIDENCE_CHECK_EXIT=0

pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
INDEX_EXIT=0
```

`pwsh` is not on PATH on this machine, so the evidence gates ran through
`C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe`.

The new probe is one of the 17 ignored tests in the offline run and is executed
separately by the device command above.

## Files

- `crates/riptide-render/tests/gpu_depth_uav_probe.rs` (new, device-gated with
  `#[ignore = "requires a real D3D12 GPU"]`)
- `docs/evidence/2026-12-04/2026-12-04-depth-uav-probe.md` (this file)
- `docs/evidence/INDEX.md` (regenerated by `tools/evidence-index.ps1`)

Refs: #448, #732. Related: #526.
