# ExecuteIndirect argument decoding

2026-12-02. Scope: [#82](https://github.com/Nixitov/Riptide-Native/issues/82),
an offline step for N4 in `docs/PLAN.md`.

`riptide_render::indirect` decodes single-argument draw, indexed draw, compute
dispatch, and mesh dispatch records. `ArgumentKind::try_from` maps console
type 105 to `Dispatch`. The decoder reads little-endian fields and preserves
the signed base vertex. It checks stride and offset alignment, the 32-bit
record span, and the buffer size. The span includes stride padding and uses
the smaller of the supplied count and `max_count`. The caller supplies the
count value; the decoder checks only the alignment of its optional offset.

The summary counts indexed and non-indexed draws together, and counts compute
and mesh dispatches separately. It does not update the stream counters in
[#3](https://github.com/Nixitov/Riptide-Native/issues/3). There is no loader
wiring, recording, submission, title data, or frame replay.

Reference: the reference translator, `list.rs:2143-2180` and
`indirect.rs:424-449,2484-2502`. See `NOTICE`.

## Verification

With the repository's pinned Rust toolchain on Linux:

- RED: `cargo test -p riptide-render indirect::tests` exited 101 with `E0432`
  because the new tests imported the decoder API before it existed.
- GREEN: the same command passed 11 tests. These use synthetic buffers and
  include a seeded 4,096-iteration no-panic test.
- `cargo test -p riptide-render`: 32 passed.
- `cargo clippy -p riptide-render --all-targets -- -D warnings`: passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  passed. This did not run Windows tests.
- `cargo fmt --all -- --check` and `cargo build --locked`: passed.

The Linux CI commands also passed locally: `cargo check --workspace --locked`,
`cargo test --locked --workspace --exclude riptide-loader`, and
`cargo clippy --locked --workspace --exclude riptide-loader --all-targets -- -D warnings`.
The workspace tests left the two title-dependent tests ignored. Hosted CI did
not run on this branch.
