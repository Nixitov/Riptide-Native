command: cargo test -q -p riptide-shader

# RTHS array count bounds

Refs #460. The RTHS decoder checks each user data, sampler, static sampler,
and indexed view count against the remaining bytes before it reserves space.
The check uses the record size in the pack format, not the size in memory.

## Regression tests

The new test sets each count to `u32::MAX` in a separate otherwise empty
RTHS entry. Each decode must return `PackError::Truncated`. The existing
round-trip test checks all decoded fields and the bytes after re-encoding.
The existing test for an entry with its last byte missing is unchanged.

Before the fix, the new test aborted on the first case with
`memory allocation of 85899345900 bytes failed` (exit 134) when run in the
Linux test binary with a 2 GiB virtual-memory limit (`ulimit -v 2097152`).
After the fix, all four cases passed under the same limit.

## Offline checks

```sh
export TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-rthscnt-target CARGO_NET_OFFLINE=true
cargo test -q -p riptide-shader
cargo clippy -q -p riptide-shader --all-targets -- -D warnings
cargo clippy -q --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked -q
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

All six checks exited with status 0 on Linux with Rust 1.98.1. The shader
tests reported 181 passed, 0 failed, and 2 ignored. The evidence index was
up to date.
