command: TMPDIR=/arboretum cargo test --locked --offline -p riptide-texture
date: 2026-12-04
host: Linux; no title or GPU
result: RED: 25 unit tests passed and five failed. GREEN: 31 unit tests and 11 integration tests passed.

# Texture layout validation errors (#595, claim #616)

Implementation: `d4951ad411c49a6fcbc62937e6f25bb82f29c9d4`.

```sh
TMPDIR=/arboretum cargo test --locked --offline -p riptide-texture
TMPDIR=/arboretum cargo fmt -p riptide-texture -- --check
TMPDIR=/arboretum cargo clippy --locked --offline -p riptide-texture --all-targets -- -D warnings
git diff --check HEAD^ HEAD
```

The test and Clippy commands ran in build slots through
`/home/quaternion/.local/bin/resource-queue`.

## Test results

- RED (`build-64b208af`, exit 101): Before the fix, zero width, three-byte
  elements, block factor 4 on a 1D texture, 16 samples, and 17 mips all returned
  `invalid texture description or coordinates` instead of distinct diagnostics.
- GREEN (`build-a9340770`, exit 0): 42 tests passed (31 unit and 11 integration).
  The five cases assert `InvalidExtent`, `InvalidElementSize`,
  `InvalidBlockCompression`, `InvalidSampleCount`, and `InvalidMipCount`,
  respectively, and their `Display` messages. A separate test checks
  `UnsupportedDimension` for a 1D texture with a height greater than one and a
  known swizzle that a 3D texture does not support.
- The format check, strict Clippy (`build-9764a98c`), and the implementation
  diff check passed.

## Compatibility

`Layout::new` accepts the same layouts as before. `Error::Invalid` and its
display message remain unchanged for out-of-range mips, slices, and coordinates
in offset and copy operations (`crates/riptide-texture/src/lib.rs:708` and `:842`).

The loader maps `Error::Unsupported` to `E_NOTIMPL` and other errors to
`E_INVALIDARG` with a wildcard (`crates/riptide-loader/src/hle/xg.rs:377`).
The render test calls `Layout::new` without matching `Error`
(`crates/riptide-render/tests/gpu_barrier_readback.rs:370`). The repository has
no known downstream exhaustive match. The new variants in the public enum
are a source compatibility break for external exhaustive matches.

The generated evidence index was not updated or checked.
