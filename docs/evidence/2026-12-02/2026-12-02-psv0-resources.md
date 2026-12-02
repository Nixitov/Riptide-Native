# Compute PSV0 resource records (#298, claim #301)

```sh
cargo test -p riptide-dxbc --test psv0
```

The synthetic `cs_resources/cs_6_0.dxbc` fixture is 3,820 bytes. It uses a
constant buffer (`b7, space1`), a sampler (`s1, space2`), a two-register
`Texture2D<float>` array (`t3` through `t4, space2`), and an
`RWStructuredBuffer<uint>` (`u2, space3`). The shader uses `cs_6_0` with
validator version 1.10, entry point `main`, and a `4,2,1` thread group.

The explicit binding list builds the same 184-byte PSV0 payload as DXC.
Replacing only PSV0 gives the same complete DXBC as the original fixture.
DXC writes constant buffers, samplers, SRVs, then UAVs. The builder keeps
the module order within each class. PSV0 V0 and V1 use 16-byte records.
V2 and later use 24-byte records with kind and flags.
See the pinned DXC [assembler](https://github.com/microsoft/DirectXShaderCompiler/blob/b6a4228f970e6900a4caaf54e8ba95bf0d22f939/lib/DxilContainer/DxilContainerAssembler.cpp#L1353-L1395)
and [record layout](https://github.com/microsoft/DirectXShaderCompiler/blob/b6a4228f970e6900a4caaf54e8ba95bf0d22f939/include/dxc/DxilContainer/DxilPipelineStateValidation.h#L637-L641).

In the stale control, PSV0 omits the UAV but the DXIL part is unchanged.
Both containers have valid retail checksums. The Rust test returns
`ResourceBindingMismatch` when it compares either the missing UAV or a
shortened SRV register range with the known-good PSV0. Separate tests
check `InvalidResourceRange` for reversed bounds and `ResourceStride` for
a record shorter than 16 bytes. The Rust comparison does not read DXIL.

## Reproduce with pinned DXC

Run from the repository root. The archive is the one pinned by
`tools/dxil-validate.sh`.

```sh
export TMPDIR=/arboretum/riptide-psv0r-scratch
export CARGO_TARGET_DIR=/arboretum/riptide-psv0r-target
export RIPTIDE_PSV0_EVIDENCE_DIR="$TMPDIR/inputs"
export RIPTIDE_DXC_DIR=/arboretum/riptide-dxc-cache
export WINEPREFIX="$TMPDIR/wine" DISPLAY= WINEDEBUG=-all
export WINEDLLOVERRIDES='mscoree,mshtml='
mkdir -p "$TMPDIR/dxc"
zip="$RIPTIDE_DXC_DIR/dxc_2026_11_26.zip"
printf 'c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113  %s\n' \
    "$zip" | sha256sum -c
for file in dxc.exe dxil.dll dxcompiler.dll; do
    unzip -p "$zip" "bin\\\\x64\\\\$file" > "$TMPDIR/dxc/$file"
done
fixture="$PWD/crates/riptide-dxbc/tests/fixtures/cs_resources/cs_6_0"
wine "$TMPDIR/dxc/dxc.exe" -T cs_6_0 -E main \
    -Fo "Z:$TMPDIR/cs_6_0.dxbc" "Z:$fixture.hlsl"
cmp "$fixture.dxbc" "$TMPDIR/cs_6_0.dxbc"
cargo test -p riptide-dxbc --test psv0 write_resource_dxv_inputs -- --ignored
cmp "$fixture.dxbc" "$RIPTIDE_PSV0_EVIDENCE_DIR/rebuilt.dxbc"
for name in rebuilt stale; do
    printf '\n== %s.dxbc ==\n' "$name"
    rc=0
    tools/dxil-validate.sh "$RIPTIDE_PSV0_EVIDENCE_DIR/$name.dxbc" || rc=$?
    printf '\ndxv exit %s\n' "$rc"
done
```

```text
== rebuilt.dxbc ==
DXIL validator: DXC v1.10.2611 (Windows x64)
Validation succeeded.
dxv exit 0

== stale.dxbc ==
DXIL validator: DXC v1.10.2611 (Windows x64)
error: DXIL container mismatch for 'ResourceCount' between 'PSV0' part:('3') and DXIL module:('4')
error: Container part 'Pipeline State Validation' does not match expected for module.
Validation failed.
dxv exit 1
```

This is an offline validation result. It does not test D3D12 pipeline
creation.

## Local checks

- Before implementation, the byte comparison test failed to compile because
  the typed bindings and `build_compute_with_resources` did not exist.
- `cargo test -p riptide-dxbc`: 34 passed. The ignored `dxv` input writer
  passed when run separately.
- `cargo clippy -p riptide-dxbc --all-targets -- -D warnings`: passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`: passed.
- `cargo fmt --all -- --check`: exit 0, no output.
- `cargo build --locked`: passed.
- `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check`:
  `docs/evidence/INDEX.md is up to date`.
