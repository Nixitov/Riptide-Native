command: cargo test -p riptide-loader --lib hle::xmem::tests
date: 2026-12-03
host: Windows 11 x86_64-pc-windows-msvc; Rust 1.98.1; no GPU, no title
result: xmem physical free/section failure reclaim: red on both bugs, green after the two fixes; full riptide-loader suite, fmt and clippy clean.

# xmem physical free and section-failure reclaim (#461, #465)

Two defects in `crates/riptide-loader/src/hle/xmem.rs`:

- #461 `xmem_free_physical_pages` removed frames from `physical().pages`
  before `space().free_physical` validated the request. A duplicate, unknown
  or still-mapped frame made the model reject the free after the backing was
  already removed, so a later map of the same frame failed.
- #465 `xmem_allocate_physical_pages` budgeted physical pages, then returned 0
  when `CreateFileMappingW` failed without returning the pages to the budget.

The fix validates and frees in the model first, removes backing only on
success, and releases the budgeted pages on the section-failure path. The
section failure is injectable in test builds. The physical tests now start
from an empty model, because the host can reuse an address a previous test
reserved.

## Red, before the fix

The section failure is forced through the test hook. `XMEM-MAP unknown
frame=0x100040` is the rejected free having already removed the backing.

```text
XMEM-MAP unknown frame=0x100040 at=0x100020000 index=0 state=state=0x2000 protect=0x0 type=0x20000
thread 'hle::xmem::tests::a_rejected_free_keeps_the_section_for_a_later_map' panicked at
assertion `left == right` failed: the section survives a rejected free
  left: 0x0
 right: 0x100020000
thread 'hle::xmem::tests::a_failed_section_returns_the_budgeted_pages' panicked at
assertion `left == right` failed: the budgeted pages return when the section cannot be created
  left: 1
 right: 0
test result: FAILED. 12 passed; 2 failed; 0 ignored; 0 measured; 227 filtered out; finished in 0.00s
```

## Green, after the fix

Command:

```sh
cargo test -p riptide-loader --lib hle::xmem::tests
```

Output:

```text
running 14 tests
test hle::xmem::tests::a_failed_section_returns_the_budgeted_pages ... ok
test hle::xmem::tests::a_rejected_free_keeps_the_section_for_a_later_map ... ok
test hle::xmem::tests::a_valid_free_removes_the_section ... ok
...
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 227 filtered out; finished in 0.00s
```

The physical tests touch process-wide state, so the module was run 30 times in
a row to check the model reset removed the intermittent `a_live_view` model
reservation failure.

```text
runs=30 failures=0
```

## Full crate gate

Command:

```sh
cargo test -p riptide-loader
```

Output:

```text
test result: ok. 241 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.25s
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

Command:

```sh
cargo fmt --all -- --check
```

Output: no diff; exit 0.

Command:

```sh
cargo clippy -p riptide-loader --all-targets -- -D warnings
```

Output: `Finished`; exit 0.
