# N3: typed-load lowering through a generic DXIL 3.7 writer (2026-12-02, #77)

> **Status: historical (2026-12-05).** The writer port landed in [PR #108](https://github.com/Nixitov/Riptide-Native/pull/108), and the current native front-end status is recorded in [the N3 status row](../STATUS.md#L163). See [ADR 0026](../decisions/0026-native-shader-front-end-port.md) for the accepted port decision. The dated route analysis below is retained as a historical record, not current work direction.

The 7.0.1 control proved no stock `llvm-as` emits the host's `BC C0 DE 21 0C`
format. The translator's `emit/bitcode.rs` does. The original note compared two
routes before a port.

## 1. Writer inventory (`victory-shader/src/emit/bitcode.rs`, 1,279 lines)

| part | lines (approx.) | needed for the two calls |
| --- | ---: | --- |
| IR types + `Module`/builder (`Ty`, `TypeDef`, `Const`, `V`, `Op`, `Inst`, `Block`, `Term`, `Func`, `Global`, `Md`) | 551 (1-551) | yes, the converter targets it |
| `write()` (module/type/constants/functions/metadata) | 408 (552-960) | yes |
| `Writer` (VBR, blocks, records, `BC C0 DE`) | 80 (965-1044) | yes |
| tests | 233 (1046-1279) | port with the writer (synthetic round-trips) |

`bitcode/opt.rs` (2,228 lines) and `bitcode/census.rs` (174) are
translation-specific and **not** needed for writing.

The **input IR is the translator's own `Module`**, a generic DXIL SSA form (types,
constants, functions, instructions, metadata), not the GFX10 front end. The
the original proposal called for two additions for the console module:

- parameterize the hard-coded `dxil-ms-dx` triple/data layout at `write()` line
  609 (the console module is `dxil-ms-xb2`): **~10-20 lines**;
