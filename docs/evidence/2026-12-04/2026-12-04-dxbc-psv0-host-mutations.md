command: cargo test --locked -p riptide-render --test gpu_repack_pso -- --ignored --nocapture gpu_dxbc_mutation_probe
date: 2026-12-04
host: Windows 11 Pro 10.0.26200 x64; Rust 1.98.1 MSVC; native D3D12; NVIDIA GeForce RTX 5080, driver 596.49
result: Native Windows D3D12 accepts the valid controls, the too-small DXIL SizeInUint32, stale PSV0, and an oversized outer size; it returns E_FAIL for outer version 2.0, a too-large DXIL SizeInUint32, a truncated outer size, and stale DXIL part sizes. No case removed the device.
title: DXBC version/size/PSV0 mutations on native Windows D3D12 (#583, claim #730)

# DXBC version/size/PSV0 mutations on native Windows D3D12 (#583, claim #730)

This probe settles the host-behaviour gaps named in `docs/plans/N3-container-contract.md`
around the outer version, stale `SizeInUint32`, stale outer and part sizes, and native
Windows stale PSV0. The evidence is the native Windows D3D12 result from
`CreateComputePipelineState`, not an offline parser verdict.

Only synthetic fixtures are used. The input is the repository's DXC
`cs_6_0.dxbc` fixture and the synthetic control from
`riptide-dxil-writer`; no title, capture, or game data is read.

## Inputs and device

Fixture: `crates/riptide-dxbc/tests/fixtures/cs_6_0.dxbc`, 2060 bytes,
SHA-256 `5bb33db0954f376dc4bb1c9ada5a7f0123389df1e60185d61f5bb5a5543d83f0`.

```text
size=2060 version=(1, 0) program=0x50060 dxil=0x100 bitcode=1196..2060
part SFI0 header=60 data=68..76
part ISG1 header=76 data=84..92
part OSG1 header=92 data=100..108
part PSV0 header=108 data=116..200
part STAT header=200 data=208..1136
part HASH header=1136 data=1144..1164
part DXIL header=1164 data=1172..2060
```

The DXIL program header in this fixture records `SizeInUint32 = 222` words,
which is `(24 + 864) / 4` for the 864-byte bitcode.

Device reported by the probe:

```text
adapter: NVIDIA GeForce RTX 5080 (10de:2c02)
device 1: NVIDIA GeForce RTX 5080 (10de:2c02) luid=00000000:0001266c feature_level=0xc000 (12_0)
CreateRootSignature: HRESULT 0x00000000
```

The run used native Windows 11 Pro 10.0.26200 with Rust 1.98.1
(`x86_64-pc-windows-msvc`). The probe created the device at
`D3D_FEATURE_LEVEL_12_0`; `CheckFeatureSupport` reports 12_0 for that requested
level. This is the feature level used for the probe, not a claim about the
adapter's absolute maximum.

## Mutations

The explicit version and size mutations call `resign`, which writes
`Container::retail_checksum`, the DXC retail digest over the declared container
bytes. The stale and rebuilt PSV0 containers come from
`Container::replace_part`, which writes the same digest. A digest failure is
therefore not the reason for a rejection in this table. The valid controls are
the unchanged fixture and the existing rebuilt-PSV0 repack.

| # | Input | Mutation | Bytes |
| ---: | --- | --- | ---: |
| 1 | valid control | unmodified DXC `cs_6_0`, version (1, 0), outer size 2060, `SizeInUint32` 222 | 2060 |
| 2 | valid control | synthetic `cs_6_0` control bitcode with a freshly built V0 PSV0 | 1892 |
| 3 | outer version | header bytes 20..24 set to (2, 0) | 2060 |
| 4 | `SizeInUint32` too large | DXIL program word 1 set to 223 words, DXC wrote 222 | 2060 |
| 5 | `SizeInUint32` too small | DXIL program word 1 set to 221 words, DXC wrote 222 | 2060 |
| 6 | stale PSV0 | synthetic control bitcode with the fixture's original PSV0 | 1944 |
| 7 | outer size too large | outer size 2064, last part still ends at 2060, buffer padded with four zero bytes | 2064 |
| 8 | outer size too small | outer size 2056, truncating the last four bytes of the 2060-byte layout | 2056 |
| 9 | DXIL part size too large | DXIL part header size 892, actual payload 888 | 2060 |
| 10 | DXIL part size too small | DXIL part header size 884, actual payload 888 | 2060 |

## Results

`GetDeviceRemovedReason` was read after every `CreateComputePipelineState`.
`0x00000000` means the device survived. No case removed the device, so the
probe never continued on a removed device and the stop condition was not
triggered. If a case had removed the device, the probe would record that row,
create a fresh device, and run only the remaining cases on the fresh device; it
never reuses a removed device.

| # | Case | CreateComputePipelineState | GetDeviceRemovedReason | Device survived |
| ---: | --- | --- | --- | --- |
| 1 | valid control: unmodified DXC `cs_6_0` | `0x00000000` (`S_OK`) | `0x00000000` | yes |
| 2 | valid control: rebuilt PSV0 | `0x00000000` (`S_OK`) | `0x00000000` | yes |
| 3 | outer version 2.0 | `0x80004005` (`E_FAIL`) | `0x00000000` | yes |
| 4 | DXIL `SizeInUint32` too large | `0x80004005` (`E_FAIL`) | `0x00000000` | yes |
| 5 | DXIL `SizeInUint32` too small | `0x00000000` (`S_OK`) | `0x00000000` | yes |
| 6 | stale PSV0 | `0x00000000` (`S_OK`) | `0x00000000` | yes |
| 7 | outer size too large | `0x00000000` (`S_OK`) | `0x00000000` | yes |
| 8 | outer size too small | `0x80004005` (`E_FAIL`) | `0x00000000` | yes |
| 9 | DXIL part size too large | `0x80004005` (`E_FAIL`) | `0x00000000` | yes |
| 10 | DXIL part size too small | `0x80004005` (`E_FAIL`) | `0x00000000` | yes |

## Interpretation

- Both valid controls created a compute PSO, so the fixture and the device are
  usable for the mutation rows.
- Outer version (2, 0) returned `E_FAIL`. The host accepted only the observed
  DXC version (1, 0) in this probe. Other version values are not established.
- A too-large `SizeInUint32` (223 versus 222) returned `E_FAIL`, while a
  too-small value (221 versus 222) returned `S_OK`. The native host does not
  enforce the exact size word for this input. This matches the earlier pinned
  `dxv` result that accepted the too-small value and rejected the too-large
  value.
- Stale PSV0 returned `S_OK` on native Windows D3D12 for this synthetic control.
  Native Windows therefore accepts this stale PSV0 case; the probe does not
  establish that every stale PSV0 is accepted.
- An outer size four bytes past the last part returned `S_OK` when the buffer
  was padded to the declared size. A truncated outer size four bytes below the
  layout returned `E_FAIL`.
- Both stale DXIL part sizes returned `E_FAIL`: a part that claims four extra
  bytes and a part that claims four missing bytes are both rejected.
- The device survived every case: `GetDeviceRemovedReason` stayed
  `0x00000000`. This run does not establish behaviour after a device removal.

### Size mutation confounds

A stale size field is inconsistent with the rest of the container by
construction, so the size rows record the host's response to that combined
shape, not to one isolated byte field:

- `SizeInUint32` 223 also makes the program 892 bytes, four bytes past the
  888-byte DXIL payload. The 221 value stays inside the payload, so its `S_OK`
  is the cleaner isolation of the size word.
- The 892-byte DXIL part size extends four bytes past the 2060-byte container.
  The 884-byte part size truncates the 888-byte program payload that the part
  header still describes.
- The 2056-byte outer size truncates the last four bytes of the part layout.
  The 2064-byte outer size adds four trailing bytes.

The table does not claim that each `E_FAIL` isolates one field. It records the
native host's response to the stale layout named in the row.

## Commands and output

Device probe, from the repository root:

```powershell
cargo test --locked -p riptide-render --test gpu_repack_pso -- --ignored --nocapture gpu_dxbc_mutation_probe
```

```text
running 1 test
adapter: NVIDIA GeForce RTX 5080 (10de:2c02)
device 1: NVIDIA GeForce RTX 5080 (10de:2c02) luid=00000000:0001266c feature_level=0xc000 (12_0)
CreateRootSignature: HRESULT 0x00000000
valid control: unmodified DXC cs_6_0 (2060 bytes): HRESULT 0x00000000
valid control: rebuilt PSV0 (1892 bytes): HRESULT 0x00000000
outer version 2.0 (2060 bytes): HRESULT 0x80004005
DXIL SizeInUint32 too large (2060 bytes): HRESULT 0x80004005
DXIL SizeInUint32 too small (2060 bytes): HRESULT 0x00000000
stale PSV0 (1944 bytes): HRESULT 0x00000000
outer size too large (2064 bytes): HRESULT 0x00000000
outer size too small (2056 bytes): HRESULT 0x80004005
DXIL part size too large (2060 bytes): HRESULT 0x80004005
DXIL part size too small (2060 bytes): HRESULT 0x80004005

| # | case | device | bytes | mutation | CreateComputePipelineState | GetDeviceRemovedReason | device survived |
| ---: | --- | ---: | ---: | --- | --- | --- | --- |
| 1 | valid control: unmodified DXC cs_6_0 | 1 | 2060 | version=(1, 0), size=2060, program_words=222 | 0x00000000 | 0x00000000 | yes |
| 2 | valid control: rebuilt PSV0 | 1 | 1892 | synthetic cs_6_0 bitcode with a freshly built V0 PSV0; 1892 bytes | 0x00000000 | 0x00000000 | yes |
| 3 | outer version 2.0 | 1 | 2060 | container version (2, 0); DXC wrote (1, 0) | 0x80004005 | 0x00000000 | yes |
| 4 | DXIL SizeInUint32 too large | 1 | 2060 | DXIL SizeInUint32=223 words; DXC wrote 222 | 0x80004005 | 0x00000000 | yes |
| 5 | DXIL SizeInUint32 too small | 1 | 2060 | DXIL SizeInUint32=221 words; DXC wrote 222 | 0x00000000 | 0x00000000 | yes |
| 6 | stale PSV0 | 1 | 1944 | synthetic cs_6_0 bitcode with the DXC fixture's PSV0 | 0x00000000 | 0x00000000 | yes |
| 7 | outer size too large | 1 | 2064 | container SizeInUint32=2064; the last part ends at 2060, buffer padded to 2064 | 0x00000000 | 0x00000000 | yes |
| 8 | outer size too small | 1 | 2056 | container SizeInUint32=2056; truncates the last 4 bytes of the 2060-byte layout | 0x80004005 | 0x00000000 | yes |
| 9 | DXIL part size too large | 1 | 2060 | DXIL part size=892 B; actual payload=888 B | 0x80004005 | 0x00000000 | yes |
| 10 | DXIL part size too small | 1 | 2060 | DXIL part size=884 B; actual payload=888 B | 0x80004005 | 0x00000000 | yes |

probe complete: 10 cases, 1 device(s) used
test gpu_dxbc_mutation_probe ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out
```

Existing repack controls on the same machine, for comparison:

```powershell
cargo test --locked -p riptide-render --test gpu_repack_pso -- --ignored --nocapture gpu_compute_pso_from_repacked_container
```

```text
unmodified DXC cs_6_0 (2060 bytes): HRESULT 0x00000000
repack with stale PSV0 (1944 bytes): HRESULT 0x00000000
repack with rebuilt PSV0 (1892 bytes): HRESULT 0x00000000
test gpu_compute_pso_from_repacked_container ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out
```

Offline gates:

```powershell
cargo fmt --all -- --check
```

Exited 0 with no output.

```powershell
cargo clippy -p riptide-render --all-targets -- -D warnings
```

```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.41s
```

```powershell
cargo test --locked -p riptide-render
```

All test binaries passed. The affected binary reports the gated test as ignored
by default:

```text
Running tests\gpu_repack_pso.rs
running 2 tests
test gpu_compute_pso_from_repacked_container ... ignored, requires a real D3D12 GPU
test gpu_dxbc_mutation_probe ... ignored, requires a real D3D12 GPU
test result: ok. 0 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out
```

The crate's normal unit tests reported `32 passed; 0 failed; 1 ignored` in the
library target, and every integration test binary ended with
`0 failed`.

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
```

```text
docs/evidence/INDEX.md is up to date
```

## Limits

This probe measured one fixture, one adapter, one driver, and four-byte size
mutations. It does not establish other outer-version values, larger size
deltas, other part types, debug-layer output, or behaviour after a device
removal. The stale-PSV0 result is for the synthetic control bitcode paired with
this fixture's PSV0; it is not a general guarantee that stale PSV0 is accepted.
