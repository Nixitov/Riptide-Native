title: Native pack merge fails closed on failed or mismatched rows (#735, claim #774)
command: cargo test -p riptide-render --test native_pack
result: A failed or mismatched manifest row now exits 1 and writes no pack by default; --allow-partial reproduces the historical partial pack and successful merges keep identical bytes.

# Native pack merge fails closed on failed or mismatched rows (#735, claim #774)

**Result.** `native_pack --merge-manifest` now exits 1 and does not write the
output pack when any row fails (missing container, translate error, verifier
error, add error) or its computed key differs from the manifest's expected key.
The summary line still reports `merged`, `failed`, `mismatch` and `duplicate`.
`--allow-partial` is the explicit opt-out: it writes the historical partial
pack and exits 0. `--help` documents the flag and the failure rule.

**Baseline.** Before this change `merge_manifest` counted `failed`/`mismatch`
but always built and wrote the pack, and `run` returned `ExitCode::SUCCESS`.
That is the row loop the issue cites as
`crates/riptide-render/src/bin/native_pack.rs:394-489` on PR #500. #499 shipped
`merged=2679 failed=3` as green.

**Stack.** `--merge-manifest` is from PR #500 (`research/483-pso-gap`,
`f30b344`), which is not in `upstream/master`. This change is stacked on that
branch; the successful path and pack bytes are unchanged.

**Change.**

- `crates/riptide-render/src/bin/native_pack.rs`: the row loop classifies each
  manifest row as merged, duplicate, failed or mismatch; `failed > 0` or
  `mismatch > 0` closes the merge unless `--allow-partial` is present. The gate
  runs after the summary line and before `std::fs::write`, so a closed merge
  leaves the output path untouched. The verifier and translator are passed to
  the row classifier as closures, which lets the verifier-failure path run
  offline without a game container.
- `crates/riptide-render/tests/native_pack.rs`: two synthetic compute
  containers built in the test (not game data) drive the binary through a
  missing row, a key mismatch, a successful add and the opt-out. The successful
  pack is compared byte-for-byte with the pre-existing `--merge` path.

## Tests

```text
cargo test -p riptide-render --test native_pack -- --test-threads=1
running 6 tests
test help_documents_the_partial_opt_out ... ok
test merge_manifest_key_mismatch_fails_closed ... ok
test merge_manifest_missing_container_fails_closed ... ok
test merge_manifest_success_keeps_the_pack_bytes_and_exits_zero ... ok
test merge_output_aliasing_existing_or_container_is_refused ... ok
test single_input_output_alias_is_refused_before_reading ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

| Test | Behavior proven |
| --- | --- |
| `merge_manifest_missing_container_fails_closed` | A manifest whose only row names a missing file exits 1 and prints `failed=1`; the output is absent. With `--allow-partial` it exits 0 and writes the existing pack bytes. |
| `merge_manifest_key_mismatch_fails_closed` | A row with a wrong expected key exits 1 and prints `mismatch=1`; the output is absent. With `--allow-partial` it exits 0 and writes the existing pack bytes. |
| `verifier_failure_row_is_counted_and_closes_the_merge` | The row classifier turns a verifier error into `failed=1`; `merge_exit` returns 1 by default and 0 with the opt-out. The test injects the verifier error through the same closure the binary uses, because the repository cannot carry a game container that fails the real verifier. |
| `merge_manifest_success_keeps_the_pack_bytes_and_exits_zero` | A successful row exits 0. Its pack is byte-identical to the `--merge` baseline and to the `--allow-partial` run. |
| `help_documents_the_partial_opt_out` | `--help` exits 0 and names `--merge-manifest`, `--allow-partial`, the nonzero exit and the unwritten pack. |
| alias tests | The existing input/output alias refusal still exits 2 before reading. |

The binary unit tests also cover the argument parser and the gate:

```text
cargo test -p riptide-render --bin native_pack
running 13 tests
test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

## Manual transcript

The synthetic containers are written to `%TEMP%\np735-manual`; the existing
pack is built from `a.xsc` with the single-entry mode.

```text
NATIVE-PACK manifest read missing line 1: ... (os error 2)
NATIVE-PACK manifest merged=0 failed=1 mismatch=0 duplicate=0 pack=1422 path=out.hsh
NATIVE-PACK manifest not written: failed=1 mismatch=0; pass --allow-partial to reproduce the partial pack
missing default exit=1 output=False

NATIVE-PACK manifest key mismatch ... expected=deadbeef computed=1144f81287a06b64f524941e141327ae50dc5e238bb4fb4725a23adf57b6c197
NATIVE-PACK manifest merged=0 failed=0 mismatch=1 duplicate=0 pack=1422 path=out-mismatch.hsh
NATIVE-PACK manifest not written: failed=0 mismatch=1; pass --allow-partial to reproduce the partial pack
mismatch default exit=1 output=False

NATIVE-PACK manifest merged=1 failed=0 mismatch=0 duplicate=0 pack=2800 path=merged.hsh
success default exit=0
NATIVE-PACK manifest merged=1 failed=0 mismatch=0 duplicate=0 pack=2800 path=merged-partial.hsh
success opt-out exit=0
NATIVE-PACK merged entries=1 pack=2800 path=baseline.hsh
merge baseline exit=0
```

The three successful outputs are byte-identical:

```text
SHA256 086D0A2D0FE1870D85A975CA6A77C230060EFB4E910E22330F80F1DA771723EF merged.hsh
SHA256 086D0A2D0FE1870D85A975CA6A77C230060EFB4E910E22330F80F1DA771723EF merged-partial.hsh
SHA256 086D0A2D0FE1870D85A975CA6A77C230060EFB4E910E22330F80F1DA771723EF baseline.hsh
```

The historical opt-out outputs are the existing pack, unchanged:

```text
SHA256 C1B0CFF57C0C90C497ADF5E85426B8B3652CB36370145602C0CCE34941B22FDD existing.hsh
SHA256 C1B0CFF57C0C90C497ADF5E85426B8B3652CB36370145602C0CCE34941B22FDD partial-missing.hsh
SHA256 C1B0CFF57C0C90C497ADF5E85426B8B3652CB36370145602C0CCE34941B22FDD partial-mismatch.hsh
```

## Gates

```text
cargo fmt --all -- --check
fmt_exit=0

cargo clippy -p riptide-render --all-targets -- -D warnings
clippy_exit=0

pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
evidence-index exit=0
```