- add an `InsertValue` op and its `write()` record (the console IR builds the
  `ResRet` aggregate with `insertvalue`; the writer's `Op` has no such op):
  **~30-50 lines**.

The planned writer was a **discrete, generic DXIL 3.7 writer**: ~1,046 logic lines
(+233 tests) plus ~40-70 lines of parameterization. It does not depend on
`lower.rs`/GFX10; the metadata is the generic `mds`/`named` list.

## 2. Historical converter proposal: console DXIL 3.7 -> writer `Module`

The console module uses **abbreviated records**; the proposed writer reads its own
`Module`, not LLVM IR. Two routes were considered:

- **LLVM 15/22 C API**: parse the console bitcode into an LLVM module and map
  types/values/instructions/metadata to the writer's `Module`. Mapping is
  **~800-1,500 lines**, plus a Rust LLVM binding/dependency (llvm-sys/inkwell,
  version-locked; the loader is Windows-only).
- **Small 3.7 reader**: parse blocks/abbreviations/value IDs/metadata directly
  into the writer's `Module`. Reader **~1,200-2,500 lines**; mapping
  **~600-1,200 lines**; no external dependency.

The original estimate was **~1,200-2,500 lines** on the reader path; this was the
front-end-specific part of the proposal.

## 3. Historical route comparison

### (a) Writer + converter

- Writer port: 1,279 lines (incl. 233 tests) + ~40-70 parameterization =
  **~1,320 lines**, planned as contributor-owned and parallel.
- Converter: **~1,200-2,500 lines**, in the original owner scope.
- Total: **~2,500-3,800 lines**; the converter was the original critical path.

### (b) Targeted patcher of the original 3.7 module

- Targeted 3.7 reader (blocks/abbreviations/string table/call records):
  **~600-1,200 lines**.
- In-place editor (append `dx.op.bufferLoad.f32`, repoint the function name,
  change opcode 138 -> 68, keep/replace the fourth operand): **~300-600 lines**.
- Total: **~900-1,800 lines**, originally scoped as a one-off; it would preserve the console
  `dxil-ms-xb2` triple and metadata; no front-end/converter.

## 4. Historical decision (2026-12-02; superseded by PR #108)

At the time, **route (a) was selected** because the writer was considered a
discrete, generic DXIL 3.7 writer that could be ported in parallel with the
converter. The converter was the front-end-specific part of that slice. The
writer was not coupled to GFX10, so it was considered a suitable contributor port.

- **Historical contributor scope**: port `emit/bitcode.rs` (Writer + IR + `write()` + tables
  + the 233 test lines), add the generic triple/data layout and `InsertValue`,
  with synthetic round-trip tests. No `opt.rs`/`census.rs`; no `lower.rs`/GFX10.
- **Original owner scope**: the DXIL -> writer-IR converter and the first integration (the two
  call sites), plus the host probe (49 PSOs target).
- **Historical fallback considered**: if the writer port stalled or the converter exceeded ~2,500
  lines, the targeted patcher (~900-1,800) is the smaller one-off; it preserves
  the console module and needs no writer.

At that point, the pre-pass and allow list stayed unchanged until a lowered blob
was host-valid. #56/#52 were blocked; #60/#79 had merged.


## Converter started (2026-12-02)

New `riptide-dxil` crate: the 3.7 bitstream reader (VBR/blocks/abbreviations/char6/
blob/record tree), the module triple/data-layout, and five synthetic tests. The real
24,804-byte blob parses the header, `MODULE_BLOCK` (6,198 words, code 3) and `VERSION`,
then stops at the console module's `BLOCKINFO` abbreviation table. The next increment is
BLOCKINFO/abbreviation inheritance, then the typed module. The converter estimate is
unchanged (~1,200-2,500 lines).


### BLOCKINFO done (2026-12-02)

The fixed-width abbreviation id, the BLOCKINFO `SETBID`/`DEFINE_ABBREV` inheritance,
and the child block padding fix make the reader parse the real 24,804-byte module:
`dxil-ms-xb2`, 24 module records, 9 child blocks (TYPE 85, CONSTANTS 23, METADATA
62+18, FUNCTION 3219). Next: the typed module.


### Typed module done (2026-12-02)

The reader now decodes the real 24,804-byte module into module values (21 functions),
module constants (17), the function-local constants (76) and the `main` body: 275
blocks, 3,218 instructions, 556 calls, and the two `xbox.TypedLoad.i32` sites at
instructions 56/98 (value IDs 168/207, four operands each). Value IDs are the
relative/forward-reference scheme from LLVM's `PushValueAndType`, contiguous over
non-void instructions, with local constants before the body (base 114). 18 reader
tests, clippy clean. The writer (`riptide-dxil-writer`, #108) is available; next is
`!dx.*` metadata and then the mapping to `Module::write(&Target)`.


### Metadata done (2026-12-02)

The metadata blocks decode (48 definitions, 7 named nodes, 18 kinds) including
`!dx.version` 1.5, `!dx.valver`, `!dx.shaderModel` cs 6.5, `!dx.resources` and
`!dx.entryPoints` with `@main`. Record order gives IDs in the writer's creation
order, so the mapping is a replay. 21 reader tests.


### Reader -> writer mapping done (2026-12-02)

`riptide-dxil::lower` maps the typed console module onto `riptide-dxil-writer` and
writes a complete module. The real 24,804-byte blob re-emits as 27,868 bytes with
`BC C0 DE 21 0C`, and reads back with the same counts: 21 values, 93 constants, 48
metadata definitions, 7 named nodes, 275 blocks, 3,218 instructions, 556 calls and
the two typed-load sites. Writer extensions (switch, alloca, general gep, vector and
anonymous structs) landed in 886e336. Remaining: lower the two `xbox.TypedLoad.i32`
calls and validate on the host.


### Typed load lowered (2026-12-02)

`riptide-dxil::lower` now rewrites the two `xbox.TypedLoad.i32` calls (format 65 =
16_16_16_16_UNORM): `dx.op.bufferLoad.f32` (68) with offset 0, then per channel
`fmul 65535.0` + `fptoui` to recover the raw 16-bit field, and a `ResRet.i32`
rebuilt with `insertvalue` (status at [4]). The console declaration is dropped. The
real blob re-emits as 28,108 bytes with `BC C0 DE 21 0C`, 3,254 instructions, 556
calls, zero typed-load names. 25 reader tests. The host probe waits for the title
executable, which is not reachable on this machine.


### Host probe: E_FAIL (2026-12-02)

The lowered 28,108-byte blob (bufferLoad.f32 + *65535/fptoui, ResRet.i32 rebuilt)
passes the pre-pass but `CreateComputePipelineState` returns E_FAIL (0x80004005) on
call #48 (blake3 5e68767498c57eb6). The host throws a clean COM error from
D3D12Core (no LLVM abort), so it parsed the module. Count stays 48 host PSOs. Next
questions: the SRV class is StructuredBuffer<D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC>
(so bufferLoad.f32 may be the wrong op), the fourth operand 65 is not a byte offset,
and a control re-emit of an accepted shader is needed to separate the writer from the
lowering.


### Probe 2, validator bug and debug layer (2026-12-02)

`dxc.exe -dumpbin` runs the DXIL validator offline and named the first failure:
"Explicit load/store type does not match pointee type of pointer operand". The writer's
`gep` typed its result as pointer-to-source instead of the type reached by walking the
indices; fixed (writer + reader result type) and covered by
gep_types_the_indexed_element_not_the_source. The 28,104-byte module now passes the
offline validator, but the host still returns E_FAIL (0x80004005) on call #48. The
debug layer cannot be enabled: 0x887A002D (SDK_COMPONENT_MISSING), no elevation, and
the Agility SDK opt-in (exports verified, Epic 1.611 core+layer deployed) is ignored
by this OS (system D3D12Core loads). Metadata comparison: !dx.resources and
!dx.entryPoints are identical; only unreferenced TBAA nodes are not copied. Next:
structured-buffer lowering (rawBufferLoad at index*stride) or a debug-layer-capable
machine.


### Structured lowering fails too; route (b) (2026-12-02)

The structured lowering (`rawBufferLoad.i32` 139 at `index * 48`, mask 3, 16-bit field
extraction) passes `dxc -dumpbin` (28,024 bytes) and the host still returns
0x80004005 on call #48. Both reasoned lowerings are validator-clean and both rejected,
so the load op is unlikely to be the sole cause; the re-emission differs from the
original in abbreviation, block order/latch folding, merged constants, missing
METADATA_ATTACHMENT and re-interned types. Switch to the documented fallback (b): patch
the original 3.7 module in place. The patch is not a plain repoint: the structured call
needs a byte-address multiply and field extraction, so it is the ~300-600-line in-place
editor from the plan.


### Control fails: re-emission proven, route (b) (2026-12-02)

The unchanged re-emission (Keep mode, 27,864 bytes, dxc -dumpbin clean, sha256
C5008DA5...) also returns E_FAIL 0x80004005 from the host. The writer's re-emission is
sufficient to fail without any lowering, so route (b) is mandatory: patch the original
3.7 module in place. The first patch is the minimal one: rename the single 4-parameter
ResRet.i32 declaration to dx.op.bufferLoad.i32 (same signature) and set the two call
constants to opcode 68 and offset 0, leaving every function-body byte untouched. If the
validator accepts it, the host probe follows; otherwise the structured insertion
editor is next.


### Route (b) minimal patch: validator-clean, host E_FAIL (2026-12-02)

riptide-dxil::patch_typed_load rewrites the original 3.7 bitstream in place: rename the
single 4-parameter ResRet.i32 declaration to dx.op.bufferLoad.i32 (same signature) and
set its opcode/offset constants to 68/0. 24,804 bytes stay 24,804; dxc -dumpbin passes;
the two calls read dx.op.bufferLoad.i32(68, handle, index, 0). The host still returns
E_FAIL 0x80004005 on call #48. With the unchanged re-emission control also failing, the
writer and the console name/opcode are not the only causes; the rejection is at the
shader/PSO level. Stop and decide: full in-place insertion editor (structured call) or
investigate the PSO context the loader passes for call #48.


### PSO-context check: original aborts the host reader (2026-12-02)

Submitting the original 38,248-byte container unchanged to call #48 makes the host
abort with "Invalid record (Producer: 'LLVM7.0.1' Reader: 'LLVM 7.0.1')". Context diff
versus accepted call #1: same triple, DXIL 1.5, cs 6.5, node mask 0, flags 0, cached
PSO null, 4-byte-aligned lengths; call #47 shares #48's root signature and is accepted.
So the context is fine and the module records are the problem. Decision rule applied:
do not build the insertion editor; make a host-consumable shader from the lifted IR.
Also noted: the probe replaces a DXBC container; earlier lowered probes passed raw
bitcode, so a future probe must be container-wrapped.


### Container splice: both variants E_INVALIDARG (2026-12-02)

Built two containers from the original: (a) the DXIL part's bitcode replaced by the
24,804-byte in-place patch (same size; only 152 bytes differ; container 38,248 B), and
(b) by the writer's unchanged 27,864-byte re-emission (DXIL part 34,340 -> 37,400, XDAT
program size 27,888, xbop offset 27,984, container 41,308 B). Both return
E_INVALIDARG (0x80070057) at call #48; raw bitcode returned E_FAIL. Per the matrix,
switch to the offline AOT recompile of the lifted IR. Caveats: the container digest is
not a standard hash of the original (left untouched with the HASH part), and the STAT
part carries a second metadata-only module that still names xbox.TypedLoad.i32.


### Second container round (2026-12-02)

Accepted DXIL parts have the same header+wrapper+bitcode+xbop shape as #48 (pure
bitcode is not the format). Patching STAT (A1) or removing it (A2) still gives
E_INVALIDARG, as does the writer-lowered rawBufferLoad module (28,024 B, validator-clean)
in the normal part (W1). So a host-valid writer emission in-container is also rejected;
the next step is the offline AOT recompile of the lifted IR.


