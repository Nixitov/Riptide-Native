# Offline RGBA8 frame comparison

Refs #131 and #130. These checks use synthetic frames. They do not use a GPU or
title data. They do not verify an actual N4 readback.

## Comparison

`crates/riptide-render/src/compare.rs:54` checks the dimensions and both
buffer layouts before it compares pixels. It returns `DimensionMismatch`,
`ZeroSize`, `PitchTooSmall`, `ShortBuffer`, or `Overflow` for invalid input.
The minimum buffer size is `(height - 1) * pitch + width * 4`. The two pitches
can differ, and the last row need not include padding.

The comparison hashes each image's active row bytes with BLAKE3. It also checks
the pixel bytes for exact equality, counts the differing pixels, and gives their
zero-based bounds with exclusive right and bottom edges. PSNR is
`10 * log10(255^2 / MSE)`, where MSE is the mean squared error across all four
channels, including alpha. Exact matches give positive infinity.

## Example

Put two 16-byte files in the same directory. Set all bytes in `a.raw` to zero.
In `b.raw`, set byte 7 (zero-based) to 255 and all other bytes to zero. Run
from the repository root with paths to those files:

```sh
cargo run --locked --quiet -p riptide-render --example frame_compare -- a.raw b.raw --width 2 --height 2 --pitch 8 --threshold-db 12
```

```text
exact=false hash_a=e572dff82304700b856a555ac3a4558d0df3646a3727816500270a93c66aac1e hash_b=114b841a171f34d4b6477dae673fb6bb11052395ff76016f7ab6fa609784508d psnr_db=12.041200 differing_pixels=1 diff_bbox=1,0,2,1
```

This command exited 0 because the PSNR is above 12 dB. Without a threshold,
only an exact match exits 0. A non-match exits 1 and an error exits 2. Add
`--pitch-b P2` if the second file has a different row pitch.

## Verification

Rust 1.98.1 on Linux. `CARGO_TARGET_DIR=/arboretum/riptide-fcmp-target`
for all Cargo commands.

- RED: `cargo test -p riptide-render --test compare` exited 101 before the
  module existed, then exited 101 on the PSNR and differing-pixel assertions
  before those metrics were implemented.
- RED: `cargo test -p riptide-render --test frame_compare_cli` exited 101
  before the example target existed.
- GREEN: `cargo test -p riptide-render` passed 49 tests, including four
  comparison tests and one example integration test.
- `cargo clippy -p riptide-render --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
  passed as a cross-target check. No Windows runtime test was run.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.

Local logs: `/arboretum/riptide-fcmp-target/{red-api,red-metrics,red-cli,checks,sample}.log`.
