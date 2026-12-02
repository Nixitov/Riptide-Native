# N3 DXBC/DXIL container contract

- Status: evidence-backed plan; no policy change
- Trigger: #232
- Related: #230 (verifier, merged in PR #241), #239 (PSO probe), #259 (missing PSV0 rule)

## Purpose and limits

This plan records the container and module behavior shown by the probes. It does not define behavior that the probes did not establish.

The parser reports the declared DXBC size, digest, parts, DXIL versions, bitcode range, and optional XDAT data. Parsing does not verify the digest. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-parser.md`, "Format and result", lines 10-21.]

## DXBC container

The failing container had `DXBC` magic, a total size of 38,248 bytes, and nine chunks. Its `DXIL` part used DXIL version `0x105`, bitcode offset `0x70`, and 24,804 bytes of bitcode. Its prefix began with `XDAT`, and its trailer used the console format. [Evidence: `docs/evidence/2026-12-02/2026-12-02-compute-pso-slot62.md`, "The failing blob", lines 50-62.]

A DXC `cs_6_0` fixture had seven parts. The verifier reported each part offset and payload size in table order. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, "Controls", lines 65-83.]

| Part | Offset | Payload size |
| --- | ---: | ---: |
| `SFI0` | `0x3c` | 8 B |
| `ISG1` | `0x4c` | 8 B |
| `OSG1` | `0x5c` | 8 B |
| `PSV0` | `0x6c` | 84 B |
| `STAT` | `0xc8` | 928 B |
| `HASH` | `0x470` | 20 B |
| `DXIL` | `0x48c` | 888 B |

The DXC retail checksum covers the declared container bytes from byte 20 to the end. It is not plain MD5. Console containers can use another checksum. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-repack.md`, lines 7-11.]

The accepted L2 re-emitted reference parsed with outer version `(1, 0)` and total size 2,204 bytes. This is one observed container version, not a supported version range. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 781-795, 834-841.]

The host accepted the reference with its retail digest. It returned `E_INVALIDARG` when the first digest byte was flipped or when the digest was zeroed. The host uses DXC's modified MD5-style retail hash over `container[20..]`. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 801-818.]

`riptide-dxbc` can parse a container without checking its digest. A successful parse does not prove checksum validity. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-parser.md`, lines 10-14.]

The evidence does not establish which other outer version values the host accepts. **Not established.** A host probe with other outer version values would settle this. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 781-799.]

## DXIL program header

The program header is 24 bytes and contains six 32-bit words. The accepted reference records each word's value and meaning. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, "The six DXIL part-header words", lines 779-798.]

| Word | Field | Measured meaning |
| --- | --- | --- |
| 0 | `ProgramVersion` | Value `0x00050065`: compute stage and shader model 6.5. It must match the module metadata. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-790; `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, lines 157-163.] |
| 1 | `SizeInUint32` | Value `0x000001DE`: part size in 4-byte words. It equals `(24 + bitcode_len) / 4` for the DXC-shaped part. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-799.] |
| 2 | `DXIL` tag | Value `"DXIL"`: identifies the DXIL part. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-790.] |
| 3 | `DXILVersion` | Value `0x00000105`: DXIL version 1.5. It must match `!dx.version`. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-790, 507-520.] |
| 4 | `BitcodeOffset` | Value `0x10` for this part. The offset is measured from the inner `DXIL` tag. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-795; `docs/evidence/2026-12-02/2026-12-02-dxbc-parser.md`, lines 16-21.] |
| 5 | `BitcodeSize` | Value `0x760`, or 1,888 bytes. This size and the offset locate the bitcode range `316..2204`. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 783-798.] |

The accepted title module used a DXC-shaped `DXIL` part, with the title's `SFI0` and `PSV0` parts and a fresh digest. The original console layout has an XDAT prefix and `xbop` trailer. The evidence does not test the size equation on that original layout. **Not established.** A recorded original console DXIL header, bitcode length, and part size would settle this. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 858-871, 906-911; `docs/evidence/2026-12-02/2026-12-02-compute-pso-slot62.md`, lines 53-62.]

## Module metadata and resource binds