### DXC control passes; module content is the wall (2026-12-02)

A trivial DXC cs_6_0 container is accepted at call #48 (path probe: 48 real + 1
stand-in), so the PSO context/root signature/container path are fine. Accepted parts are
console-shaped (112-byte XDAT header + wrapper + bitcode + xbop) or DXC-shaped (16-byte
header + wrapper + bitcode): both are accepted. Dropping PSV0/HASH changes nothing; the
console XDAT/xbop shape gives E_INVALIDARG, while a DXC-shaped part with our patched or
writer-lowered module compiles and returns E_FAIL. The wall is the module content.
Recompile with DXC-shaped parts is the next slice. lower_with now uses
try_call/try_write (Error::Writer), closing the writer half of the robustness issue.


### Metadata diff + C matrix (2026-12-02)

DXC reference: dxil-ms-dx, DXIL 1.0, cs 6.0, numthreads entry point, no resources, no
dx.op declarations. Ours: dxil-ms-xb2, DXIL 1.5, cs 6.5, 3 resource ranges, 20
declarations. C1/C2/C3 (DXC parts, DXC 6.0/1.0 header) give E_INVALIDARG; C2c/C3c (same
parts, module-consistent 6.5/1.5 header) give E_FAIL for both the patched module and the
dx-triple writer module. So the E_INVALIDARG was the header-version mismatch, and the
triple alone is not the wall. The module content is; the recompile slice is justified
with the DXC-shaped target.


