command: cargo test -p riptide-pack
date: 2026-12-04
host: Windows 11 x64; Rust 1.98.1; PowerShell 7.6.2; no GPU; no title
result: Empty and comment-only censuses fail with NoPipelines ("no pipelines"), pack-build exits 1 without writing a pack, and the real fixture still builds with coverage complete; all 30 riptide-pack tests pass.
title: Reject a census with no pipelines (#835, claim #837)

# Reject a census with no pipelines (#835, claim #837)

`Census::parse` accepted empty input and returned `Ok` with no pipelines. `pack-build`
then wrote a valid empty pack and reported `coverage: complete`, so a scanner that found
nothing looked like a complete build.

## Change

- `crates/riptide-pack/src/census.rs:167` adds `CensusError::NoPipelines` with the
  message `no pipelines`.
- `crates/riptide-pack/src/census.rs:261` returns it when the input declared no
  pipeline.
- `crates/riptide-pack/src/census.rs:171` documents the new requirement.
- `crates/riptide-pack/tests/pack_build.rs:120` and `:134` are the regression tests.
- `crates/riptide-dxbc/tests/shader_census.rs:245` updates the one consumer test that
  expected a note-only scan to parse as an empty census.

`Pack`, `PackBuilder`, `build_pack`, and the pack format are unchanged. Only a parsed
census requires a pipeline, so `PackBuilder::default().build()` still produces an
explicitly empty pack for tests.

## Before

The new tests failed against the unmodified library:

```text
thread 'census_rejects_input_without_pipelines' panicked at crates\riptide-pack\tests\pack_build.rs:127:42:
a census without pipelines must fail: Census { pipelines: [], notes: [] }

thread 'cli_rejects_a_census_without_pipelines_and_writes_no_pack' panicked at crates\riptide-pack\tests\pack_build.rs:155:9:
assertion `left == right` failed: ""
  left: Some(0)
 right: Some(1)
```

The CLI exited 0 for an empty census and wrote a pack.

## Comment-only census fails by name and writes no pack

Reproduction with a synthetic blob directory and the built CLI:

```powershell
$root = 'C:\Users\Usuario\AppData\Local\Temp\opencode\riptide-835-demo'
$blobs = Join-Path $root 'blobs'
$comment = Join-Path $root 'comment-only.census'
[IO.File]::WriteAllText($comment, "# notes only`n")
& target\debug\pack-build.exe --census $comment --blobs $blobs --out (Join-Path $root 'empty.hsh')
```

```text
EMPTY_CENSUS_EXIT=1
EMPTY_CENSUS_STDERR=pack-build: no pipelines
EMPTY_PACK_EXISTS=False
```

`Census::parse("")`, `Census::parse("# notes only\n")`, and a note-only input all return
`CensusError::NoPipelines`, checked by `census_rejects_input_without_pipelines`. The CLI
test also passes `--report` and `--manifest` and confirms that neither is written.

## The real fixture still builds

```powershell
& target\debug\pack-build.exe --census crates\riptide-pack\tests\fixtures\pack-build.census `
    --blobs $blobs --out (Join-Path $root 'fixture.hsh') --report (Join-Path $root 'fixture-report.txt')
```

```text
FIXTURE_EXIT=0
FIXTURE_PACK_BYTES=308
coverage: complete
pipeline kind outcome
dispatch compute Hit
draw graphics Miss PS:BlobMissing
empty compute Miss CS:EmptyBlob
hull graphics Miss HS:UnsupportedStage
mesh mesh Miss AS:UnsupportedStage
```

The fixture keeps its deliberate misses (missing PS blob, empty CS blob, unsupported
HS/AS stages). `coverage: complete` means the scan was complete; it does not mean every
stage resolved.

## An explicitly empty pack is still buildable

```powershell
cargo test -p riptide-pack accepts_an_empty_pack_and_empty_blobs -- --exact
```

```text
test accepts_an_empty_pack_and_empty_blobs ... ok
```

## Gates

```powershell
cargo test -p riptide-pack
cargo fmt --all -- --check
cargo clippy -p riptide-pack --all-targets -- -D warnings
cargo test -p riptide-dxbc --test shader_census names_limits_and_rejects_directories -- --exact
```

```text
tests\cache.rs: 4 passed
tests\pack.rs: 8 passed
tests\pack_build.rs: 10 passed
tests\pack_runtime.rs: 3 passed
tests\validation.rs: 5 passed
30 passed, 0 failed

cargo fmt --all -- --check: exit 0
cargo clippy -p riptide-pack --all-targets -- -D warnings: exit 0
test names_limits_and_rejects_directories ... ok
```

## Evidence gates

Run after the commit:

```powershell
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.ps1 -Check -Strict
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both exit 0.
