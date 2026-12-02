date: 2026-12-02
host: Linux x86-64, Rust 1.98.1, no GPU
result: All 25 texture tests pass. The synthetic decode covers eight modes, RGBA8, BC1, and BC7. The 64 KiB R_X profile also matches five sets of Mesa addrlib results. The profile is UNVERIFIED against console hardware.

# N4: Texture layout and detiling (#68)

`riptide-texture` computes plane size and alignment, mip and slice position,
tail placement, and element addresses. It copies between tiled memory and
linear rows without changing padding. The crate has no dependencies and no
renderer or loader integration. The workspace `crates/*` glob and the Linux
CI commands that exclude only `riptide-loader` include this crate without
configuration changes.

## Coverage

- Copies: linear, 256 B S/D, 4 KiB S/D, 64 KiB S/D, and single-sample 2D
  64 KiB R_X with the explicit RB+ 16-pipe, 8-packer, 256-byte interleave
  profile and a surface pipe-bank XOR value. The profile comes from
  `gfx10SwizzlePattern.h`, entries 40–44 of
  `GFX10_SW_64K_R_X_1xaa_RBPLUS_PATINFO`. It is an assumption for console
  data, **UNVERIFIED against console hardware**. The API does not select it
  by default.
- Formats: DXGI mappings from the reference translator (`texture.rs:830-959`),
  including 1/2/4/8/16-byte uncompressed elements, BC1–BC7 blocks of 8 or
  16 bytes, and separate depth and stencil data planes. Compression metadata
  planes are not included. Unknown format IDs and swizzle numbers return
  `UnsupportedFormat` and `UnsupportedSwizzle`.
- The other known XOR modes and MSAA support layout only. Coordinates and
  copies return `Unsupported` for these configurations.

## Reference decodes

The slow Rust oracle computes placement from the addrlib rules, then evaluates
each output address bit from the RB+ coordinate table or equation. It does not
use the crate's layout metadata, address helper, input-axis lookup tables, or
run-copy loop. The test covers each copy mode at 519 × 271 texels, ten mips,
and three array slices with odd linear row pitches. The active tiled bytes are
a function of their addresses; padding has a fixed sentinel. It compares
detiled buffers byte for byte (including untouched row padding) and retiles
into a sentinel-filled buffer for exact equality with the tiled input. It also
checks that each active byte has a distinct address.

A separate check uses five golden tuples from Mesa addrlib at
`be9c2e25f1bd4fd32be5face7e0bd7ec4fd16919` (MIT; see `NOTICE`).
A standalone C++17 harness built the sources in `src/amd/addrlib` and used
`AddrCreate` with engine `0xD`, Navi family `0x8f`, revision `0x28`, and
`gbAddrConfig = 0x304`. It asked `Addr2ComputeSurfaceInfo` for size and first
tail mip and `Addr2ComputeSurfaceAddrFromCoord` for each active element,
with `pipeBankXor = 0x89`, one sample and one fragment. For BC1 and BC7 the
address call takes extents rounded up to elements. The harness hashed the
64-bit little-endian offsets with FNV-1a in mip, slice, row, column order.
The test stores only the tuples for 1/2/4/8/16-byte elements, not the harness
or Mesa sources. These are software reference results, not measured console
addresses. No title data was used.

## Checks

- RED: `cargo test -p riptide-texture --test reference_decode` failed with
  `E0432` before the API existed. With a stub R_X equation, the unit suite
  passed (23 tests) and both integration tests failed. The decode expected
  byte 690432 at mip 0, slice 0, coordinate (0,0); the stub returned 655360.
  The Mesa vectors also rejected the wrong pipe/packer table group even when
  the Rust oracle used that same group.
- GREEN: `cargo test -p riptide-texture`: 23 unit and 2 integration tests
  passed.
- `cargo clippy -p riptide-texture --all-targets -- -D warnings`: passed.
- `cargo check --workspace --locked`, `cargo test --locked --workspace
  --exclude riptide-loader`, and `cargo clippy --locked --workspace --exclude
  riptide-loader --all-targets -- -D warnings`: passed locally; two existing
  title-dependent tests were ignored. Hosted CI was not run.
- `CARGO_TARGET_DIR=/arboretum/riptide-detile-target cargo clippy --workspace
  --all-targets --target x86_64-pc-windows-gnu -- -D warnings`: passed.
- `cargo fmt --all -- --check` and `cargo build --locked`: passed.
