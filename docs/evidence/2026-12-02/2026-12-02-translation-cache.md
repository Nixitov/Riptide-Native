# Translation cache: offline evidence

Date: 2026-12-02. Claim #75, issue #70. Base: `ad03ae4`.
The tests used synthetic source and translated bytes only. No device or title
data was used.

`TranslationCache` uses the same BLAKE3 hash as pack blobs. `get` returns
`None` on a miss. `lookup` returns `CacheMiss` with the source hash. Each call
counts one hit or miss. `put` rejects an empty translation and does not replace
an existing translation. An identical repeat succeeds. The put counters
include all input bytes, but only a new entry increases the stored byte count.
The cache does not persist entries or change the pack format.

## RED and GREEN

- `cargo test -p riptide-pack --test cache` first failed to compile because the
  cache API did not exist. The lookup test then passed: two hits, one named miss.
- The focused tests failed before each fix: the cache accepted conflicting
  bytes, accepted an empty blob, and left the put counters at zero. The final
  counter test shows five puts, 19 input bytes, and nine stored bytes.
- `cargo test -p riptide-pack`: pass (16 tests, including four cache tests).
- `cargo clippy -p riptide-pack --all-targets -- -D warnings`: pass.
- `cargo fmt --all -- --check`: pass.
- `cargo build --locked -p riptide-pack` and `cargo build --locked`: pass.
