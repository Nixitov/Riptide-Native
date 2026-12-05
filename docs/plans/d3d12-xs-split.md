# d3d12_xs.rs mechanical split plan

- Status: plan complete, 2026-12-04. This document and its evidence are the only
  changes. The implementation is a later slice under claim #713.
- Issue: #453. Claim: #713.
- Base: `upstream/master` at `4a5296e82a1fd080b48a7ad5fe42b103cc49c8fd`,
  fetched 2026-12-04. It contains the task's `d51c0fd`; the plan is refreshed
  to this head.
- Source: `crates/riptide-loader/src/hle/d3d12_xs.rs`, 581,825 bytes and 15,880
  lines. Git blob `50aae3c6367c09f80a368ca1cb5af44dbfc962de`, SHA-256
  `35468a390513fb97a21378949fdfc27e20a508b93e28319e659319ed9aeea42e`.
- Evidence: `docs/evidence/2026-12-04/2026-12-04-d3d12-xs-split-plan.md`.

**Goal:** Split the 15,880-line module along its device, queue, list, view and
resource seams so parallel loader edits stop colliding, while the console
device vtable, object layouts, host calls and tests stay byte-for-byte
equivalent in behaviour.

**Architecture:** Keep `d3d12_xs.rs` as the facade and ABI assembly point. Add
private child modules `common`, `diagnostics`, `device`, `queue`, `list`,
`view` and `resource`, plus the two existing test modules as files. The
facade keeps `module()`, `dump_behavior()`, the device vtable builder,
`device()`, `create_device_with()` and `create_device()`. Every other item
moves verbatim. Visibility widens only to `pub(super)` inside the
`hle::d3d12_xs` subtree.

**Tech stack:** Rust 1.98.1 (pinned by `rust-toolchain.toml`), `windows-sys`,
`riptide-render::pso`, the in-tree fake-host tests, PowerShell 7.

**Spec:** Issue #453 and claim #713. This plan is the spec for the follow-up
implementation slices.

## Global constraints

- One writer per file. The plan itself was written by one worker.
- No behaviour, vtable, ABI or host-call-order change.
- No new `pub` or `pub(crate)` API. The only widened visibility is
  `pub(super)` inside `hle::d3d12_xs`.
- No change to `#[repr(C)]`, field order, offset assertions, `extern "system"`
  signatures, unsafe blocks or vtable slot indices.
- No change to test inputs, assertions or names. The only test edit is the
  trace call in Slice 0, which adds no assertion and no new test.
- Every slice passes the full loader suite and the call-order comparison.
- One logical commit per slice, Conventional Commits, with an `Evidence:` line.
- Line numbers in this plan are base-commit numbers. They are historical
  pointers, not instructions for later tree states.

## Review focus

The five failure modes most likely to survive a green build, in order:

1. A vtable slot assigned to the wrong function or moved to another index.
2. A host call reordered, skipped or given different arguments.
3. A `#[repr(C)]` layout or `offset_of!` assertion changed by a field edit.
4. A test renamed, dropped or silently filtered.
5. A visibility change beyond `pub(super)`, or a glob import hiding a missing
   item.

Each has a named gate in sections 3, 4 and 6.

## 1. Current inventory

### 1.1 File facts

Measured on the base commit with the commands in section 1.4.

| Fact | Value |
| --- | --- |
| Path | `crates/riptide-loader/src/hle/d3d12_xs.rs` |
| Bytes | 581,825 |
| Lines | 15,880 |
| Git blob | `50aae3c6367c09f80a368ca1cb5af44dbfc962de` |
| SHA-256 | `35468a390513fb97a21378949fdfc27e20a508b93e28319e659319ed9aeea42e` |
| Top-level items | 709 |
| Loader lib tests | 235 |
| `hle::d3d12_xs` tests | 91 (76 in `tests`, 15 in `allocator_callback_tests`) |
| Loader targets | 239 tests: 235 lib, 3 `static_tls`, 1 `examples/run`, 0 doc |

Issue #453 still says 14,416 lines. That number is stale; the measured base
has 15,880 lines.

### 1.2 Current sections

These are the file's existing functional sections, in source order. The file
has nine explicit `// ---- ...` headers at 517 (host COM calls), 870 (console
device table), 6232 (console fence), 6493 (console command allocator), 7536
(console command list), 9766 (descriptor heaps), 10453 (first GPU resource),
12027 (console frame pacing) and 12458 (console root-signature flags). The
table below groups them into functional sections. Sections 4, 6, 7, 15, 18,
20 and 21 mix owners; Appendix A resolves every item.

| # | Current section | Base lines | Top-level items | Owner(s) |
| --- | --- | --- | --- | --- |
| 1 | Header, imports, status codes | 1-53 | 20 | `facade` (14 uses), `common.rs` (6 consts) |
| 2 | Virtual-memory ABI | 55-104 | 4 | `device.rs` |
| 3 | COM GUIDs and feature constants | 106-231 | 21 | `common.rs` |
| 4 | Device object and instrumentation | 233-515 | 26 | `device.rs` 9, `diagnostics.rs` 8, `view.rs` 4, `resource.rs` 3, `facade` 2 |
| 5 | PC slot map | 517-656 | 1 | `common.rs` |
| 6 | Host COM, debug layer, DXGI | 658-1321 | 57 | `device.rs` 48, `common.rs` 9 |
| 7 | Device methods and resource creation | 1323-1615 | 11 | `device.rs` 9, `resource.rs` 2 |
| 8 | Root signature and pipelines | 1617-3121 | 48 | `device.rs` |
| 9 | Views, CBV uploads, placed views | 3123-4578 | 44 | `view.rs` 43, `device.rs` 1 |
| 10 | Page-pool registration | 4580-4645 | 2 | `resource.rs` |
| 11 | Heap properties and allocation info | 4647-4874 | 7 | `resource.rs` |
| 12 | Queue | 4876-5513 | 37 | `queue.rs` 36, `common.rs` 1 |
| 13 | Present | 5515-6230 | 26 | `queue.rs` |
| 14 | Fence | 6232-6491 | 25 | `queue.rs` 21, `common.rs` 4 |
| 15 | Allocator and host-call diagnostics | 6493-7174 | 52 | `diagnostics.rs` 28, `queue.rs` 22, `common.rs` 1, `device.rs` 1 |
| 16 | Command signature and queue creation | 7176-7534 | 12 | `queue.rs` |
| 17 | Command list | 7536-9764 | 125 | `list.rs` |
| 18 | Descriptor heaps | 9766-10451 | 50 | `view.rs` 48, `common.rs` 2 |
| 19 | Resources | 10453-12025 | 92 | `resource.rs` |
| 20 | Frame pacing | 12027-12286 | 26 | `device.rs` 25, `facade` 1 |
| 21 | Device vtable, creation, root-signature export | 12458-12597 | 20 | `device.rs` 9, `common.rs` 7, `facade` 4 |
| 22 | `module()` | 12599-12617 | 1 | `facade` |
| 23 | Tests | 12619-15880 | 2 | `tests.rs`, `allocator_callback_tests.rs` |

### 1.3 Top-level item totals

Counted by the syn inventory described in section 1.4.

| Kind | Count |
| --- | --- |
| `fn` | 182 |
| `extern "system" fn` | 143 |
| `const` | 98 |
| `static` | 86 |
| `struct` | 81 |
| `type` | 66 |
| `impl` | 17 |
| `macro` (2 definitions, 12 invocations) | 14 |
| `use` | 14 |
| `unsafe fn` | 4 |
| `mod` | 3 |
| `enum` | 1 |
| **Total** | **709** |

Per destination, with item count and the sum of item spans (attribute line to
last line). Item spans exclude blank lines and section comments, so the final
file sizes will be larger.

| Destination | Items | Item-span lines |
| --- | --- | --- |
| `device.rs` | 154 | 2,614 |
| `list.rs` | 125 | 2,145 |
| `queue.rs` | 117 | 2,163 |
| `resource.rs` | 106 | 1,956 |
| `view.rs` | 95 | 2,031 |
| `common.rs` | 52 | 405 |
| `diagnostics.rs` | 36 | 390 |
| `facade` | 22 | 350 |
| `tests.rs` | 1 module | 2,652 |
| `allocator_callback_tests.rs` | 1 module | 609 |
| **Total** | **709** | |

No item is unassigned. Appendix A names every item and its destination.
The total remains 709 at this base because the three new hostile-probe helpers
are nested inside `mod tests`; every top-level line coordinate was regenerated.

### 1.4 Measurement

Run from the repository root on Windows with PowerShell 7:

```powershell
$pwsh = 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe'
$f = 'crates/riptide-loader/src/hle/d3d12_xs.rs'
(Get-Item $f).Length
[System.IO.File]::ReadAllLines((Resolve-Path $f)).Count
git hash-object $f
(Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
```

Output:

```text
581825
15880
50aae3c6367c09f80a368ca1cb5af44dbfc962de
35468a390513fb97a21378949fdfc27e20a508b93e28319e659319ed9aeea42e
```

The top-level inventory was produced by a temporary `syn` 2.0.119 +
`proc-macro2` 1.0.107 program that parses the file and prints every
`syn::Item` with its span. The full source is in the evidence file. The
command was:

```powershell
syn-inventory.exe crates/riptide-loader/src/hle/d3d12_xs.rs
```

It printed 709 rows. `Base lines` in Appendix A are the attribute-inclusive
item spans; `name@decl-end` is the declaration keyword line through the item's
last line. For example, `VirtualMemory` has attributes on 55-60 and the
declaration `pub struct VirtualMemory` on 61, so Appendix A shows
`VirtualMemory@61-67` inside base range 55-67.

Test counts and the test-name hash:

```powershell
cargo test --color never -p riptide-loader --lib -- --list |
  Where-Object { $_ -match ': test$' } |
  Set-Content -Encoding utf8 all-lib-tests.txt
(Get-Content all-lib-tests.txt).Count
(Get-Content all-lib-tests.txt | Select-String 'd3d12_xs').Count
(Get-FileHash all-lib-tests.txt -Algorithm SHA256).Hash.ToLower()
```

Output:

```text
235
91
8590beea4c00049642f26783b24a738bc9da39730c3afb63115a48bb92e30b06
```

The full suite:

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

## 2. Proposed module layout

### 2.1 Files

All new files live under `crates/riptide-loader/src/hle/d3d12_xs/`.
`d3d12_xs.rs` stays the parent module file, so no `mod.rs` conversion is
needed and the public module path does not change.

