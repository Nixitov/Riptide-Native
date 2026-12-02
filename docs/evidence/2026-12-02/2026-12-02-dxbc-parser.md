# Offline DXBC/XDAT parser (#69, claim #74)

The 49th compute PSO has a console DXIL layout. The existing
[pre-pass](2026-12-02-shader-prepass.md) detects a console-only intrinsic before
the host reads its bitcode. This change does not modify that pre-pass or add
shader translation.

## Format and result

`riptide_dxbc::Container::parse` takes a byte slice. It reports the DXBC size,
digest and parts, the DXIL versions and bitcode range, the optional XDAT
prefix and entries, and the optional `xbop` range. All ranges and error offsets
start at the first byte of the input. The parser reads the digest as-is; it
does not check the checksum, and a successful parse does not prove integrity.

The DXIL header stores the bitcode offset relative to the inner `DXIL` tag.
The console fixture puts the DXIL payload at byte 60, the tag at payload
`+0x08`, and `0x68` in the offset field. Thus `0x08 + 0x68 = 0x70`
from the payload start, and the parser reports byte range `172..180` for the
synthetic eight-byte bitcode. The reported shader starts at the same relative
position but has 24,804 bytes of bitcode.

The parser checks the XDAT entry table before it reads any entries. It gets
the `xbop` range from entry kind `0x0a` and checks the record's tag. It does
not search for the tag inside an unrelated blob or decode the compiler
options. Format sources: the reference translator `dxbc.rs:1-11,69-111`,
`dxil.rs:1-15,78-133`, and `native.rs:3-12,66-68,501-519`.

## Verification

- RED: `cargo test -p riptide-dxbc --test container parses_console_layout_with_bounded_compiler_options`
  failed against the parser stub. The overlap regression also failed before
  the parser checked intersecting ranges.
- GREEN: `cargo test -p riptide-dxbc` passed all seven integration tests.
  These include every strict truncation of the console fixture, 8,192
  deterministic random or mutated inputs, and exact error kinds and offsets.
- `cargo clippy -p riptide-dxbc --all-targets -- -D warnings` passed.
- `CARGO_TARGET_DIR=/arboretum/riptide-dxbc-target cargo clippy --workspace --target x86_64-pc-windows-gnu --all-targets -- -D warnings`
  passed.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.

All fixtures are synthetic. No title data or LLVM calls were used.
