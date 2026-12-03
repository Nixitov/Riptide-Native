# NEXT

Read this first. It answers "what do I do next" in under a minute. Rewritten at the
end of every work session.

**Updated:** 2026-12-03.

## Process (non-negotiable)

Read `PROCESS.md` and this file at the start of every turn. Re-read
[`docs/agent-process.md`](docs/agent-process.md) after any context summary or
compaction, and load the skill named there for the current slice.

- **No blocking question dialogs.** Not the `question` tool, not an OpenChamber answer
  page. A decision that needs a human goes in `docs/REQUESTS.md` with the question,
  options, recommendation, cost and default.
- **Take reversible, cheap recommendations** and label them (`DECISION-DEFAULT`). The
  maintainer overrides later; they do not unblock the work at 4am.
- **Public claim before work.** At the start of every turn run `tools/claims.ps1`
  (or `gh issue list --state open --json number,title,labels`) and inspect every
  issue labelled `claim` **or titled `[claim] ...`**. Do not start a slice/file claimed
  by someone else; open a claim issue before a new slice and keep its status current.
  The protocol is pinned in #12; **#51/#57/#61/#63/#66 are closed**; our active claim is

  **#77 writer plan / converter for `xbox.TypedLoad.i32`** (the writer port is contributor

  claim **#91**; the converter is ours), and **#56 wire the submit recorder + first live

  submit** stays blocked on #77 and the downstream order. Contributors own **#14 Slot 41**,

  **#15 Proton launcher**, **#16 runner self-AV**, **#19 DStorage (#4)**, **#60 submit

  recorder** (merged), **#69/#70/#71/#74 shader front-end prep**, **#88/#89/#90 draw /

  ExecuteIndirect / census**, and the PSO builder **#44**; do not take them. #52 stays

  blocked.
- One title instance; check `public-v082/tools/game.lock`; launch only through
  `tools/run-bounded.ps1`. No game data in the repository.

## Current milestone

**N0 is done: the title creates its own real device and queues.** Run 13
(`docs/evidence/2026-12-02/2026-12-02-loader-live-13.md`) used the real path
(`RIPTIDE_D3D12_REAL=1`) and created a host `ID3D12Device` (12_0), answered
`GetCustomHeapProperties` for heap kinds 1/2/3, and created a real direct
`ID3D12CommandQueue`. Everything after the device/queues is the renderer.

Run 14 (`docs/evidence/2026-12-02/2026-12-02-loader-live-14.md`) added the fence and
console-queue slice: five shared host fences (`flags=0x1`) and four real host COMPUTE
queues from `CreateCommandQueueX` (console engines 1, 2, 3 and engine 0/queue 1). The
queue mapping is logged once per distinct console key.

Run 15 (`docs/evidence/2026-12-02/2026-12-02-loader-live-15.md`) added the real DIRECT
host allocator; the title then named `CreateCommandListX` (slot 73) with the same
allocator and the console description `{kind=0 DIRECT, flags=2, nodes=1,
barrier_batch=0}`.

The command-list slice is implemented: a real host graphics list from slot 73, Close at
9, Reset at 10 and 139, allocator/list kind pairing with both kinds and the caller RVA,
and stream counters (calls/lists/draws/dispatches/copies, first twenty calls of the
first list). The flags are decoded, not passed: `flags=0x2`/`0x6` are unrecovered
console-only hints, not the known `ENABLE_IB_CHAINING=0x1`.

Run 16 (`docs/evidence/2026-12-02/2026-12-02-loader-live-16.md`) accepted the slice:
581 lists created/closed, DIRECT and COMPUTE, with the kind pairing held. The first
list's calls were `SyncBottomOfPipeX` (131/132), `SyncTopOfPipeX`, `Close`; there was no
`Reset`. Stream counts: **lists=581, calls=591, draws=0, dispatches=0, copies=0** — no
recording call has arrived.

Run 17 (`docs/evidence/2026-12-02/2026-12-02-loader-live-17.md`) accepted frame pacing
(ADR 0014): a 33,333 us interval, origin and flip scheduled at offset 0. The title did
not wait; the next call is `GetDescriptorHandleIncrementSize` (slot 15, heap type 0).

Run 18 (`docs/evidence/2026-12-02/2026-12-02-loader-live-18.md`) accepted the host
increment size (32 for CBV/SRV/UAV), then named the first GPU-memory resource:
`CreatePlacedResourceX` (device slot 133) at a title VA, state UNDEFINED, before any
descriptor heap. The resource policy is written before wrapping it:
`docs/plans/N3-resource-policy.md` and ADR 0015.

Run 19 (`docs/evidence/2026-12-02/2026-12-02-loader-live-19.md`) identified the first
resource: a **174 MiB write-heavy buffer** at VA `0x162f0000`, the translator's
constants/skinning span (`0xAE00000`, routine `+0x1e86440`). The `0xae00000` traffic line
is an upload source, not a readback; the title writes 17 MB a frame in ~600 pieces
(`port.rs:20-21`). CPU reads of GPU-written bytes are unproven.

Run 22 (`docs/evidence/2026-12-02/2026-12-02-loader-live-22.md`) implemented ADR 0016
slice 1 and created a real 174 MiB GPU-local resource: VA `0x239c0000`, host
`0x2f2c29be260`, GPU `0x12000000`, size `0xae00000`, alignment `0x10000`. The page watch
is pending because the title creates the resource before mapping its pages (`MEM_RESERVE`);
it arms on `XMemMapPhysicalPages` and requires the whole range. No CPU touch was reached.