| File | Items | Role |
| --- | --- | --- |
| `d3d12_xs.rs` (existing, becomes facade) | 22 | Module docs, child `mod` declarations, `module()`, `dump_behavior()`, device vtable assembly, `device()`, `create_device_with()`, `create_device()`, `runner_at()`, re-export of `pc`. |
| `d3d12_xs/common.rs` | 52 | Status codes, `Guid` and all IIDs, PC slot map, host COM helpers, shared `HeapRecord`, title pointer/span validation, `describe_caller`, `query_mbi`, host device export loader, fence/queue host function-pointer types. No dependency on a seam module. |
| `d3d12_xs/diagnostics.rs` | 36 | Missing-method ring, call history, host-call bracket, device removal probes, fence oracle. Depends on `common` only. |
| `d3d12_xs/device.rs` | 154 | Virtual-memory ABI, `DeviceObject` and table, DXGI objects, debug layer, device methods, root signature and PSO/stream, frame pacing, device removal query. No vtable assembly. |
| `d3d12_xs/queue.rs` | 117 | Queue, present, fence, allocator, command signature, queue creation. |
| `d3d12_xs/list.rs` | 125 | Command list object, table, recording calls, clear/barrier/write/wait helpers, list creation. |
| `d3d12_xs/view.rs` | 95 | Descriptor heaps, view creation, CBV uploads, placed views, `LastView`. |
| `d3d12_xs/resource.rs` | 106 | `ResourceObject`, registry, committed/placed creation, heap properties, allocation info, page-pool registration, `LastPlaced`. |
| `d3d12_xs/tests.rs` | 1 module | Existing `tests` module body, 76 tests, names unchanged. |
| `d3d12_xs/allocator_callback_tests.rs` | 1 module | Existing `allocator_callback_tests` module body, 15 tests, names unchanged. |
| `d3d12_xs/test_support.rs` | 1 helper module | `#[cfg(test)]` only: `fake_call()` for the call-order trace. No tests. |

### 2.2 Facade contract

The final facade is deliberately small and contains the ABI assembly:

```rust
mod common;
mod diagnostics;
mod device;
mod list;
mod queue;
mod resource;
mod view;

#[cfg(test)]
mod allocator_callback_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub use common::pc;

// Explicit imports from each child module; no glob imports.
use device::{configure_virtual_memory, serialize_versioned_root_signature};

// dump_32(), pub fn dump_behavior(): cross-seam read-only diagnostics.
// fn runner_at(), fn device_vtable(), fn device(), fn create_device_with(),
// extern "system" fn create_device(): the 160-slot device table and creation.
// pub fn module(): the three HleExport addresses.
```

The vtable builder stays in the facade on purpose. If it moved into
`device.rs`, `device` would import every seam and every seam would import
`device`, creating a wider cycle. The facade already imports every seam for
`dump_behavior()`, so it is the natural assembly point.

### 2.3 Visibility changes

Rules, in order:

1. A moved item keeps its current visibility by default.
2. The first `cargo check` of a slice reports every private item used from a
   sibling module. Add `pub(super)` to that item. Do not add `pub(crate)` or
   `pub`.
3. A moved struct field read from a sibling gets `pub(super)`. Do not reorder,
   retype, remove or add fields. `#[repr(C)]` and every `offset_of!` assertion
   stay unchanged.
4. Tuple structs whose `.0` is read from a sibling get `pub(super)` on the
   tuple field. This applies to `DeviceVTable`, `QueueVTable`, `FenceVTable`,
   `AllocatorVTable`, `ListVTable`, `ResourceVTable`, `DescriptorHeapVTable`
   and `Dxgi*VTable`.
5. `pc` stays `pub` and is re-exported by the facade, so
   `d3d12_xs::pc::device::...` still resolves.
6. `dump_behavior()` stays `pub`; `title_span()` stays `pub(crate)`;
   `module()` stays `pub`. Nothing else is public.
7. Macros move with their user: `missing_device!` in `device.rs`,
   `missing_list!` in `list.rs`, `thread_local! PRESENT_STATE` in `queue.rs`.
   No macro is exported.
8. Known cross-seam anchors that will need `pub(super)` from the start:
   `S_OK`/`S_FALSE`/`E_*`, `Guid`, `IID_*`, `pc`, `host_vtable`,
   `host_method`, `host_release`, `HeapRecord`, `title_pointer`, `title_span`,
   `describe_caller`, `query_mbi`, `DeviceObject` and its fields,
   `device_missing_unknown`, `note_missing`, `record_call`, `bracket_call`,
   `probe_device_removed`, `fence_oracle`, `ResourceObject` and fields,
   `ListObject` and fields, `QueueObject` and fields, `HeapRecord` fields.
   The compiler decides the rest.

No per-item visibility table is precomputed because the compiler is the
exact source of truth for step 2, and guessing would be worse than deriving.
The beacons above are the ones a sibling needs by design. The expected
boundary per module is:

| Module | Expected `pub(super)` surface | Expected private interior |
| --- | --- | --- |
| `common` | status codes, `Guid`, IIDs, `pc`, host COM helpers, host device loader, `HeapRecord` and fields, `title_pointer`/`title_span`, `describe_caller`, `query_mbi`, host function-pointer types | helpers used only inside `common` |
| `diagnostics` | `note_missing`, `note_missing_hr`, `record_call`, `bracket_call`, `probe_device_removed`, `fence_oracle*`, `oracle_after_call`, `device_reason`, `device_removed_reason_name` | the call ring, oracle statics and timing helpers |
| `device` | `DeviceObject` and fields, table types and `.0`, `device_missing_unknown`, vtable methods, `create_root_signature`, PSO entry points, frame entry points, `configure_virtual_memory`, `serialize_versioned_root_signature` | PSO conversion, dump and stream helpers |
| `queue` | queue/fence/allocator objects and fields, table types and `.0`, vtable accessors, `create_command_queue*`, `create_fence`, `create_command_allocator`, `create_command_signature`, `create_queue_object`, `execute_lists` | present copy/readback helpers and queue-local probes |
| `list` | `ListObject` and fields, `ListVTable` and `.0`, `list_vtable`, recording entry points, `create_command_list_x` | list-local probe and trace helpers |
| `view` | descriptor heap object and fields, heap table and `.0`, heap and view entry points, placed view entry points, `LastView` and fields, `LAST_VIEW`, `note_view` | format, width and copy helpers |
| `resource` | `ResourceObject` and fields, resource table and `.0`, `resource_at`, `resource_containing`, committed/placed entry points, `LastPlaced` and fields, `note_placed`, `LAST_PLACED`, page-pool entry points | descriptor conversion and allocation helpers |

If the compiler asks for an item not in this table, add `pub(super)` and note
it in the slice evidence. If it asks for `pub(crate)` or `pub`, stop.

### 2.4 Import direction

The intended graph after the split:

```text
common  <-  diagnostics  <-  device  <-  resource  <-  view  <-  queue
                                             ^          ^
                                             |          |
                                           list  ------>+
facade imports everything; seams do not import the facade.
```

The one real sibling cycle is `queue` <-> `list`: `execute_lists` in
`queue.rs` reads `ListObject`, and `create_command_list_x` in `list.rs` calls
`allocator_info` from `queue.rs`. Rust modules are not compilation units, so
this is legal; there is no static initialisation cycle because both sides use
runtime registries (`LIST_OBJECTS`, `ALLOCATOR_OBJECTS`) and function calls.
Section 5.1 keeps the full analysis.

### 2.5 Item map

Appendix A maps all 709 top-level items. The summary is section 1.3.

## 3. Extraction order

Each slice is one commit and can be reverted alone. The order moves
dependencies first and leaves the facade's vtable assembly in place until the
end, so no slice ever needs a behaviour change to compile.

| Slice | Move | Test count | Fake-host trace |
| --- | --- | --- | --- |
| 0 | Test-only `fake_call` trace | 239 total, 91 `d3d12_xs` | establishes the baseline |
| 1 | `common.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 2 | `diagnostics.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 3 | `device.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 4 | `resource.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 5 | `view.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 6 | `queue.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 7 | `list.rs` | 239 total, 91 `d3d12_xs` | identical to Slice 0 |
| 8 | Test files and facade cleanup | 239 total, 91 `d3d12_xs` | identical to Slice 0 |

### Slice 0: test-only call-order trace

**Files:** `crates/riptide-loader/src/hle/d3d12_xs/test_support.rs` (new),
`d3d12_xs.rs` (add `mod test_support;` and `fake_call` calls in the test
module), later the two test module files.

**Work:**
- Add `fake_call(label: &'static str)` that prints `FAKECALL <label>` when
  `RIPTIDE_FAKE_CALL_TRACE` is set.
- Add one call at the top of each of the 29 test host callbacks listed in
  Appendix B. `call_queue_slot` is a naked trampoline, not a host callback, and
  is excluded. Labels are the ones in that table.
- Do not add, remove or rename a test, and do not change an assertion.

**Invariant:** 239 tests still pass; 91 `d3d12_xs` tests, same names. The new
trace becomes the baseline for every later slice. A test-only commit is
expected; no production line changes.

**Commit:** `test(loader): trace fake-host calls for the d3d12_xs split`

**Rollback:** revert the commit; the baseline trace is discarded and the plan
stops if the trace cannot be captured reproducibly.

### Slice 1: `common.rs`

**Move:** status constants (`48-53`), `Guid` and all IIDs (`106-231`),
the `pc` module and host COM helpers (`519-714`),
`iid_text`/`iid_bytes` (`872`, `979`), `HostDeviceRemovedReason` (`6548`),
`HeapRecord` (`9814-9834`), `describe_caller` (`7662-7664`), `query_mbi`
(`10434-10451`), title pointer/span constants and functions (`12519-12549`),
and fence/queue host function types (`5001`, `6275-6279`).

**Also:** create `common.rs`, add `mod common;`, add explicit facade imports,
add `pub use common::pc;`.

**Invariant:** full suite 239; 91 `d3d12_xs`; trace identical; no vtable or
layout change. `common.rs` has no `use crate::hle::d3d12_xs::{device,...}`
line.

**Commit:** `refactor(loader): move d3d12_xs shared ABI into common`

**Rollback:** revert; `common.rs` disappears and the facade is byte-identical
to the base.

### Slice 2: `diagnostics.rs`

