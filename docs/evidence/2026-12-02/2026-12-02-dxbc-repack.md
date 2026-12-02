# DXBC checksum and part replacement (#183, claim #187)

```sh
cargo test -p riptide-dxbc
```

`Container::parse` still accepts containers without checking the digest.
Console containers can use a different checksum. `verify_checksum` checks the
DXC retail digest over the declared bytes from byte 20 to the end, not plain
MD5. A mismatch reports the stored and computed digests. `to_bytes` copies the
declared bytes as-is, including gaps and any bad digest.

`replace_part` takes a complete part payload. It updates the part size, later
offsets, container size and retail checksum. It does not change the other part
contents. The `repack` example takes bare DXIL bitcode and a PC template with a
valid retail checksum. It keeps the DXIL program header and bitcode offset,
updates the sizes, and pads the bitcode to a four-byte boundary. It does not
rewrite console XDAT records or update related container metadata.

## DXC checksum oracle

The three files in `crates/riptide-dxbc/tests/fixtures` were compiled under Wine
with Windows x64 DXC v1.10.2611. The archive SHA-256 was
`c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113`.
The expected checksum comes directly from bytes 4 through 19 of each DXC file.

| Profile | Container bytes | Hashed length mod 64 | Digest (DXC and Rust) |
| --- | ---: | ---: | --- |
| `cs_6_0` | 2,060 | 56 | `c12eed44421742388c83668cc60fcf8f` |
| `vs_6_0` | 2,824 | 52 | `663d457f11f2456faa60e9bc25c2298e` |
| `ps_6_0` | 2,528 | 12 | `810a1fc7e59bbce2169fc178b7a6f31e` |

These fixtures check both the one-block and two-block final padding in DXC's
[`ComputeHashRetail`](https://github.com/microsoft/DirectXShaderCompiler/blob/b6a4228f970e6900a4caaf54e8ba95bf0d22f939/lib/DxilHash/DxilHash.cpp).
To reproduce the fixtures, set `out` to a work directory under `/arboretum`,
set `dxc` to the extracted x64 `dxc.exe` with its DLLs beside it, and set
`WINEPREFIX` to a Wine prefix with `Z:` mapped to `/`.

```sh
export WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
printf '%s\n' '[numthreads(1,1,1)] void main() {}' > "$out/cs_6_0.hlsl"
printf '%s\n' 'float4 main(float4 p : POSITION) : SV_Position { return p; }' > "$out/vs_6_0.hlsl"
printf '%s\n' 'float4 main() : SV_Target { return float4(1,0,0,1); }' > "$out/ps_6_0.hlsl"
for profile in cs_6_0 vs_6_0 ps_6_0; do
    wine "$dxc" -T "$profile" -E main -Fo "Z:$out/$profile.dxbc" "Z:$out/$profile.hlsl"
done
```

## Writer control in a DXC template

Set `RIPTIDE_DXC_DIR` to a work cache that contains the pinned DXC archive.

```sh
cargo run --locked -p riptide-dxil-writer --example validate_control -- "$out/control.bc"
cargo run --locked -p riptide-dxbc --example repack -- \
    --template "$out/cs_6_0.dxbc" --dxil "$out/control.bc" -o "$out/control.dxbc"
tools/dxil-validate.sh "$out/control.dxbc"
```

The writer made 748 bytes of bare bitcode. Repack wrote a 1,944-byte DXBC
container with digest `ef1edfe55f365191f243a50f2c49b428`. The validator accepted
the original DXC template and the bare writer control separately (exit 0 for
each). It rejected the repacked container (exit 1):

```text
DXIL validator: DXC v1.10.2611 (Windows x64)
error: DXIL container mismatch for 'PSVRuntimeInfoSize' between 'PSV0' part:('60') and DXIL module:('24')
Validation failed.
```

For a no-change control, a local program called `replace_part` with the
template's own DXIL payload, parsed the result, and wrote it with `to_bytes`.
`cmp "$out/cs_6_0.dxbc" "$out/api-noop.dxbc"` returned 0.
`tools/dxil-validate.sh "$out/api-noop.dxbc"` printed `Validation succeeded.`
and returned 0.

For #77, when a replacement module changes the runtime metadata, regenerate
`PSV0` and any other parts that depend on that metadata to match the new
module. A valid retail checksum does not remove that requirement. This change
does not regenerate those parts or test D3D12 pipeline creation.

## Checks

- RED: focused checksum, round-trip and replacement tests failed because the
  new APIs did not exist. The empty table test expected `PartCount` but got
  `MissingDxil`. The example test failed because the repack function did not
  exist.
- GREEN: `cargo test -p riptide-dxbc` passed 17 integration tests, including
  the scanner tests. `cargo test -p riptide-dxbc --example repack` passed one
  test.
- `cargo clippy -p riptide-dxbc --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --target x86_64-pc-windows-gnu --all-targets -- -D warnings`
  passed.
- `cargo fmt --all -- --check` returned 0 with no output.
- `cargo build --locked` passed.
- `tools/evidence-index.ps1 -Check` reported that the regenerated index is
  up to date.
