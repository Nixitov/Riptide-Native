# DXBC container and module cross-check (#230, claim #234)

```sh
cargo run --locked -p riptide-verify -- crates/riptide-dxbc/tests/fixtures/cs_6_0.dxbc
```

The verifier checks the container metadata and its agreement with the DXIL
module. It does not replace `dxv` or test PSO creation. These tests use synthetic
shaders only. The `STAT` bitcode marker is a finding, not an error. The verifier
uses the DXC retail checksum; a different console checksum is not a match.

The corrected host ladder from the #49 PSO investigation is: `DXIL` only ->
`E_FAIL`; `DXIL + PSV0` -> accepted; `DXIL + PSV0 + STAT/HASH` -> accepted.

The missing-PSV0 test inputs are rebuilt from the three DXC fixture parts with
the part table, container size, offsets, and retail checksum updated. The
single-part variants retain `DXIL` plus only the named optional part.

| Test input | Verifier output |
| --- | --- |
| DXC `cs_6_0`, with PSV0 | OK: 2060 B, 7 parts, `cs 6.0` |
| DXC `cs_6_0`, without PSV0 | `Psv0Missing`: compute stage `cs`; parts `SFI0, ISG1, OSG1, STAT, HASH, DXIL` |
| DXC `vs_6_0`, without PSV0 | OK: 2664 B, 6 parts, `vs 6.0` |
| DXC `ps_6_0`, without PSV0 | OK: 2408 B, 6 parts, `ps 6.0` |
| Compute `DXIL + STAT`, no PSV0 | `Psv0Missing`: compute stage `cs`; parts `STAT, DXIL` |
| Compute `DXIL + HASH`, no PSV0 | `Psv0Missing`: compute stage `cs`; parts `HASH, DXIL` |

`tools/dxil-validate.sh` on the PSV0-less compute fixture reported
`error: Missing part 'Pipeline State Validation' required by module.`, then
`Validation failed.` (exit 1). This is additional `dxv` evidence, not an
independent host test.

## Reproduce

The test inputs use the existing DXC fixtures and two versions of the
writer's `validate_control` example. `control-sm60.bc` is the example's output
as-is. To generate `control-sm65.bc`, change the shader model minor, DXIL
version minor, and validator version minor from 0 to 5 in a scratch copy of
that example. No other field changes.

```sh
export TMPDIR=/arboretum/riptide-verify-scratch
export CARGO_TARGET_DIR=/arboretum/riptide-verify-target
export RIPTIDE_VERIFY_EVIDENCE_DIR="$TMPDIR/final-inputs"
export RIPTIDE_DXC_DIR=/arboretum/riptide-dxc-cache
export WINEPREFIX="$TMPDIR/wine"
export DISPLAY=
cargo test -p riptide-verify --test verify write_dxv_inputs -- --ignored
for blob in crates/riptide-dxbc/tests/fixtures/{cs,vs,ps}_6_0.dxbc \
            "$RIPTIDE_VERIFY_EVIDENCE_DIR"/*.dxbc; do
    printf '\n== %s ==\n' "$blob"
    rc=0
    cargo run --locked -q -p riptide-verify -- "$blob" || rc=$?
    printf 'verifier exit %s\n' "$rc"
    rc=0
    tools/dxil-validate.sh "$blob" || rc=$?
    printf '\ndxv exit %s\n' "$rc"
done
```

`tools/dxil-validate.sh` used DXC v1.10.2611 (Windows x64) under Wine. The
writer control is byte-for-byte identical to the output from the #221 repack
example with `--build-psv0 1,1,1`.

## Results

| Input | Verifier | `dxv` |
| --- | --- | --- |
| DXC `cs_6_0` | OK (0) | Succeeded (0) |
| DXC `vs_6_0` | OK (0) | Succeeded (0) |
| DXC `ps_6_0` | OK (0) | Succeeded (0) |
| Writer control, rebuilt PSV0 V0 | OK (0) | Succeeded (0) |
| cs 6.0 / DXIL 1.0 header, cs 6.5 / DXIL 1.5 module | `ProgramVersionMismatch` (1) | Failed (1) |
| Shorter replacement, stale `SizeInUint32` too large | `SizeInUint32Mismatch` (1) | Failed (1) |
| Writer control, stale PSV0 V4 | `PsvRuntimeInfoSize` (1) | Failed (1) |
| Longer replacement, stale `SizeInUint32` too small | `SizeInUint32Mismatch` (1) | Succeeded (0) |

The two stale-size inputs have correct outer part sizes and freshly computed
DXBC checksums. The pinned `dxv` rejects the stale word when it is too large
but accepts it when it is too small. The verifier checks equality and catches
both cases. This is an offline result. The host rejection that motivated the
check is reported in #230; this test did not run the host.

### Controls

