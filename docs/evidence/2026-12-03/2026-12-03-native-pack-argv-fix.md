command: cargo test -q -p riptide-render

# Native pack argument dispatch (#472)

The merge probe now consumes the first argument only if it is `--merge`.
The dispatcher tests check both single-entry paths, zero defaults, one and two
optional key values, merge selection, and status 2 for malformed arguments.
Before the fix, the two-path test got usage, and the test with an optional
value got the output path as input and the value as output.

## CLI checks

Use the checked-in host DXBC fixture to test argument dispatch without game
data or a GPU. It is neither a native container nor an existing pack, so the
commands stop after dispatch and do not write an output file.

```sh
export TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-argv-target CARGO_NET_OFFLINE=true
fixture=crates/riptide-dxbc/tests/fixtures/ps_6_0.dxbc
output=/arboretum/riptide-argv-no-output.pack
cargo run -p riptide-render --bin native_pack -- "$fixture" "$output"
cargo run -p riptide-render --bin native_pack -- "$fixture" "$output" 0x7 19
cargo run -p riptide-render --bin native_pack -- --merge "$output" "$fixture" "$fixture"
cargo run -p riptide-render --bin native_pack -- "$fixture" "$output" nope
```

- Both valid single-entry forms reported `NATIVE-PACK translate` for the
  input path and returned 1, with no usage message.
- The merge form reported `NATIVE-PACK open` for the existing pack path,
  followed by `invalid pack magic`, and returned 2.
- The malformed key argument reported `NATIVE-PACK invalid key argument`
  and returned 2 before translation.

## Offline gates

| Command | Result |
| --- | --- |
| `cargo test -q -p riptide-render` | 103 passed; GPU tests not run |
| `cargo clippy -q -p riptide-render --all-targets -- -D warnings` | Pass |
| `cargo clippy -q --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | Pass |
| `cargo fmt --all -- --check` | Pass |
| `cargo build --locked -q` | Pass |
| `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check` | Pass after regeneration |
