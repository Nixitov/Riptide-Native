# Offline root-bind coverage audit

```sh
cargo test -q -p riptide-verify --example audit_rootbind -- --nocapture
```

The four-register test uses the pinned verifier compute container as a
template. It replaces DXIL and PSV0 with a synthetic shader that declares
`t0`, `u0`, `u1`, and `b0` in space 0. It uses a DXC-serialized root
signature 1.0 that matches the
[call #48 signature](../2026-12-02/2026-12-02-typed-load-host-probe.md#L643-L652).
The test checks that the `RTS0` version field is 1 (root signature 1.0).

| Result | Register | Resource |
|---|---|---|
| present | `b0 space0` | `Params` |
| present | `t0 space0` | `Input` |
| present | `u0 space0` | `Output` |
| present | `u1 space0` | `Scratch` |

The test also checks that the audit reports 19 32-bit values for `b0`.
`Num32BitValues` is the size of the block, not the number of `b` registers.
The audit reports this size but does not compare it with the shader's
constant-buffer layout.

A test with a synthetic 1.1 root signature moves `u1` to `u2`. The same
shader produces exactly these two differences:

| Result | Register | Resource |
|---|---|---|
| missing | `u1 space0` | `Scratch` |
| extra | `u2 space0` | `<root only>` |

Moving `u1` to space 1 without changing the register also fails: the audit
reports `u1 space0` as missing and `u1 space1` as extra. When the root
signature binds only `b0 space0`, the audit reports `b0 space0` as present
and `t0 space0` and `u0 space0` as missing.

Missing bindings fail the audit; extra root slots are informational because a signature can be a superset. "Nothing stale" means every PSV0 resource has a binding, not that every root slot is used.

A separate test keeps all four bindings and adds `s3 space4`. The audit
reports the extra register and passes. The pinned resource fixture also
checks an unbounded descriptor table, nonzero register spaces, and the
static sampler row `present s1 space2 source_sampler`.

For an unbounded shader range, the audit checks every register from the PSV0
lower bound through `u32::MAX`, not only the first register. When the shader
declares an unbounded range starting at `u1 space0` and the signature covers
only `u1`, the audit reports `u2-u4294967295 space0` as missing.

The audit rejects `compute-without-psv0.dxbc` with the existing
`Psv0Missing` diagnostic. The example names the input file in the error.

## Fixture pin

`crates/riptide-verify/tests/fixtures/call-48-root.dxbc.hex` contains the full
152-byte DXC output (one `RTS0` part) in LF hex. The decoded bytes have SHA-256
`853ba7ea76baef782fc93f9df4b40e40b74602cd4fa70d318e32a57a572c7dc3`.
Use the same cached Windows x64 DXC v1.10.2611 as the
[renderer fixtures](../2026-12-03/2026-12-03-gpu-draw.md#fixture-pin).
`dxc.exe --version` reports `1.10.2611.19 (b6a4228f9)`.
`dxc.exe` SHA-256 is `b72f208e5df4d40c7eb52a241942f49f88dccc377af6701b4b575f80a8b1cc0c`.
The archive SHA-256 is `c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113`.
With `DXC_DIR` set to the cached x64 binaries, run these commands from the
repository root. They use a dedicated Wine prefix and do not require a GPU.

```sh
work=$(mktemp -d /arboretum/riptide-rootbind-dxc.XXXXXX)
cat > "$work/call-48.hlsl" <<'EOF'
#define Call48 "RootConstants(num32BitConstants=19, b0), UAV(u0), UAV(u1), SRV(t0)"
EOF
xvfb-run -a env WINEPREFIX="$work/wineprefix" WINEDEBUG=-all \
  WINEDLLOVERRIDES='mscoree,mshtml=' wine "$DXC_DIR/dxc.exe" \
  -T rootsig_1_0 -E Call48 -Fo "$work/call-48.dxbc" "$work/call-48.hlsl"
xxd -p -c 16 "$work/call-48.dxbc" \
  > crates/riptide-verify/tests/fixtures/call-48-root.dxbc.hex
```

`crates/riptide-verify/tests/fixtures/cs-resources.dxbc.hex` contains the
4,060-byte output of the same DXC build with reflection retained in DXIL.
The decoded bytes have SHA-256
`04ec1898b4ae0e1a8e83253f8d63c96976746f04e81f63a11b32ffb41b2a861f`.
With the same `work` and `DXC_DIR`, run:

```sh
xvfb-run -a env WINEPREFIX="$work/wineprefix" WINEDEBUG=-all \
  WINEDLLOVERRIDES='mscoree,mshtml=' wine "$DXC_DIR/dxc.exe" \
  -T cs_6_0 -E main -Qkeep_reflect_in_dxil -Fo "$work/cs-resources.dxbc" \
  crates/riptide-dxbc/tests/fixtures/cs_resources/cs_6_0.hlsl
xxd -p -c 16 "$work/cs-resources.dxbc" \
  > crates/riptide-verify/tests/fixtures/cs-resources.dxbc.hex
```

## Usage

To audit another pair, run:

```sh
cargo run -q -p riptide-verify --example audit_rootbind -- compute.dxbc root.dxbc
```

The second argument accepts a DXBC file with an `RTS0` part or a bare
`RTS0` payload. The audit supports root signature 1.0 and 1.1, not 1.2.
The 1.1 tests use synthetic signatures only.
It checks register coverage, not root-signature compatibility on a device.
The audit does not check whether root descriptors can bind typed SRVs, typed UAVs, or structured UAVs with counters.