Runs 24-34 (`docs/evidence/2026-12-02/2026-12-02-loader-live-34.md`) measured the first
descriptor heap. The title asks for **1,245,184** shader-visible CBV/SRV/UAV descriptors;
the host accepts a **1,000,000**-slot heap (`DESC-HEAP-CAP`), and the host GPU handle is
valid. The console description carries a **placement** `{address, size}`: run 34's is
`0x204b0000`, `39,845,888` logical bytes. The title's own allocation for the CPU shadow is
**10,485,760 bytes**; the title wrote all 2,560 pages / 327,680 slots, max index
**327,679**, and stopped. The samples are the heap's free-list initialisation
(1, 2, ..., `0xFFFFFFFF`), not live descriptors. No tail slot was touched; the logical
tail is unbacked and is not watched. The next 10 MiB region belongs to another allocation
(`0x20eb0000`), and the 174 MiB resource starts at `+11 MiB`; the earlier count had
treated those foreign regions as committed.

ADR 0017 is accepted with run 34: identity slots + copy-on-bind. The host heap stays
1,000,000 slots; a bind copies only the named 32-byte ranges from the shadow to the host
heap at the same index.

Two host ABI fixes from this slice: `GetResourceAllocationInfo` is `(this, out, ...)`,
and `GetCPUDescriptorHandleForHeapStart` / `GetGPUDescriptorHandleForHeapStart` are
`(this, out)` with a hidden result pointer. Both were found from dumps.

Bind-only: **31 HLE / 463 host / 72 title / 21 missing**, 21 traps. Tests: 76.


## One next action