### DXC reference for the exact operation is accepted (2026-12-02)

An HLSL structured buffer with 48-byte elements, two dwords loaded at the element, four
16-bit extractions and a status check compiles with DXC to cs_6_5 and is accepted at call
#48 (path probe: 48 real + 1 stand-in). The reference is 1,532 bytes: triple dxil-ms-dx,
DXIL 1.5, cs 6.5, six declarations (main, threadId, rawBufferLoad, checkAccessFullyMapped,
rawBufferStore, createHandle), SRV 12/48 + UAV 12/16, numthreads entry point. Our
writer emission differs in the declaration set (20 incl. console intrinsics), resource
metadata and entry-point attributes. Next writer increment: match the reference. Container
invariant: the DXIL part header's program/DXIL version must match the module, else
E_INVALIDARG before compilation.


### Widened reference rejected: interface wall (2026-12-02)

The DXC reference rebuilt with the real interface (SRV t12 stride 48, UAVs u11/u12, CBV
b76, numthreads 1024) returns E_INVALIDARG at call #48, while the trivial/narrow
references (no resources / t0+u0, 1 thread) pass. The console module records the same
resources at 0-based DXIL binds (0/0/1/0, space 0); DXC maps the registers to binds
12/11/12/76. Decision point: the interface as specified is the wall, or the reference
must use the console's DXIL binds. No register was changed in the failed run.


### Root signature contract + 0-based reference accepted (2026-12-02)

Dumped #48's root signature with D3D12's deserializer: 4 params, flags 0 - root constants
b0 (19 dwords), root UAV u0, root UAV u1, root SRV t0, all space 0, visibility ALL. The
DXC reference recompiled with the console numbering (t0/u0/u1/b0, 1024 threads) is
accepted at call #48 (48 real + 1 stand-in). The earlier t12/u11/u12/b76 reference was
rejected because it did not match the root signature. The interface is cleared; the
remaining wall is module encoding (entry-point attributes and declaration set).


### A/B results (2026-12-02)

Entry flags decode: 0x900010 = bit 4 raw/structured + bit 20 i64 + bit 23 native 16-bit;
reference 0x1010 = bit 4 + bit 12 tiled resources. Guard kept bits 4 and 20 (semantic),
cleared only bit 23 (no native i16/half types in the module). A = E_FAIL. B: all 19
declarations are referenced by the body, so the used-set pass drops nothing; the module is
identical to A. The remaining deltas are the body and resource formats, not dead
declarations or flags. Added an entry-flags override to examples/lower and a
used-functions filter to lower_target.


