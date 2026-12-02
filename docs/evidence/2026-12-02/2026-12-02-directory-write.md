# N1: stream the shader directory to a writer (#146, claim #147)

Date: 2026-12-02.

`Directory::write_to(&self, w: &mut impl std::io::Write) -> std::io::Result<()>`
streams the same little-endian two-`u32` entries (`backing + 1`, page base
offset; `(0, 0)` for a hole) in virtual page order through a fixed 4 KiB
stack buffer, flushing each full buffer via `write_all` before filling the
next. `serialize()` is now a thin wrapper that calls `write_to` into a
`Vec<u8>`, keeping its signature and all existing callers unchanged.

The encoding, the 2^37 address ceiling, and the budget accounting are
unchanged. The 4 KiB buffer is a multiple of the 8-byte entry size, so
entries never straddle a flush boundary.

## RED / GREEN

RED: `cargo test -p riptide-mem --test directory` failed with four
`E0599: no method named write_to` errors before the implementation was added.
The four existing directory tests compiled and would have passed.

GREEN: all 8 directory tests pass after the implementation.

## Peak RSS comparison

Binary: `crates/riptide-mem/examples/directory_write_bench.rs`, debug build.
Layout: two committed pages (address 0 and `2^37 - 1`); 2,097,152 entries
total. Measured with `/usr/bin/time -v` on Linux x86-64.

| Mode | Peak RSS |
|---|---:|
| `serialize` (Vec allocation) | 21,000 KiB (~20.5 MiB) |
| `write_to(sink())` (stack buffer only) | 4,748 KiB (~4.6 MiB) |

`serialize` allocates a second 16 MiB `Vec<u8>` next to the 16 MiB entries
vector, giving roughly 32 MiB live at once. `write_to` into `sink()` holds
only the entries vector and the 4 KiB stack buffer, reducing peak RSS by
approximately 16 MiB (~77%).

## Checks

Passed on base `a964e23` (feat/directory-write):

```sh
cargo test -p riptide-mem
cargo clippy -p riptide-mem --all-targets -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked
```

No device, title data, native Windows run, or hardware budget test was used.
