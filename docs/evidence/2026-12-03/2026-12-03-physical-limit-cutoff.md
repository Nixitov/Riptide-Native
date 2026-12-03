# Physical page allocation cutoff tests

Status: **model test coverage**.

The `riptide-mem` tests exercise the initial physical frame (`0x10_0000`),
the final valid page index, rejection beyond that index with the available
capacity reported, and reuse of a freed final frame. The capacity test sets the
allocator cursor directly; it does not allocate the full physical page pool.

Verification:

- `cargo test -q -p riptide-mem`
- `cargo clippy -q -p riptide-mem --all-targets -- -D warnings`
- `cargo fmt --all -- --check`
