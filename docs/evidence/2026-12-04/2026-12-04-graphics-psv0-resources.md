command: cargo test -p riptide-verify psv0
date: 2026-12-04
host: Windows 11 Pro 10.0.26200 x64; Rust 1.98.1 MSVC; no GPU or game data used
result: 9 PSV0 integration tests passed, 0 failed; graphics stage tags and resources are checked for Vs/Ps/Gs/Hs/Ds/Ms/As, V0 keeps the no-stage rule, and the existing compute tests still pass
title: Graphics-stage PSV0 resource checks (#748, claim #780)

# Graphics-stage PSV0 resource checks (#748, claim #780)

`riptide-verify` previously called `check_compute_psv0` only when the DXIL
module declared `cs`. This change generalizes the PSV0 stage-tag check and the
`!dx.resources` comparison to `vs`, `ps`, `gs`, `hs`, `ds`, `ms` and `as`, and
leaves the compute path unchanged. A container without PSV0 is still an error
only for compute.

## Pinned layout

The layout is the one already pinned by `crates/riptide-dxbc/src/psv0.rs`:
DirectXShaderCompiler `include/dxc/DxilContainer/DxilPipelineStateValidation.h`
at commit `b6a4228f970e6900a4caaf54e8ba95bf0d22f939`.

The fields this check reads are stable in that header:

- `PSVRuntimeInfo1::ShaderStage`, a `PSVShaderKind` byte, at runtime-info
  offset 24, after the 24-byte V0 prefix. V0 has no stage tag.
- The resource count follows the runtime-info structure, then the resource
  record stride and `PSVResourceBindInfo0` (V0 and V1, 16 bytes) or
  `PSVResourceBindInfo1` (V2 and later, 24 bytes). The table is common to
  compute and all graphics stages.

The stage mapping is ps=0, vs=1, gs=2, hs=3, ds=4, cs=5, ms=13, as=14.
`lib` and the raytracing kinds remain unchecked.

## Coverage limit (recorded gap)

The check does not compare the stage-specific `PSVRuntimeInfo0` union
(`VSInfo`, `HSInfo`, `DSInfo`, `GSInfo`, `PSInfo`, `MSInfo`, `ASInfo`), the
signature element tables, or the ViewID and input-output dependency tables.
Those fields have a pinned layout, but this slice does not read or compare
them, so no layout is guessed and no field is checked partially. The stage tag
and the common resource table are the only graphics PSV0 fields added to the
comparison.

## Stage cases

The new test `checks_graphics_psv0_stage_tags` builds a minimal module for each
of ps, vs, gs, hs, ds, ms and as with a V1 PSV0 and the matching stage tag. Each
case succeeds with `--check-psv0`. Changing the stage tag in the same payload
returns `PsvStageMismatch` for every stage.

The test also changes the stage byte of the real DXC `vs_6_0.dxbc` fixture to
pixel and expects `PsvStageMismatch`. That proves the real graphics fixture is
now checked instead of skipped. The existing
`dxc_fixtures_verify_with_psv0_check_and_default_output_is_unchanged` test runs
both real DXC `vs_6_0` and `ps_6_0` fixtures through `--check-psv0`; both pass
and the checked output equals the default output.

## Resource cases and negative controls

The new test `checks_graphics_psv0_resources_and_negative_controls` uses a
synthetic vs module and a synthetic ms module, each with one structured UAV
(space 3, registers 2 through unbounded, counter, 64-bit atomics) and a
matching V2 PSV0 record. Both succeed with `--check-psv0`. Each of these
mutations returns one diagnostic:

| Mutation | Expected diagnostic |
| --- | --- |
| record space changed from 3 to 4 | `PsvResourceMismatch` |
| record kind changed from structured to raw | `PsvResourceMismatch` |
| PSV0 has no resource record but the module declares one | `PsvResourceMismatch` |
| resource-count word removed | `PsvResourceCountMissing` |
| payload truncated after the count word | `Psv0Malformed` |
| record stride changed from 24 to 20 | `PsvResourceMismatch` |
| module `!dx.resources` range size 0 | `ResourceMetadata` |

The new test `keeps_the_v0_no_stage_rule_for_graphics_psv0` builds a V0 PSV0
with one 16-byte resource record for an ms module. The matching record passes.
Changing bytes in the untagged V0 stage union still passes, because V0 has no
stage tag. Changing the record space still returns `PsvResourceMismatch`, so
the `!dx.resources` comparison runs without a stage tag.

## Compute behavior unchanged

The compute tests were not changed in behavior. `checks_compute_psv0_only_on_request`
still covers a correct V2 binding and the wrong stage, wrong space, wrong kind,
wrong stride, missing count, truncated payload and unreadable metadata cases.
`checks_legacy_compute_psv0_without_a_stage_or_kind_field` still covers V0.
`names_the_psv0_drift`, `missing_psv0_is_an_error_only_for_compute_dxil` and
`stat_only_and_hash_only_compute_containers_still_need_psv0` still pass. The
compute diagnostic strings are unchanged, including
`PSV0 declares shader kind ..., but the module declares compute (5).` and
`The compute module has unreadable !dx.resources binding metadata.`

## Commands and output

Focused PSV0 tests:

```powershell
cargo test -p riptide-verify psv0
```

```text
running 9 tests
test names_the_psv0_drift ... ok
test stat_only_and_hash_only_compute_containers_still_need_psv0 ... ok
test missing_psv0_is_an_error_only_for_compute_dxil ... ok
test checks_legacy_compute_psv0_without_a_stage_or_kind_field ... ok
test keeps_the_v0_no_stage_rule_for_graphics_psv0 ... ok
test dxc_fixtures_verify_with_psv0_check_and_default_output_is_unchanged ... ok
test checks_compute_psv0_only_on_request ... ok
test checks_graphics_psv0_resources_and_negative_controls ... ok
test checks_graphics_psv0_stage_tags ... ok

test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.26s
```

The same command also runs the crate's example tests: `audit_rootbind`
reported `1 passed; 0 failed`, `verify_pack` reported `0 passed; 0 failed;
8 filtered out`, and the library and binary targets reported `0 tests`.

Full crate tests:

```powershell
cargo test -p riptide-verify
```

```text
tests\verify.rs: 22 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
examples\audit_rootbind.rs: 8 passed; 0 failed; 0 ignored
examples\verify_pack.rs: 8 passed; 0 failed; 0 ignored
Doc-tests riptide_verify: 0 passed; 0 failed
```

The one ignored test is `write_dxv_inputs`, which writes files for an external
validator cross-check.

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
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.25s
```

Evidence index:

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
```

```text
docs/evidence/INDEX.md is up to date
```

## Limits

The synthetic graphics modules use SM 6.0 for every stage and carry no
signature or dependency tables. They exercise the stage tag and the common
resource table, not stage-specific PSV0 metadata. The real DXC fixtures cover
vs and ps only; gs, hs, ds, ms and as are covered by synthetic modules. The
check does not establish that every graphics PSV0 produced by the title parses;
it rejects an unreadable PSV0 as `Psv0Malformed` instead of guessing.