**Move:** `DEVICE_MISSING` (`260`), `note_missing`/`note_missing_hr`
(`262-287`), `CallRecord` and call history (`289-317`),
`device_removed_reason_name` (`6550`),
`DEVICE_REMOVED_FIRST` (`6563`), `host_bracket_lock`/`device_reason`
(`6565-6591`), `HostCallRecord` and the host-call ring (`6593-6749`), and the
fence oracle (`6773-6929`).

**Invariant:** full suite 239; trace identical; no change to
`record_host_call` labels, `HOST_CALLS` bound (1024) or the probe environment
variables. `diagnostics.rs` imports `common` only.

**Commit:** `refactor(loader): move d3d12_xs diagnostics out of the facade`

**Rollback:** revert; diagnostics returns to the facade.

### Slice 3: `device.rs`

**Move:** virtual-memory ABI (`55-104`), `DeviceObject`/`DeviceVTable`/`DEVICE`
(`233-259`), `real_device_enabled`/debug layer (`716-868`), DXGI
(`882-1321`), device methods and `missing_device!` (`1323-1489`), root
signature/PSO/stream (`1617-3121`), `device_missing_unknown` (`4564-4578`),
`get_device_removed_reason` (`6751-6771`), frame pacing (`12029-12276`), and
root signature flags/serialization (`12460-12517`, `12551-12597`).

**Leave in facade:** `device_vtable`, `device`, `create_device_with`,
`create_device`, `runner_at`, `dump_behavior`.

**Invariant:** full suite 239; trace identical; the 160-slot table is built
from the same function addresses; every `offset_of!` assertion still compiles;
`RIPTIDE_VTABLE_DUMP=1` slot lines are unchanged after address normalization.

**Commit:** `refactor(loader): move the d3d12_xs device and pipeline code`

**Rollback:** revert; device code returns to the facade and the vtable is
unchanged.

### Slice 4: `resource.rs`

**Move:** `LastPlaced`/`note_placed` (`330-370`), `create_committed_resource`
and `create_query_heap` (`1491-1615`), page-pool registration (`4580-4645`),
heap properties and allocation info (`4647-4874`), and the resource block
(`10455-12025`).

**Invariant:** full suite 239; trace identical; host call order for committed
and placed resources unchanged; the offset assertions in `ResourceObject` and
`ResourceDesc` still compile; `resource_at` results in tests unchanged.

**Commit:** `refactor(loader): move the d3d12_xs resource seam`

**Rollback:** revert; resource code returns to the facade.

### Slice 5: `view.rs`

**Move:** `LastView`/`NULL_DESCRIPTORS`/`note_view` (`319-328`, `372-379`),
the view block (`3123-4562`), and descriptor heaps (`9768-10432`).
`HeapRecord` (`9814-9834`) and `query_mbi` (`10434-10451`) were already
moved to `common` in Slice 1; do not move them again.

**Invariant:** full suite 239; trace identical; CBV/UAV/SRV/RTV/DSV host call
order unchanged; heap registry and `HeapRecord` behaviour unchanged. The
`query_mbi` helper comes from `common`, not from this module.

**Commit:** `refactor(loader): move the d3d12_xs view and heap seam`

**Rollback:** revert; view code returns to the facade.

### Slice 6: `queue.rs`

**Move:** queue (`4876-6491`, except `HostQueueSignal` at 5001 and the fence
host types at 6275-6279, already in `common`), the allocator object, table and
registry (`6495-6547`, except `HostDeviceRemovedReason` at 6548, already in
`common`), the allocator mapping and methods (`6931-7174`), and the command
signature and queue creation (`7176-7534`). `get_device_removed_reason`
(`6751-6771`) is already in `device`; the host-call bracket and fence oracle
(`6550-6929`) are already in `diagnostics`. Do not move them again.

**Invariant:** full suite 239; trace identical; present, submit, fence and
allocator host call order unchanged; `PRESENT_STATE` remains a
`thread_local!` in this module.

**Commit:** `refactor(loader): move the d3d12_xs queue, present, fence and allocator seam`

**Rollback:** revert; queue code returns to the facade.

### Slice 7: `list.rs`

**Move:** the command list block (`7538-9764`). `describe_caller` was already
moved to `common` in Slice 1; do not move it again.

**Invariant:** full suite 239; trace identical; every list slot function,
`ListObject` layout and stream counter is unchanged; the `queue` <-> `list`
cycle is the only new import cycle and compiles without an indirection.

**Commit:** `refactor(loader): move the d3d12_xs command-list seam`

**Rollback:** revert; list code returns to the facade.

### Slice 8: test modules and facade cleanup

**Move:** `mod tests` body (`12619-15270`) to `d3d12_xs/tests.rs` and
`mod allocator_callback_tests` body (`15272-15880`) to
`d3d12_xs/allocator_callback_tests.rs`. Replace the facade's temporary
glob imports with the explicit set the facade needs for `module()`, the
vtable builder and `dump_behavior()`. Add the test imports from each seam.

**Invariant:** test paths are still `hle::d3d12_xs::tests::*` and
`hle::d3d12_xs::allocator_callback_tests::*` because the module names and
parent do not change. 91 tests, same names, same order; trace identical; the
test-name list hash is unchanged (`8590be...`); full suite 239.

**Commit:** `refactor(loader): move the d3d12_xs tests beside the facade`

**Rollback:** revert; tests return to the facade; no production change.

## 4. Call-order comparison

### 4.1 Harness

The fake-host harness is in the two test modules of the current file:

- `#[cfg(test)] mod tests` at base lines 12619-15270, 76 tests.
- `#[cfg(test)] mod allocator_callback_tests` at 15272-15880, 15 tests.
- Both build local `FakeHost` structs and install `extern "system" fn` shims
  into host vtable storage, or call the production entry points with those
  shims. There is no global fake-host recorder today; the assertions inspect
  the arguments each shim received.

The test modules contain 30 `extern "system" fn` items. Twenty-eight are the
non-unsafe host shims (including the three `hostile_*` helpers); `host_get` is
an unsafe DXGI output callback installed at host slot 8; `call_queue_slot` is
an unsafe naked trampoline that tail-calls a vtable slot, not a host callback.
The trace instruments the 29 host callbacks and excludes the trampoline. Appendix B lists them with base lines and the
unique trace label each one gets. Slice 0 adds `fake_call("<label>")` as the
first statement of each. The call order is then observable without changing any
assertion or test name.

The trace is exhaustive for the fake host: a host call can only enter through
one of these 29 function pointers. The slice 0 check counts all 30 extern
functions, subtracts the one trampoline, and requires 29, so a new shim cannot
be silently missed:

```powershell
$testStart = 12619
$testLines = Get-Content crates/riptide-loader/src/hle/d3d12_xs.rs |
  Select-Object -Skip ($testStart - 1)
$externs = ($testLines | Select-String 'extern "system" fn ').Count
$trampolines = ($testLines | Select-String 'fn call_queue_slot').Count
$shims = $externs - $trampolines
if ($shims -ne 29) {
  throw "fake-host shim count changed: $shims (externs=$externs trampolines=$trampolines)"
}
```

### 4.2 Capture and compare

PowerShell 7, from the repository root:

```powershell
$pwsh = 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe'
$dir = 'target/d3d12-xs-call-order'
New-Item -ItemType Directory -Force $dir | Out-Null

$env:RIPTIDE_FAKE_CALL_TRACE = '1'
cargo test --color never -p riptide-loader --lib hle::d3d12_xs `
  -- --test-threads=1 --nocapture 2>&1 |
  Tee-Object -FilePath "$dir/after.raw.log"
Remove-Item Env:RIPTIDE_FAKE_CALL_TRACE

Get-Content "$dir/after.raw.log" |
  ForEach-Object { $_ -replace "`e\[[0-9;]*m", '' } |
  Where-Object { $_ -match '^(FAKECALL |test .* \.\.\. (ok|FAILED))' } |
  Set-Content -Encoding utf8 "$dir/after.trace"
```

Save the slice 0 trace as `before.trace` and compare after every later slice:

```powershell
git diff --no-index --unified=0 "$dir/before.trace" "$dir/after.trace"
if ($LASTEXITCODE -ne 0) { throw 'fake-host call order changed' }
```

Pass criteria:

- The diff is empty.
- The trace ends with 91 `test ... ok` lines and no `FAILED`.
- The trace hash is recorded in the slice evidence.

`--test-threads=1` makes the order deterministic. The labels are static
strings; no address is in the trace, so no normalization beyond ANSI escape
removal is needed. The trace records the sequence, while the unchanged tests
keep asserting the arguments.

### 4.3 Test-count invariant

Every slice runs and records:

```powershell
cargo test --color never -p riptide-loader
cargo test --color never -p riptide-loader --lib -- --list
cargo test --color never -p riptide-loader --lib hle::d3d12_xs -- --list
```

Required result after every slice:

| Target | Count |
| --- | --- |
| Loader lib | 235 passed, 0 failed, 0 ignored |
| `tests/static_tls.rs` | 3 passed |
| `examples/run.rs` | 1 passed |
| Doc-tests | 0 |
| Total across targets | 239 |
| `hle::d3d12_xs` | 91, names and order unchanged |

The 235-name lib list hash is `8590beea...`; a slice that changes a test name
or count fails this check before the trace is compared.

### 4.4 Vtable and ABI checks

In addition to the suite:

```powershell
$env:RIPTIDE_VTABLE_DUMP = '1'
cargo test --color never -p riptide-loader --lib `
  the_pc_device_slots_are_the_sdk_order -- --test-threads=1 --nocapture
Remove-Item Env:RIPTIDE_VTABLE_DUMP
```

The `D3D12-VTABLE slot=N value=...` lines must match the base run after
replacing `0x[0-9a-f]+` with `0xADDR`. The offset assertions are compile-time
checks, so a successful build proves the `#[repr(C)]` layouts are unchanged.

## 5. Risks and mitigations

### 5.1 Cyclic imports

The intended graph is acyclic except `queue` <-> `list`:

- `queue.rs::execute_lists` reads `ListObject`, `LIST_OBJECTS` and the list
  counters.
- `list.rs::create_command_list_x` calls `allocator_info` from `queue.rs` to
  pair the list with its allocator.

Rust permits sibling modules to import each other. There is no static
initialisation cycle: both registries are `OnceLock`/`Mutex` values filled at
runtime, and every cross-seam access is a function call. No trait object,
callback table or lazy re-initialisation is introduced, because that would
change the ABI or the host call path, which is a stop condition.

