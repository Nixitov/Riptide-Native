# N1 memory budget (#67)

`AddressSpace::new()` still uses the uncapped `Default` profile. Use
`AddressSpace::with_budget(MemoryBudget::low_memory())` to select `LowMemory`.
`usage()` reports the profile and the usage and cap for each resource.

| Resource | Default (12 GB target) | LowMemory (8 GB target) | Source |
| --- | ---: | ---: | --- |
| Physical pages (64 KiB each) | Unbounded | 114,688 (7 GiB) | ADR 0003 records 114,096 pages across all three boot allocations. The 6,345-page ring pool is part of that total. A 7 GiB cap leaves 1 GiB for other uses in the nominal 8 GiB envelope. |
| Alias pages | Unbounded | 262,144 | ADR 0003 records 29,801 ring aliases. The cap also covers the conservative upper bound of 214,704 non-zero map entries across boot, ring, and scatter. Aliases do not add physical backing. |
| Staging bytes | Unbounded | 268,435,456 (256 MiB) | Initial policy: reserve up to one quarter of the 1 GiB outside the physical pool for staging. ADR 0007 section 2 requires a cap but does not specify a value. |
| Shader directory entries | Unbounded | 2,097,152 (16 MiB at 8 bytes per entry) | ADR 0002 describes this starting directory layout. The cap allows one full directory. |

Unbounded is reported as `u64::MAX`; this does not remove address or page
number limits. Physical usage counts only pages from `allocate_physical`, not
private virtual commits. Each physical page with `n` mappings uses `max(n - 1, 0)`
alias slots. Both `map` and `alias` check the final alias count before changing
any mapping, including when the request replaces an existing mapping. A
`BudgetExceeded` error does not change usage or mapping state.

N2 staging and N3 directory consumers can use the reserve and release hooks to
report usage. The hooks do not allocate storage. N4/N5 can log `usage()` with
`Profile::name()`. No loader code or profile selection changed.

**UNVERIFIED on 8 GB hardware.** These are limits for the model, not a total
residency estimate or performance result. No GPU or title ran for this check.

## RED

```text
$ cargo test -p riptide-mem --test budget
error[E0432]: unresolved imports `riptide_mem::BudgetResource`, `riptide_mem::MemoryBudget`
error[E0599]: no associated function or constant named `with_budget` found for struct `AddressSpace`
error[E0599]: no variant named `BudgetExceeded` found for enum `MemError`
exit=101

$ cargo test -p riptide-mem --test budget aliases_charge
test aliases_charge_duplicate_mappings_and_failed_replacements_are_atomic ... FAILED
assertion `left == right` failed
  left: 0
 right: 1
exit=101

$ cargo test -p riptide-mem --test budget
error[E0599]: no method named `reserve_staging` found for struct `AddressSpace`
error[E0599]: no method named `reserve_directory_entries` found for struct `AddressSpace`
exit=101
```

## GREEN and other checks

Linux x86_64, Rust 1.98.1; `CARGO_TARGET_DIR=/arboretum/riptide-membudget-target`.
The property test compares the four reported counts and the mapping state with
an independent model for 64 seeds and 200 steps per budget. It runs both
profiles and a small budget that exercises rejection paths without allocating
GiBs of backing.

```text
$ cargo test -p riptide-mem
test result: ok. 3 passed; 0 failed
test accounting_rejects_overflow_and_over_release ... ok
test a_physical_request_crossing_the_cap_changes_nothing ... ok
test aliases_charge_duplicate_mappings_and_failed_replacements_are_atomic ... ok
test both_profiles_run_the_same_sequence_until_a_cap_is_hit ... ok
test randomized_budget_usage_matches_model ... ok
test result: ok. 5 passed; 0 failed
test result: ok. 17 passed; 0 failed
test result: ok. 1 passed; 0 failed
test result: ok. 1 passed; 0 failed
exit=0

$ cargo clippy -p riptide-mem --all-targets -- -D warnings
Finished `dev` profile [unoptimized + debuginfo]
exit=0

$ cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
Checking riptide-loader v0.0.0
Finished `dev` profile [unoptimized + debuginfo]
exit=0

$ cargo fmt --all -- --check
exit=0

$ cargo build --locked
Compiling riptide-loader v0.0.0
Finished `dev` profile [unoptimized + debuginfo]
exit=0
```

The Windows check is a cross-target Clippy run on Linux, not a native Windows
test run. No hosted CI ran for this local branch.
