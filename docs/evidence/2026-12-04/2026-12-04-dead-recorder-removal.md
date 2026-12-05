command: cargo test -p riptide-loader
date: 2026-12-04
host: Windows; Rust toolchain from rust-toolchain.toml; no GPU; no title
result: The dead record/submit slice is deleted; cargo test -p riptide-loader passes 232 unit tests (236 across targets) after removing 27 dead tests, and fmt, clippy and the reference search pass.
title: Remove the dead loader record/submit slice (#463)

# Remove the dead loader record/submit slice (#463)

## Why the slice was dead

`crates/riptide-loader/src/hle/record.rs:30` and
`crates/riptide-loader/src/hle/submit.rs:26` carried `#![allow(dead_code, ...)]`.
No live code imported either module: the only references were `hle/mod.rs` and
the two modules' mutual `use` and test paths. The live vtable has its own path:

- `d3d12_xs.rs:7572` `ListObject` owns the host list, the `closed` flag and the
  per-list allocator.
- `d3d12_xs.rs:7832` `list_close` sets `closed` after a successful host `Close`.
- `d3d12_xs.rs:7884` `list_reset` clears it after a successful host `Reset`.
- `d3d12_xs.rs:5144` `execute_lists` validates and submits the registered
  closed lists.
- `d3d12_xs.rs:6020` `queue_present_x` presents through the live swapchain
  path.

`record.rs` and `submit.rs` were unreachable, so deleting them changes no
vtable slot, host call order, or ABI. The live draw slots remain stubs at
`d3d12_xs.rs:8011`; this slice did not change them.

## Before and after

Before, with the dead slice:

```text
$ cargo test -p riptide-loader
     running 259 tests
     test result: ok. 259 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.25s
     running 3 tests
     test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
     running 1 test
     test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Doc-tests riptide_loader
     test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

After deleting `record.rs`, `submit.rs` and their two `mod` lines:

```text
$ cargo test -p riptide-loader
     running 232 tests
     test result: ok. 232 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.24s
     running 3 tests
     test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
     running 1 test
     test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Doc-tests riptide_loader
     test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

The 27 removed tests are the 19 `hle::record::tests` and 8
`hle::submit::tests` functions. The live `d3d12_xs` tests, including
`a_submit_runs_only_closed_known_lists` and `a_present_requires_a_direct_queue`,
remain and pass. Output above is filtered to the `running` and `test result`
lines.

## Gates

```text
$ cargo fmt --all -- --check
EXIT=0
(no output)

$ cargo clippy -p riptide-loader --all-targets -- -D warnings
    Checking riptide-loader v0.0.0
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.69s
EXIT=0
```

## Reference search

The acceptance command was run after the deletion:

```text
$ rg -n "record\.rs|submit\.rs|RECORDER" crates/riptide-loader/src
(no output; exit 1)

$ rg -l "record\.rs|submit\.rs|RECORDER" docs
docs\decisions\0001-reuse-or-rewrite.md
docs\ARCHITECTURE.md
docs\evidence\INDEX.md
docs\evidence\2026-12-03\2026-12-03-ir-replay-seed.md
docs\evidence\2026-12-02\2026-12-02-list-record.md
docs\evidence\2026-12-02\2026-12-02-host-submit.md
docs\evidence\2026-12-02\2026-12-02-translator-replay-detiling.md
```

No source match remains. The `docs` matches are the reference translator's own
`replay/record.rs` (`ARCHITECTURE.md`, decision 0001 and the translator
evidence), the generated INDEX command for the dated 2026-12-02 submit
evidence, and dated evidence that records the slice as it existed then. The
2026-12-03 seed note now says the files were removed and points here. The
2026-12-02 notes are historical records, not live instructions.

## Evidence index

PowerShell 7 is not on this shell's default PATH; the run prepended
`C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows`.

```text
$ pwsh -NoProfile -File tools/evidence-index.ps1
wrote docs/evidence/INDEX.md (264 entries; 0 missing dates)
EXIT=0

$ pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
EXIT=0
```

## Scope

`crates/riptide-loader/src/hle/d3d12_xs.rs` was not edited. The live
`execute_lists`/`ListObject` submit path, `queue_present_x`, the vtable and the
host call order are unchanged. No new recorder behavior was wired. TDD was not
needed because no live behavior changed; the existing suite and the reference
search are the regression proof.