`device.rs` has no seam imports because the vtable builder stays in the
facade. `diagnostics.rs` imports `common` only because the fence host types
are in `common`.

### 5.2 Macro and use churn

- `missing_device!` and its three invocations stay together in `device.rs`.
- `missing_list!` and its eight invocations stay together in `list.rs`.
- `thread_local! PRESENT_STATE` stays with `present_copy_and_readback` in
  `queue.rs`.
- Each module declares only the imports it uses. The facade keeps the imports
  for `module()`, the vtable builder and `dump_behavior()`.
- `pub use common::pc` preserves the current `pc::*` paths.
- No glob import is left in the final facade. The test files may use glob
  imports from sibling modules because the current tests already use
  `use super::*`; this is a test-only convenience and does not cross the
  crate boundary.

### 5.3 Private helpers crossing seams

The compiler is the audit. Start each slice with the existing visibility and
let `cargo check` name every private item read from another module; add
`pub(super)` to that item. This avoids a guessed list and guarantees no
missing symbol. The known anchors are listed in section 2.3, item 8. If a
helper needs `pub(crate)` to compile, stop: that is an API expansion outside
this plan.

### 5.4 Struct fields and layout

`DeviceObject`, `ListObject`, `QueueObject`, `FenceObject`, `AllocatorObject`,
`ResourceObject`, `DescriptorHeapObject`, `HeapRecord`, `LastView`,
`LastPlaced`, `PresentState`, `FrameClock` and the DXGI objects are
`#[repr(C)]` or layout-sensitive. Only field visibility changes, never field
order, type or `repr`. The `const _: () = assert!(offset_of!(...))` lines are
the guard; any move that breaks one fails the build. Tuple tables keep the
same length and slot order.

### 5.5 Test module moves

The two modules keep their names and parent, so the test paths and `--list`
output do not change. Slice 8 is the only slice that moves test files; before
it, tests stay in the facade and see moved items through the facade imports.
After it, the test files import the same items from sibling modules. The test
count, names and trace are the invariant. If a test module move forces an
assertion or input edit, stop; that is outside a mechanical split.

### 5.6 Line-number references

Every line in this plan is a base-commit coordinate. After the first slice,
those coordinates no longer describe the tree. Do not update this plan in
place and do not use its line numbers as test filters. The implementation
evidence records the new inventory per slice. The plan's Appendix A is the
authoritative mapping from the base file, not a live map.

### 5.7 Rollback per slice

Each slice is one commit. To undo a bad slice, `git revert <sha>` on the
branch, then rerun the full suite and the trace. Do not force-push a shared
branch. If the same slice fails twice, stop and report the seam and the
failing command instead of accumulating partial moves.

## 6. Stop conditions

Stop the plan, or the current slice, and report the exact seam with `file:line`
when any of these is required:

- A change to an `extern "system"` signature, calling convention or argument
  order.
- A change to a `table[slot]` assignment, a slot index, the 160-entry table
  size, or the order in which the table is filled.
- A change to `#[repr(C)]`, field order, field type, struct size, or any
  `offset_of!` assertion.
- A change to the host call sequence, host call arguments, vtable dump, or the
  fake-host trace.
- A change to behaviour, including initialisation order, environment variable
  handling, logging that affects control flow, reference counts, or error
  codes.
- A new `pub` or `pub(crate)` item, a trait object, a callback registration, or
  a function-pointer indirection introduced only to break an import cycle.
- A test count, test name, test input or assertion change, other than the
  Slice 0 trace call.
- An inventory that cannot be reproduced: the file does not parse, the item
  count changes without a source change, or the line ranges disagree with the
  commands in section 1.4.

The mechanical split ends at the first such seam. It is not planned around.

## 7. File ownership

One writer per file. The current sections map to owners as follows; mixed
sections are split by Appendix A.

| Owner | Current sections or items | Parallel rule |
| --- | --- | --- |
| `d3d12_xs.rs` facade | 1 (module docs), 21 (vtable and creation), 22 (`module`), `dump_behavior` | ABI hub; one writer; changes here serialize every seam. |
| `common.rs` | 1 (status), 3 (GUIDs), 5 (PC slots), 6 (host COM), `HeapRecord`, title pointer checks, `describe_caller`, `query_mbi` | Shared leaf; every seam depends on it; one writer. |
| `diagnostics.rs` | 4 (missing/call history), 15 (host-call bracket, fence oracle) | Shared observer; one writer. |
| `device.rs` | 2, 4 (device object), 6 (debug/DXGI), 7 (device methods), 8, 20, 21 (root signature export) | One writer. |
| `queue.rs` | 12, 13, 14, 15 (allocator), 16 | One writer. |
| `list.rs` | 17 | One writer. |
| `view.rs` | 4 (LastView), 9, 18 | One writer. |
| `resource.rs` | 4 (LastPlaced), 7 (committed/query heap), 10, 11, 19 | One writer. |
| `tests.rs`, `allocator_callback_tests.rs` | 23 | One writer; test edits serialize with the owning seam. |

A change to `common.rs` or the facade requires the full suite and the trace,
because it can affect every seam. A change to one seam file still requires the
full suite, because the facade vtable links all seams at runtime.

## 8. Acceptance for the follow-up implementation

- All eight slices land as separate commits with an `Evidence:` line.
- `cargo test -p riptide-loader` passes 239 tests after every slice.
- The 91 `hle::d3d12_xs` tests keep their names and order.
- The fake-host trace is identical to the Slice 0 baseline after every slice.
- `cargo fmt --all -- --check` and
  `cargo clippy -p riptide-loader --all-targets -- -D warnings` pass.
- `docs/evidence/INDEX.md` is regenerated and `-Check -Strict` passes.
- A fresh reviewer checks the final diff for forbidden changes: vtable slots,
  layouts, signatures, host calls and test assertions.
- The final PR is against `Nixitov:master`; it is not merged by the author.

## Appendix A: top-level item inventory and destination

Generated from the base file by the syn inventory in section 1.4. `Base lines`
is the attribute-inclusive span; `name@decl-end` starts at the declaration
keyword. `use` declarations are assigned to `facade` because the final module
imports are rebuilt per module. The two test `mod` items cover all nested test
functions and helpers.

