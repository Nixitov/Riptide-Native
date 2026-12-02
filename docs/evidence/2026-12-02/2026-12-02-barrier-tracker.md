# Offline resource barrier tracker

Refs #71 and #76. These checks used synthetic resources and commands. They did not
use a GPU or title data. The loader is unchanged.

## Behavior

- `crates/riptide-render/src/barrier.rs:25` defines the supported native state
  masks. Read flags can combine, but a write flag must stand alone.
  `COMMON` and `PRESENT` are both zero and match only zero.
- `crates/riptide-render/src/barrier.rs:118` describes transition, UAV, and
  aliasing barriers. A device adapter must convert the descriptions to native
  barriers. The tracker does not implement split transitions or implicit state
  promotion and decay.
- `crates/riptide-render/src/barrier.rs:295` processes one event at a time.
  Strict mode returns `MissingBarrier` if a use needs a transition. Auto mode
  inserts a whole-resource transition for a uniform `ALL_SUBRESOURCES` use or
  individual transitions as needed. An explicit transition must match the tracked
  before state of each selected subresource. The tracker drops and counts a
  matching no-op transition.
- `crates/riptide-render/src/barrier.rs:365` treats each UAV use as a write and
  inserts a UAV barrier before a write that overlaps a pending write to the same
  resource. An explicit UAV barrier also orders pending writes. The counters
  record emitted barriers, redundant transitions, and uses that needed a
  transition.

API sources, checked 2026-12-02:
[D3D12 resource state values](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_states)
and [D3D12 read/write state rules](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12#readwrite-resource-state-restrictions).

## Verification

Rust 1.98.1 on Linux. `CARGO_TARGET_DIR=/arboretum/riptide-barrier-target`
for all Cargo checks.

- RED: `cargo test -p riptide-render --test barrier` exited 101 with E0432
  (`could not find barrier in riptide_render`) before the module existed.
- GREEN: `cargo test -p riptide-render` passed 21 tests, including the 10 new
  cases in `crates/riptide-render/tests/barrier.rs`.
- `cargo clippy -p riptide-render --all-targets -- -D warnings` exited 0.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
  exited 0. This was a cross-target check, not a Windows runtime test.
- `cargo fmt --all -- --check` and `cargo build --locked` both exited 0.

Local logs: `/arboretum/riptide-barrier-target/{red,green,checks}.log`.
