# Shader census console XDAT (#308, claim #313)

The census now selects the console-aware parser when a candidate contains an
XDAT tag. The strict parser remains the default for candidates without XDAT.
The synthetic 112-byte XDAT layout produces a CS census row whose key is the
BLAKE3 hash of the complete source container. The offline pack-build regression
resolves that key to its blob. A malformed XDAT entry remains a named scanner
error.

## Commands and outputs

```sh
CARGO_TARGET_DIR=/arboretum/riptide-census-target cargo test -p riptide-dxbc
```

Pass: all crate tests, including
`scans_console_xdat_and_builds_a_pack_by_source_hash` and
`malformed_console_xdat_reports_named_error`.

```sh
CARGO_TARGET_DIR=/arboretum/riptide-census-target cargo clippy -p riptide-dxbc --all-targets -- -D warnings
CARGO_TARGET_DIR=/arboretum/riptide-census-target cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
CARGO_TARGET_DIR=/arboretum/riptide-census-target cargo fmt --all -- --check
CARGO_TARGET_DIR=/arboretum/riptide-census-target cargo build --locked
```

Pass: both Clippy commands completed with no warnings; formatting check
completed with no diff; locked workspace build completed successfully.