| Base lines | Kind | Items (name@decl-end) | Destination |
| --- | --- | --- | --- |
| 22-46 | use | std :: cell :: RefCell@22, std :: collections :: { HashMap , HashSet , VecDeque }@23, std :: ffi :: c_void@24, std :: sync :: atomic :: { AtomicBool , AtomicU32 , AtomicU64 , AtomicUsize , Ordering }@25, std :: sync :: { Mutex , OnceLock }@26, std :: time :: { Duration , Instant }@27, windows_sys :: Win32 :: Foundation :: HWND@29, windows_sys :: Win32 :: System :: LibraryLoader :: { GetModuleFileNameW , GetModuleHandleW , GetProcAddress , LoadLibraryW , }@30-32, windows_sys :: Win32 :: System :: Memory :: { MEM_COMMIT , MEMORY_BASIC_INFORMATION , PAGE_GUARD , PAGE_NOACCESS , VirtualQuery , }@33-35, windows_sys :: Win32 :: System :: SystemInformation :: { GetSystemInfo , SYSTEM_INFO }@36, windows_sys :: Win32 :: System :: Threading :: GetCurrentThreadId@37, windows_sys :: Win32 :: UI :: WindowsAndMessaging :: { CreateWindowExW , DestroyWindow , WS_OVERLAPPEDWINDOW , }@38-40, riptide_render :: pso :: { ComputePipelineDesc , GraphicsPipelineDesc , PipelineDevice , RootSignatureDesc , }@42-44, super :: { HleExport , HleModule }@46 | `facade` |
| 48-53 | const | S_OK@48, S_FALSE@49, E_FAIL@50, E_INVALIDARG@51, E_NOINTERFACE@52, E_NOTIMPL@53 | `common.rs` |
| 55-67 | struct | VirtualMemory@61-67 | `device.rs` |
| 69-69 | const | _@69 | `device.rs` |
| 71-80 | fn | user_space@71-80 | `device.rs` |
| 82-104 | extern-fn | configure_virtual_memory@82-104 | `device.rs` |
| 106-115 | struct | Guid@110-115 | `common.rs` |
| 117-231 | const | IID_ID3D12_DEVICE@120-125, IID_ID3D12_COMMAND_QUEUE@126-131, IID_ID3D12_FENCE@132-137, IID_ID3D12_COMMAND_ALLOCATOR@138-143, IID_ID3D12_COMMAND_SIGNATURE@144-149, IID_ID3D12_GRAPHICS_COMMAND_LIST@150-155, IID_ID3D12_DESCRIPTOR_HEAP@156-161, IID_ID3D12_RESOURCE@162-167, IID_ID3D12_QUERY_HEAP@168-173, IID_ID3D12_HEAP@174-179, IID_ID3D12_DEVICE3@180-185, IID_ID3D12_DEVICE13@186-191, IID_IDXGI_DEVICE@192-197, IID_IUNKNOWN@198-203, IID_IDXGI_ADAPTER@204-209, IID_IDXGI_OUTPUT@210-215, IID_IDXGI_FACTORY1@216-221, E_POINTER@222, IID_ID3D12_DEVICE10@224-229, D3D_FEATURE_LEVEL_12_0@231 | `common.rs` |
| 233-244 | struct | DeviceObject@237-244 | `device.rs` |
| 246-247 | const | _@246, _@247 | `device.rs` |
| 250-252 | impl | DeviceObject@250, DeviceObject@252 | `device.rs` |
| 254-254 | struct | DeviceVTable@254 | `device.rs` |
| 256-256 | impl | DeviceVTable@256 | `device.rs` |
| 258-259 | static | DEVICE@258, DEVICE_VTABLE@259 | `device.rs` |
| 260-260 | static | DEVICE_MISSING@260 | `diagnostics.rs` |
| 262-287 | fn | note_missing@262-264, note_missing_hr@266-287 | `diagnostics.rs` |
| 289-296 | struct | CallRecord@292-296 | `diagnostics.rs` |
| 298-298 | static | CALL_HISTORY@298 | `diagnostics.rs` |
| 299-299 | const | CALL_HISTORY_LEN@299 | `diagnostics.rs` |
| 301-317 | fn | call_history@301-303, record_call@305-317 | `diagnostics.rs` |
| 319-325 | struct | LastView@320-325 | `view.rs` |
| 327-328 | static | LAST_VIEW@327, NULL_DESCRIPTORS@328 | `view.rs` |
| 330-341 | struct | LastPlaced@331-341 | `resource.rs` |
| 343-343 | static | LAST_PLACED@343 | `resource.rs` |
| 345-370 | fn | note_placed@346-370 | `resource.rs` |
| 372-379 | fn | note_view@372-379 | `view.rs` |
| 381-515 | fn | dump_32@381-392, dump_behavior@396-515 | `facade` |
| 519-656 | mod | pc@526-656 | `common.rs` |
| 658-658 | type | HostRelease@658 | `common.rs` |
| 660-671 | unsafe-fn | host_vtable@660-665, host_method@667-671 | `common.rs` |
| 673-673 | static | LEAKED_HOST_OBJECTS@673 | `common.rs` |
| 675-693 | unsafe-fn | host_release@675-693 | `common.rs` |
| 695-696 | type | HostD3D12CreateDevice@695-696 | `common.rs` |
| 698-714 | fn | host_d3d12_create_device@698-714 | `common.rs` |
| 716-732 | fn | real_device_enabled@716-723, debug_layer_enabled@725-732 | `device.rs` |
| 734-745 | const | IID_ID3D12_DEBUG@734-739, IID_ID3D12_INFO_QUEUE@740-745 | `device.rs` |
| 747-755 | struct | D3D12Message@749-755 | `device.rs` |
| 757-868 | fn | enable_debug_layer@760-792, info_queue@794-807, info_queue_count@810-819, dump_info_queue@823-868 | `device.rs` |
| 872-880 | fn | iid_text@872-880 | `common.rs` |
| 882-889 | type | HostAddRef@882, HostGetAdapterLuid@883, HostCreateDXGIFactory1@884, HostEnumAdapters1@885, HostGetDesc1@886, HostEnumOutputs@887, HostGetDisplayModeList@888-889 | `device.rs` |
| 891-922 | struct | DxgiDeviceObject@895-899, DxgiAdapterObject@904-908, DxgiOutputObject@914-918, DxgiDeviceVTable@920, DxgiAdapterVTable@921, DxgiOutputVTable@922 | `device.rs` |
| 924-926 | impl | DxgiDeviceVTable@924, DxgiAdapterVTable@925, DxgiOutputVTable@926 | `device.rs` |
| 928-931 | static | DXGI_DEVICE_TABLE@928, DXGI_ADAPTER_TABLE@929, DXGI_OUTPUT_TABLE@930, DXGI_SLOTS@931 | `device.rs` |
| 933-977 | fn | dxgi_device_table@933-943, dxgi_adapter_table@945-955, dxgi_output_table@957-967, log_dxgi_slot@969-977 | `device.rs` |
| 979-982 | fn | iid_bytes@979-982 | `common.rs` |
| 984-1208 | extern-fn | dxgi_missing@984-987, dxgi_add_ref@989-995, dxgi_device_query@997-1022, dxgi_device_release@1024-1041, dxgi_device_get_adapter@1043-1065, dxgi_adapter_query@1067-1092, dxgi_adapter_release@1094-1111, dxgi_adapter_enum_outputs@1113-1144, dxgi_output_query@1146-1171, dxgi_output_release@1173-1190, dxgi_output_get_display_mode_list@1192-1208 | `device.rs` |
| 1210-1383 | fn | dxgi_adapter_new@1210-1223, dxgi_device_new@1225-1235, dxgi_factory@1237-1255, create_dxgi_device@1257-1321, configure_host_waves@1327-1383 | `device.rs` |
| 1385-1468 | extern-fn | device_query@1385-1431, device_add_ref@1433-1443, device_release@1445-1464, device_node_count@1466-1468 | `device.rs` |
| 1470-1489 | macro | missing_device@1470-1485, macro_rules@1487, macro_rules@1488, macro_rules@1489 | `device.rs` |
| 1491-1615 | extern-fn | create_committed_resource@1497-1568, create_query_heap@1574-1615 | `resource.rs` |
| 1617-1624 | type | HostCreateRootSignature@1617-1624 | `device.rs` |
| 1626-1673 | extern-fn | create_root_signature@1629-1673 | `device.rs` |
| 1675-1678 | fn | root_signature_blobs@1675-1678 | `device.rs` |
| 1680-1691 | const | IID_ID3D12_ROOT_SIGNATURE_DESERIALIZER@1680-1685, IID_ID3D12_VERSIONED_ROOT_SIGNATURE_DESERIALIZER@1686-1691 | `device.rs` |
| 1693-1712 | struct | HostRootSignatureDesc@1694-1703, HostRootParameter@1706-1712 | `device.rs` |
| 1714-1891 | fn | dump_root_signature@1714-1818, print_root_signature_desc@1820-1891 | `device.rs` |
| 1893-1903 | struct | ConsoleComputeHead@1897-1903 | `device.rs` |
| 1905-1915 | fn | parse_compute_head@1905-1915 | `device.rs` |
| 1917-1938 | struct | ComputeShaderBytecode@1918-1921, ComputeCachedState@1924-1927, HostComputePipelineDesc@1932-1938 | `device.rs` |
| 1940-1945 | type | HostCreateComputePipelineState@1940-1945 | `device.rs` |
| 1947-2067 | struct | HostStreamOutputDesc@1948-1955, HostRenderTargetBlendDesc@1959-1971, HostBlendDesc@1974-1978, HostRasterizerDesc@1981-1993, HostStencilOpDesc@1997-2002, HostDepthStencilDesc@2005-2015, HostInputElementDesc@2018-2026, HostInputLayoutDesc@2029-2033, HostSampleDesc@2036-2039, HostGraphicsPipelineDesc@2045-2067 | `device.rs` |
| 2069-2074 | type | HostCreateGraphicsPipelineState@2069-2074 | `device.rs` |
| 2076-2149 | fn | host_blend@2076-2110, host_rasterizer@2112-2126, host_stencil@2128-2135, host_depth_stencil@2137-2149 | `device.rs` |
| 2151-2152 | struct | PipelineCreateError@2152 | `device.rs` |
| 2154-2164 | impl | PipelineCreateError@2154-2162, PipelineCreateError@2164 | `device.rs` |
| 2166-2170 | struct | HostPipelineDevice@2167-2170 | `device.rs` |
| 2172-2314 | impl | HostPipelineDevice@2172-2314 | `device.rs` |
| 2316-2345 | extern-fn | create_graphics_pipeline_state_x@2324-2345 | `device.rs` |
| 2347-2376 | fn | dump_pso57@2347-2376 | `device.rs` |
| 2378-2413 | extern-fn | create_stream@2382-2413 | `device.rs` |
| 2415-2425 | struct | StreamDesc@2416-2419, Bytecode@2422-2425 | `device.rs` |
| 2427-2894 | fn | subobject@2427-2450, probe_pso86_translation@2452-2500, stream_pipeline@2504-2743, pso_topology@2745-2753, dump_pso86@2755-2894 | `device.rs` |
| 2896-2912 | struct | InputLayoutDesc@2897-2901, InputElement@2904-2912 | `device.rs` |
| 2914-3121 | extern-fn | create_compute_pipeline_state_x@2914-3121 | `device.rs` |
| 3123-3126 | type | HostCreateView@3123, HostCreateCbv@3124, HostCreateUav@3125-3126 | `view.rs` |
| 3127-3130 | static | VIEWS_CREATED@3127, VIEWS_SKIPPED@3128, DRAWS_SKIPPED@3129, VIEW_LOGGED@3130 | `view.rs` |
| 3132-3138 | fn | log_view_function@3132-3138 | `view.rs` |
| 3140-3140 | static | VIEW_CALLS_LOGGED@3140 | `view.rs` |
| 3142-3220 | fn | log_view_call@3142-3149, host_view_resource@3151-3171, view_handle@3178-3212, cbv_probe_enabled@3214-3216, cbv_untranslated_enabled@3218-3220 | `view.rs` |
| 3222-3224 | const | D3D12_HEAP_TYPE_UPLOAD@3222, D3D12_RESOURCE_STATE_GENERIC_READ@3223, CBV_LARGEST@3224 | `view.rs` |
| 3226-3232 | struct | ConstantBufferViewDesc@3228-3232 | `view.rs` |
| 3234-3234 | const | _@3234 | `view.rs` |
| 3236-3241 | fn | constant_bytes@3239-3241 | `view.rs` |
| 3243-3252 | struct | ConstantUpload@3244-3252 | `view.rs` |
| 3254-3254 | static | CONSTANT_UPLOADS@3254 | `view.rs` |
| 3256-3541 | fn | constant_uploads@3256-3258, refresh_constant_upload@3264-3285, constant_upload@3293-3427, refresh_constant_uploads@3432-3439, log_cbv_probe@3447-3507, write_null_view@3512-3526, copy_view_to_shadow@3528-3541 | `view.rs` |
| 3543-3558 | struct | ViewEquality@3549-3558 | `view.rs` |
| 3560-3909 | fn | verify_view_equality@3560-3618, log_view@3620-3643, create_view_impl@3648-3909 | `view.rs` |
| 3911-4332 | extern-fn | create_constant_buffer_view@3913-4027, create_shader_resource_view@4030-4044, create_unordered_access_view@4050-4298, create_render_target_view@4301-4315, create_depth_stencil_view@4318-4332 | `view.rs` |
| 4334-4335 | static | PLACED_VIEWS@4334, PLACED_LOGGED@4335 | `view.rs` |
| 4337-4528 | fn | create_placed_view_impl@4343-4528 | `view.rs` |
| 4530-4562 | extern-fn | create_placed_srv@4531-4545, create_placed_uav@4548-4562 | `view.rs` |
| 4564-4578 | extern-fn | device_missing_unknown@4564-4578 | `device.rs` |
| 4580-4645 | extern-fn | register_page_pool@4584-4634, unregister_page_pool@4637-4645 | `resource.rs` |
| 4647-4657 | struct | CustomHeapProperties@4651-4657 | `resource.rs` |
| 4659-4662 | const | _@4659, D3D12_HEAP_TYPE_CUSTOM@4661, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK@4662 | `resource.rs` |
| 4664-4874 | extern-fn | get_custom_heap_properties@4667-4694, get_resource_allocation_info@4701-4780, get_resource_allocation_info2@4786-4874 | `resource.rs` |
| 4876-4885 | struct | CommandQueueDesc@4880-4885 | `queue.rs` |
| 4887-4887 | const | _@4887 | `queue.rs` |
| 4889-4900 | struct | CommandQueueDescX@4895-4900 | `queue.rs` |
| 4902-4902 | const | _@4902 | `queue.rs` |
| 4904-4922 | fn | queue_kind_name@4904-4912, host_queue_type@4917-4922 | `queue.rs` |
| 4924-4924 | type | QueueMapping@4924 | `queue.rs` |
| 4925-4925 | static | QUEUE_MAPPINGS@4925 | `queue.rs` |
| 4927-4959 | fn | log_queue_mapping@4927-4959 | `queue.rs` |
| 4961-4983 | struct | QueueObject@4964-4983 | `queue.rs` |
| 4985-4986 | const | _@4985, _@4986 | `queue.rs` |
| 4988-4988 | struct | QueueVTable@4988 | `queue.rs` |
| 4990-4990 | impl | QueueVTable@4990 | `queue.rs` |
| 4992-4992 | static | QUEUE_VTABLE@4992 | `queue.rs` |
| 4994-5000 | type | HostCreateCommandQueue@4994-4999, HostTimestampFrequency@5000 | `queue.rs` |
| 5001-5001 | type | HostQueueSignal@5001 | `common.rs` |
| 5003-5060 | extern-fn | queue_query@5003-5016, queue_add_ref@5018-5024, queue_release@5026-5047, queue_parent_device@5049-5060 | `queue.rs` |
| 5062-5079 | fn | queue_device_host@5068-5079 | `queue.rs` |
| 5081-5081 | type | HostExecuteCommandLists@5081 | `queue.rs` |
| 5083-5083 | static | SUBMITS@5083 | `queue.rs` |
| 5085-5342 | fn | wait_for_submit@5088-5139, execute_lists@5144-5290, wait_queue_idle@5296-5338, wait_submit_enabled@5340-5342 | `queue.rs` |
| 5344-5513 | extern-fn | queue_execute@5344-5357, queue_signal@5363-5395, queue_wait@5400-5406, queue_timestamp_frequency@5408-5421, queue_desc@5423-5466, queue_suspend@5468-5471, queue_resume@5473-5476, queue_copy_page_mappings_batch_x@5478-5513 | `queue.rs` |
| 5515-5540 | struct | PresentPlane@5517-5522, PresentPipeline@5524-5531, PresentState@5533-5540 | `queue.rs` |
| 5542-5565 | impl | PresentState@5542-5565 | `queue.rs` |
| 5567-5571 | struct | ReadRange@5568-5571 | `queue.rs` |
| 5573-5575 | const | D3D12_RESOURCE_STATE_COPY_DEST@5573, D3D12_RESOURCE_STATE_COPY_SOURCE@5574, D3D12_HEAP_TYPE_READBACK@5575 | `queue.rs` |
| 5577-5577 | type | HostCopyResource@5577 | `queue.rs` |
| 5579-5614 | struct | SubresourceFootprint@5581-5587, PlacedFootprint@5591-5594, TextureCopyLocation@5598-5603, Box3@5607-5614 | `queue.rs` |
| 5616-5624 | type | HostCopyTextureRegion@5616-5624 | `queue.rs` |
| 5626-5627 | const | D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX@5626, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT@5627 | `queue.rs` |
| 5629-5970 | fn | fnv1a@5629-5636, present_copy_and_readback@5641-5970 | `queue.rs` |
| 5972-5974 | macro | macro_rules@5972-5974 | `queue.rs` |
| 5976-5976 | static | PRESENTS@5976 | `queue.rs` |
| 5978-6013 | fn | create_hidden_window@5978-5998, present_plane_prefix@6000-6013 | `queue.rs` |
| 6015-6202 | extern-fn | queue_present_x@6020-6168, queue_execute_x@6170-6189, queue_missing_unknown@6191-6202 | `queue.rs` |
| 6204-6230 | fn | queue_vtable@6204-6230 | `queue.rs` |
| 6234-6249 | struct | FenceObject@6239-6249 | `queue.rs` |
| 6251-6252 | const | _@6251, _@6252 | `queue.rs` |
| 6254-6254 | struct | FenceVTable@6254 | `queue.rs` |
| 6256-6256 | impl | FenceVTable@6256 | `queue.rs` |
| 6258-6259 | static | FENCE_VTABLE@6258, FENCE_OBJECTS@6259 | `queue.rs` |
| 6261-6273 | fn | fence_registry@6261-6263, is_fence_object@6267-6273 | `queue.rs` |
| 6275-6279 | type | HostCreateFence@6275-6276, HostGetCompletedValue@6277, HostSetEventOnCompletion@6278, HostFenceSignal@6279 | `common.rs` |
| 6281-6426 | extern-fn | fence_query@6281-6294, fence_add_ref@6296-6302, fence_release@6304-6324, fence_parent_device@6326-6337, fence_completed@6339-6356, fence_set_event@6358-6373, fence_signal@6375-6394, fence_creation_flags@6396-6402, fence_gpu_address@6407-6413, fence_missing_unknown@6415-6426 | `queue.rs` |
| 6428-6442 | fn | fence_vtable@6428-6442 | `queue.rs` |
| 6444-6491 | extern-fn | create_fence@6444-6491 | `queue.rs` |
| 6495-6512 | struct | AllocatorObject@6498-6512 | `queue.rs` |
| 6514-6515 | const | _@6514, _@6515 | `queue.rs` |
| 6517-6517 | struct | AllocatorVTable@6517 | `queue.rs` |
| 6519-6519 | impl | AllocatorVTable@6519 | `queue.rs` |
| 6521-6523 | static | ALLOCATOR_VTABLE@6521, ALLOCATOR_MAPPINGS@6522, ALLOCATOR_OBJECTS@6523 | `queue.rs` |
| 6525-6543 | fn | allocator_registry@6525-6527, allocator_info@6531-6543 | `queue.rs` |
| 6545-6547 | type | HostCreateCommandAllocator@6545-6546, HostAllocatorReset@6547 | `queue.rs` |
| 6548-6548 | type | HostDeviceRemovedReason@6548 | `common.rs` |
| 6550-6561 | fn | device_removed_reason_name@6550-6561 | `diagnostics.rs` |
| 6563-6563 | static | DEVICE_REMOVED_FIRST@6563 | `diagnostics.rs` |
| 6565-6591 | fn | host_bracket_lock@6569-6577, device_reason@6582-6591 | `diagnostics.rs` |
| 6593-6605 | struct | HostCallRecord@6597-6605 | `diagnostics.rs` |
| 6607-6610 | static | HOST_CALLS@6607, HOST_CALL_SEQ@6608, HOST_CALL_BASE@6609, HOST_CALL_DUMPED@6610 | `diagnostics.rs` |
| 6612-6749 | fn | host_now_ns@6612-6617, record_host_call@6619-6644, dump_host_calls@6648-6694, is_removal_transition@6698-6700, bracket_call@6705-6729, probe_device_removed@6733-6749 | `diagnostics.rs` |
| 6751-6771 | extern-fn | get_device_removed_reason@6752-6771 | `device.rs` |
| 6773-6776 | static | FENCE_ORACLE@6773, FENCE_ORACLE_ACTIVE@6774, FENCE_ORACLE_FIRST@6775, FENCE_ORACLE_DUMPED@6776 | `diagnostics.rs` |
| 6778-6887 | fn | fence_oracle_enabled@6778-6780, device_vtable_dump@6784-6801, fence_oracle_init@6806-6835, fresh_device_reason@6840-6866, fence_oracle@6868-6887 | `diagnostics.rs` |
| 6889-6890 | static | FENCE_ORACLE_LAST@6889, FENCE_ORACLE_SEEN@6890 | `diagnostics.rs` |
| 6892-6929 | fn | fence_oracle_call@6896-6920, oracle_after_call@6927-6929 | `diagnostics.rs` |
| 6931-6945 | fn | log_allocator_mapping@6931-6945 | `queue.rs` |
| 6947-7068 | extern-fn | allocator_query@6947-6960, allocator_add_ref@6962-6968, allocator_release@6970-6990, allocator_parent_device@6992-7003, allocator_reset@7005-7025, allocator_allocation_callback@7033-7055, allocator_missing_unknown@7057-7068 | `queue.rs` |
| 7070-7081 | fn | allocator_vtable@7070-7081 | `queue.rs` |
| 7083-7174 | extern-fn | create_command_allocator@7083-7174 | `queue.rs` |
| 7176-7189 | struct | CommandSignatureDesc@7184-7189 | `queue.rs` |
| 7191-7195 | const | _@7191-7195 | `queue.rs` |
| 7197-7202 | struct | HostCommandSignature@7197-7202 | `queue.rs` |
| 7204-7247 | unsafe-fn | decode_command_signature@7209-7247 | `queue.rs` |
| 7249-7251 | const | CREATE_COMMAND_SIGNATURE_SLOT@7250, CREATE_COMMAND_SIGNATURE_LABEL@7251 | `queue.rs` |
| 7253-7259 | type | HostCreateCommandSignature@7253-7259 | `queue.rs` |
| 7261-7269 | fn | refuse_command_signature@7261-7269 | `queue.rs` |
| 7271-7342 | extern-fn | create_command_signature@7271-7342 | `queue.rs` |
| 7344-7431 | fn | create_queue_object@7347-7431 | `queue.rs` |
| 7433-7534 | extern-fn | create_command_queue@7433-7474, create_command_queue_x@7476-7534 | `queue.rs` |
| 7538-7548 | struct | CommandListDesc@7543-7548 | `list.rs` |
| 7550-7550 | const | _@7550 | `list.rs` |
| 7552-7613 | struct | DeferredWrite@7553-7557, ValueWait@7560-7565, ListObject@7572-7613 | `list.rs` |
| 7615-7618 | const | _@7615, _@7616, _@7617, _@7618 | `list.rs` |
| 7620-7620 | struct | ListVTable@7620 | `list.rs` |
| 7622-7622 | impl | ListVTable@7622 | `list.rs` |
| 7624-7634 | static | LIST_VTABLE@7624, LIST_FLAGS_LOGGED@7625, LIST_COUNT@7627, LIST_CALL_TOTAL@7628, DRAW_CALLS@7629, DISPATCH_CALLS@7630, COPY_CALLS@7631, FRAMES@7632, FIRST_LIST@7633, LIST_OBJECTS@7634 | `list.rs` |
| 7636-7648 | fn | list_objects@7636-7638, is_list_object@7642-7648 | `list.rs` |
| 7650-7660 | type | HostCreateCommandList@7650-7658, HostListClose@7659, HostListReset@7660 | `list.rs` |
| 7662-7715 | fn | describe_caller@7662-7664, log_stream_totals@7670-7687, console_list_flags_note@7693-7704, log_list_flags_once@7706-7715 | `list.rs` |
| 7717-7717 | static | LIST_TRACE@7717 | `list.rs` |
| 7718-7745 | fn | list_trace@7718-7720, list_trace_enabled@7722-7724, list_call@7726-7745 | `list.rs` |
| 7747-7768 | extern-fn | list_query@7747-7760, list_add_ref@7762-7768 | `list.rs` |
| 7770-7782 | fn | clear_native@7770-7782 | `list.rs` |
| 7784-8096 | extern-fn | list_release@7784-7809, list_parent_device@7811-7822, list_get_type@7824-7830, list_close@7832-7878, list_reset@7884-8009, list_draw@8011-8024, list_draw_indexed@8026-8039, list_dispatch@8041-8081, list_copy@8083-8096 | `list.rs` |
| 8098-8112 | type | HostSetPipelineState@8098, HostDispatch@8099, HostSetDescriptorHeaps@8100, HostSetComputeRootSignature@8101, HostSetComputeRootDescriptorTable@8102, HostSetGraphicsRootSignature@8103, HostSetGraphicsRootDescriptorTable@8104, HostSetComputeRoot32BitConstant@8105, HostSetComputeRoot32BitConstants@8106-8107, HostSetGraphicsRoot32BitConstants@8108-8109, HostRSSetViewports@8110, HostRSSetScissorRects@8111, HostOMSetBlendFactor@8112 | `list.rs` |
| 8114-8164 | fn | list_native@8114-8127, set_translated_b0@8130-8164 | `list.rs` |
| 8166-8266 | extern-fn | list_pipeline@8166-8266 | `list.rs` |
| 8268-8292 | fn | descriptor_heap_parts@8271-8292 | `list.rs` |
| 8294-8698 | extern-fn | list_heaps@8294-8369, list_compute_root@8371-8413, list_compute_table@8415-8457, list_compute_constant@8459-8494, list_compute_constants@8496-8549, list_graphics_root@8551-8587, list_graphics_table@8589-8625, list_viewports@8627-8649, list_scissors@8651-8674, list_blend@8676-8698 | `list.rs` |
| 8700-8728 | macro | missing_list@8700-8716, macro_rules@8718, macro_rules@8719, macro_rules@8720, macro_rules@8721, macro_rules@8722, macro_rules@8723, macro_rules@8724-8727, macro_rules@8728 | `list.rs` |
| 8730-8739 | struct | Barrier@8733-8739 | `list.rs` |
| 8741-8749 | const | _@8741, UAV_BARRIER@8743-8749 | `list.rs` |
| 8751-8753 | type | HostIASetPrimitiveTopology@8751, HostOMSetStencilRef@8752, HostResourceBarrier@8753 | `list.rs` |
| 8755-8764 | fn | host_topology@8758-8764 | `list.rs` |
| 8766-8828 | extern-fn | list_topology@8766-8802, list_stencil@8804-8828 | `list.rs` |
| 8830-8843 | fn | emit_uav_barrier@8830-8843 | `list.rs` |
| 8845-8866 | extern-fn | list_barrier_group@8845-8866 | `list.rs` |
| 8868-8886 | fn | list_sync@8868-8886 | `list.rs` |
| 8888-8924 | extern-fn | list_sync_top@8888-8905, list_sync_bottom@8907-8924 | `list.rs` |
| 8926-8927 | type | HostClearRenderTargetView@8926-8927 | `list.rs` |
| 8929-8936 | struct | ClearRect@8931-8936 | `list.rs` |
| 8938-8941 | const | _@8938, D3D12_RESOURCE_STATE_COMMON@8940, D3D12_RESOURCE_STATE_RENDER_TARGET@8941 | `list.rs` |
| 8943-9097 | extern-fn | list_clear_rtv@8947-9097 | `list.rs` |
| 9099-9128 | fn | record_write@9099-9128 | `list.rs` |
| 9130-9168 | extern-fn | list_write32@9130-9148, list_write64@9150-9168 | `list.rs` |
| 9170-9251 | fn | readable@9170-9188, read_value@9190-9203, wait_met@9205-9224, record_wait@9226-9251 | `list.rs` |
| 9253-9289 | extern-fn | list_wait_value@9253-9270, list_wait_value64@9272-9289 | `list.rs` |
| 9291-9346 | fn | apply_writes@9291-9319, check_waits@9321-9346 | `list.rs` |
| 9348-9368 | extern-fn | list_ignored_state@9351-9368 | `list.rs` |
| 9370-9422 | fn | list_probe_slot@9373-9422 | `list.rs` |
| 9424-9520 | extern-fn | list_probe_44@9424-9434, list_probe_126@9435-9445, list_probe_47@9446-9456, list_probe_48@9457-9467, list_probe_50@9468-9478, list_probe_70@9479-9489, list_probe_75@9490-9500, list_missing_unknown@9502-9520 | `list.rs` |
| 9522-9586 | fn | list_vtable@9522-9586 | `list.rs` |
| 9588-9764 | extern-fn | create_command_list_x@9588-9764 | `list.rs` |
| 9768-9778 | struct | DescriptorHeapDesc@9773-9778 | `view.rs` |
| 9780-9780 | const | _@9780 | `view.rs` |
| 9782-9790 | struct | DescriptorHeapPlacement@9787-9790 | `view.rs` |
| 9792-9794 | const | _@9792, DESCRIPTOR_HEAP_SHADER_VISIBLE@9794 | `view.rs` |
| 9796-9812 | struct | DescriptorHeapObject@9801-9812 | `view.rs` |
| 9814-9834 | struct | HeapRecord@9819-9834 | `common.rs` |
| 9836-9836 | static | HEAP_REGISTRY@9836 | `view.rs` |
| 9838-9864 | fn | heap_registry@9838-9840, register_heap@9842-9847, unregister_heap@9849-9854, heap_for_handle@9856-9864 | `view.rs` |
| 9866-9868 | static | RTV_RESOURCES@9868 | `view.rs` |
| 9869-9871 | fn | rtv_resources@9869-9871 | `view.rs` |
| 9873-9876 | static | RTV_WORDS@9876 | `view.rs` |
| 9877-9879 | fn | rtv_words@9877-9879 | `view.rs` |
| 9881-9887 | struct | ScratchRtv@9881-9887 | `view.rs` |
| 9889-9889 | impl | ScratchRtv@9889 | `view.rs` |
| 9891-9891 | static | SCRATCH_RTV@9891 | `view.rs` |
| 9893-9956 | fn | scratch_rtv@9896-9956 | `view.rs` |
| 9958-9960 | static | RTV_STATES@9960 | `view.rs` |
| 9961-9963 | fn | rtv_states@9961-9963 | `view.rs` |
| 9965-9966 | const | _@9965, _@9966 | `view.rs` |
| 9968-9968 | struct | DescriptorHeapVTable@9968 | `view.rs` |
| 9970-9970 | impl | DescriptorHeapVTable@9970 | `view.rs` |
| 9972-9977 | static | DESCRIPTOR_HEAP_VTABLE@9972, DESCRIPTOR_HEAPS@9973, DESCRIPTOR_HEAP_CAPPED@9974, DESCRIPTOR_CPU_HANDLES@9975, DESCRIPTOR_GPU_HANDLES@9976, DESCRIPTOR_INCREMENT_LOGGED@9977 | `view.rs` |
| 9979-9986 | type | HostCreateDescriptorHeap@9979-9984, HostDescriptorIncrement@9985, HostHeapHandle@9986 | `view.rs` |
| 9988-9996 | fn | descriptor_kind_name@9988-9996 | `view.rs` |
| 9998-10126 | extern-fn | heap_query@9998-10011, heap_add_ref@10013-10019, heap_release@10021-10038, heap_parent_device@10040-10051, heap_desc@10053-10059, heap_cpu_start@10061-10081, heap_gpu_start@10083-10113, heap_missing_unknown@10115-10126 | `view.rs` |
| 10128-10140 | fn | heap_vtable@10128-10140 | `view.rs` |
| 10142-10175 | extern-fn | get_descriptor_handle_increment_size@10145-10175 | `view.rs` |
| 10177-10180 | const | HOST_VIEW_HEAP_CAP@10180 | `view.rs` |
| 10182-10189 | fn | descriptor_host_count@10182-10189 | `view.rs` |
| 10191-10432 | extern-fn | create_descriptor_heap@10195-10432 | `view.rs` |
| 10434-10451 | fn | query_mbi@10434-10451 | `common.rs` |
| 10455-10474 | struct | ResourceDesc@10460-10474 | `resource.rs` |
| 10476-10481 | const | _@10476, _@10477, _@10478, _@10479, _@10480, _@10481 | `resource.rs` |
| 10483-10492 | struct | ResourceDesc1@10489-10492 | `resource.rs` |
| 10494-10494 | const | _@10494 | `resource.rs` |
| 10496-10506 | enum | ResourceClass@10497-10506 | `resource.rs` |
| 10508-10530 | fn | resource_class@10508-10530 | `resource.rs` |
| 10532-10536 | const | TARGET_STAND_INS@10536 | `resource.rs` |
| 10538-10580 | fn | target_stand_in@10538-10543, depth_stand_in@10548-10550, is_target@10554-10556, is_depth_resource@10561-10563, host_view_format@10568-10580 | `resource.rs` |
| 10582-10587 | const | MAX_VIEW_WORDS@10587 | `resource.rs` |
| 10589-10827 | fn | host_view_width@10589-10636, console_view_width@10640-10642, widen_view_desc@10649-10673, texture_bytes@10677-10703, console_bytes_per_texel@10705-10711, target_allocation_note@10715-10729, log_target_allocation@10734-10749, host_resource_desc@10751-10795, placed_resource_desc@10803-10816, legacy_state@10818-10827 | `resource.rs` |
| 10829-10843 | struct | ResourceAllocationInfo@10831-10834, AllocationInfo1@10839-10843 | `resource.rs` |
| 10844-10844 | const | _@10844 | `resource.rs` |
| 10846-10855 | struct | HeapProperties@10849-10855 | `resource.rs` |
| 10857-10859 | const | _@10857, D3D12_HEAP_TYPE_DEFAULT@10858, D3D12_HEAP_FLAG_NONE@10859 | `resource.rs` |
| 10861-10869 | struct | QueryHeapDesc@10865-10869 | `resource.rs` |
| 10871-10871 | const | _@10871 | `resource.rs` |
| 10873-10942 | type | HostCreateCommittedResource@10873-10882, HostCreateQueryHeap@10886-10891, HostCreateCommittedResource3@10895-10907, HostQueryInterface@10909-10910, HostAllocationInfo@10911-10917, HostOpenExistingHeap@10918-10919, HostOpenExistingHeap1@10920-10926, HostCreatePlacedResource@10927-10936, HostResourceGpuAddress@10937, HostResourceMap@10938-10939, HostResourceUnmap@10940, HostResourceHeapProperties@10941-10942 | `resource.rs` |
| 10944-10956 | struct | ResourceObject@10947-10956 | `resource.rs` |
| 10958-10959 | const | _@10958, _@10959 | `resource.rs` |
| 10961-10965 | static | RESOURCE_REGISTRY@10965 | `resource.rs` |
| 10967-11037 | fn | resource_registry@10967-10969, register_resource@10971-10979, unregister_resource@10981-10986, resource_at@10988-11006, resource_containing@11012-11037 | `resource.rs` |
| 11039-11039 | struct | ResourceVTable@11039 | `resource.rs` |
| 11041-11041 | impl | ResourceVTable@11041 | `resource.rs` |
| 11043-11049 | static | RESOURCE_VTABLE@11043, RESOURCE_MBI_LOGGED@11044, RESOURCES_PLACED@11045, RESOURCES_GPU_LOCAL@11046, RESOURCES_REFUSED@11047, RESOURCE_BYTES@11048, DEBUG_COPIES@11049 | `resource.rs` |
| 11051-11072 | extern-fn | resource_query@11051-11064, resource_add_ref@11066-11072 | `resource.rs` |
| 11074-11074 | static | RETIRED_HOST_RESOURCES@11074 | `resource.rs` |
| 11076-11085 | fn | retire_host_resource@11081-11085 | `resource.rs` |
| 11087-11227 | extern-fn | resource_release@11087-11109, resource_parent_device@11111-11122, resource_map@11124-11150, resource_unmap@11152-11170, resource_desc@11172-11178, resource_gpu_address@11180-11193, resource_heap_properties@11195-11214, resource_missing_unknown@11216-11227 | `resource.rs` |
| 11229-11458 | fn | resource_vtable@11229-11243, refuse_placement@11245-11264, refuse_backing@11266-11285, finish_resource@11287-11315, create_gpu_local_resource@11320-11458 | `resource.rs` |
| 11460-11460 | static | COMMITTED3_FALLBACKS@11460 | `resource.rs` |
| 11462-11614 | extern-fn | create_committed_resource3@11476-11614 | `resource.rs` |
| 11616-12011 | fn | pool_probe_enabled@11618-11620, pool_end_deviation@11627-11635, xmem_committed@11637-11642, log_placement_probe@11645-11656, create_placed_resource_impl@11663-12011 | `resource.rs` |
| 12013-12025 | extern-fn | create_placed_resource_x@12015-12025 | `resource.rs` |
| 12029-12031 | const | FRAME_ORIGIN@12029, FRAME_TOKEN_ON_TIMEOUT@12030, FRAME_DEFAULT_US@12031 | `device.rs` |
| 12033-12038 | struct | FrameClock@12033-12038 | `device.rs` |
| 12040-12051 | static | FRAME_CLOCK@12040, FRAME_LAST@12041, FRAME_OFFSET_US@12042, FRAME_SCHEDULES_LOGGED@12043, FRAME_WAITS@12044, FRAME_LIST_LOGGED@12045, FRAME_BASE_LISTS@12047, FRAME_BASE_CALLS@12048, FRAME_BASE_DRAWS@12049, FRAME_BASE_DISPATCHES@12050, FRAME_BASE_COPIES@12051 | `device.rs` |
| 12053-12125 | fn | frame_interval_from_us@12053-12058, frame_slot@12060-12062, frame_last@12064-12066, next_frame_tick@12071-12091, log_frame_stream@12096-12120, frame_count@12123-12125 | `device.rs` |
| 12127-12276 | extern-fn | set_frame_interval@12130-12158, schedule_frame_event@12163-12190, wait_frame_event@12195-12251, get_frame_statistics@12255-12276 | `device.rs` |
| 12278-12447 | fn | runner_at@12278-12286, device_vtable@12288-12360, device@12362-12371, create_device_with@12373-12447 | `facade` |
| 12449-12456 | extern-fn | create_device@12449-12456 | `facade` |
| 12460-12463 | const | CONSOLE_ROOT_SIGNATURE_FLAGS@12463 | `device.rs` |
| 12465-12467 | static | ROOT_SIG_LOGGED@12465, ROOT_SIG_CONSOLE_FLAGS@12466, PSO_CALLS@12467 | `device.rs` |
| 12469-12472 | fn | mask_root_signature_flags@12470-12472 | `device.rs` |
| 12474-12475 | type | HostSerializeVersionedRootSignature@12474-12475 | `device.rs` |
| 12477-12517 | fn | host_serialize_versioned_root_signature@12477-12505, desc_readable@12507-12517 | `device.rs` |
| 12519-12526 | const | USER_LIMIT@12521, TITLE_POINTER_NULL@12523, TITLE_POINTER_OUTSIDE_USER_RANGE@12524, TITLE_POINTER_UNREADABLE@12525, TITLE_SPAN_OVERFLOW@12526 | `common.rs` |
| 12528-12549 | fn | title_pointer@12531-12542, title_span@12546-12549 | `common.rs` |
| 12551-12597 | extern-fn | serialize_versioned_root_signature@12555-12597 | `device.rs` |
| 12599-12617 | fn | module@12599-12617 | `facade` |
| 12619-15270 | mod | tests@12620-15270 | `tests.rs` |
| 15272-15880 | mod | allocator_callback_tests@15273-15880 | `allocator_callback_tests.rs` |

