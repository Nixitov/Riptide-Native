# ExecuteIndirect host list

2026-12-02. Scope: [#89](https://github.com/Nixitov/Riptide-Native/issues/89),
claimed in [#95](https://github.com/Nixitov/Riptide-Native/issues/95).

`riptide_render::indirect_exec` checks the signature, byte offsets, and
buffer ranges before it calls `IndirectList::execute_indirect`. The list
gets the original handles, maximum count, and offsets. The argument buffer
must fit `stride * max_count` bytes at the given offset, even when the call
has a count buffer. A maximum count of zero passes the same metadata checks
and executes no commands.

The host clamps the count buffer value to the maximum, as specified by
[D3D12 ExecuteIndirect][d3d12]. The optional
`execute_indirect_with_contents` path rejects a CPU snapshot count above the
maximum. When the snapshot passes the checks, this path decodes the records
with `indirect::decode` and forwards the same host call. It does not read
GPU memory. There is no loader wiring, recorder integration, or submission.

[d3d12]: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-executeindirect

## Verification

On Linux with Rust 1.98.1:

- RED: `cargo test -p riptide-render --test indirect_exec forwards_all_four_kinds_with_and_without_a_count_buffer`
  failed with `E0432` before the module existed.
- RED: `cargo test -p riptide-render --test indirect_exec` failed because
  the forwarding-only implementation accepted an invalid stride.
- RED: `cargo test -p riptide-render --test indirect_exec contents` failed
  with `E0432` and `E0599` before the strict contents API existed.
- GREEN: `cargo test -p riptide-render` passed 40 tests. The eight new tests
  use a fake list and synthetic inputs. They include a seeded 4,096-iteration
  no-panic test and check that rejected calls never reach the list.
- `cargo clippy -p riptide-render --all-targets -- -D warnings`: passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  passed. This did not run Windows tests.
- `cargo fmt --all -- --check` and `cargo build --locked`: passed.

No title data or GPU was used.
