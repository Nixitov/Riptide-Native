title: d3d12_xs shared ABI moved into common (Slice 1, #453, claim #713)
date: 2026-12-04
command: cargo test --color never -p riptide-loader
result: PASS: Slice 1 moves the shared ABI and helpers into d3d12_xs/common.rs with no behavior change; 235 lib + 3 integration + 1 example = 239 tests pass, the 91 hle::d3d12_xs tests keep their names and order, and the fake-host trace is byte-identical to SHA-256 e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9 (174 lines, 83 FAKECALL, 91 test ok, 10,244 bytes)
host: Windows 11 Pro 10.0.26200; Rust 1.98.1 x86_64-pc-windows-msvc; no GPU; no title

# d3d12_xs shared ABI moved into common (Slice 1, #453, claim #713)

## Scope

This is Slice 1 of `docs/plans/d3d12-xs-split.md`. It moves the shared ABI
items and helpers out of `crates/riptide-loader/src/hle/d3d12_xs.rs` into the
new `crates/riptide-loader/src/hle/d3d12_xs/common.rs`. The move is mechanical:
no behavior, vtable, ABI, host-call order, test name or assertion changes.

- Slice base: `upstream/master` at
  `453c7a680ae004b7cd59f4510900a40bf746a73c`. It contains Slice 0
  (`4eb6dd1`, fake-host call-order trace).
- Before this slice, `crates/riptide-loader/src/hle/d3d12_xs.rs` is 583,645
  bytes and 15,912 lines, git blob
  `bfde029639cd427428b4b776eb4718124e1fd09f`, SHA-256
  `b003b671b868cf0fbace7247ccc1b8b7959d82b42b5603dc5ef9b8c768c9cf2d`.
- After this slice, the facade is 568,238 bytes and 15,499 lines, git blob
  `f180fea56f5beb507b2e30d1ec4e5d08f7124564`, SHA-256
  `1e0dbd7b65cc8f765d391a5c2fbaf70fc0a0e790582a11fb41a9850c0ee2ef19`.
- The new `common.rs` is 17,244 bytes and 441 lines, git blob
  `3ff9643b59eed763120f7abfb20df7740a37ae4a`, SHA-256
  `4001d3ee9e91d3700ed54d637eab1494b0dcfccc09340f8c4bbff7fc7f4e8d06`.

## Items moved

The plan's Slice 1 item list, with the base coordinates it cites. The blank
line after each block moved with it. The section header at 517 moved with the
`pc` module.

| Plan base lines | Items moved to `common.rs` |
| --- | --- |
| 48-53 | `S_OK`, `S_FALSE`, `E_FAIL`, `E_INVALIDARG`, `E_NOINTERFACE`, `E_NOTIMPL` |
| 106-231 | `Guid` and fields; all 18 `IID_*` constants; `E_POINTER`; `D3D_FEATURE_LEVEL_12_0` |
| 519-714 | `pc` module and host COM helpers: `HostRelease`, `host_vtable`, `host_method`, `LEAKED_HOST_OBJECTS`, `host_release`, `HostD3D12CreateDevice`, `host_d3d12_create_device` |
| 872 | `iid_text` (872-880) |
| 979 | `iid_bytes` (979-982) |
| 5001 | `HostQueueSignal` |
| 6275-6279 | `HostCreateFence`, `HostGetCompletedValue`, `HostSetEventOnCompletion`, `HostFenceSignal` |
| 6548 | `HostDeviceRemovedReason` |
| 7662-7664 | `describe_caller` |
| 9814-9834 | `HeapRecord` and its fields |
| 10434-10451 | `query_mbi` |
| 12519-12549 | `USER_LIMIT`, the four title-pointer reason constants, `title_pointer`, `title_span` |

The facade adds `mod common;`, `pub use common::pc;`, the explicit
`use common::{...};` set, and `pub(crate) use common::title_span;`. The last
re-export keeps the existing `crate::hle::d3d12_xs::title_span` path used by
`crate::hle::xmem`.

## Items left in the facade

Everything not named above stays in `d3d12_xs.rs`, including `DeviceObject`,
the queue, list, view and resource objects, the vtable builders,
`device()`, `create_device_with()`, `create_device()`, `runner_at()`,
`dump_behavior()`, `module()`, `desc_readable()`, and every test body.

`desc_readable` is the only Slice 1 parent dependency: the moved
`title_pointer` calls `super::desc_readable` because `desc_readable` is not in
the Slice 1 item list and remains in the facade until Slice 3. This is a
parent-module call, not an import of a seam module (`device`, `list`, `queue`,
`resource`, `view`, `diagnostics`). `common.rs` imports only `std` and
`windows-sys`.

## Visibility

The moved items keep their previous effective scope inside the
`hle::d3d12_xs` subtree. No new `pub` or `pub(crate)` API is added.

The six status constants were `pub` at the facade root. They are `pub`
inside the private `common` module and are imported privately by the
facade, so their effective scope is now `pub(super)`. No in-repo code
outside `hle::d3d12_xs` references them. This is the plan's expected
`pub(super)` surface; a later slice can re-export them if external API
stability matters.

- `Guid` and its four fields, the 18 `IID_*` constants, `E_POINTER`,
  `D3D_FEATURE_LEVEL_12_0`.
- `HostRelease`, `host_vtable`, `host_method`, `host_release`,
  `host_d3d12_create_device`.
- `iid_text`, `iid_bytes`.
- `HostQueueSignal`, `HostCreateFence`, `HostGetCompletedValue`,
  `HostSetEventOnCompletion`, `HostFenceSignal`, `HostDeviceRemovedReason`.
- `HeapRecord` and its nine fields.
- `describe_caller`, `query_mbi`, `title_pointer`, and the three named
  `TITLE_POINTER_*` reason constants.
- `title_span` stays `pub(crate)` and is re-exported by the facade.
- The three `TITLE_POINTER_*` imports are `#[cfg(test)]`; the tests reach them
  through the existing `use super::*` and the production build has no unused
  import.

`HostRelease` and the `Guid` fields are not named in section 2.3 item 8, but
the facade still reads them, so the compiler required `pub(super)` there. No
field order, type, `#[repr(C)]`, `offset_of!` assertion or table slot changed.

## Tests

```powershell
cargo test --color never -p riptide-loader
```

Output, filtered to the targets:

```text
running 235 tests
test result: ok. 235 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 3 tests
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 1 test
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The 235 lib and 91 `hle::d3d12_xs` name lists are byte-identical to Slice 0:

```text
lib_list_count=235
lib_list_sha256=8590beea4c00049642f26783b24a738bc9da39730c3afb63115a48bb92e30b06
d3d12_xs_list_count=91
d3d12_xs_list_sha256=d6b9c742dc9ae17494852ba9ff893a9dddaabeeb9c947f339e5a307ec8ed3b4b
```

## Call order

The capture and filter follow section 4.2 of the plan. The baseline
`before.trace` was captured on this branch before the move and reproduced the
Slice 0 hash. The comparison after the move:

```powershell
$env:RIPTIDE_FAKE_CALL_TRACE = '1'
cargo test --color never -p riptide-loader --lib hle::d3d12_xs `
  -- --test-threads=1 --nocapture 2>&1 |
  Tee-Object -FilePath "$dir/after.raw.log"
Remove-Item Env:RIPTIDE_FAKE_CALL_TRACE

Get-Content "$dir/after.raw.log" |
  ForEach-Object { $_ -replace "`e\[[0-9;]*m", '' } |
  Where-Object { $_ -match '^(FAKECALL |test .* \.\.\. (ok|FAILED))' } |
  Set-Content -Encoding utf8 "$dir/after.trace"

git diff --no-index --unified=0 "$dir/before.trace" "$dir/after.trace"
```

Output:

```text
trace_lines=174
fakecall_lines=83
test_ok_lines=91
failed_lines=0
trace_bytes=10244
before_sha256=e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
after_sha256=e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
expected_sha256=e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
diff_exit=0
```

## Gates

```text
$ cargo fmt --all -- --check
(no output; exit 0)

$ cargo clippy --color never -p riptide-loader --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.63s
exit 0

$ pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date

$ pwsh -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

## Scope proof

```text
crates/riptide-loader/src/hle/d3d12_xs.rs        |  19 +  432 -
crates/riptide-loader/src/hle/d3d12_xs/common.rs | 441 +
```

`git diff --check` exits 0. The diff has no `table[` assignment,
`device_vtable`, `offset_of!` or production `extern "system" fn` change. The
only removed `#[repr(C)]` line is `Guid`, which is unchanged in `common.rs`.
The vtable builders and the 160-slot device table were not edited, and the two
PC slot-order tests still pass. The test module is untouched: the list counts
and hashes above match Slice 0.

## Rules kept

- No title instance was launched; no game data, no GPU, no DRM circumvention.
- No secrets and no new public API.
- Claim #713 and issue #453 are referenced. The plan file is unchanged.
- The change is one mechanical commit on `refactor/453-slice1-common`; the PR
  targets `Nixitov:master` and is not merged by the author.
