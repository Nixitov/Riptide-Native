# Offline root-bind coverage audit

```sh
cargo test -q -p riptide-verify --example audit_rootbind -- --nocapture
```

The four-register test uses the pinned verifier compute container as a
template. It replaces DXIL and PSV0 with a synthetic shader that declares
`t0`, `u0`, `u1`, and `b0` in space 0. The root signature binds `b0` with
root constants and the other three registers with root descriptors.

| Result | Register | Resource |
|---|---|---|
| present | `b0 space0` | `Params` |
| present | `t0 space0` | `Input` |
| present | `u0 space0` | `Output` |
| present | `u1 space0` | `Scratch` |

The audit passes. If the root signature moves `u1` to `u2`, the same
shader produces exactly these two differences:

| Result | Register | Resource |
|---|---|---|
| missing | `u1 space0` | `Scratch` |
| extra | `u2 space0` | `<root only>` |

The missing binding fails the audit. A separate test keeps all four
bindings and adds `s3 space4`. The audit reports the extra register and
passes. The pinned resource fixture also checks descriptor-table coverage,
an unbounded range, a static sampler, and nonzero register spaces.

The audit rejects `compute-without-psv0.dxbc` with the existing
`Psv0Missing` diagnostic. The example names the input file in the error.

To audit another pair, run:

```sh
cargo run -q -p riptide-verify --example audit_rootbind -- compute.dxbc root.dxbc
```

The second argument accepts a DXBC file with an `RTS0` part or a bare
`RTS0` payload (root signature 1.0 or 1.1). This check compares register
coverage. It does not validate root-signature compatibility on a device.
