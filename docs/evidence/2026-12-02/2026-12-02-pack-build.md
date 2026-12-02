# N3: build a pack from a census

Refs #81. This command packs existing blobs. It does not translate shaders,
create host pipeline objects, or test GPU output.

## Run

```sh
cargo run -p riptide-pack --bin pack-build -- \
  --census input.census --blobs translated --out frame.hsh --report coverage.txt
```

If `--report` is absent, the command writes the report to stdout. Use separate
paths for the input census, input blobs, output pack, and output report. The
command exits zero if it writes the pack and reports the results, even when a
pipeline misses. Invalid arguments, invalid census data, and I/O or pack
validation errors give a nonzero exit status.

## Census and blobs

The census is UTF-8 text. Use `pipeline <id> <graphics|compute|mesh>` followed
by one or more `stage <stage> <source-hash> <flags>` lines. Use a unique
printable ASCII token for each pipeline ID. Separate fields with whitespace.
Blank lines and full-line `#` comments are ignored, except for
[named scan notes](2026-12-02-census-notes.md). Stage names are `VS`, `PS`, `CS`,
`GS`, `HS`, `DS`, `MS`, and `AS`. Do not repeat a stage within one pipeline.
The kind labels the pipeline; the stage lines specify what to check.

Use a 64-digit hex BLAKE3 hash of the source container. The blob directory must
exist. Each blob's filename is the lowercase source hash without an extension.
Use hex byte pairs for canonical key flags, or `-` for empty flags. The pack
key uses the decoded 32 source hash bytes and the decoded flags, not the
hex text. The directory provides one blob per source hash. Stages and flags
can give the same blob different pack keys.

## Coverage

The report header shows whether the census has notes for scan omissions.
`coverage: complete` means no such notes were present. It does not mean each
declared stage has an entry.

A pipeline hits when all of its declared stages have entries. A miss lists
each failed stage and its reason:

- `BlobMissing`: supply a translated blob for the source hash.
- `EmptyBlob`: replace the zero-byte file with a translated blob.
- `UnsupportedStage`: supply front-end support for `HS`, `DS`, `GS`, or `AS`.
  This build does not put these stages in the pack, even if a file exists.

A pipeline that misses can still contribute the stages that hit. Stage entries
count unique stored keys. Hits and misses count stage references in the census.
`no entries` means the pack stores no keys for the stage; it does not say that
the census contains no references to the stage.

## Synthetic run

Input: [`pack-build.census`](../../../crates/riptide-pack/tests/fixtures/pack-build.census).
The tests and this run use `DXIL-vs`, `DXIL-cs`, and `DXIL-ms` as opaque blobs at
hashes with 64 repeats of `1`, `2`, and `4`, respectively. There is no file for
`3`. The file for `5` is empty.

```text
root hash: 6990fd94b8740367ceda88caef3fe7ce09037015b0d8e8343ff562383da39201
pack size bytes: 308
coverage: complete

stage entries hits misses
VS 1 2 0
PS 0 0 1 no entries
CS 1 2 1
GS 0 0 0 no entries
HS 0 0 1 no entries
DS 0 0 0 no entries
MS 1 1 0
AS 0 0 1 no entries

pipeline kind outcome
dispatch compute Hit
  CS key c7e90a8f9a6deb0279b6be8c793ce34146b3606cd1a05e0797ce671efae6fc8d
dispatch_alias compute Hit
  CS key c7e90a8f9a6deb0279b6be8c793ce34146b3606cd1a05e0797ce671efae6fc8d
draw graphics Miss PS:BlobMissing
  VS key 69c835193363c4a7f77d60edc7f8459bfba6931b976d3bc9f12d24a8aab97b61
  PS key 6af2b07fb0672b7635db143ebb4341537875b906a4b16669f0968f2ed88dcb2b
empty compute Miss CS:EmptyBlob
  CS key 9b1a4f62e6511f6e23cce51aee5a35abefc0deb2f90f6a6bbf2c1c11d8244b18
hull graphics Miss HS:UnsupportedStage
  VS key 69c835193363c4a7f77d60edc7f8459bfba6931b976d3bc9f12d24a8aab97b61
  HS key 0d441d6435354fc8bf847412719e459d5f81627a36236376a4b427b66689ddb1
mesh mesh Miss AS:UnsupportedStage
  MS key d604c563465fb064a8cb0446855dbe21d8eaa79dd5dd4c532d4559ea312283f1
  AS key 64b74d42a90ec95dfaf639e3ee15aa04158cc1e15eb85aefcfcde35ab56c7fe7

load time ns: 5300
```

Both runs exited zero. `cmp` found identical pack bytes and report text after
removing the `load time ns` line. The pack SHA-256 was
`af57ee116f65f5ffbb5519b5c269775e923bc9b529e4140596598ff49e8c50cb`.
Load time includes reading and validating the written file. It does not
measure driver load time.

## Test evidence

Each new test was added before its implementation. The focused test failed to
compile first: the census types, the report module, and then the binary target
were absent. After each implementation, the corresponding test passed.

Local checks passed:

- `cargo test -p riptide-pack`: 19 tests.
- `cargo clippy -p riptide-pack --all-targets -- -D warnings`
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
- `cargo fmt --all -- --check`
- `cargo build --locked`
- Local Linux CI commands: `cargo check --workspace --locked`,
  `cargo test --locked --workspace --exclude riptide-loader`, and
  `cargo clippy --locked --workspace --exclude riptide-loader --all-targets -- -D warnings`.
  Two existing tests that require local captures were ignored as marked.