The console module reports `!dx.version` 1.5, `!dx.valver` 1.8, and `!dx.shaderModel` `cs 6.5`. Its `!dx.entryPoints` node contains the function, name, signature, resources node, and shader attributes. Its `!dx.resources` node contains SRV, UAV, CBV, and sampler data. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxil-typed-module.md`, "Metadata", lines 90-104.]

The measured console module uses SRV `t0`, UAVs `u0` and `u1`, and CBV `b0`, in space 0. Those binds match the title's root signature. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, "Root signature at call #48", lines 636-652; "Probe 1: our resource entries", lines 721-732.]

| Probe | Bind numbers | Result |
| --- | --- | --- |
| Console root signature | `b0`, `u0`, `u1`, `t0` | The root signature uses these zero-based binds. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 643-652.] |
| DXC compile with source registers | `t12`, `u11`, `u12`, `b76` | The host returned `E_INVALIDARG`; the DXC reference used source-register binds that did not match the root signature. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 599-630.] |
| DXC compile with console binds | `t0`, `u0`, `u1`, `b0` | The host accepted this reference. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 654-668.] |

## PSV0 runtime information

DXC selects the PSV0 runtime-info version from the module's `dx.valver`, not from the shader profile. This mapping follows the pinned DXC source and caps at V4. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-psv0.md`, "Runtime version", lines 15-27.]

| `dx.valver` | Runtime info | Size |
| --- | --- | ---: |
| 1.0 | V0 | 24 B |
| 1.1 through 1.5 | V1 | 36 B |
| 1.6 through 1.7 | V2 | 48 B |
| 1.8 through 1.9 | V3 | 52 B |
| 1.10 | V4 | 60 B |

[Evidence for mapping: `docs/evidence/2026-12-02/2026-12-02-dxbc-psv0.md`, lines 29-43.]

The `PSVRuntimeInfoSize` diagnostic names a runtime-info size mismatch inside `PSV0`. In the measured control, PSV0 said 60 bytes while `!dx.valver` 1.0 required 24 bytes. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, "Mutations", lines 171-175.]

## Host probe results and error decoding

The corrected probe ladder shows that `PSV0` is required at call #48. A fresh-digest container without `PSV0` returned `E_FAIL`; adding `PSV0` created a PSO. `STAT` and `HASH` were optional in the original-bitcode controls. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, "The corrected ladder", lines 834-856.]

The accepted 49th shader used the title's `SFI0` and `PSV0`, a DXC-shaped `DXIL` part, and a fresh digest. The probe created 49 host PSOs. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 858-886, 906-916.]

| Result | Meaning in the measured probe |
| --- | --- |
| `E_INVALIDARG` (`0x80070057`) | A mismatched 6.0/1.0 header for a 6.5/1.5 module returned this result. A flipped or zeroed digest also returned it for a compilable module. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 517-521, 801-832.] |
| `E_FAIL` (`0x80004005`) | The fresh-digest control without `PSV0` returned this result. The corrected evidence does not support a general rule that `E_FAIL` means module-compilation rejection. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 770-777, 834-856.] |
| Reader abort | The original console container caused an unhandled LLVM 7.0.1 `Invalid record` error. The process aborted before it returned an HRESULT. [Evidence: `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 263-283.] |

## Validator and local PSO limits

The verifier rejects stale `SizeInUint32` values that are too large or too small. Pinned `dxv` rejects the too-large value, but accepts the too-small value. These inputs had correct outer part sizes and fresh DXBC checksums. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, lines 53-61, 165-182.]

vkd3d-proton accepted a repacked container with stale PSV0, while pinned `dxv` rejected it with `PSVRuntimeInfoSize`. A local PSO result is not proof that PSV0 is valid. [Evidence: `docs/evidence/2026-12-02/2026-12-02-gpu-repack-pso.md`, lines 22-34.]

A `dxv` pass is not proof that the verifier's size invariant holds. The too-small stale `SizeInUint32` passed `dxv` and failed the verifier. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, lines 55-61, 178-182.]

**Not established:** the host's response to stale `SizeInUint32` values or stale outer container and part sizes. The evidence tests these size mutations offline, not through `CreateComputePipelineState`. A host probe of each mutation would settle this. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, lines 57-61; `docs/evidence/2026-12-02/2026-12-02-typed-load-host-probe.md`, lines 834-856.]

**Not established:** native Windows D3D12 behavior for stale PSV0. The PSO test used vkd3d-proton and states that native Windows may reject an input it accepts. A native Windows PSO probe would settle this. [Evidence: `docs/evidence/2026-12-02/2026-12-02-gpu-repack-pso.md`, lines 28-34.]

## How to check

- Use `riptide-dxbc` to parse the DXBC layout and inspect its parts. Parsing alone does not verify the checksum. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-parser.md`, lines 10-14, 29-40.]
- Use `riptide-dxbc::psv0` to parse or build PSV0 data. Select its runtime-info version from `dx.valver`. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-psv0.md`, lines 15-43.]
- Use the verifier from #230, merged in PR #241, for container and module checks:

  ```sh
  cargo run --locked -p riptide-verify -- crates/riptide-dxbc/tests/fixtures/cs_6_0.dxbc
  ```

  The verifier does not replace `dxv` or a PSO test. [Evidence: `docs/evidence/2026-12-02/2026-12-02-dxbc-verify.md`, lines 3-10.]