```text
== cs_6_0.dxbc ==
checksum: ok (DXC retail c12eed44421742388c83668cc60fcf8f)
parts (payload sizes):
  SFI0 offset=0x3c size=8 B
  ISG1 offset=0x4c size=8 B
  OSG1 offset=0x5c size=8 B
  PSV0 offset=0x6c size=84 B
  STAT offset=0xc8 size=928 B [bitcode magic]
  HASH offset=0x470 size=20 B
  DXIL offset=0x48c size=888 B [bitcode magic]
module:
  triple: dxil-ms-dx
  !dx.version: 1.0
  !dx.valver: 1.10
  !dx.shaderModel: cs 6.0
  !dx.entryPoints: main
  xbox.* declarations: 0
ok: 2060 B, 7 parts, dxil-ms-dx, cs 6.0
verifier exit 0
Validation succeeded.
dxv exit 0

== vs_6_0.dxbc ==
checksum: ok (DXC retail 663d457f11f2456faa60e9bc25c2298e)
parts (payload sizes):
  SFI0 offset=0x3c size=8 B
  ISG1 offset=0x4c size=52 B
  OSG1 offset=0x88 size=52 B
  PSV0 offset=0xc4 size=148 B
  STAT offset=0x160 size=1192 B [bitcode magic]
  HASH offset=0x610 size=20 B
  DXIL offset=0x62c size=1236 B [bitcode magic]
module:
  triple: dxil-ms-dx
  !dx.version: 1.0
  !dx.valver: 1.10
  !dx.shaderModel: vs 6.0
  !dx.entryPoints: main
  xbox.* declarations: 0
ok: 2824 B, 7 parts, dxil-ms-dx, vs 6.0
verifier exit 0
Validation succeeded.
dxv exit 0

== ps_6_0.dxbc ==
checksum: ok (DXC retail 810a1fc7e59bbce2169fc178b7a6f31e)
parts (payload sizes):
  SFI0 offset=0x3c size=8 B
  ISG1 offset=0x4c size=8 B
  OSG1 offset=0x5c size=52 B
  PSV0 offset=0x98 size=108 B
  STAT offset=0x10c size=1100 B [bitcode magic]
  HASH offset=0x560 size=20 B
  DXIL offset=0x57c size=1116 B [bitcode magic]
module:
  triple: dxil-ms-dx
  !dx.version: 1.0
  !dx.valver: 1.10
  !dx.shaderModel: ps 6.0
  !dx.entryPoints: main
  xbox.* declarations: 0
ok: 2528 B, 7 parts, dxil-ms-dx, ps 6.0
verifier exit 0
Validation succeeded.
dxv exit 0

== writer-control.dxbc ==
checksum: ok (DXC retail ae9fe4bedc093be5ff07f1fc6ff46172)
parts (payload sizes):
  SFI0 offset=0x3c size=8 B
  ISG1 offset=0x4c size=8 B
  OSG1 offset=0x5c size=8 B
  PSV0 offset=0x6c size=32 B
  STAT offset=0x94 size=928 B [bitcode magic]
  HASH offset=0x43c size=20 B
  DXIL offset=0x458 size=772 B [bitcode magic]
module:
  triple: dxil-ms-dx
  !dx.version: 1.0
  !dx.valver: 1.0
  !dx.shaderModel: cs 6.0
  !dx.entryPoints: main
  xbox.* declarations: 0
ok: 1892 B, 7 parts, dxil-ms-dx, cs 6.0
verifier exit 0
Validation succeeded.
dxv exit 0
```

### Mutations

```text
== program-version.dxbc ==
ProgramVersionMismatch: The DXIL part header declares cs 6.0 and DXIL 1.0, but the module declares cs 6.5 and DXIL 1.5.
verifier exit 1
error: Program Version is 6.0 but Dxil Module shader model version is 6.5.
Validation failed.
dxv exit 1

== stale-size-too-large.dxbc ==
SizeInUint32Mismatch: The DXIL header SizeInUint32 is 222, but a 748 B bitcode requires 193 words.
verifier exit 1
Validation failed.
dxv exit 1

== stale-psv0.dxbc ==
PsvRuntimeInfoSize: The PSV0 runtime-info size is 60 B, but the module's !dx.valver 1.0 requires 24 B.
verifier exit 1
error: DXIL container mismatch for 'PSVRuntimeInfoSize' between 'PSV0' part:('60') and DXIL module:('24')
Validation failed.
dxv exit 1

== stale-size-too-small.dxbc ==
SizeInUint32Mismatch: The DXIL header SizeInUint32 is 193, but a 864 B bitcode requires 222 words.
verifier exit 1
Validation succeeded.
dxv exit 0
```

## Local checks

- RED: `cargo test -p riptide-verify --test verify names_the_program_header_and_module_versions`
  failed with exit 101 because the verifier returned `Ok` for the mismatched
  header before the comparison was implemented.
- GREEN: `cargo test -p riptide-verify` passed nine tests. The ignored input
  generator passed in a separate run before the `dxv` cross-check.
- `cargo test -p riptide-dxbc` passed.
- `cargo clippy -p riptide-verify --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` passed.
- `cargo fmt --all -- --check` exited 0 with zero bytes of output.
- `cargo build --locked` passed.
- `tools/evidence-index.ps1 -Check` reported that the regenerated index is up to date.