### Resource bind check + writer round-trip (2026-12-02)

Our !dx.resources is console-numbered: SRV bind 0, UAVs 0/1, CBV 0, space 0; 76 is the
CBV format, not a bind, so no renumbering. Round-tripping the accepted bind-0 reference
through our writer (Keep) gives a dxc-clean 1,888-byte module with identical metadata
(zero fields as Integer(0) vs i32 Null), but the containers return E_INVALIDARG: the full
one carries the original HASH/PSV0/STAT (stale for the new bytes) and the minimal one
drops them (also rejected). The writer's encoding is neither exonerated nor proven; the
next confound is generating DXC-consistent parts for a re-emitted module, or preserving
the bitstream.


### Correction + 49th PSO (2026-12-02)

The round-trip "container-blocked" result was the DXBC header digest, not the writer. The host
checks DXC's `ComputeHashRetail` over `container[20..]` (port `crates/riptide-dxbc/src/checksum.rs:5`;
`repack.rs:46` writes it); the ad-hoc probe builder left the reference digest on changed bytes,
so every rebuilt container returned `E_INVALIDARG`. With a fresh digest, the ladder shows PSV0 is
required at call #48 (minimal parts alone `E_FAIL` even with DXC's own module) and STAT/HASH are
optional; the re-emitted reference is accepted at rung 2 (2,204 B). The title's lowered 49th
module (flags `0x100010`, 28,024 B) with the title's SFI0/PSV0 and a DXC-shaped DXIL part
(28,340 B, digest `421b97ed...`) creates the 49th host PSO (run: 49 created, 0 failed, 0 draws).
The writer/converter are host-consumable; raw UAV 11/0 + CBV 76 are accepted with the title's
PSV0. Call #49 (the 50th PSO, 11,840 B, blake3 `caa78b8c`) stops at
`xbox.V_PK_MAX_F16`/`xbox.V_PK_MIN_F16` (`E_NOTIMPL`). Next: loader-side container rebuild for the
lowered module, then the 50th shader's intrinsics. The recompile is not required by this
evidence.


### Default loader path: 49 without the probe (2026-12-02)

The loader now parses the console container with the named `parse_console` (`parse` stays
strict), replaces only the DXIL part with the DXC-shaped header + lowered bitcode,
`replace_part` writes the retail digest, `riptide-verify` checks it, and the full 9-part
container (SFI0 ISG1 OSG1 PSV0 RTS0 STAT ILDN HASH DXIL) is submitted. Default run: 49 host
PSOs, 0 failed, 0 draws; rebuilt 31,956 B, digest 97db9185..., original flags 0x900010. The
50th PSO (call #49, 11,840 B, blake3 caa78b8c) stops at xbox.V_PK_MAX_F16 /
xbox.V_PK_MIN_F16; next is the DXC half2 min/max reference.


### 50th reference accepted (2026-12-02)

The 50th module is cs 6.5, 64 threads, no SRV, raw UAVs 0/1, CBV 0 16 B, and calls
xbox.V_PK_MIN_F16 / xbox.V_PK_MAX_F16. A DXC reference doing half2 min/max on an i32 split
into two 16-bit lanes (`asfloat16`/`asuint16`, `-enable-16bit-types -HV 2021`) is accepted at
call #49 with the 50th's SFI0/PSV0 (ref50-min-psv0.dxbc, 1,904 B, digest bbbb0a11...): 50
host PSOs, 0 failed. Next: lower the two intrinsics to bitcast <2 x half>, fmin/fmax, bitcast
back, and probe the default path.


### Packed half min/max lowering + 53 default PSOs (2026-12-02)

The 50th intrinsic is `{half,half} (i32, {half,half}, {half,half})`; the accepted DXC
reference proves `dx.op.binary.f16` FMin=36/FMax=35 per lane. The converter now supports
`Half` (writer record 10), module globals with their address space, half constants and the
two packed-half intrinsics (two per-lane `dx.op.binary.f16` calls). Default run: 49th, 50th,
51st rebuilt (97db9185/f4e45424/2c60c318), 52nd/53rd pass; **53 host PSOs, 0 failed, 0
draws**. The title then crashes (breakpad). Next: the first failure after the PSOs / the
draw slice.