**#57/#61/#63 are in: the upload is refused, the dump is deleted, the console
root-signature flags are masked, and console compute-PSO slot 62 creates real host
PSOs.** The desc carries `flags=0x03000000` (bits 24-25); the loader drops
`0xff000000` on a copy (the translator's `CONSOLE_FLAGS`) and forwards to the host
serializer. The breakpad host is refused by name (`NET-REFUSE ... count=1`), the log
has no `HTTP Return code`/`result:`/`WinHttpReadData`, and the launcher prints
`DUMPS removed=1` with an empty `temp`. Slot 62 decodes the console compute desc
prefix, ignores the extension list (`pipeline.rs:695-708`), builds
`riptide-render::pso::ComputePipelineDesc`, and creates the host PSO through
`ID3D12Device::CreateComputePipelineState`. Runs 90/92 create **48 real host PSOs**.
ADR 0024/0025; evidence `docs/evidence/2026-12-02/2026-12-02-upload-and-root-sig.md`
and `2026-12-02-compute-pso-slot62.md`.

**#66 is in: the 49th shader is classified and the host no longer aborts.** It is
`XboxBvhBuilder+0x2c1b0` (38,248 B, blake3 `5e68767498c57eb6`), a valid `dxil-ms-xb2`
module. The only `xbox.*` name outside the 48 host-accepted shaders is
**`xbox.TypedLoad.i32`** (2 calls); every other name it uses is in the accepted set.
`hle/shader.rs` char6-scans the bitcode against the evidence-based allow list and fails
`SHADER-CONSOLE-ONLY` before the host call. Run 93: 48 real PSOs, then
`SHADER-CONSOLE-ONLY intrinsic="xbox.TypedLoad.i32" ... E_NOTIMPL`, no
`Invalid record`/`Program aborted`, upload refused, dump deleted, 0 draws.

**Writer plan with numbers (claim #77), not started.** The 7.0.1 control proved no stock
`llvm-as` emits `BC C0 DE 21 0C`; `21 0C` is the **DXIL-fixed LLVM 3.7** format. The
decision is **(a) generic writer + converter**:
- **Writer port (contributor claim #91):** `emit/bitcode.rs` 1,279 lines; needed Writer +
  IR + `write()` + block/VBR tables ~1,046 logic + 233 tests; add a generic triple/data
  layout (~10-20) and `InsertValue` (~30-50); no `opt.rs`/`census.rs`, no GFX10 front end.
  Target `BC C0 DE 21 0C`.
- **Converter (mine):** console DXIL 3.7 -> writer `Module`; ~1,200-2,500 lines with a small
  3.7 reader, or ~800-1,500 mapping + an LLVM binding. First integration and the host probe
  are mine.
- **(b) fallback:** a targeted patcher of the original 3.7 module is ~900-1,800 lines
  (targeted reader + in-place edit); take it if the writer port stalls or the converter
  exceeds ~2,500 lines.
Plan: `docs/plans/N3-typed-load-writer.md`.

**Converter started (2026-12-02).** New `riptide-dxil` crate: the 3.7 bitstream reader
(VBR/blocks/abbreviations/char6/blob/record tree) and the module triple/data-layout;
5 synthetic tests. The real 24,804-byte blob now decodes to a typed module: 73 types, 21 functions, 17
module constants, 76 function constants, and `main` as 275 blocks / 3,218
instructions / 556 calls. The two `xbox.TypedLoad.i32` sites are instructions 56/98
(value IDs 168/207); `!dx.*` metadata also decodes (48 defs, 7 named nodes, version
1.5, shaderModel cs 6.5, entryPoints with `@main`). The typed module now maps to `riptide-dxil-writer` and re-emits the whole blob
(27,868 B, `BC C0 DE 21 0C`, same 275 blocks / 3,218 instructions / 556 calls /
2 typed-load sites). The two `xbox.TypedLoad.i32` calls now lower to `dx.op.bufferLoad.f32` +
`fmul 65535.0`/`fptoui` and a rebuilt `ResRet.i32`; the blob is 28,108 B with
`BC C0 DE 21 0C` and no console name. Host probe: the lowered blob passes the pre-pass and (after fixing the writer's GEP
result type) the offline DXIL validator, but `CreateComputePipelineState` still returns
E_FAIL (0x80004005) on call #48; 48 PSOs. The debug layer is unavailable here
(0x887A002D, no elevation; Agility opt-in ignored). The structured lowering (`rawBufferLoad.i32` at `index * 48`) is `dxc -dumpbin`-clean
but the host still returns E_FAIL on call #48; both reasoned lowerings are rejected.
The unchanged re-emission control and the route-(b) in-place patch (rename the
4-parameter ResRet.i32 declaration to `dx.op.bufferLoad.i32`, constants 68/0; 24,804 B
unchanged, `dxc -dumpbin` clean) both fail the host with E_FAIL 0x80004005 on call #48.
PSO-context check done: the original 38,248-byte container, submitted unchanged to call
#48, aborts the host's LLVM 7.0.1 reader with "Invalid record". The context and shader
model match accepted call #1 (cs 6.5, DXIL 1.5, node mask 0, flags 0, same root family),
so no editor will help. The contract is dumped, the bind-0 reference is accepted, and the rebuilt-container
E_INVALIDARG was the DXBC header digest (DXC's retail modified MD5 over `container[20..]`),
not the writer. With a fresh digest, PSV0 is required at call #48 (minimal parts alone
E_FAIL even with DXC's own module); the re-emitted reference is accepted at 2,204 B. The
title's lowered 49th module with the title's SFI0/PSV0 and a DXC-shaped DXIL part creates
the 49th host PSO (49 created, 0 failed, 0 draws; probe-delivered container, real module).
The loader builds the container in `hle/shader.rs::prepare` with
`Container::parse_console` + `replace_part` + `riptide-verify`. The default path now lowers
the 49th typed load, the 50th `xbox.V_PK_MIN_F16`/`MAX` (per-lane `dx.op.binary.f16` 36/35)
and the 51st, and **creates 53 host PSOs, 0 failed, 0 draws**; the 52nd/53rd pass unchanged.
The post-53-PSO crash is named: EXCEPTION_BREAKPOINT (0x80000003) at the title's
game_scarlett_master.exe+0x1e6c2c5; call [device_vtable+0x250] (slot 74) returned E_NOTIMPL and
the title's jns falls into its own int3. The last recorded HLE is device slot +0x1E8 (61)
Device.Unknown E_NOTIMPL (ignored); last success is Device.CreateRootSignature S_OK. #56 is NOT
confirmed (no Queue.ExecuteCommandLists call). `RegisterPagePool` (slot 0x250) is implemented
per the translator (public-v082 70fb13b, GPL-3.0) plus the modeled-VA range check and a 40-bit
placement link; run: handle=1 base=0xe1c800000 pages=99776 bytes=6538919936 bits=40, and the
title passes it. **Probe answered (2026-12-03):** the probe indices were wrong, not `pc`
(fence `GetCompletedValue` 8, queue `Signal` 14; 7/13 called `GetDevice`/`EndEvent`). The
corrected oracle signals `S_OK`; the 53 PSOs, root sigs and the null pre-pool CBV stay
`completed=0x1`, and the first `0xffffffffffffffff` is at the post-pool
`Device.CreateConstantBufferView`. Slot 37 resolves to `D3D12Core.dll+0x528e0`; a fresh device
returns `S_OK` from 37, so the title's device is genuinely removed. The per-call oracle shows
the COPY `CreateCommandQueue` does **not** flip; the CBV does. Its inputs:
`handle=0x24870320` / host `0x25904de0320`, inside the 10 MiB shadow and 32 MB host heap
(`offset=0x320`, index 25, stride 32), `BufferLocation=0xd49401b00`, `SizeInBytes=0x80`.
`0x80` is not a multiple of 256; the address is a console/title VA in the `0xd49400000` title
pool with `resource=none` (the placed SRVs there have no host resource), so it was not
translated to a host GPU VA. The pre-pool CBV was `(0,0)` (null). No descriptor write outside
the shadow. The reason probe is restricted to a device `this` (run 58's `List.Close`
`0x11`/`0x14` were foreign-vtable reads); run 59's first reason is the CBV, `first=true`.
**CBV translated (run 64):** a real 256-byte-aligned upload buffer (`UPLOAD`, `ROW_MAJOR`,
`GENERIC_READ`) per descriptor slot; title bytes copied, `size=0x80 -> host_bytes=0x100`, host
descriptor rebuilt with `upload_gpu=0x11e1f000`. **No `DEVICE-REMOVED`**; `stage=CBV
completed=0x1`. Initial fill at creation; `refresh_constant_uploads()` at the
`Queue.ExecuteCommandLists`/`X` submit entry, matching the reference's submission-time copy
(no host submit yet, #56). The title pool at `0x749400000` is **not** the registered
`0xe1c800000` pool; placed SRVs there have no host resource and no `CreatePlacedResourceX`
registered that address, so an SRV/UAV still needs the registry entry.
**XG cleared (run 66):** `hle/xg.rs` implements `XGSuggestSwizzleMode` (`0x100 | mode`; 1D
`0x100`, depth `0x118`, render target `0x11b`, ordinary `0x105`) and a real ref-counted
`XGCreateTextureComputer` object with layout/element-offset/copy/tiling backed by
`riptide-texture`. `XG-TEXTURE create` ran; `xg_missing=0`, `av16f71=0`, `pso=53`,
`removed=0`, `stage=CBV completed=0x1`. **Placed registry done (run 72):** the three views
from caller `+0x4ecc821` carry complete 14-dword resource records (texture dim 3 256x128
format 61; buffers 6144/768); XG only computed the texture layout. `placed_resource_desc` reads
the resource record, and `create_placed_view_impl` creates real committed host resources on
demand, bypassing the page-pool gate only for this path (named deviation; removal when the
title's creator/pool registration is found). `created=3`, views `n=2/3/4` succeed, `pso=53`,
`removed=0`, `stage=CBV 0x1`. The host-copy fill from title memory is the next data gap (the
reference fills on first use; no draw reached). **XMem scatter fixed (run 77):** the
`+0xf2cc4b` call is `XMemMapPhysicalPagesScatter`, not a path resolver; `data0.rpf`/
`D:\LocalDumps` are the breakpoint reporter's path keys. The scatter subrange of the 24 GiB
placeholder is now split with `VirtualFree(MEM_RELEASE|MEM_PRESERVE_PLACEHOLDER)` before
`MapViewOfFile3`, and the mapped `SEC_RESERVE` pages are committed with
`VirtualAlloc(MEM_COMMIT)` (reference `show_as`/`split`, `commit_shown`). `break_f2=0`,
`av500=0`, `pso=53`, `removed=0`, `stage=CBV 0x1`; DStorage `EnqueueRequest`/`EnqueueStatus`/
`Submit`/`IsComplete` proceed (status after the read). **Slot 108 + title pool (runs 78-79):**
`+0xabfe1b` was `GetResourceAllocationInfo2` (slot 108), not a heap validator; it is
implemented and tested. The next wall was explicit `CreatePlacedResourceX` at
`0xd57c00000`, inside the committed 0x283 pool but outside the registered page pool;
a named title-pool deviation now creates real committed host resources from the
console record (normal placements stay pool-gated; removal when the 0x283 pool is
registered or the real creator path is found). `break_ab=0 break_cc=0 pso=53
removed=0`, `stage=CBV 0x1`. The AV at `game_scarlett_master.exe+0x24840c5` is **fixed**. `r14+0x270` is filled by
`game_scarlett_master.exe+0x247af60` with a fixed 4+4 title ring (not a loop; sizes
`r14+0x188=0x800` and `r14+0x18c=0x99c`), and the four bank-1 entries were null because
`Device.CreateQueryHeap` (slot 39) and `Device.CreateCommittedResource` (slot 27) were
`missing_device!` stubs returning E_NOTIMPL. Both now forward to the host and the readback
buffer is a real `ResourceObject`; `resource_at` skips committed resources (title address 0),
and an address-0 placed texture view creates a committed resource from the 14-dword record.
Runs 87-90: `pso=53 removed=0 break_ab=0 break_cc=0`, no AV. The target stand-ins are in:
`TARGET_STAND_INS = [(86,28),(115,28),(67,10)]`, applied only to RT/UAV textures; the
allocation is computed from the stand-in and records the difference (run 91: console 7372800
vs host 15728640, delta 8355840), views map their first word only when the resource is in that
stand-in, and a refused target is a named `TARGET-FORMAT` failure. A depth target with UAV
drops the UAV bit for the host (`resource.rs:3020-3032`); the colour twin is not implemented.
Run 92: `break_344196=0`, `refused=0`, `pso=53`, `removed=0`. The next wall was
`CreatePlacedResourceX` at `0xfa2400000`, exactly the registered pool end. The reference never
reads its page-pool table (`resource.rs:3498-3531`; `create_at_address` checks only `desc != null`
and `address != 0`), so its acceptance is not evidence of an inclusive range. The title's size is
hardcoded (`movabs r11,0x185c00000` at `+0x24796bc`, selected by the TLS/version check `+0x75140`)
and its helper keeps `pages-1` as the last index (`+0x1e6c1f3`). Diagnostic run 94
(`RIPTIDE_POOL_END_PROBE=1`) placed at `0xfa2400000` (xmem `Committed`, backing 186897) and saw
**no second `RegisterPagePool`** (`registers=1`): the title's allocator places one page past its
own last index into a committed page. Final handling is a named deviation:
`pool_end_deviation(address, committed)` allows only a registered pool's exact `end` when the xmem
model says `Committed`/`Mapped`; `end + 1` and an uncommitted `end` stay outside, and it logs
`D3D12-POOL-END-DEVIATION` with the removal condition. `RIPTIDE_POOL_END_PROBE=1` only adds verbose
logs now. Run 95 (default): `pso=53 removed=0 refused=0 break5707=0 deviation=1`. The APU slice is
now real: `acphal` implements the heap (`ApuCreateHeap`/`ApuAlloc`/`ApuFree`/maps), the SHAPE context
arrays, and `AcpHalCreate` with a real Acp object (`connect`/`submit`/messages); `xapu` implements
`XApuConnect`/`Disconnect` and the control command/result queue, with `PROCESS` a named `E_NOTIMPL`
(no Opus/XMA decode). The DSP slice is now real too: `dsp` implements
`XDspConnectWithMaximumStreamLimit` with the reference validation, real `Dsp`/`Stream`/`Status`
objects, `XDspActivate`/`Deactivate`/`Disconnect`, and `XDspSubmitCommand` with the real
status/ticket (output silence; convolution not computed, named). Run 101: `break43ad94e=0`,
`apu_missing=0`, `dsp_missing=0`, `pso=53 removed=0 refused=0 deviation=1`. The breakpoint clears
because the DSP calls are real, not a stub. The next failure is a compute-PSO family: run 102
(`RIPTIDE_SHADER_DUMP`) has 53 created and 209 failed (190 `E_INVALIDARG`, 19 `E_OUTOFMEMORY`). All
209 share one **7-part console container** (`SFI0,ISG1,OSG1,PSV0,HASH,DXIL,PRIV`; 209 unique hashes,
sizes 572..69384); the first failed call is #53 `40f2f9ed6d702c11` (1264 B, `node_mask=1`, heap).
Run 105 names the real cause: the `DXIL` part has **no LLVM bitcode**. It carries an `XBCH` XDAT
entry whose zlib stream inflates to native `FSSM`/GFX10 (version `0x101`), so `riptide_dxil` cannot
re-emit it and the "PC-shaped rebuild" plan does not apply. Across the 271 run-102 dumps, 219 are
`XBCH` with no `BC C0 DE`; the 52 that carry bitcode (including #52 `162216b9cfd91aaf`) stay on the
bytecode path. `prepare` now fails the native-only shape by name before the host sees it:
`SHADER-PREPARE native console shader: FSSM/XBCH ...`. Run 105: `pso=53 failed=0 rebuild=3
prepare=151 native=151 removed=0 refused=0 deviation=1 apu_missing=0 dsp_missing=0`; #52 still
creates an object. **The native front end is ported** as `crates/riptide-shader` (ADR 0026,
reference `victory-shader` 70fb13b, `NOTICE` file-level): pure/offline, 178 tests. **The first
vertical slice is green:** #53 decodes to IR, emits a 2680 B `cs 6.6` DXIL container,
`riptide-verify --check-psv0` accepts it, and a real RTX 5070 creates a compute PSO with the
translated root signature (`pso=0x...`, `user_data_dwords=8`, one static sampler, no root
descriptors). Evidence: `docs/evidence/2026-12-03/2026-12-03-native-shader-vertical-slice.md`.
The D3D12 enum order and heap flags found there are `32BIT_CONSTANTS=1, CBV=2, SRV=3, UAV=4`,
flags `0x400|0x800`; the layout test pins them. **The bind remap and dispatch are green:**
`crates/riptide-render/src/roots.rs` maps title slots to `b0` dwords using only
`HostShader.user_data` and fails by name otherwise; #53 (`UserData { index: 4, slot: 0,
Table, dword: 0 }`) dispatches on the RTX 5070 with the translated root signature and writes
a known 8x8 UAV (source/expected/readback `1..64`, no device removal). The sample's `unorm`
bit is clear, so the title's CBV holds the inverse dimensions (`1/8`), not a copy scale; the
first attempt with `1.0` proved the normalization contract. Evidence:
`docs/evidence/2026-12-03/2026-12-03-native-shader-bind-and-dispatch.md`.
**Loader setters and the pack are in.** `SetComputeRootSignature` / `SetComputeRootDescriptorTable` /
`SetComputeRoot32BitConstant(s)` now map through `map_user_data` (and the table's heap offset);
`SetPipelineState`/`SetDescriptorHeaps` forward. The loader tests pin table `b0[4]=0x60` and
constants `b0[0]=9`. The offline `native_pack` bin translates (release profile, key `0ecc2a?`)
and the runtime loads the entry, decodes it, verifies it, and never translates. Run 106:
`pso=54`, `failed=0`, `translated=1`, `registered=1`, `removed=0`, `native_refused=41`
(unique refusals before the next wall), #52 accepted. `+0xf2cc4b` is not reached. The
allocator slot 9 `SetAllocatorCallbackX(callback, context)` is now recorded on the allocator
(lifetime of the object) and returns S_OK; the callback's **invocation** ABI is not known (the
pointer lands inside a `.pdata` sort loop) and is not guessed. The AV at
`D3D12Core+0x23742f` was **not** the callback: it was our `SetDescriptorHeaps` forwarding console
heap wrappers (D3D12Core string ?Node mask mismatch between descriptor heap and command list?).
`list_heaps` now unwraps each heap to its host heap and fails by name on a foreign one; the
binding heap base is the console heap start. Run 108: `pso=54`, `failed=0`, `translated=1`,
`registered=1`, `removed=0`, `native_refused=213` (+#53 = 214/219 reached), `EXCEPTION first=0`,
#52 accepted; the run reaches `+0xf2cc4b` and `+0x3dda76b` (not chased). The five unreached are
the run-102 tail (`17fba369?`, `305809281?`, `6b60e764?`, `7dfd9a07?`, `e4d850a7?`). The
next slice is in: `Queue.CopyPageMappingsBatchX` is a real page alias (kinds 0/1/2/3, 64 KiB,
pool frames -> `map_pages`, `UnmapViewOfFile2` for kind 2, named failures; unit test), and the
graphics setters (`SetGraphicsRootSignature`/`SetGraphicsRootDescriptorTable` stage-aware,
`RSSetViewports`/`RSSetScissorRects`/`OMSetBlendFactor` forwarded) reach the host. Run 110:
`pso=54 translated=1 registered=1 removed=0`, `native_refused=259` (+#53 = 260), `EXCEPTION
first=0`, page mapping `count=1 pool=0xe1c800000` with no failure, all four graphics setters no
longer missing, #52 accepted; reaches `+0xf2cc4b`/`+0x3dda76b` (not chased). All 219 run-102
native containers (including the five previous tail hashes) are reached; the other 41 of 260 are
new native containers on the further path. Evidence:
`docs/evidence/2026-12-03/2026-12-03-native-pagebatch-graphics.md`. Pack rule: the key includes
the translator source revision; a formatting-only shader change changes it (`0ecc2a` ->
`bacbbd27`), so rebuild the pack with the loader's source. A mismatched pack is refused by name
("is not in the translation pack: pipeline ..."); offline failure is a build error, live miss is
counted. The 219 are not batched. **Scatter page-0 unmap (run 112):** `+0xf2cc4b` is
`xmem.dll!XMemMapPhysicalPagesScatter` returning 0, not a path key. The title maps
`0x540040000/0x540050000/0x540060000` to `0x162590/0x1625a0/0x1625b0`, then asks for page 0 at
each (the reference's unmap). `map_pages` now unmaps on null `pages`, and the scatter maps page 0
to the null pointer; test `a_scatter_with_page_zero_unmaps`. Run 112: `scatter_failed=0`,
`+0xf2cc4b` gone, `pso=54 translated=1 registered=1 removed=0`, 642 unique refusals + #53 = 643,
#52 accepted, page mapping `count=1`. The terminal is now **only** `+0x3dda76b`: a `strncmp`
chain on the 32-byte crash-context text at `rsi+0x2e` (the object holds
`guid=00000000-0000-0000-0000-000000000000` and XML), no AV/throw/device removal; the title writes
a 30,642,893-byte minidump and tries `submit.backtrace.io` (DNS 12007). ~9.5 s, not the 120 s
bound. No draw. **Queue submit and present (run 113):** `Queue.ExecuteCommandLists`/`X` map
console lists to our host lists (registry + `closed`) and call the host queue; `Queue.PresentX`
creates a hidden-window swapchain on the DIRECT queue and presents every call with the real DXGI
status. Run 113: `exec_missing=0 present_missing=0`, 4 submits (1+1+1+2 = 5 lists), 2 presents
(S_OK), `removed=0`, `pso=54 translated=1 registered=1`, 642 refusals + #53 = 643, #52 accepted;
draws 0. The 625 are created/closed, not submitted. **List state/sync (run 114):** `IASetPrimitiveTopology`, `OMSetStencilRef`, `BarrierGroup` and
`SyncTop/BottomOfPipeX` call the host; the newer layout's writes (71/72) and waits (73/74) are real;
16 writes and 4 met waits. **ClearRenderTargetView and the device removal (runs 115-153):** the loader called PC slot 52,
which is `BeginQuery`; the live vtable scan gives `ClearDepthStencilView = 47`,
`ClearRenderTargetView = 48`. Fixed to 48. The minimal committed 3840x2160 RGBA8 experiment:
`rt-only` and the title's `rt+uav` (flags 0x5) pass with readback `RGBA=[0,0,0,0]` exact; a typeless
view removes the device at execution (must be concrete); an array2 resource removes the device (not
the title's array 1). The later `0x887A0001` removal was not a recorded command: a record limit showed
an **empty** list still removed. The title shares one host allocator across several lists and the
loader reset it per list, invalidating the earlier closed lists' commands; each host list now gets its
own host allocator (as the reference's `HostList` does). Run 153: `clear=4 bad_close=0 reset_failed=0
submits=4 presents=2 removed=0 draws=0`; the second present is accepted. The PC slot map is pinned by a
test; `wait_for_submit` treats the MAX sentinel as a removal; a duplicate host list is refused. Native
count remains strict subsets of run 113's 642. `+0x3dda76b` recorded, not chased. Evidence:
`docs/evidence/2026-12-03/2026-12-03-native-allocator-shared-device-removal.md`.
**Present image (run 157):** the plane wrapper has a host resource (3840x2160 format 28) and the
swapchain is now the plane's size. A dedicated copy pipeline records `COMMON/PRESENT -> COPY_DEST`,
the plane `COMMON -> COPY_SOURCE`, copies the plane into the back buffer, copies both sides to 33 MB
READBACK buffers and restores the states. The readback is byte-equal to the title's plane
(`bytes=33177600 equal=true psnr_db=inf hash=0x7f2c?`); `nonzero=0` because the plane is the RT
cleared to `[0,0,0,0]` and the title records 0 draws. `presents=2 removed=0`. Evidence:
`docs/evidence/2026-12-03/2026-12-03-native-present-image-copy.md`.
**#88 phase (runs 159-213):** the identity path is real, the graphics adapter is proven, the depth
format-53 resource hosts as D32_FLOAT (40)/R32_FLOAT (41) with dependent views skipped/counted, and
the format-86 target hosts as `86 -> 28` with a valid zero host clear (named content deviation). The
console slot map is corrected from the reference: **25 = `set_pipeline`** (`list.rs:2842`), **44 = SRV**
(`list.rs:2856`), **47 = index buffer**, **142 = ignored sample mask** (`list.rs:2144-2159`), not a
setter. Slot 142 now returns S_OK; slot 25 maps a registered host PSO or one unambiguous host-PSO field
in a commit-checked wrapper. Run 213: **0 slot-25 calls** (the `[rax+0xc8]` path is skipped while the
pipeline pointer is null) and **0 hits** at the `0x31d50` phase guard (`RIPTIDE_PHASE_PROBE=1`; the filter
hooks fired 1047 times), so the title never reaches the pipeline-bind phase. The removal bracket is per-call and fake-host tested. The host SRV width is fixed: `widen_view_desc`
rebuilds the PC width (TEXTURE2D 7, TEXTURE2DARRAY 9, BUFFER 8, BUFFER UAV 10, ...), with the missing
`ResourceMinLODClamp` word zero; test `a_six_word_texture2d_srv_gets_the_seventh_host_word` holds it (228
tests). The buffer SRV is now mapped by name: its console union starts at word 4 (pad at 3) and the fields are
FirstElement (u64), NumElements, StructureByteStride, Flags; `0x1680000` is NumElements, not a stride. The
real-record test asserts the host fields and the TYPELESS/RAW rule (229 tests). Run 216 (wall harness) still
flips at `Device.CreateShaderResourceView`, but on a **valid structured buffer**
`[0x0, 1, 0x1688, 0, 0, 0x1c200, 4, 0]` (UNKNOWN, FirstElement 0, NumElements 0x1c200, stride 4) covering the
460,800-byte resource, so the field-order wall is cleared at the descriptor level and the remaining removal is
not the buffer mapping. Runs 217-218 log the resource and the call arguments: both the console and host resource are buffers
(`dim=1`, 460,800 bytes, format UNKNOWN, flags 0x4), the handle is 32-byte aligned at index 83 of a
shader-visible CBV/SRV/UAV heap (kind 0, flags 0x1, 1,000,000 slots), and the resource is registered with a
matching host COM pointer. The two succeeding texture SRVs use the same heap; the only difference is the
buffer view. The global cross-thread oracle (run 220) names the buffer SRV as the first `S_OK -> INVALID_CALL`
transition on tid 10844 with no overlapping call. The resource heap is DEFAULT committed, flags 0x4,
host desc dim=1/460800/format 0/ROW_MAJOR, all valid. The offset test fixes the layout: `D3D12_SHADER_RESOURCE_VIEW_DESC.Anonymous` is at offset **16**, not
12, because the 8-byte-aligned union follows the mapping word; word 3 is padding. The console record matches
that, so the loader copies the words in place and the widths include the padding word (BUFFER 9, TEXTURE2D 8,
TEXTURE2DARRAY 10). The device-gated named-field test passes and the buffer SRV now writes a real descriptor.
Run 224: the UAV union is at word 2 (no `Shader4ComponentMapping`); the named-field device test passes
(236 tests). The depth-53 UAV (console format 53 hosted as D32_FLOAT, view format 0x38, dimension 5, array
size 6) is now skipped as a named deviation: a null descriptor is written and `VIEWS_SKIPPED` counts it.
Run 225: 312 depth-UAV skips, `skipped_views=4282`, **no device removal**, 57 presents. The crash is the title's
shutdown `memset` through a null pointer. Run 25 named the object: the slot is at RVA **`0x76b4260`** (the
`0x77e4260` was off by `0x130000`), it holds **0**, and no title code stores `0x40`. The initialiser at
`0x5eb6aec` stores 0; the consumer at `0x5ebea22` reads 0 and calls `memset(0, 0, 0x40000)` at `0x5ebea33`.
VCRUNTIME's memset aligns the null destination up by `0x40` (`R9=-0x40`, `R8=0x40000-0x40=0x3ffc0`), so the
fault address `0x40` is an artifact, not a stored pointer. The populate site is named: `0x2913480`
(`mov [rsi+0x10], rax`) stored the getter result `0x0` for the record at `0x76b4250` (and `0x76b42f0` for
`0x76b4300`); the getter `0x4fd2940` returned 0. Run 28/29 name #483: `f20` is the host `ResourceObject` for the
256x256 texture `0xd1ee90000`/`0xd1ee60000`; `[vt+0x58]` is `resource_gpu_address` (resource vtable slot 11) and
returns `gpu_address=0` (a texture has no `GetGPUVirtualAddress`); the mapping `0x700000000..0xD00000000`
excludes 0. Run 29 with the UI pack drops the "no translation" lines but `native_refused=2682`;
`SetPipelineState=0` and 25 dispatch E_NOTIMPL, while the crash log says `Game State: Game Init`, `Frame: 0`,
`Streaming Requests: 5`. Run 30's first refused init `Dispatch` (line 67383) has the task-path stack
`+0x2215eca -> +0x23cf104 -> +0x23cf210 -> +0x4fd1ae5 -> +0x4fd1c3e -> +0x122216 -> +0x1236d2`, not the
title-main thread; the 256x256 resource is `dimension=3` TEXTURE2D, so its zero VA is correct and the exit
cause is elsewhere. The entry thread returns through the CRT exit path while the render thread presents
(37 frames); the exact return branch is not logged, but the refused init work is the best-supported cause. The bind is absent: no slot-25 call (`SetPipelineState=0`), no `SetPipelineState1`/state object, no other list; `Device.CreateGraphicsPipelineStateX` (slot 57) is a loader stub (`E_NOTIMPL`, first hit `+0x247757e`) and the compute shaders are not in the UI pack (`SHADER-PREPARE ... (Cs)`, `native_refused=2682`), so no PSO is registered to bind.
PHASE-GUARD 0, slot 25 0. #88 stays open. Evidence:
`docs/evidence/2026-12-03/2026-12-03-native-0x40-is-memset-alignment.md` and
`docs/evidence/2026-12-03/2026-12-03-native-getter-null-and-game-init-exit.md`. `#344 pitch_texels` is queued;
**do not change `xg.rs`** until the title's call site for the value is checked.
`RIPTIDE_CBV_UNTRANSLATED` is a crawl aid (null descriptor, loud), not a fix. Rebuild is
content-scoped (3/2); the debug probe is hash-scoped. Writer port #91 proceeds in parallel; the
pre-pass/allow list stay unchanged.

**Downstream order (maintainer):** #88's register wall is solved (slot 86's written state) and a UI
VS/PS pair translates through the #53 AOT path with PSV0. Two walls: the runtime uses a different UI
permutation than the packed pair, and the loader has no graphics PSO adapter (compute-only trait;
no combined VS/PS root signature/bindings). Capture/translate the exact runtime pair or the set, then
implement one graphics PSO (host `D3D12_GRAPHICS_PIPELINE_STATE_DESC`, RT format 87 mapping) and
re-check for `SetPipelineState` + `Draw*`, non-zero RT and PSNR. #89 (`ExecuteIndirect`) follows once
a draw is submitted. The submit recorder **#56** is **in** (run 113). Do not duplicate #88/#89/#90 or
#60/#69/#70/#71/#74. #52 stays blocked. Evidence:
`docs/evidence/2026-12-02/2026-12-02-typed-load-lowering.md` (runs 94-98).



Process: the `0x5c8f990` `int3` bridge is a **named temporary deviation** (ADR 0023);
#52 removes it and stays blocked behind the submit slice. It is not the permanent
design. `SyncBottomOfPipeX`/`SyncTopOfPipeX` are not HRESULT-tested by the title; they
stay named misses.

No slot 41, no storage (#19/#24/#25), no #31/#34/#37; no fake session, no 2 MiB split,
no renderer change, no blind resume. Keep the first-chance VEH first and
`RIPTIDE_VIEW_EQUALITY=1` for new views; no bind copy, 0 draws.

## Acceptance

- The first live failure is named from code, not guessed.
- Any change fixes the producer, never the symptom field.
- The live report is first failure, then parsed, then bound, with caller module+RVA.
- Missing count falls only for real implementations with claims (21 now).
- No game data enters the repository; cache/log paths are outside it.

## Last three results

| result | number | evidence |
|---|---|---|
| Callback allocation + runs 76/77 | Hook proves `0x56a2a60` is registered at `0x247ad64` but never invoked; no guard faults; `0x10000` XMem is `0xdd2b00000` (same as translator) and is not the base. Translator's `0x84010000` follows a 64 MiB `victory_gpu::copystat` block, so the base is the GPU-side 64 MiB host block. No 64 MiB block in our trace path; assert span still `0x4000000` | `docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0021 addendum |
| Task queue provider + run 74 | Real `073b7dcb` XTaskQueue/XAsync provider from the translator's `xasync.rs`; 98 tests, clippy; run 74 trace count 2, arrays `0xd0191ec00`/`0xd0191ed80`, but global `0x0` and `+0x247af2d` still reached. Necessary, not sufficient; #10 collision noted | same evidence; ADR 0022 |
| Static call-site + run 73 | `0x247942b` on the only success path; translator executes it; global `0x84010000`, count 2, arrays `0x191ec00`/`0x191ed80` | same evidence; ADR 0021 |

## Rules for this session

- **No blocking question dialogs.** Access, a long run or a direction change goes into
  `docs/REQUESTS.md`; end the turn and the coordinator answers.
- **One bounded instance per approval.** Launch only through
  `tools/run-bounded.ps1` (rebuild, hash, lock, recheck, launch). If the lock is free
  and the run is approved, launch promptly; if an active run holds it, wait or stop.
- **A breakpoint VEH logs and passes the exception on.** Never swallow it or continue
  past an assert.
- **Never fabricate a field to pass a check.** `[rsi+0xc]` is a symptom; find its
  producer.
- **A static import census is a lower bound (ADR 0008).**
- **Input and storage objects are instruments (ADRs 0009, 0010).**
- **The device is real behind `RIPTIDE_D3D12_REAL=1`; the instrument stays for
  comparison (ADR 0013).**
- **N2 is core and has no copy fallback.** Temporal ring question parked until N4/N5 or
  a read/write trace.
- **Stay on D3D12; low memory from N1; dual-mode only if measured (ADR 0007).**
- No game data in the repo; the dump, exe and cache paths are runtime arguments.
- Every claim gets a log path. Update `docs/STATUS.md` and `docs/journal.md` before
  ending the session.