## Appendix B: fake-host functions to instrument in Slice 0

These are the 29 test host callbacks. Each gets one `fake_call("<label>")` at
entry. `host_get` is the unsafe DXGI output callback installed at host slot 8;
the three `hostile_*` functions are the new probe helpers; `call_queue_slot` is
a naked trampoline, not a host callback, and is excluded. The labels are fixed
so a moved function does not change the trace.

| Base line | Test host fn | Location | Trace label |
| --- | --- | --- | --- |
| 12767 | `signature_test_host_create` | `command_signature_slot_refuses_bad_records_before_checking_for_a_host` | `signature.host_create` |
| 13084 | `fake_queue_frequency` | `the_console_queue_description_is_the_documented_layout` | `queue_desc.frequency` |
| 13091 | `fake_queue_signal` | `the_console_queue_description_is_the_documented_layout` | `queue_desc.signal` |
| 13201 | `fake_queue_execute` | `console_queue_slot_18_writes_the_host_timestamp_frequency` | `slot18.execute` |
| 13270 | `fake_topology` | `a_submit_runs_only_closed_known_lists` | `submit.topology` |
| 13275 | `fake_stencil` | `a_submit_runs_only_closed_known_lists` | `submit.stencil` |
| 13280 | `fake_barrier` | `a_submit_runs_only_closed_known_lists` | `submit.barrier` |
| 13357 | `fake_clear` | `a_met_wait_passes_and_an_unmet_wait_is_named` | `wait.clear` |
| 13370 | `fake_transition` | `a_met_wait_passes_and_an_unmet_wait_is_named` | `wait.transition` |
| 13652 | `fake_allocation` | `a_placed_view_copy_writes_only_the_32_byte_slot` | `placed_view.allocation` |
| 13670 | `fake_cbv` | `a_placed_view_copy_writes_only_the_32_byte_slot` | `placed_view.cbv` |
| 13684 | `fake_uav` | `a_placed_view_copy_writes_only_the_32_byte_slot` | `placed_view.uav` |
| 14191 | `fake_release` | `console_slot_127_calls_create_committed_resource3_in_order` | `create3.release` |
| 14194 | `fake_gpu_address` | `console_slot_127_calls_create_committed_resource3_in_order` | `create3.gpu_address` |
| 14197 | `fake_qi` | `console_slot_127_calls_create_committed_resource3_in_order` | `create3.qi` |
| 14215 | `fake_create3` | `console_slot_127_calls_create_committed_resource3_in_order` | `create3.create` |
| 14362 | `fake_gpu_address` | `console_slot_127_falls_back_to_committed_resource_in_common` | `fallback.gpu_address` |
| 14365 | `fake_absent` | `console_slot_127_falls_back_to_committed_resource_in_common` | `fallback.absent` |
| 14374 | `fake_create` | `console_slot_127_falls_back_to_committed_resource_in_common` | `fallback.create` |
| 14496 | `fake_gpu_address` | `create_committed_resource_forwards_and_wraps_the_host_resource` | `commit.gpu_address` |
| 14499 | `fake_create` | `create_committed_resource_forwards_and_wraps_the_host_resource` | `commit.create` |
| 14607 | `fake_create` | `create_query_heap_forwards_the_host_object` | `query_heap.create` |
| 14774 | `fake_allocation` | `allocation_for_a_format_86_target_is_computed_from_the_stand_in` | `format86.allocation` |
| 14837 | `fake_rtv` | `a_format_86_target_view_carries_the_stand_in` | `format86.rtv` |
| 14963 | `host_get` | `console_output_slot_21_maps_to_host_display_modes` | `dxgi_output.host_get` |
| 15079 | `hostile_heaps_host` | `mod tests` | `hostile.heaps` |
| 15087 | `hostile_pipeline_host` | `mod tests` | `hostile.pipeline` |
| 15092 | `hostile_probe_host` | `mod tests` | `hostile.probe` |
| 15319 | `fake_removed` | `the_bracket_names_the_call_that_flips_the_reason` | `bracket.removed` |


## Appendix C: baseline commands

The evidence file records the full output of:

```powershell
git fetch upstream
git log -1 --format='%H %ci %s' upstream/master
(Get-Item crates/riptide-loader/src/hle/d3d12_xs.rs).Length
[System.IO.File]::ReadAllLines((Resolve-Path crates/riptide-loader/src/hle/d3d12_xs.rs)).Count
git hash-object crates/riptide-loader/src/hle/d3d12_xs.rs
cargo test --color never -p riptide-loader -- --list
cargo test --color never -p riptide-loader
pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
```
