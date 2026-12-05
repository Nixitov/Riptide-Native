command: cargo test --locked -p riptide-verify --test verify random_bytes_never_panic
date: 2026-12-04
host: Windows 11 Pro 10.0.26200 x64; Rust 1.98.1 MSVC; no GPU or game data used
result: the focused test passes, both verify entry points reject at least one arbitrary slice without panicking, and the valid CS fixture still verifies
title: Deterministic arbitrary-container no-panic pass for riptide-verify (#852, claim #860)

# Deterministic arbitrary-container no-panic pass for riptide-verify (#852, claim #860)

`riptide-verify` composes the DXBC container, DXIL program, metadata and PSV0
parsers. Its tests covered fixtures and hand-mutated containers, but no
arbitrary-byte pass reached both public entry points.

## Change

`crates/riptide-verify/tests/verify.rs` adds `random_bytes_never_panic`:

- a fixed-seed 64-bit LCG, with the same constants as
  `crates/riptide-dxbc/tests/random.rs` and `crates/riptide-dxil/tests/random.rs`;
- 1024 slices of 32 to 256 bytes; even cases start with `DXBC` and every fourth
  case declares its length, so the pass covers input with and without the magic;
- each slice goes to `verify` and `verify_with_psv0` inside `catch_unwind`;
- the test fails with the case number and bytes if either entry point panics,
  fails if either entry point accepts all 1024 slices, and asserts that the
  valid `CS` fixture still verifies through both entry points.

No production code, dependency, GPU or game file is involved. The seed is
constant, so a failing case is reproducible from the case number alone.

## Commands and output

Focused test:

```powershell
cargo test --locked -p riptide-verify --test verify random_bytes_never_panic
```

```text
running 1 test
test random_bytes_never_panic ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 28 filtered out; finished in 0.00s
```

Full test file:

```powershell
cargo test --locked -p riptide-verify --test verify
```

```text
test result: ok. 28 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.27s
```

Formatting:

```powershell
cargo fmt --all -- --check
```

Exited 0 with no output.

Clippy:

```powershell
cargo clippy -p riptide-verify --all-targets -- -D warnings
```

```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.48s
```

## Evidence gates

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

## Limits

The pass sends arbitrary bytes, so most slices fail in the container layout
before reaching DXIL module parsing. Deeper parser paths remain covered by the
parser crates' own arbitrary-byte tests and by the existing hand-mutated
containers in this file.
