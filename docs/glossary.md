# Glossary

The vocabulary used by the open backlog, the evidence files and the plan. Each entry has a one-sentence definition, the source that establishes it, and one issue, pull request, evidence file or source location that uses it.

If the tree does not establish a meaning, the entry says **UNVERIFIED** instead of guessing.

## Runtime and loader

### HLE

**Definition.** High-level emulation is the loader's own implementation of the console platform DLL exports, replacing the console library with code in this repository.

**Source.** `crates/riptide-loader/src/hle/mod.rs:1-6`; `docs/ARCHITECTURE.md:43-45,63`. The acronym expansion is the standard one (Wikipedia, [High-level emulation](https://en.wikipedia.org/wiki/High-level_emulation), last edited 2026-11-28, accessed 2026-12-06).

**Example.** Issue #930, "docs(hle): add a registry for the env-gated HLE providers".

### QueryApiImpl / QAPI

**Definition.** `QueryApiImpl` is the console runtime export that returns one runtime area object for a provider GUID and interface IID; QAPI is the project's shorthand for the call and the provider/interface pair it looks up.

**Source.** `crates/riptide-loader/src/hle/xgameruntime.rs:1-15,174-346`; the signature claim at `crates/riptide-loader/src/bind.rs:206-210`.

**Example.** `docs/evidence/2026-12-02/2026-12-02-loader-live-4.md:47` records the title asking for five runtime areas through `QueryApiImpl`.

### HLE provider

**Definition.** An HLE provider is the module that answers one console API class with a COM-style object and method table instead of forwarding to a host or title export.

**Source.** `crates/riptide-loader/src/hle/mod.rs:1-6`; the provider shape in `docs/plans/gameinput-provider.md:1-9`.

**Example.** Issue #930, which asks for one registry row per env-gated provider.

### Stub

**Definition.** A stub is a loader export or method that resolves the title's call, logs it and returns a fixed failure or zero instead of implementing the behaviour.

**Source.** `crates/riptide-loader/src/hle/xgameruntime.rs:96-107` (the `missing` slot logs the area and returns `E_NOTIMPL`); `crates/riptide-loader/src/hle/gameinput.rs:3-7` (every input method returns a named failure).

**Example.** Issue #930 asks which slots of each provider are still stubs.

### Env gate

**Definition.** An env gate is a `RIPTIDE_*` environment variable that turns on an opt-in loader path; the accepted value is documented with the gate, since some check presence, some require `1`, and some take a path.

**Source.** `crates/riptide-loader/src/hle/native_pack.rs:20` (`RIPTIDE_NATIVE_PACK`, a path); `crates/riptide-loader/src/hle/d3d12_xs.rs:9` (`RIPTIDE_D3D12_REAL=1`).

**Example.** Issue #932 names the `RIPTIDE_XNETWORKING` gate and requires it to be documented as off by default.

### Vtable

**Definition.** A vtable is the array of function pointers that sits behind a COM-style object; the title calls a method by its slot index in that array.

**Source.** `crates/riptide-loader/src/hle/xgameruntime.rs:60-89` (the object's first word and the `Methods` table); `crates/riptide-loader/src/hle/gameinput.rs:26-43` (a 22-slot `VTable`).

**Example.** Issue #932 asks for the XNetworking provider's 21-slot vtable, slot by slot.

### IID / class GUID

**Definition.** An IID or class GUID is the 128-bit identifier that names the provider and interface pair a title passes to `QueryApiImpl`.

**Source.** `crates/riptide-loader/src/hle/xgameruntime.rs:28-36,88-89`.

**Example.** Issue #930 asks for each provider's class GUID and the interface it answers.

### XMem

**Definition.** XMem is the console memory ABI (`XMemAlloc`, `XMemVirtualAlloc`, map, free and the 64 KiB page rules) that the loader implements over host memory.

**Source.** `crates/riptide-loader/src/hle/xmem.rs:1-13`; the N1 contract in `docs/PLAN.md:55-88`.

**Example.** Issue #585 traces the title's `XMemVirtualAlloc` and `RegisterPagePool` use for the `0x283` pool.

### Model shadow and host mapping

**Definition.** A committed console range has two representations behind one [console VA](#console-va): the **host mapping**, the process memory at the title VA that the [XMem](#xmem) `XMemVirtualAlloc` call commits (and `commit_range` backs for a [placement](#placement)), which the title's own CPU writes hit, and the **model shadow**, the page-table backing `model_commit` records for the same range, which starts zeroed, is not kept in sync with the host mapping, and is what `xmem::read` returns. When the range is directly readable, a loader read that feeds the GPU (an upload, a copy source, an IA view) must read the host mapping and use the shadow only as a fallback: **do not feed the GPU from the shadow when the VA is directly readable.** Otherwise the GPU receives zeros or stale bytes while the title's bytes sit at the same VA, and no API error reports the split.

**Source.** `crates/riptide-loader/src/hle/xmem.rs:328-343,438-552,1138-1277` (`model_commit`; `XMemVirtualAlloc` maps the host range at the title VA and calls `model_reserve`/`model_commit`; `commit_range` commits a placement and calls `model_commit`); `crates/riptide-mem/src/space.rs:161-181,390-413` (a commit allocates zeroed backing, and `read` returns that backing); `crates/riptide-loader/src/hle/d3d12_xs.rs:7662-7683,28253-28263; crates/riptide-loader/src/hle/d3d12_xs/common.rs:444-455` (`refresh_constant_upload`, an upload read that takes the title VA directly, and `desc_readable`/`title_pointer`, the direct-readability test). The IA-side `read_ia_bytes` that chooses the host mapping over the shadow, and the `xmem::read` it falls back to, are on `research/483-pso-gap`, not on `e69daa4`.

**Example (branch-only).** On `research/483-pso-gap`, Run 540 in `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md` records ten IA ranges with `model_nonzero=0` from the shadow and `hash == upload_hash`, while the host mapping at the same VAs held the vertex and index bytes (`20202cff…` in the first 64 bytes of `0xd07684a80`); `xmem::read`, the upload source, returned the zero shadow, so the upload and the IA views fed the GPU zeros until the read was switched to the host mapping. The `master` copy of the file does not contain Run 540.

### UMA shadow

**Definition.** A UMA shadow is the loader-owned, host-mappable CPU allocation that stands in for a console `Map` of a GPU-local resource when the PC host's `Map` fails (the observed case is `E_INVALIDARG`, `hr=0x80070057`, on a GPU-local heap): `map_shadow` allocates or reuses a page-aligned `ShadowBuffer` and returns its pointer with its data and allocation lengths, or `None` when it cannot size the resource or the retained set already holds 512 other resources. When the resource has a title VA, `Map` attempts to fill the shadow's `data_len` bytes from the page-table backing with `xmem::read`, and `Unmap` attempts to write them back with `xmem::write`; an unbacked range keeps its previous bytes, and the buffer is retained for the next map of the same resource. The `map UMA shadow` line reports `data=` (the shadow's data length and the intended copy-in/out byte count), `alloc=` (the allocation length, `data=` rounded up to at least one 4 KiB page), and `range=` (the allocation's half-open `start..end`, where the end is `start + alloc_len`); the `unmap UMA shadow` line reports `bytes=` (the same data length) and `alloc=`, and marks the buffer `(retained)`. It is not the page-table [model shadow](#model-shadow-and-host-mapping): the UMA shadow is a separate process-heap allocation keyed by the resource object and exists only for the resource's `Map`/`Unmap` path, while the model shadow is the page-table backing of the console range itself.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:23953-24028` (the console-`Map` shadow, `ShadowBuffer` and its page-aligned zeroed allocation), `:24086-24129` (`map_shadow` sizes and fills it), `:24182-24196` (the failed host `Map` fallback and the `map UMA shadow` record), `:24201-24248` (`resource_unmap`, the write-back and the `unmap UMA shadow` record); `crates/riptide-loader/src/hle/xmem.rs:180-193` (`read` and `write` through the page-table backing).

**Example.** Run 556 maps the 256x1 R32 LUT at title VA `0xdcb788000` and records `map UMA shadow ... data=1024 alloc=4096 range=0x19bbcf5b000..0x19bbcf5c000` and `unmap ... bytes=1024 alloc=4096 (retained)`: the 4,096-byte title write fits inside the 4,096-byte allocation (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:15453-15455`).

### PSV0

**Definition.** PSV0 is the DXBC part that records pipeline-state validation metadata, including the stage, resource bindings and runtime-info version, so a shader can be checked against a pipeline state.

**Source.** `crates/riptide-dxbc/src/psv0.rs:1-6`; the runtime-info version table in `docs/plans/N3-container-contract.md:66-80`.

**Example.** Issue #454 requires per-shader verification with PSV0 in the batch translation.

### Native pack (.hsh)

**Definition.** The `.hsh` native pack is the content-addressed offline file that stores translated shader and pipeline blobs under pipeline keys, with a root hash and per-blob BLAKE3 hashes.

**Source.** `crates/riptide-pack/src/lib.rs:1-34`; `docs/ARCHITECTURE.md:68`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-pack-live.md:9-34` builds a pack offline and looks it up live.

**Key.** Entries are addressed by a `PipelineKey` over the stage, the console container and the pack flags, and the flags include the translator fingerprint, so any translator change invalidates every entry; `node_mask` is part of the flags, so a pack stored for one mask cannot satisfy a lookup at another. A pack without a `<pack>.fingerprint` sidecar loads as `unverified`; a mismatched sidecar refuses.

### PipelineKey

**Definition.** `PipelineKey` is the 32-byte BLAKE3 hash and stage that address one pack entry; `PipelineKey::derive` hashes the ASCII domain `riptide-pack-key` and the format version, then length-prefixes and hashes the stage byte, the source bytes and the caller-canonical flags bytes, and keeps the stage so a miss can name it. In the native pack the source is the console container and the flags are the pack flags below.

**Source.** `crates/riptide-pack/src/lib.rs:106-128`; the wire entry at `:17-27`.

**Example.** `crates/riptide-render/src/roots.rs:328-339` derives the same console container at `(Cs, 1, 0)` twice, then at `(Cs, 2, 0)` and `(Cs, 1, 1)`, and asserts that both changes alter the key and that the derived stage is not `Ps` (`:335`).

### native_pack_key

**Definition.** `native_pack_key` maps a translated `HwStage` to a pack `Stage` and derives its `PipelineKey` from the stage, the console container and `native_pack_flags(node_mask, flags)`; the runtime calls it, while the offline builder imports `native_pack_stage` and `native_pack_flags` and passes their output to `PackBuilder::add`, which derives the same key, so a translator, pipeline-state or node-mask change produces a different key and a miss instead of serving an old translation.

**Source.** `crates/riptide-render/src/roots.rs:25-50`.

**Example.** `crates/riptide-render/src/bin/native_pack.rs:970-981` derives the runtime key with `native_pack_key` at `(Cs, 1, 0)`, resolves the stored entry, and shows that the same container at `(Cs, 0, 0)` misses.

### node_mask

**Definition.** A node mask is the console D3D12 adapter-node bitmask that selects which GPU node runs a pipeline; on this single-GPU title node 0 is bit 0, so its mask value is `1` and `0` names no node, while the loader passes the compute PSO's descriptor mask into `native_pack::translated` unchanged.

**Source.** `crates/riptide-render/src/roots.rs:17-23` (the mask joins the pack flags); `crates/riptide-loader/src/hle/native_pack.rs:187-192` (the mask joins the key); `crates/riptide-loader/src/hle/shader.rs:208-221` (the value reaches `translated` unchanged); `crates/riptide-loader/src/hle/d3d12_xs.rs:2216-2225,5320-5341` (the compute descriptor and its call); `crates/riptide-render/src/bin/native_pack.rs:65-83` (the builder default).

**Example.** Run 519 missed 3,893 distinct compute keys while all 3,818 graphics keys resolved: the pack builder of the time stored compute entries at `node_mask = 0` and the runtime queried `1`, so the same container produced different keys (`docs/evidence/2026-12-06/2026-12-06-compute-node-mask.md:9-16`).

### Pack flags

**Definition.** Pack flags are the canonical byte string `native_pack_flags` puts in a native pack key: the ASCII tag `riptide-native-v1`, the `node_mask`, the caller's pipeline-state `flags` and `translation_fingerprint()`, in that order; every byte is hashed into the key, so a change to any part, including the translator fingerprint, invalidates every entry.

**Source.** `crates/riptide-render/src/roots.rs:13-23`; the key encoding at `crates/riptide-pack/src/lib.rs:30-34`.

**Example.** `crates/riptide-render/src/roots.rs:328-339` asserts that changing either the node mask or the caller's flags changes the key.

### Translator fingerprint (translation_fingerprint)

**Definition.** The translator fingerprint is the byte string `translation_fingerprint()` returns: the translator source hash, the diagnostics and debug-assertion bits, every `VICTORY_*` switch it reads, the host's widest wave and RDNA facts, the view-heap and raw-view limits, the loop limit, group sync and the shader-optimisation setting. It is part of every native pack key through the pack flags, so any translator change invalidates every entry, and the builder also writes it to the pack sidecar.

**Source.** `crates/riptide-shader/src/emit/mod.rs:398-428`; `crates/riptide-render/src/roots.rs:21` (the fingerprint joins the pack flags).

**Example.** `crates/riptide-render/tests/native_pack.rs:85-104` changes `VICTORY_GROUP_SYNC`, re-runs `native_pack --fingerprint` against the same pack and asserts `match=false` because the fingerprint, and therefore the key, changed.

### Pack sidecar (`<pack>.fingerprint`)

**Definition.** The pack sidecar is the `<pack>.fingerprint` file the builder writes beside a pack: one lowercase-hex line holding the translator fingerprint the entries were keyed with. The loader reads it before the pack; a pack without a sidecar loads as `unverified`, while a mismatched, empty, malformed or unreadable sidecar refuses the pack, and `--merge` refuses an existing pack without a matching sidecar so copied entries cannot be stamped as verified.

**Source.** `crates/riptide-render/src/bin/native_pack.rs:168-191`; `crates/riptide-loader/src/hle/native_pack.rs:46-126`; the merge check at `crates/riptide-render/src/bin/native_pack.rs:221-259`.

**Example.** `crates/riptide-loader/src/hle/native_pack.rs:334-411` tests a matching sidecar (`verified`), a mismatched one (refused with both fingerprints named) and a missing one (`unverified`).

### Pack miss

**Definition.** A pack miss is a lookup whose `PipelineKey` is absent from the pack; `Pack::lookup` returns a `PackLookupError::Miss` carrying a `PackMiss` and counts one miss for the stage, and the loader reports `native container <key> is not in the translation pack`, with no translation or fallback at runtime.

**Consequence.** The miss is per stage. A compute (`Cs`) miss makes `shader::prepare_with_state` return `PrepareError::Native`, so `CreateComputePipelineStateX` logs `SHADER-PREPARE ... -> E_FAIL` and creates no compute PSO for that key; every `Dispatch` that would use the missing pipeline then finds no bound host pipeline and returns `E_NOTIMPL`. A GPU-driven title that builds its draw arguments in compute therefore issues no draws at all, which reads as a black frame with healthy presents. Run 526 measured the difference: compute misses fell from 3,903 to 41 and `Dispatch without a bound host pipeline` from 166 to 0, with 95 compute PSOs created (commit `5f13a6d`, "Run 526" section of `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md` on `research/483-pso-gap`); the 41 residual misses are dump-coverage gaps. That 120 s capture stopped inside the PSO precompile, so it recorded 1 frame and 0 executed dispatches: the refusals are gone, but the world pass drawing is not yet observed.

**Source.** `crates/riptide-pack/src/lib.rs:159-165,382-390,419-422`; `crates/riptide-loader/src/hle/native_pack.rs:219-229`.

**Example.** `crates/riptide-pack/tests/pack_runtime.rs:72-87` looks up a key in an empty pack, gets the named `Miss` and counts one compute miss.

### Lazy pack / partial pack (`--allow-partial`)

**Definition.** A lazy pack is a pack opened through `PackReader`, which validates the header, directory and root at open but verifies each blob's BLAKE3 hash only on first lookup and caches the result; `Pack::parse` is the eager form that verifies every blob up front. A partial pack is a pack built from only the inputs that succeeded, leaving the rest as pack misses; the format accepts an empty pack or a subset, and `--allow-partial` is the `--merge-manifest` opt-out that writes the historical partial pack.

**Source.** `crates/riptide-pack/src/lib.rs:25,226-249,342-358,425-490`; `--allow-partial` is documented in PR #775, which is stacked on the research branch and not on `master`.

**Example.** `crates/riptide-pack/tests/pack.rs:118-147` opens a three-entry lazy pack, sees zero blob hashes, looks every entry up ten times and sees exactly three hashes; PR #775 records the partial-merge case with `merged=2679 failed=3`.

## D3D12

### Console slot vs host slot

**Definition.** A console slot is the index in the console object's vtable as the title invokes it; a host slot is the index in the host D3D12 object's vtable that the loader calls. The `pc` module holds the PC `ID3D12*` vtable slots in SDK order and excludes console slots (`crates/riptide-loader/src/hle/d3d12_xs/common.rs:155-162`), so the `pc::list` and `pc::device` constants name host slots; the loader reaches the used ones through `host_method` (`crates/riptide-loader/src/hle/d3d12_xs.rs:18466`, `:20172`, `:2814`), while `RESOLVE_QUERY_DATA = 54` is a host slot whose console handler is still the `list_resolve_query` stub (`crates/riptide-loader/src/hle/d3d12_xs/common.rs:262`, `crates/riptide-loader/src/hle/d3d12_xs.rs:19699`, `:20755`). A console slot is the number the title uses and appears in the console tables as a literal (`crates/riptide-loader/src/hle/d3d12_xs.rs:20719`, `:20747`, `:20765`, `:28063`), whether or not the host number matches; a console table reuses a `pc::list` constant only where the two numbers coincide, as `DISPATCH` does at `:20713`. The same number can therefore name different methods in the two schemes (console 52 is `ClearRenderTargetView`, host 52 is `BeginQuery`), so a slot number is meaningless without saying which object's vtable it indexes. Never compare or store a console slot where a host slot is expected, or the reverse; prefer the call name that follows `D3D12-LIST` in the log line, because it identifies the method in either scheme.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs/common.rs:155-162` (the `pc` module is the host vtable slots and excludes console slots), `crates/riptide-loader/src/hle/d3d12_xs/common.rs:250` (`DISPATCH = 14`), `crates/riptide-loader/src/hle/d3d12_xs/common.rs:251-253` (the copy constants), `crates/riptide-loader/src/hle/d3d12_xs/common.rs:257-258` (the clear constants, including `CLEAR_RENDER_TARGET_VIEW = 48`), `crates/riptide-loader/src/hle/d3d12_xs/common.rs:260` (`BEGIN_QUERY = 52` is the host slot whose number collides with console 52), `crates/riptide-loader/src/hle/d3d12_xs/common.rs:262` (`RESOLVE_QUERY_DATA = 54` is the host slot, while console list slot 30 maps `list_resolve_query` at `crates/riptide-loader/src/hle/d3d12_xs.rs:20755`), `:20719` (console list slot 19 maps `list_resolve`), `:20747` (console list slot 47 is a probe), `:20765` (console list slot 52 maps `list_clear_rtv`), `:28062-28063` (console device slot 62 maps `create_compute_pipeline_state_x`), `:31447-31448` (the host clear pins 47/48). See [Vtable](#vtable) for the array layout and [Slot-67 console pipeline](#slot-67-console-pipeline) for a console slot with no host equivalent.

**Example.** `ClearRenderTargetView` is console list slot 52 (`crates/riptide-loader/src/hle/d3d12_xs.rs:20765`) but host list slot 48 (`:20172`, pinned at `:31447-31448`); `ResolveSubresource` is console list slot 19 (`:20719`) and returns `E_NOTIMPL` through the named refusal `List.ResolveSubresource` (`:19692`); `CreateComputePipelineStateX` is console device slot 62 (`:28062-28063`, test `:28779-28784`), while the host pipeline is created at host device slot 11 (`crates/riptide-loader/src/hle/d3d12_xs/common.rs:177`, `crates/riptide-loader/src/hle/d3d12_xs.rs:2814`).

### PSO

**Definition.** A pipeline state object is the D3D12 object that bundles the shaders, fixed-function state and root signature used together for a draw or dispatch.

**Source.** Microsoft, [Managing Graphics Pipeline State in Direct3D 12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/managing-graphics-pipeline-state-in-direct3d-12), updated 2025-03-11, accessed 2026-12-06; `crates/riptide-render/src/pso.rs:1-6`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-pack-live.md:46-53` creates a compute PSO from a pack entry.

### Dispatch

**Definition.** `Dispatch(x, y, z)` is the console command-list call, list slot 14, that runs the currently bound compute PSO over `x` by `y` by `z` thread groups; the loader increments `DISPATCH_CALLS`, calls the host `Dispatch` only when a registered compute pipeline is bound, and otherwise returns `E_NOTIMPL` without a host call, logging `Dispatch without a bound host pipeline` when no pipeline is bound.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs/common.rs:250` (the slot), `crates/riptide-loader/src/hle/d3d12_xs.rs:18429-18468` (the handler and both refusals), `:20713` (the vtable entry), `:14651` and `:14703` (the counter and the `D3D12-STREAM` field).

**Example.** Run 480 records `dispatches=1764` in `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,34`.

### Dispatch (indirect)

**Definition.** A Dispatch (indirect) is a `Dispatch` record read from an indirect argument buffer: D3D12 argument type 2, or console single-pass type 105, with three 32-bit thread-group counts and a 12-byte record; `ExecuteIndirect` executes up to `MaxCommandCount` such records, while this tree decodes and validates them in `riptide-render` and does not yet submit indirect work from the loader.

**Source.** `crates/riptide-render/src/indirect.rs:9-14,22-29,43-47,74-78,188-192`; `crates/riptide-render/src/indirect_exec.rs:17-27,59-109`.

**Example.** `crates/riptide-render/src/indirect/tests.rs:63-89` decodes types 2 and 105 as `Dispatch` with counts `(3, 8, 13)`.

### Command signature

**Definition.** A command signature is the D3D12 object that says which argument type an `ExecuteIndirect` call reads and the byte stride between records; the loader decodes the console `0x18`-byte descriptor, accepts one root-free argument of type DRAW, DRAW_INDEXED, DISPATCH (including console `0x69`) or DISPATCH_MESH (`0xa`) with its required stride, and creates the host signature at device slot 41, refusing any other count, type, stride or root signature by name.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:13544-13563` (the descriptor shape), `:13572-13615` (the decode, types and strides), `:13629-13710` (the host create and named refusals).

**Example.** `crates/riptide-render/tests/gpu_indirect.rs:96-124` builds the same `0x18`-byte descriptor for a stride-20 DRAW_INDEXED argument and creates a real host command signature through device slot 41.

### Indirect argument buffer

**Definition.** An indirect argument buffer is the GPU buffer, plus the optional count buffer, that an `ExecuteIndirect` call reads command records from: the signature fixes the record stride, `MaxCommandCount` bounds the command count, a count buffer clamps it, and the argument offset selects the first record; `riptide-render` validates the stride, alignment, span and count against a CPU copy before it hands the call to a host list.

**Source.** `crates/riptide-render/src/indirect.rs:32-55,100-161`; `crates/riptide-render/src/indirect_exec.rs:17-27,59-109`.

**Example.** `crates/riptide-render/tests/indirect_exec.rs:80-108` executes an indexed draw from a 20-byte argument buffer with a count buffer at offset 4, and the captured host call carries the clamped count 2.

### DispatchMesh / DrawMeshTasks

**Definition.** `DispatchMesh(x, y, z)` launches a grid of mesh-shader thread groups; the run evidence also tracks the `DrawMeshTasks` spelling for a mesh dispatch, and the indirect form is argument type 10 with the same three 32-bit counts and a 12-byte record. This tree decodes and counts `DispatchMesh` records in `riptide-render`, but the loader has no mesh-dispatch list handler and no `ExecuteIndirect` submission, so neither contributes to `dispatches`.

**Source.** `crates/riptide-render/src/indirect.rs:13,26,46,79-83,193-197,216`; `crates/riptide-shader/src/emit/mod.rs:73` (a mesh program's single group counts as `DispatchMesh(x, 1, 1)`).

**Example.** `crates/riptide-render/src/indirect/tests.rs:63-89` decodes type 10 with counts `(3, 8, 13)`; Run 142 creates 2,921 `Ms` PSOs but records `DrawMeshTasks=0`, `DispatchMesh=0` and `ExecuteIndirect=0` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1734-1738`).

### Compute PSO

**Definition.** A compute PSO is the `D3D12_COMPUTE_PIPELINE_STATE_DESC` pipeline with one CS shader, a root signature, a node mask and flags; `CreateComputePipelineStateX` prepares the CS container with `shader::prepare_with_state`, which for a native FSSM/XBCH container resolves the pre-translated shader from the native pack (it never translates at runtime), registers the translated pipeline for `SetPipelineState`, and logs `D3D12-PSO compute object=` on success or a named failure otherwise.

**Source.** `crates/riptide-render/src/pso.rs:42-49,67-70`; `crates/riptide-loader/src/hle/d3d12_xs.rs:5122-5136` (the slot-62 entry), `:5227-5283` (the pack prepare and its failures), `:5319-5409` (the host create, registration and log).

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-pack-live.md:46-54` loads a one-entry CS pack, registers the translated pipeline and records `D3D12-PSO compute object=` with `node_mask=1`.

### SHADER-PREPARE

**Definition.** `SHADER-PREPARE` is the loader log line for a failed `shader::prepare_with_state`: it names the `PrepareError` reason, root signature, container address, byte length, magic and BLAKE3, then returns `E_FAIL`; for a native console shader the reason is `native console shader: native container <key> is not in the translation pack`, so the line marks a shader that produced no host pipeline.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:5272-5282`; `crates/riptide-loader/src/hle/shader.rs:136-165,208-221`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-pagebatch-graphics.md:92-95` quotes `SHADER-PREPARE native console shader: native container <key> is not in the translation pack: pipeline <key> (Cs) is not in the pack`.

### Slot-67 console pipeline

**Definition.** The slot-67 console pipeline is the console-only pipeline creation at device vtable slot 67 (byte offset `0x218`), whose description is the same class as slot 57: a root signature word followed by `{address, length}` pairs carrying console register state and shader machine code, not the written subobject stream of slot 86. Master leaves slot 67 at `device_missing_unknown`; `research/483-pso-gap` maps it to `create_console_pipeline`, which assembles the packets into a container, looks it up in the pack with node mask 1, creates a compute PSO on a hit, and names a miss instead of fabricating one.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:28024` (the table default) and `:28054-28063` (slots 57, 86, 67 and 62 are mapped); `docs/evidence/2026-12-06/2026-12-06-compute-node-mask.md:31-36` (the research-branch slot-67 compute path and its `translated(container, 1, 0)` call); `docs/evidence/2026-12-03/2026-12-03-native-draw-phase-menu.md:29,34-39` (the reference's `unknown_pipeline` description).

**Example.** Run 159-160 decodes 42 calls to device slot 67 as the retried/other console pipeline, while the reference documents slots 57 and 67 as `unknown_pipeline` (`docs/evidence/2026-12-03/2026-12-03-native-draw-phase-menu.md:24-39`).

### Stream pipeline

**Definition.** A stream pipeline is a pipeline the title requests by handing over a console pipeline stream: device slot 57's `CreateGraphicsPipelineStateX` description is the root signature word plus six packets (pair0 pipeline/stage state, pair1 the stage-signature/input-layout blob, pair2/pair3 pixel code and metadata, pair4/pair5 vertex code and metadata), and device slot 67's `Device.ConsolePipeline` description is the root signature word plus four packets (pipeline registers, a 20-byte hash, GFX10 code and metadata). The loader can satisfy such a request from the written-stream cache or a translated pack entry; it does not translate the console packets at runtime. The runtime does not decode the slot-57 state packet and does not assemble the six packets, so by default a slot-57 call only reuses the last host graphics PSO cached from device slot 86's written stream when the pair2 and pair4 fragments match the cached console containers; the recorded fragments are not byte substrings of the stored containers, compressed or decompressed, so it returns `E_NOTIMPL`, and the env-gated `RIPTIDE_PSO57_REUSE_ANY` diagnostic can return the cached object without a match. For the recorded non-DXBC packets, slot 67 rebuilds its four packets into an `FSPX`/`ACCC` container, looks the container up in the native pack and, when the key is absent, logs `D3D12-PSO slot67 is not in the pack` and returns `E_NOTIMPL` as `Device.ConsolePipeline`. A stream pipeline is distinct from a translated pack entry: the stream pipeline is the title's request form, while a translated pack entry is a pre-translated shader or pipeline blob, keyed by the console container and node mask, that can satisfy the request. It is also distinct from the six-packet FSSM path, the offline `assemble_slot57` that builds an FSSM/DXBC container from the six packets for offline translation; that path has no pack entry or runtime lookup, the cache translates nothing at runtime, and slot 57 remains `E_NOTIMPL` at runtime.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:3072-3084` (the slot-57 entry), `:3114-3127` (the guarded pair read for the cache match), `:3132-3158` (the `CachedGraphics` match and reuse), `:3164-3177` (the env-gated bypass), `:3190-3192` (the slot-57 `E_NOTIMPL` refusal), `:3360-3386` (the guarded pair reader), `:3481-3492` (the slot-67 description), `:3503` (slot 67 reads four pairs), `:3388-3445` (the `FSPX`/`ACCC` rebuild), `:3577-3583` (the rebuild call and native-pack lookup), `:3669` (the named pack miss), `:3682-3694` (the named `Device.ConsolePipeline` refusal), `:3749` (slot 86 calls the stream builder), `:4640-4653` (slot 86 fills the cache); `crates/riptide-shader/src/native.rs:568-572` (the four packets become `FSPX` offline), `:698-700` (pair1 is the input layout), `:975-985` (the offline six-packet assembler), `:1015-1018` (pixel is pair2/3 and vertex is pair4/5); `crates/riptide-loader/src/hle/native_pack.rs:172-191` (a translated entry is keyed from the container and node mask); `docs/plans/slot57-fssm-assembly.md:3-5` (offline only, no pack entry, runtime `E_NOTIMPL`); `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:7507-7510,7515-7525,7522-7523` (the slot-67 packet kinds, sizes and non-DXBC blobs), `:7934-7948` (pair1 is the signature blob), `:11134-11141` (the corrected stage pairing).

**Example.** Run 427's slot-57 record 01 has `pair0` 388 bytes of pipeline/stage state, `pair1` 188 bytes of signature/input-layout data naming `POSITION`, `COLOR` and `TEXCOORD` (Run 436), `pair2`/`pair3` 512-byte pixel code and 208-byte metadata, and `pair4`/`pair5` 512-byte vertex code and 176-byte metadata (Run 498 corrects the stage labels); the code pairs are GFX10, not DXBC, and the raw fragments are not byte substrings of the stored containers, so no `CachedGraphics` match is made and the slot-57 calls return `E_NOTIMPL` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:7657-7663,7665-7666,7669-7679,7934-7948,11134-11141`).

### RTV

**Definition.** A render target view is the descriptor that binds a resource as a render target for output-merger writes.

**Source.** Microsoft, [ID3D12Device::CreateRenderTargetView](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createrendertargetview), updated 2024-02-22, accessed 2026-12-06; `crates/riptide-loader/src/hle/d3d12_xs.rs:9229-9244`, which maps the title's create call to the host method.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-clear-rtv-and-reset-wall.md:15` follows an RTV CPU handle into the host clear.

### DSV

**Definition.** A depth stencil view is the descriptor that binds a resource as the depth and stencil target.

**Source.** Microsoft, [ID3D12Device::CreateDepthStencilView](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createdepthstencilview), updated 2024-02-22, accessed 2026-12-06; `crates/riptide-loader/src/hle/d3d12_xs.rs:9246-9261`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-depth-format-53-and-skipped-views.md:15` selects the host format for a DSV.

### G-buffer

**Definition.** The G-buffer is the deferred world scene target set, distinct from the UI pass: the Run 559 PSO census classifies the world-material and two sky/atmosphere PSOs as declaring six render targets plus depth, while the other scene passes declare one render target (the terrain/vegetation PSO adds six auxiliary slices). The six PSOs were created in one batch at the frame-507/508 boundary and none was bound through frame 940, so the census records the target set their translated DXIL declares, not a world pass observed drawing.

**Source.** `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:15570-15572` (0 binds and 0 draws for the six), `:15647-15652` (the signatures, target layouts and classifications), `:15666-15672` (world/G-buffer/sky, created in one batch and never bound through frame 940).

### Clear (ClearRenderTargetView / ClearDepthStencilView)

**Definition.** Clear is the command-list method that writes a colour, or depth and stencil values, over a bound render target or depth-stencil target: `ClearRenderTargetView` is host list slot 48 and is reached from console list slot 52, while `ClearDepthStencilView` is host list slot 47 and the tree defines and pins that host slot but has no clear implementation for it (console slot 47 is a probe). For a render-target clear the loader resolves the title's RTV CPU handle through `view_handle` to the host descriptor heap, reads the four floats at the colour pointer, validates the rects, and transitions the resource to `RENDER_TARGET` once; it then records `ClearRenderTargetView` on the open host list with the host clear handle (`clear_handle`, the host RTV or a scratch RTV), that colour array, the rect count and the rect pointer, and logs `D3D12-LIST ClearRenderTargetView ... color=[...]` at record time (the tree has no `D3D12-CLEAR` line). The host list runs the recorded clear at submission. A clear to `[0,0,0,0]` writes zero-valued bytes over its target, so a present copied from that target reads `nonzero=0` even when draws ran; a draw changes the present only if it writes the present plane after the clear or its result is copied into that plane (see [nonzero](#nonzero--plane_nonzero)).

**Source.** `crates/riptide-loader/src/hle/d3d12_xs/common.rs:257-258` (host list slots 47 and 48), `crates/riptide-loader/src/hle/d3d12_xs.rs:20005-20017` (console list slot 52 and the CPU-handle rule), `:20023-20047` (the RTV registry and the colour array), `:20107-20109` (the `view_handle` resolve), `:20117-20188` (the one-time barrier, the host call at `:20171-20176`, the host or scratch clear handle at `:20154-20169` and the log at `:20180-20187`), `:20566-20621` and `:20747` (console slot 47 is a probe), `:20765` (console slot 52 maps the handler), `:31447-31448` (the host slot pin). Microsoft, [ID3D12GraphicsCommandList::ClearRenderTargetView](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-clearrendertargetview), updated 2024-02-22, accessed 2026-12-06.

**Example.** Run 120 records `D3D12-LIST ClearRenderTargetView barrier resource=0x... 0x0 -> 0x4` and `handle=0x... host_handle=0x... resource=0x... color=[0.000,0.000,0.000,0.000] rects=0` but leaves the clear list open, so the clear is recorded and never submitted (`docs/evidence/2026-12-03/2026-12-03-native-clear-rtv-and-reset-wall.md:32-33,63-70`); Run 480 records `draws=19499` and 1,837 presents with `nonzero=0` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,30-34`).

### Present plane

**Definition.** The present plane is the title's swapchain buffer for `Queue.PresentX`: the resource named by `D3D12-PRESENT plane wrapper=<wrapper> host=<host> dim=<dimension> width=<width> height=<height> format=<format> flags=<flags>`, which the loader resolves from the present prefix's first resource through `host_view_resource`, creates the hidden host swapchain at that size and format, and, when the plane matches it, copies into the back buffer before presenting. It is distinct from an offscreen colour target, a separate resource with its own host allocation that a pass draws into: a pass writing an offscreen target does not change the present plane unless something copies or composites that target into the plane. `plane_hash` is computed over this plane's readback, and `plane_nonzero` would count the same bytes, not an offscreen target's; the run-counter entries [plane_hash](#plane_hash), [nonzero / plane_nonzero](#nonzero--plane_nonzero) and [equal](#equal) define those fields.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11295-11302` (the copy function), `:11557-11560` (the `CopyResource` into the current back buffer), `:11757-11758,12033-12050` (the plane readback and the hashes), `:12244-12257` (the first resource selection), `:12293-12309` (the host resolve and the log line), `:12328-12360` (the swapchain description and creation), `:12369-12372,12404-12410` (the size/format match and the copy call).

**Example.** Run 157 logs `D3D12-PRESENT plane wrapper=0x2a24a0b18f0 host=0x2a22e5fd0a0 dim=3 width=3840 height=2160 format=28 flags=0x300005` and its copied present reads `nonzero=0 equal=true hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325` over 33,177,600 bytes (`docs/evidence/2026-12-03/2026-12-03-native-present-image-copy.md:15,56`). Run 90 resolves the present plane and the offscreen as distinct host resources, the offscreen a third title resource with its own title VA (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:629-645`).

### SRV

**Definition.** A shader resource view is the descriptor that binds a resource for reads by a shader.

**Source.** Microsoft, [D3D12_DESCRIPTOR_RANGE_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_descriptor_range_type), updated 2024-02-22, accessed 2026-12-06; `crates/riptide-render/src/pso/state.rs:54-62`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-compute-dispatch.md:12` binds a raw SRV at `t0`.

### CBV

**Definition.** A constant buffer view is the descriptor that binds a constant buffer to a shader.

**Source.** Microsoft, [D3D12_DESCRIPTOR_RANGE_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_descriptor_range_type), updated 2024-02-22, accessed 2026-12-06; `crates/riptide-render/src/pso/state.rs:54-62`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-cbv-translation.md:10` records that the CBV is translated rather than dropped.

### UAV

**Definition.** An unordered access view is the descriptor that binds a resource for unordered read and write access from a shader.

**Source.** Microsoft, [D3D12_DESCRIPTOR_RANGE_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_descriptor_range_type), updated 2024-02-22, accessed 2026-12-06; `crates/riptide-render/src/pso/state.rs:54-62`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-compute-dispatch.md:12` binds a raw UAV at `u0` and reads it back at `:54`.

### Root signature

**Definition.** A root signature is the D3D12 description of the resources a shader stage can bind: root constants, root descriptors, descriptor tables and static samplers.

**Source.** Microsoft, [Using a Root Signature](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-a-root-signature), updated 2025-03-11, accessed 2026-12-06; `crates/riptide-render/src/pso/state.rs:5-11`.

**Example.** `docs/evidence/2026-12-04/2026-12-04-root-signature-census.md:4,22-26` reads an `RTS0` part and reports its version and parameter kinds.

### Descriptor table

**Definition.** A descriptor table is a contiguous range of descriptors in a shader-visible heap, bound as one root parameter.

**Source.** Microsoft, [Using a Root Signature](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-a-root-signature), updated 2025-03-11, accessed 2026-12-06; `crates/riptide-render/src/roots.rs:52-65`.

**Example.** `docs/evidence/2026-12-04/2026-12-04-gpu-descriptor-table-draw.md:4,9-14` draws through a real root descriptor table.

### Descriptor heap

**Definition.** A descriptor heap is the D3D12 allocation that holds descriptor slots and yields the CPU and GPU handles a view is written through and a draw binds; the console heap here is virtual, with the title's placement as its CPU shadow.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:20968-21014`; `docs/decisions/0017-descriptor-heap.md:1,27,62`. Microsoft, [Descriptor Heaps Overview](https://learn.microsoft.com/en-us/windows/win32/direct3d12/descriptor-heaps-overview), updated 2025-03-11, accessed 2026-12-06.

**Example.** `docs/evidence/2026-12-02/2026-12-02-loader-live-29.md:1,19-33` records the title's 1,245,184-slot shader-visible heap and the 1,000,000-slot host cap.

### Directly indexed heap

**Definition.** A directly indexed heap is the root-signature form in which a shader reads a descriptor from the CBV/SRV/UAV or sampler heap at an index it computes, so the layout carries the heap's 32-bit address instead of a table range.

**Source.** `crates/riptide-shader/src/native.rs:363-366,377-378`; `crates/riptide-shader/src/emit/shader.rs:16-19`; `docs/evidence/2026-12-03/2026-12-03-native-graphics-pso-created.md:29-31` (root-signature flags `0x0c00`). Microsoft, [D3D12_ROOT_SIGNATURE_FLAGS](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_root_signature_flags), updated 2024-02-22, accessed 2026-12-06; [HLSL Dynamic Resources](https://github.com/microsoft/DirectX-Specs/blob/master/d3d/HLSL_SM_6_6_DynamicResources.md), v1.00, 2021-04-20 (change log 2024-07-31), accessed 2026-12-06.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-shader-bind-and-dispatch.md:58-60` binds both heaps directly indexed and has the shader index the same heap.

### Bindless

**Definition.** Bindless is the heap-indexed access pattern of SM 6.6 dynamic resources, where a shader picks a view from a descriptor heap at an index it computes and the host readies the whole heap instead of binding one table range per draw.

**Source.** `crates/riptide-shader/src/emit/shader.rs:16-30`; `crates/riptide-shader/src/resource.rs:2600-2630`. Microsoft, [HLSL Dynamic Resources](https://github.com/microsoft/DirectX-Specs/blob/master/d3d/HLSL_SM_6_6_DynamicResources.md), v1.00, 2021-04-20 (change log 2024-07-31), accessed 2026-12-06.

**Example.** `crates/riptide-shader/src/emit/shader.rs:30` names the full bindless heap buffer sweep that a shader with computed heap indices asks the host to run.

### Input layout

**Definition.** A `D3D12_INPUT_LAYOUT_DESC` describes the vertex shader's inputs with one element per semantic, each with `SemanticName`, `SemanticIndex`, `Format`, `InputSlot`, `AlignedByteOffset`, `InputSlotClass` and `InstanceDataStepRate`.

**Source.** The loader decodes kind 12 into `InputElementDesc` values, copies them into `HostInputElementDesc` records and passes their pointer and count as `HostInputLayoutDesc` in `HostGraphicsPipelineDesc.input_layout` to host `CreateGraphicsPipelineState` (`crates/riptide-loader/src/hle/d3d12_xs.rs:2327-2343,2351-2384,2694-2706,2733-2737,2768-2773,2781-2783,4131-4163,4475,4561-4563`). The kind-12 dump reads the stream's `InputLayoutDesc` and `InputElement` structures (`crates/riptide-loader/src/hle/d3d12_xs.rs:5005-5012,5040-5048,5059-5075`). Issue #1136 reports that an unbound or zero vertex attribute makes a passthrough or tint pixel shader output black (or zero) with no API error, with the draw still counted, the target still covered, and the result detectable only by reading back the target or the attribute. Run 534 is **UNVERIFIED** in this tree, where the `ps=1983` trace and readback are from Run 116 (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:912,914-915,925-933`). [Issue #1136](https://github.com/Nixitov/Riptide-Native/issues/1136).

**Example.** The `DRAW-STATE` layout places `POSITION0`, `COLOR0` and `TEXCOORD0` at byte offsets 0, 12 and 16 in slot 0 (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:576-579,594-597`).

### Semantic / semantic index

**Definition.** The `SemanticName` and `SemanticIndex` pair identifies which vertex shader input a layout element supplies, and a pixel shader input fed by a vertex shader output must match that output on both fields, which the container's `ISG1` input row carries as a name reference and a [semantic index](#semantic-index).

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:4154-4159` copies the name and index separately, and `crates/riptide-shader/src/emit/container.rs:6-10,67-75,98-114` describes stage linkage by semantic and writes the name offset and index.

**Example.** The packed-signature test represents `TEXCOORD0` and `TEXCOORD1` with the same name `TEXCOORD` and indices 0 and 1 respectively (`crates/riptide-shader/src/emit/lower.rs:14506-14516,14556-14564`).

### Vertex stream (input slot)

**Definition.** A vertex stream is the vertex-buffer binding selected by a layout element's `InputSlot`, with D3D12 reading per-vertex data for `class=0` and `step=0`, or per-instance data for `class=1` where `step=` gives the number of instances that share a record before the buffer advances.

**Source.** The layout dump prints `slot=`, `class=` and `step=` from the corresponding element fields (`crates/riptide-loader/src/hle/d3d12_xs.rs:5040-5048`), and the render PSO builder requires a zero step rate for per-vertex data (`crates/riptide-render/src/pso.rs:251-260`). Microsoft, [D3D12_INPUT_CLASSIFICATION](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_input_classification) and [D3D12_INPUT_ELEMENT_DESC](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_input_element_desc).

**Example.** The pack-coverage report's `POSITION index=0 format=6 slot=0 offset=0 class=0 step=0` describes a per-vertex position at byte offset 0 in vertex-buffer slot 0 (`docs/evidence/2026-12-03/2026-12-03-native-pack-coverage.md:37-39`).

### IA view (D3D12-IA)

**Definition.** An IA (input assembler) view is the binding that `IASetVertexBuffers` or `IASetIndexBuffer` names: a console address, a byte size and a stride for a [vertex stream](#vertex-stream-input-slot) or a format for the [index buffer](#index-buffer), which the loader resolves to a host buffer, copies once into a staging UPLOAD buffer at the first bind when the range is eligible, and decodes at draw time to report the vertex positions.

**Source.** The console binding is read as `ConsoleVertexBufferView { address, size, stride }` or `ConsoleIndexBufferView { address, size, format }` (`crates/riptide-loader/src/hle/d3d12_xs.rs:15071-15087`), and the `D3D12-IA` log prints the resolved `address`, `location`, `size`, `stride`, `title_va`, `dimension`, `width`, `format` and the first bytes (`:15390-15393`). `upload_ia_buffer` copies a range only when `ia_upload_eligible` accepts it (`0 < size <= 64 KiB`, `:5724-5726`), transitions `COMMON -> COPY_DEST -> COMMON` around `CopyBufferRegion` (`:6828-6842`), skips a range already recorded for the same `(host resource, offset, size)` (`:6744-6759`), and counts the copy in the `IA-UPLOAD` log's `total` (`:6843-6845`). `dump_ia_reality` decodes the bound vertex range at `first * stride` and prints the vertices plus the extents at offsets 0 and 12 (`:17071-17157`).

**Example.** The `D3D12-IA` probe reads the first `IASetVertexBuffers` view as a 4080-byte, `stride=24` range at `address=0x1530ef30`, `IA-UPLOAD ... size=4080 hash=0xa9994e0771d49cc total=1` records its one copy, and `IA-REALITY ... stride=24 ... points=[(0,0,0),(0,2160,0),(3840,2160,0)] area=4147200` decodes a full-target triangle (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:492,522,585-591`).

### Index buffer

**Definition.** An index buffer holds the 16-bit or 32-bit unsigned indices that an indexed draw (`DrawIndexedInstanced` in D3D12) reads to select vertices from the separate vertex streams.

**Source.** The loader probes the title's `IASetIndexBuffer` slot, and its `DrawIndexedInstanced` handler counts the call and returns `E_NOTIMPL` (`docs/evidence/2026-12-03/2026-12-03-native-draw-gate.md:44-46`, `crates/riptide-loader/src/hle/d3d12_xs.rs:15395-15472,18063-18082,20712,20747`). Host binding for the title's index buffer is **UNVERIFIED** in this tree. Microsoft, [DrawIndexedInstanced](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-drawindexedinstanced) and [Direct3D 12.0 format support](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/hardware-support-for-direct3d-12-0-formats).

**Example.** The host GPU descriptor-table test binds a six-byte `DXGI_FORMAT_R16_UINT` index-buffer view and issues `DrawIndexedInstanced(3, 1, 0, 0, 0)` (`crates/riptide-render/tests/gpu_descriptor_table.rs:865-870`).

## Descriptor placement and handles

The vocabulary of the console descriptor heap's placement and its two handle kinds. Three invariants hold across these entries:

**Branch note.** At `ba933b8`, `reserve_placement`, `mirror_table_range` and the GPU-start binding are not yet on `master`: they are on `research/483-pso-gap` (`297b12f` for the reserve and mirror bounds, `659e663` for the GPU start). The master-side mechanisms and the Run 64 CPU-start bug are cited in the entries below.

1. A placed resource is created at its **console VA**; `xmem::reserve_placement` must reserve the whole declared range, and a later allocation inside it is a collision the loader must refuse or relocate (`crates/riptide-loader/src/hle/xmem.rs`).
2. `commit_range` backs only the pages the range actually owns; a mirror that reads past `shadow.backed` reads another allocation (`mirror_table_range`; the stop is `crates/riptide-loader/src/hle/xmem.rs:1178-1189,1268-1277`, and `view_handle` enforces the same bound at `crates/riptide-loader/src/hle/d3d12_xs.rs:5466-5507`).
3. The CPU handle is where the title writes and reads descriptors; the GPU handle is the host heap's, and the table offset must be computed from the GPU start (`BindingState::record_table`, `crates/riptide-loader/src/hle/native_bind.rs:392-404`). Run 524 crashed with a null vtable when the CPU handle was moved to a private shadow, so the two cannot be swapped (issue #1087).

### Console VA

**Definition.** The console VA is the address the title uses in its own console address space, printed as `va=` or `title_va`, and for a placed descriptor heap it is also the CPU handle the title writes through; the loader keeps it as the heap record's `start` while the host object has a different address.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs/common.rs:387-394` (a placed heap has a console shadow start and a distinct host start); `crates/riptide-loader/src/hle/d3d12_xs.rs:21251-21270` (the CPU handle is the placement VA); `:21540-21547` (a placed heap's `start` is `placement.address`).

**Example.** The `DESC-TABLE-CELL` line records the placed heap at `start=0x39fc0000` and the host at `host_start=0x19e86cd0000` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:295-296`).

### Host VA

**Definition.** The host VA is the host-side virtual address of a console object, as opposed to its console VA: for a resource it is the host GPU virtual address printed as `gpu=` or `host_gpu` that a descriptor stores and a shader reads, while the console VA remains the placement key; for a descriptor heap it is the host allocation's address printed as `host_start` or `host_cpu` that the loader writes through.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:24258-24268` (the title VA is the placement key; shaders use the host GPU address); `crates/riptide-loader/src/hle/d3d12_xs/common.rs:387-394` (the console shadow start and the host start are separate fields); `crates/riptide-loader/src/hle/d3d12_xs.rs:21538-21551` (`host_start` is the host CPU handle).

**Example.** Run 78 logs the 128-byte buffer at `va=0x1fabde20` with `gpu=0x1fc76000`, and the bound descriptor resolves `gpu=0x1fc76000 title_va=0x1fabde20` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:394-398`).

### Placement

**Definition.** A placement is the console address and size at which the title places an object: a resource passed to `CreatePlacedResourceX`, or a descriptor heap at the address that follows the console heap description; the loader keeps the address as the console VA (and, for a heap, as its CPU handle), and commits host backing or creates the placed host resource there.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:24825-24848` (a `CreatePlacedResourceX` request carries the title address); `:21410-21430` (the heap placement follows the description and `placed` requires its size to match); `:21503-21553` (commit, then `start = placement.address`); `crates/riptide-loader/src/hle/xmem.rs:1120-1136` (commit the placement range).

**Example.** The `DESC-TABLE-CELL` line records the heap at `start=0x39fc0000`, the placement, with the host at `host_start=0x19e86cd0000` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:295-296`).

### Placement record

**Definition.** A placement record is the `PlacementShadow` that `commit_range` returns: `logical` is the declared placement size and `backed` is the part of the range the placement allocation actually owns and has committed, and the heap registry turns `backed` into `shadow_count` so the descriptor shadow stops before a foreign allocation.

**Source.** `crates/riptide-loader/src/hle/xmem.rs:1120-1136` (the type and the rule that only the contiguous part owned by the placement allocation is writable shadow); `:1268-1277` (the record returned); `crates/riptide-loader/src/hle/d3d12_xs.rs:21552-21567` (`shadow_count` from `shadow.backed`).

**Example.** The `DESC-TABLE-CELL` line records `shadow_backed_end=0x3a9c0000` for the placement at `0x39fc0000`, so the record backs 10 MiB of the logical range (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:295-298`).

### Reservation

**Definition.** A reservation is the loader's record of a host range it has reserved for the title, `Reservation { size, placeholder }` in `RESERVATIONS`; `XMemVirtualAlloc` creates it, a 64 KiB placeholder is the reservation that a later physical-page mapping replaces, and a repeat call over the same base takes the placeholder-replacement path instead of treating the overlap as an error.

**Source.** `crates/riptide-loader/src/hle/xmem.rs:58-68` (the reservation record and map); `:303-316` (`model_reserve`, where an overlap is the placeholder path); `:438-538` (`XMemVirtualAlloc` maps the console bits to `MEM_RESERVE_PLACEHOLDER` and records the range).

**Example.** `a_mapped_physical_page_is_writeable` reserves a 64 KiB placeholder, maps one physical page over it and writes through the returned title address (`crates/riptide-loader/src/hle/xmem.rs:1592-1618`).

### Committed backing

**Definition.** Committed backing is the part of a placement's logical range that is committed and owned by the placement allocation; `commit_range` counts it into `PlacementShadow.backed`, stops at the first region whose `AllocationBase` is not the placement start, and a placement with zero backing is refused because the title would write into unbacked pages.

**Source.** `crates/riptide-loader/src/hle/xmem.rs:1126-1136` (only the owned contiguous part is writable shadow); `:1178-1189` (a foreign allocation stops the count); `:1268-1277` (`backed` is capped and returned); `crates/riptide-loader/src/hle/d3d12_xs.rs:21508-21531` (zero backing fails and the watch covers `backed`).

**Example.** The `DESC-TABLE-CELL` line records the placement's backed shadow ending at `0x3a9c0000`, and the title cell at `0x3ab1dea0` is in a committed region with a different allocation base, so it belongs to another allocation (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:295-302`).

### Page pool

**Definition.** A page pool is the console `RegisterPagePool` table entry `(base, pages)` with a 64 KiB page size; `register` requires a non-zero, 64 KiB-aligned range wholly inside the modeled GPU VA, refuses an overlap with a live pool, returns a 1-based handle, and the placed-resource path uses the table to decide whether an address is inside a pool.

**Source.** `crates/riptide-loader/src/hle/page_pool.rs:1-24` (the table and `PagePool`); `:67-96` (`register` validates and stores); `crates/riptide-loader/src/hle/d3d12_xs.rs:9574-9639` (`RegisterPagePool` and `UnregisterPagePool`).

**Example.** Run 142's last five textures take the `D3D12-PAGE-POOL committed ... outside every registered pool` fallback because their ranges are not in a registered pool (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1757-1763`).

### On-demand placed resource

**Definition.** An on-demand placed resource is a console resource the title placed itself and never created through `CreatePlacedResourceX`: when a view first names it, the loader reads the 14-dword resource record, creates the host resource from that record (placed at the console address, or committed for a zero-address texture), and logs `DESC-PLACED-RESOURCE created` as a named deviation until the title's creator call is implemented.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:9342-9399` (the record, the on-demand create and the log); `:9352-9359` (the title placed it and did not call the creator).

**Example.** Run 78 logs `DESC-PLACED-RESOURCE created address=0x1fabde20 ... (on demand from the resource record ...)` when the bound SRV first resolves the 128-byte buffer (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:393-398`).

### CPU vs GPU descriptor handle

**Definition.** The CPU descriptor handle is the address the title writes and reads descriptors through, which for a placed heap is the console placement address; the GPU descriptor handle is the host heap's shader-visible address from `GetGPUDescriptorHandleForHeapStart`; `BindingState::record_table` computes a table offset by subtracting the heap start that `set_heap_start` recorded, so the handle passed there decides whether the offset is CPU- or GPU-based, and master passes the host CPU start.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:21251-21270` (the CPU handle is the placement VA); `:21273-21302` (the GPU handle comes from the host heap and may differ); `crates/riptide-loader/src/hle/native_bind.rs:392-404` (`record_table` subtracts the heap start); `crates/riptide-loader/src/hle/d3d12_xs.rs:19059-19060,19111-19112,19132-19141` (master passes the host CPU start, which is the Run 64 failure).

**Example.** Run 64 used the host CPU start as the heap start and produced `offset=0x5658ffb82dea0`, which does not fit 32 bits; Run 66 used the GPU start `0x5678a01000000` and the table offset became `0xb5dea0` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:108-137`).

## Shaders and containers

### DXBC

**Definition.** DXBC is the DirectX shader container: a header with a digest and version, a part table, and parts such as `DXIL`, `PSV0`, `STAT` and `XDAT`.

**Source.** `crates/riptide-dxbc/src/lib.rs:1-4,29-42`; `docs/plans/N3-container-contract.md:13-27`.

**Example.** `docs/evidence/2026-12-02/2026-12-02-dxbc-parser.md:1,10` parses a DXBC container and reports its size and parts.

### DXIL

**Definition.** DXIL is DirectX Intermediate Language, the LLVM 3.7 bitcode (magic `BC C0 DE`) with DXIL metadata that DirectXShaderCompiler emits for shader model 6.

**Source.** `crates/riptide-dxil/src/lib.rs:1-6`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-shader-vertical-slice.md:31,43` emits a PC DXIL part from a native console program.

### FSSM

**Definition.** FSSM is the native console shader blob format, magic `FSSM` and version `0x101`, that wraps GFX10 machine code and its stage records.

**Source.** `crates/riptide-shader/src/native.rs:12-14`; `docs/decisions/0026-native-shader-front-end-port.md:10-13`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-pso-family-native-fssm.md:35-51` inflates an `XBCH` entry to an `FSSM` v`0x101` program.

### FSE

**Definition.** **UNVERIFIED.** The tree and the open backlog do not establish what FSE means.

**Source.** The term appears only in issue #990's term list; a case-insensitive whole-word search of the checkout finds no other occurrence.

**Example.** Issue #990 names the term but does not use it. Do not expand it without a source.

### Wave64

**Definition.** Wave64 is an AMD GFX10 wavefront of 64 lanes; the native program flag bit 5 selects wave32 when set and wave64 when clear. (The record flags sit at `+0x14`; the compute packet uses bit 4 of the `u16` flags at `+0x12` — `crates/riptide-shader/src/native.rs:459,96,129`.)

**Source.** `crates/riptide-shader/src/native.rs:17-20`; `docs/wave64-folded.md:3-7`.

**Example.** Issue #736 tests an AMD wave64 profile against an NVIDIA wave32 profile.

### Shader container (kind-7 / v2)

**Definition.** A shader container is the DXBC wrapper around a shader's parts; the tree has a `kind-7` `XDAT` entry, a stripped program-header or metadata stub, and a PSV0 runtime-info V2 of 48 bytes, but the issue's `kind-7 / v2` pairing is **UNVERIFIED**.

**Source.** `crates/riptide-shader/src/native.rs:10-29,451-473`; `crates/riptide-shader/src/emit/container.rs:166`; `docs/plans/N3-container-contract.md:66-80`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-pso-family-native-fssm.md:35-51` shows `entry 2 kind=0x07` in a console container.

**UNVERIFIED.** Issue #990 does not say whether `v2` means PSV0 runtime-info V2 or the outer DXBC version 2.0, which the host rejects (`docs/evidence/2026-12-04/2026-12-04-dxbc-psv0-host-mutations.md:163`). Both candidates are recorded; this entry does not choose one.

### GFX10

**Definition.** GFX10 is the instruction-set generation of the console GPU this tree targets (RDNA2, GFX10.3 in `riptide-texture`), whose machine code FSSM wraps and `riptide-shader` decodes and translates.

**Source.** `crates/riptide-texture/src/lib.rs:1`; `crates/riptide-shader/src/native.rs:1-2,12-14,175`; `crates/riptide-shader/src/gfx10/mod.rs:1-15`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-shader-vertical-slice.md:31-32` decodes an FSSM/GFX10 program to IR and emits PC DXIL.

### SGPR

**Definition.** An SGPR is a GFX10 scalar register, one value shared by the wave, and it carries root parameters, descriptor addresses, compute group ids and scalar-memory addresses.

**Source.** `crates/riptide-shader/src/resource.rs:4-7,1106-1129`; `crates/riptide-shader/src/native.rs:22,153-160`; `crates/riptide-shader/src/io.rs:22-23`; `crates/riptide-shader/src/ir.rs:259-267`.

**Example.** `docs/evidence/2026-12-02/2026-12-02-translator-shader-compile.md:195-198` records that root parameters arrive in user SGPRs.

### VGPR

**Definition.** A VGPR is a GFX10 vector register, one value per lane, and it holds shader data, per-lane addresses and the thread id within a compute group.

**Source.** `crates/riptide-shader/src/native.rs:168-169,500-502`; `crates/riptide-shader/src/io.rs:4-5,63-66`; `crates/riptide-shader/src/emit/lower.rs:13471-13473`; `crates/riptide-shader/src/resource.rs:901-944`.

**Example.** `docs/evidence/2026-12-02/2026-12-02-translator-shader-compile.md:53` lists the VGPR bound of a decoded native program.

### SMEM

**Definition.** SMEM is the GFX10 scalar-memory encoding, whose `s_load`, `s_store` and `s_buffer` instructions address memory through an SGPR base plus an SGPR offset and an immediate offset, uniformly across the wave.

**Source.** `crates/riptide-shader/src/gfx10/mod.rs:14`; `crates/riptide-shader/src/gfx10/fields.rs:64-71`; `crates/riptide-shader/src/resource.rs:147-149,301-315,1106-1129`.

**Example.** `crates/riptide-shader/src/resource.rs:2971-2996` traces an `s_load_dwordx4` into a scalar address and a loaded descriptor.

### FLAT address

**Definition.** A FLAT address is the 64-bit per-lane address a GFX10 `flat_*` or `global_*` memory instruction builds from a VGPR pair (for `flat_*` and for `global_*` without an SGPR base), or from an SGPR pair plus a VGPR offset (for `global_*` with an SGPR base), and an immediate offset that is 11-bit unsigned for `flat_*` and 12-bit signed for `global_*`.

**Source.** `crates/riptide-shader/src/gfx10/fields.rs:408-438`; `crates/riptide-shader/src/resource.rs:901-944`.

**Example.** `crates/riptide-shader/src/gfx10/mod.rs:410-422` checks the `flat_load_dword` 11-bit offset, and `crates/riptide-shader/src/gfx10/fields.rs:413-418,430-434` decodes the GLOBAL form's VGPR or SGPR-base address and its 12-bit signed offset.

### Export (`exp mrt<n>`, `exp pos0`, `exp param<n>`)

**Definition.** An export is the GFX10 `exp` instruction that writes a shader result to one target: `exp mrt<n>` writes render target n, `exp pos0` the clip position and `exp param<n>` output parameter n.

**Source.** `crates/riptide-shader/src/gfx10/fields.rs:440-451`; `crates/riptide-shader/src/io.rs:8-17,430-448`.

**Example.** `crates/riptide-shader/src/native.rs:1043-1056` patches MRT1 with the code for `exp mrt1 v0-v3 done`.

### Interpolated attribute

**Definition.** An interpolated attribute is a pixel-shader input whose value `v_interp_p1` and `v_interp_p2` evaluate from a vertex output with barycentric weights, as opposed to a flat or per-vertex value.

**Source.** `crates/riptide-shader/src/io.rs:1-8,128-146`; `crates/riptide-shader/src/native.rs:33-37,215-229`.

**Example.** `crates/riptide-shader/src/io.rs:313-326` refuses an interpolation whose attribute the stage data does not list.

### Opaque lane mask

**Definition.** An opaque lane mask is a lane mask the structure pass cannot see into, such as a loaded mask or an EXEC write it does not follow, and lowering refuses it when it cannot test the lane's own bit.

**Source.** `crates/riptide-shader/src/structure.rs:47-50`; `crates/riptide-shader/src/emit/lower.rs:4784-4806`.

**Example.** `crates/riptide-shader/src/emit/lower.rs:4794,4805` stops with "an opaque lane mask".

### Typed root view

**Definition.** A typed root view is a root descriptor whose view is not one of the raw CBV, SRV or UAV forms the translator binds, so lowering refuses it by name instead of assuming a format.

**Source.** `crates/riptide-shader/src/emit/lower.rs:8871-8926`; `crates/riptide-shader/src/emit/shader.rs:87-94`.

**Example.** `crates/riptide-shader/src/emit/lower.rs:8925` stops with "a typed root view".

### Compressed export

**Definition.** A compressed export is an `exp` with the compression bit set, carrying two 16-bit values per dword instead of one 32-bit value per channel.

**Source.** `crates/riptide-shader/src/gfx10/fields.rs:440-451`; `crates/riptide-shader/src/io.rs:171-180,450-460`.

**Example.** `crates/riptide-shader/src/emit/lower.rs:13510-13517` refuses one with "a compressed export".

### s_bfm_b64

**Definition.** `s_bfm_b64` is the GFX10 scalar opcode that the decoder sizes as a 64-bit destination with two 32-bit sources; **UNVERIFIED:** the checkout has no lowering or test for it, so what it computes is not established here.

**Source.** `crates/riptide-shader/src/gfx10/opcodes.rs:64`; `crates/riptide-shader/src/gfx10/fields.rs:785-796`.

**Example.** `crates/riptide-shader/src/gfx10/opcodes.rs:64` lists it between `s_bfm_b32` and `s_mul_i32`.

### s_bfe_u32

**Definition.** `s_bfe_u32` is the GFX10 scalar bit-field extract instruction that reads an unsigned field from a 32-bit source, with the offset in bits 0-4 and the width in bits 16-22 of its second operand.

**Source.** `crates/riptide-shader/src/emit/lower.rs:7153-7159`; `crates/riptide-shader/src/gfx10/opcodes.rs:66`.

**Example.** `crates/riptide-shader/src/resource.rs:1496-1532` recognizes the upscaler's buffer descriptor and its `s_bfe_u32` with literal `0x000e0010` (offset 16, width 14).

### PSO precompile

**Definition.** PSO precompile is the creation of pipeline state objects ahead of the frame that uses them, either in the title's startup pass or in the offline N3 pack, instead of compiling on first draw.

**Source.** `docs/PLAN.md:129-133`; `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:20-22`.

**Example.** `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:20` measures the mesh-PSO precompile as finite, finishing by about 90 s.

## DXBC container vocabulary

The DXBC part table, its parts (including the native `ACCC` part and its `FSPX` header), and the signature-row fields this tree writes or reads. `PSV0` is defined above under [PSV0](#psv0).

### DXBC part table

**Definition.** The DXBC part table is the array of `u32` offsets after the `0x20`-byte container header, one offset per part, each pointing at a `FourCC` and size header followed by the part data; the total size and part count sit in the header at `+0x18` and `+0x1c`.

**Source.** `crates/riptide-shader/src/dxbc.rs:1-11,69-119`; `crates/riptide-dxbc/src/lib.rs:18-27,29-51`.

**Example.** The `round_trips_parts` test at `crates/riptide-shader/src/dxbc.rs:180-188` builds a two-part `SFI0`/`HASH` container and resolves both parts through the table.

### SFI0

**Definition.** SFI0 is the container part that carries the shader feature word, a 64-bit little-endian mask built from the shader flags (doubles, UAVs in every stage, stencil ref, typed UAV loads, ROVs, wave ops, int64, barycentrics, resource and sampler heaps, and 64-bit atomics on typed resources and heaps).

**Source.** `crates/riptide-shader/src/emit/container.rs:1-4`; `crates/riptide-shader/src/emit/shader.rs:931-968`; `crates/riptide-shader/src/dxbc.rs:29`.

**Example.** `crates/riptide-shader/src/emit/shader.rs:968,991` turns the feature bits into `SFI0` and places the part first in every emitted container.

### ISG1

**Definition.** ISG1 is the input-signature part: a `u32` element count, a `u32` row base of 8, the 32-byte rows sorted by register with unallocated last, then the NUL-terminated name block. Each row carries the semantic name offset at `+0x04` and the semantic index at `+0x08` as separate fields, so a numbered semantic keeps its base name and puts its number in the index field, never in the name. The native program names each input by its row (register) in the stage data, and the emitter matches that row and channel to the `ISG1` element.

**Source.** `crates/riptide-shader/src/emit/container.rs:67-116` (the writer and the 32-byte row); `crates/riptide-shader/src/emit/mod.rs:1504-1512,1683-1773` (the console `ISG1` read and the parser: name at `+0x04`, index at `+0x08`, register at `+0x14`); `crates/riptide-shader/src/native.rs:63` (rows are the signature's registers); `crates/riptide-shader/src/io.rs:19-20`; `crates/riptide-shader/src/emit/lower.rs:3261-3268` (the row and channel match); `crates/riptide-shader/src/dxbc.rs:25` (the FourCC).

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:557-607` writes an `SV_Position` input with index 2 and register 1, and `crates/riptide-shader/src/emit/shader.rs:969,991` writes the input rows as `ISG1`.

### OSG1

**Definition.** OSG1 is the output-signature part, written by the same 32-byte-row writer as ISG1 but with the output `rw` convention. It keeps the semantic name and index separate in the same way: an `SV_Target` output is `SV_Target` with the render-target number in the index field, not `SV_Target<n>` in the name. The native program names each output by its row (register), and the emitter matches a colour export `n` to the `OSG1` element whose kind is target and whose row is `n`.

**Source.** `crates/riptide-shader/src/emit/container.rs:67-116`; `crates/riptide-shader/src/emit/mod.rs:1511-1512,1683-1773`; `crates/riptide-shader/src/native.rs:63`; `crates/riptide-shader/src/io.rs:19-20`; `crates/riptide-shader/src/emit/lower.rs:13880-13884` (the target and row match); `crates/riptide-shader/src/dxbc.rs:26` (the FourCC).

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:598-606` writes an `SV_Target` output with index 4 and register 0, constructed at `crates/riptide-shader/src/emit/container.rs:570-581`, and asserts its name offset `40`, index `4` and system value `64`; `crates/riptide-shader/src/emit/shader.rs:970,991` writes the output rows as `OSG1`.

### HASH

**Definition.** HASH is the 20-byte DXBC part that the emitter fills with zero bytes; the tree does not establish what the part hashes, and the container's own 16-byte digest at `+0x04` is a separate MD5 over the bytes after `+0x14`.

**Source.** `crates/riptide-shader/src/emit/shader.rs:988,995`; `crates/riptide-shader/src/dxbc.rs:30,180-186`; `crates/riptide-shader/src/emit/container.rs:330-331`.

**Example.** The `round_trips_parts` test at `crates/riptide-shader/src/dxbc.rs:180-188` builds a 20-byte HASH part and asserts that the parser returns all 20 bytes.

**UNVERIFIED.** The HASH part's purpose and algorithm are not established in this tree; the entry does not expand the FourCC.

### DXIL part

**Definition.** The DXIL part is the DXBC part tagged `DXIL` that carries a shader program: a 24-byte program header (kind, shader model, `DXIL` magic at `+0x08`, DXIL version, bitcode offset and size) followed by LLVM bitcode, or on the console by an `XDAT` index and native blobs.

**Source.** `crates/riptide-shader/src/dxil.rs:1-10,87-121`; `crates/riptide-shader/src/dxbc.rs:19`; `crates/riptide-shader/src/native.rs:1-3,424-449`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-native-shader-vertical-slice.md:31-32,43` emits a PC DXIL container and verifies its 2,412-byte `DXIL` part.

### ACCC

**Definition.** ACCC is the native console-container part that carries a shader program as an `FSPX` header and its records, in place of the `DXIL` part a PC container uses. The two are alternatives: a container's program is `DXIL` or `ACCC`, and both `native_stage` and `translate_plain` read `DXIL` first and fall back to `ACCC`, so a container that carries both is read from `DXIL`.

**Source.** `crates/riptide-shader/src/dxbc.rs:21` (the FourCC); `crates/riptide-shader/src/emit/mod.rs:620-623,890-891` (the DXIL-then-ACCC selection); `crates/riptide-pack/src/lib.rs:110-125` (`native_stage` reads either part); `crates/riptide-shader/src/native.rs:424-449` (an `ACCC` payload is parsed as an `FSPX` program).

**Example.** The synthetic fixture at `crates/riptide-pack/src/lib.rs:639-672` builds the `FSPX` payload, and `native_stage_names_a_compute_program` at `crates/riptide-pack/src/lib.rs:696-701` wraps it in an `ACCC` part and asserts that `native_stage` returns `HwStage::Cs`; it uses no game bytes.

### FSPX

**Definition.** FSPX is the program header an `ACCC` part holds: the `FSPX` magic, `u32` version 1, `u32` entry count and `u32` size, a `0x10`-byte header, then 16-byte entries `{kind, offset, size, 0}` from `+0x10`. Kind 0 is the packet record (thread-group size, flags and compute registers), kind 6 the GFX10 code and kind 7 the metadata records; `native_programs` sends a part whose first four bytes are `FSPX` to `fspx_program`, which parses that header and the entries.

**Source.** `crates/riptide-shader/src/native.rs:123-134` (the version, header size and entry constants); `crates/riptide-shader/src/native.rs:424-428` (`native_programs` dispatches on the magic); `crates/riptide-shader/src/native.rs:451-495` (the observed layout and `fspx_program`).

**Example.** The coverage tool's hand-built `fspx_container` at `crates/riptide-render/src/bin/native_pack_coverage.rs:797-828` writes `FSPX` version 1 with three entries (packet kind 0, zero-length code kind 6, metadata kind 7) and a metadata record ending in the `0x43` shader hash; the synthetic fixture at `crates/riptide-pack/src/lib.rs:654-670` writes the same header with no code.

### XDAT

**Definition.** XDAT is the index table at `+0x18` of a native console program in a `DXIL` part: the `XDAT` FourCC, a `u32` entry count, a third `u32` header word, then 12-byte entries of kind, offset and size that point at blobs stored around the bitcode.

**Source.** `crates/riptide-shader/src/native.rs:1-29,424-449`; `crates/riptide-dxbc/src/lib.rs:24-27,53-66`; `crates/riptide-shader/src/dxil.rs:78-85,128-133`.

**Example.** The `detects_xbox_layout` test at `crates/riptide-shader/src/dxil.rs:174-201` builds an `XDAT` prefix and an `xbop` trailer and asserts that `xbox_extras().xdat` is true.

### signature row

**Definition.** A signature row is the 32-byte record in an `ISG1` or `OSG1` part that describes one shader input or output; the fields are stream, name offset, semantic index, system value, component type, register, mask, `rw`, and 6 bytes of padding and minimum precision.

**Source.** `crates/riptide-shader/src/emit/container.rs:6-25,67-116`.

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:557-607` asserts those fields at bytes 0, 4, 8, 12, 16, 20, 24, 25 and 26-31 of the input and output rows.

### rw convention

**Definition.** The `rw` convention is the signature row's 4-bit component mask: an input row writes `used` (`usage << col`), while an output row writes `!used & 0xf`, so the same element carries complementary masks by direction.

**Source.** `crates/riptide-shader/src/emit/container.rs:96-97`; the `rw_differs_by_direction` test at `:609-629`.

**Example.** `rw_differs_by_direction` at `crates/riptide-shader/src/emit/container.rs:609-629` writes one element (`usage=3`, `col=1`) through both directions and asserts `rw` 6 for the input and 9 for the output.

### semantic index

**Definition.** A semantic index is the row's `u32` field at offset 8 that numbers a semantic among elements that share its name; the writer copies `SigElement.index` into it. It is a field separate from the name: a render target is `SV_Target` with index n, never the name `SV_Target<n>`, and the DXIL metadata carries the name and the index separately.

**Source.** `crates/riptide-shader/src/emit/container.rs:6-10,101,590,600`; `crates/riptide-shader/src/emit/shader.rs:1022-1032` (the metadata name and index); `crates/riptide-shader/src/emit/mod.rs:1691-1695,1761` (the parser reads name and index separately).

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:557-607` asserts index 2 for the input row and 4 for the output row.

### system value

**Definition.** A system value is the row's `u32` field at offset 12 that encodes the element's system-value code, or 0 for an arbitrary semantic; `SigElement::system_value` maps the DXIL semantic kind (position, target, vertex id and so on) to that code.

**Source.** `crates/riptide-shader/src/emit/container.rs:28-51,102`; the assertions at `:591,601`.

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:557-607` asserts 1 for `SV_Position` and 64 for `SV_Target`.

### SV_CullDistance

**Definition.** `SV_CullDistance` is the per-vertex system-value semantic a vertex shader exports for distance culling: the signature parser maps system-value code 3 to kind 7, `pos1`/`pos2` carry the clip then cull distances in semantic order, and the container maps kind 7 back to system-value code 3 when it writes the signature row.

**Source.** `crates/riptide-shader/src/emit/mod.rs:1863-1867` (system-value 3 maps to kind 7); `crates/riptide-shader/src/emit/lower.rs:13959-13978` (`pos1`/`pos2` carry the clip then cull distances in semantic order); `crates/riptide-shader/src/emit/container.rs:35-36,102` (kind 7 maps to system-value code 3, which the row writer emits); `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:15648` (the `6413/6372` PSO lists `SV_CullDistance` in both its VS and PS signatures).

### component type

**Definition.** A component type is the row's `u32` field at offset 16 that encodes the element's component type in the signature's codes: `sig_comp` maps bool and u32 to 1, i32 to 2, f32 to 3 and anything else to 0, while `SigElement.comp` keeps the DXIL component code.

**Source.** `crates/riptide-shader/src/emit/container.rs:13,53-60,103`; the assertions at `:592,602`.

**Example.** `field_offsets_are_stable` at `crates/riptide-shader/src/emit/container.rs:557-607` asserts 3 for the two `f32` rows (`comp=9`).

### register/row

**Definition.** The register, or row, is the signature row's `u32` field at offset 20 that holds the start register the element occupies, or `u32::MAX` when the element has none; the writer sorts rows by register with unallocated last, then by name offset. The native program's stage data names each input and output by this row (register), and the emitter matches a native row and channel to the signature element at the same row and channel.

**Source.** `crates/riptide-shader/src/emit/container.rs:17-18,93,104`; `crates/riptide-shader/src/native.rs:63,219-220,234-235,244-245` (the native row fields); `crates/riptide-shader/src/io.rs:19-20`; `crates/riptide-shader/src/emit/lower.rs:3261-3268,13880-13884` (the input and output matches); the `names_block_follows_the_rows` test at `crates/riptide-shader/src/emit/container.rs:631-666`.

**Example.** `names_block_follows_the_rows` at `crates/riptide-shader/src/emit/container.rs:631-666` gives two elements registers 3 and 1 and asserts that the register 1 row comes first.

## Runs and evidence

### Capture

**Definition.** A capture is a recorded run, memory snapshot or shader and pipeline dump that is kept outside this repository and used as offline input.

**Source.** `docs/PLAN.md:141-146`; the capture-root and reference rules in `docs/plans/N4-reference-captures.md:6-26`.

**Example.** Issue #455 replays a captured translator frame as a reference experiment, not as the title's own frame.

### MESH-BIND

**Definition.** MESH-BIND is the run counter for binds of a mesh-shader (`Ms`) pipeline; zero means the title bound no mesh pipeline in that run.

**Source.** `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,25`, which equates `MESH-BIND=0` with no `Ms` bind; the stage map is at `crates/riptide-loader/src/hle/d3d12_xs.rs:2892-2900`.

**Example.** `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5` records `MESH-BIND=0` for the 300 s capture.

### UI-STATE

**Definition.** UI-STATE is the line the `RIPTIDE_UI_STATE` gate prints for the first depth-less draw only: a draw with at least one render target whose pipeline `dsv=` format is 0. A process-wide once guard admits that draw through either the `DrawInstanced` or the `DrawIndexedInstanced` handler; every later depth-less draw prints no UI-STATE line. The line carries `target=` (the first RTV's resource address), `dsv=` and `rtv=` (the pipeline's depth-stencil and render-target formats), `blend=` with the `src=`, `dst=`, `src_a=` and `dst_a=` factors, `mask=` (the render-target write mask), `ps_len=` and `ps_hash=` (the PS DXIL byte length and its 64-bit FNV-1a hash), `vs_len=` (the VS DXIL byte length, or 0 when the pipeline has no VS), `input_layout=` (semantic, index, input slot and byte offset per element), `samples=`, `texloads=`, `loadinput=` and `cbuffer=` (counts of the `dx.op.sample`, `dx.op.textureLoad`, `dx.op.loadInput` and `dx.op.cbufferLoad` substrings in the PS DXIL text, not executed instruction counts), `roots=` (the title root state per root parameter: table offset, constants, view address or other), `dwords=` (the `b0` user-data dwords) and `descriptors=` (the number of unique translated CBV/SRV/UAV root descriptors). It then prints one `UI-ROOT-SRV` line for each non-null root view and, when slot 0 is readable, one `UI-VERTEX` line with 128 bytes. UI-STATE has its own once guard and is not `DRAW-STATE` (the first depth-less draw's PSO, raster, viewport and topology line) or `DRAW-BIND` (the shader, root, table and constant bindings under `RIPTIDE_DRAW_BIND_DUMP`).

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:14634` (the once guard), `:17792-17822` (the `DrawInstanced` emitter), `:18159-18189` (the `DrawIndexedInstanced` emitter), `:17823-17866` (the `UI-ROOT-SRV` and `UI-VERTEX` companion lines), `:11161-11169` (`fnv1a`); `crates/riptide-loader/src/hle/native_bind.rs:370-371,388-404,580-591` (the input layout, descriptor count and `b0` dwords); `crates/riptide-render/src/roots.rs:52-65` (`TitleRoot`); `docs/live-runs.md:214`.

**Example.** `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:3153-3158` records `UI-STATE target=<plane> dsv=0 rtv=28 blend=true src=2 dst=6 mask=15 ps_len=3237 ps_hash=0x2bdacc12c355f9c9 vs_len=4481 samples=0 texloads=0 loadinput=0 cbuffer=0 roots=[Some(Table{offset:0xb5dea0})]`. That recorded line lacks `src_a=`, `dst_a=`, `input_layout=`, `dwords=` and `descriptors=`, which the current emitter prints; the `samples=` and `texloads=` values are text scans, not a disassembly, and the same evidence later calls the string scan unreliable and reads the PS as a texture composite at `:3184-3187`.

### Game State

**Definition.** Game State is the title's own crash-log line that names its current phase, for example `Game Init`, and the frame number.

**Source.** `tools/run-wall.py:27,97-99` treats the line as the gameplay marker; `docs/evidence/2026-12-03/2026-12-03-native-0x40-is-memset-alignment.md:129` quotes the title's output.

**Example.** `docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,25` records that Game State was absent from the 300 s capture.

### PresentX

**Definition.** PresentX is the console queue's present call, taking a plane count, a plane array and a parameters pointer, and it is distinct from DXGI `IDXGISwapChain::Present`.

**Source.** `docs/plans/N5-present-contract.md:16-30`.

**Example.** Issue #580 ties accepted PresentX frames to the shared present statistics.

## Run counters

These are the fields `docs/live-runs.md` asks a contributor to record. `MESH-BIND` and `Game State` already have entries under [Runs and evidence](#runs-and-evidence); the `MESH-BIND` gate is emitted only on `research/483-pso-gap`, not on `master`, so on `master` it produces no line.

### presents

**Definition.** `presents` is the count of `Queue.PresentX` calls the loader has attempted, printed as `presents=N` on the last `D3D12-PRESENT` line: `accepted presents=N` when that call succeeded, `presents=N failed hr=0x...` when it failed. `N` is cumulative, so it includes earlier failed calls. It is not `frames`: `frames` is `FRAMES`, advanced only by an origin `WaitFrameEventX` tick (`D3D12-STREAM ... frames=N`), while `presents` advances on every present call, so the two are independent and `frames=0` is normal before a frame token exists.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:12060` (the `PRESENTS` counter), `:12452,12519-12523` (increment and log), `:27828-27830` and `:27939-27946` (`frames`), `:14703` (`D3D12-STREAM` fields).

**Example.** Run 480 records `presents=1837` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,30-33`).

### draws

**Definition.** `draws` is the total of the draw-call handlers the loader maps, `DrawInstanced` and `DrawIndexedInstanced`, counted in `DRAW_CALLS` and printed as `draws=N` in `D3D12-STREAM`. The three draw forms are the non-indexed `DrawInstanced`, the indexed `DrawIndexedInstanced` and an `ExecuteIndirect` draw; on this tree only the first two handlers exist, so an indirect draw contributes only if it reaches one of them, while `Dispatch` is not a draw and is counted separately as `dispatches`. The counter advances when the call reaches the handler, not when the host GPU executes it, so it counts submitted draw calls.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:14016` (`DRAW_CALLS`), `:17696-17710` and `:18063-18082` (the two handlers), `:20711-20712` (the two vtable slots), `:14703` (`D3D12-STREAM` field).

**Example.** Run 480 records `draws=19499` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,30-34`).

### dispatches

**Definition.** `dispatches` is the count of `Dispatch` calls recorded by the loader, printed as `dispatches=N` in `D3D12-STREAM`. The counter is incremented before the host call and before the bound-pipeline checks, so it counts dispatch calls the title submitted, including a dispatch that returns `E_NOTIMPL` because no compute pipeline is bound; it is not a count of GPU dispatch work that completed.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:14651` (`DISPATCH_CALLS`), `:18429-18468` (`list_dispatch`), `:14703`.

**Example.** Run 480 records `dispatches=1764` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,30-34`).

### skipped_views

**Definition.** `skipped_views` is the count of view creations the loader replaced with a null descriptor, printed as `skipped_views=N` in `D3D12-STREAM`. A view is skipped when the console format has no host-compatible view (for example depth format 53 as an SRV, DSV or UAV) or the console view description cannot be widened to a host description; the counter records the named skip, not a draw or a present.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:5417` (`VIEWS_SKIPPED`), increments at `:8141`, `:8208`, `:8642`, `:8724`; `:14703`.

**Example.** Run 124 records `skipped_views=4282` alongside `draws=217` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1004-1006`).

### D3D12-PSO object= (pso)

**Definition.** `D3D12-PSO ... object=` is the success line for a pipeline creation: graphics prints `D3D12-PSO graphics object=...` after `CreateGraphicsPipelineState` returns `S_OK`, and compute prints `D3D12-PSO compute object=...` after `CreateComputePipelineState` returns `S_OK`. `pso=` in the wall report is the number of those `object=` lines. An attempt that fails prints a `graphics failed hr=`, `graphics VS/PS ...`, `compute failed hr=`, or unreadable/refused line and adds no object; therefore `pso=absent` or `pso=0` means no pipeline was created, and a run with 0 draws and many attempts but no `object=` line has no pipeline to draw with, so the 0 draws is not evidence that the title chose not to draw.

**Source.** graphics `crates/riptide-loader/src/hle/d3d12_xs.rs:4186`, `:4210`, `:4214`, `:4561-4693`; compute `:5152-5155`, `:5160-5165`, `:5347-5408`; `tools/run-wall.py:29` (`PSO_OBJECT_RE`), `:135-137` (count), `:225-227` (report line).

**Example.** Run 480 records `pso=60735` with `draws=19499` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,30-34`); runs 73-74 record 0 graphics PSOs (53 compute) and `draws=0` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:280-288`), the case where no graphics pipeline was created.

### stage=

**Definition.** `stage=` is a field in a `FENCE-ORACLE` line that names the host stage the oracle had just probed, not a shader stage: Device/Queue, RootSignature, PSOs, CBV, Queue or ResourcesHeaps. `completed=` is the oracle fence value (`0xffffffffffffffff` means the device is gone), and `removed=true` marks removal at that stage. The last line names the last stage that completed; the gate is off by default and only emits with `RIPTIDE_FENCE_ORACLE=1`.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:13236-13255` (`fence_oracle`), `:13174-13203` (init), `:5343` and `:12289` (PSOs and Queue calls), `docs/live-runs.md:142-146`.

**Example.** `FENCE-ORACLE stage=CBV completed=0x1 removed=false first=false` (`docs/evidence/2026-12-03/2026-12-03-cbv-translation.md:67`).

### present hash

**Definition.** `hash=` on a `D3D12-PRESENT image` line is the 64-bit FNV-1a of the presented readback, taken from the swapchain back buffer after the copy. It is a content fingerprint, not a cryptographic hash; two lines with the same `hash=` are byte-identical. The all-zero 3840x2160 image hashes to `0x7f2c361deb0f2325`.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11161-11169` (`fnv1a`), `:11757-11758,12045-12050` (read presented and plane, then log `hash=` and `plane_hash=`).

**Example.** Run 480 records `hash=0x7f2c361deb0f2325` with `nonzero=0` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:25-26`).

### nonzero / plane_nonzero

**Definition.** `nonzero=` is the number of bytes that are not zero in the presented readback, printed on `D3D12-PRESENT image`; it is a byte count, not a pixel count. `plane_nonzero` would be the same count for the title's plane readback, but the current tree does not emit it: the plane is read for `equal` and `plane_hash` only. A recorded `nonzero=0` says the presented copy is all-zero bytes; it does not by itself say no draw ran, and a plane non-zero count must not be inferred from it.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11758,11964` (plane pixels and presented nonzero), `:12045-12050` (the emitted fields); the same line has no `plane_nonzero` field.

**Example.** Run 480 records `nonzero=0` for 1,837 presents (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,25-26`); run 139 records the same `nonzero=0` with `plane_hash=0x7f2c361deb0f2325` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1413-1415`).

### equal

**Definition.** `equal=` is a boolean on `D3D12-PRESENT image`: `true` when the presented readback bytes equal the title's plane readback bytes, so the present copy reproduced the plane (or both are the same clear). It is not a check against a reference frame and does not mean the image is correct; in the black runs `equal=true` with `nonzero=0` only says both images are the same black bytes.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11758,12033` (plane and presented readbacks compared), `:12045-12050` (log).

**Example.** Run 139 records `equal=true` for 73 of 73 presents, all with `nonzero=0` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1413-1415`); Run 480 records 1,837 presents with `nonzero=0` (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5,25-26`).

### plane_hash

**Definition.** `plane_hash=` is the FNV-1a of the title's plane readback, printed beside `hash=`; when `equal=true` the two hashes match. It lets a run show whether the present copy changed the plane's bytes without dumping the image.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11758` (plane readback), `:12045-12050` (both hashes logged).

**Example.** Run 139 records `plane_hash=0x7f2c361deb0f2325` (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1413-1415`).

### psnr_db

**Definition.** `psnr_db` is the peak signal-to-noise ratio, in decibels, between the presented readback (the image in the swapchain) and the plane readback (the title's present plane), computed as `10 * log10(255^2 / MSE)` from their mean squared error over 33,177,600 bytes (3840x2160 RGBA8). It is `inf` when the MSE is at or below `f64::EPSILON`, which means the two images are identical: `psnr_db=inf` is the good case, not a missing value. A finite value means they differ, and a lower value is more different. The [hash](#present-hash), [plane_hash](#plane_hash), [equal](#equal) and [nonzero](#nonzero--plane_nonzero) entries define the other fields on the same `D3D12-PRESENT image` line.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:11757-11758,12033-12050` (both readbacks, `equal`, the squared-error loop and the `psnr` selection, and the `D3D12-PRESENT image` line at `:12045-12050`).

**Example.** Run 157 records `nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325` (`docs/evidence/2026-12-03/2026-12-03-native-present-image-copy.md:56`); the offline frame comparison's differing pair records `psnr_db=12.041200 differing_pixels=1` (`docs/evidence/2026-12-02/2026-12-02-frame-compare.md:36`).

### Device removal (0x887A0005)

**Definition.** `0x887A0005` is `DXGI_ERROR_DEVICE_REMOVED`, the HRESULT that says the host device is gone. The loader's probes emit `DEVICE-REMOVED first=... label=... reason=0x...` on the first observation with `RIPTIDE_DEVICE_REMOVED_PROBE=1`, `DEVICE-REMOVED-TRANSITION ... before=0x0 after=0x...` when a bracketed call turns `S_OK` into a failure, and `FENCE-ORACLE ... removed=true` when the oracle fence reads `0xffffffffffffffff`; `tools/run-wall.py` reports `removed=` as the number of transition lines, or observations if no transition. The `reason=` is the device's removed reason and can differ from the HRESULT that surfaced it: run 193 records `removal 0x887A0005, reason 0x887A0001` (`DXGI_ERROR_INVALID_CALL`). Record `absent` only when a probe or the oracle was on.

**Source.** `crates/riptide-loader/src/hle/d3d12_xs.rs:12918-12929` (the reason names), `:13073-13096` (transition line), `:13101-13117` (observation line), `:13250-13254` (oracle `removed=`); `tools/run-wall.py:30-31` and `:139-142` (`removed` count); `docs/live-runs.md:148-151`.

**Example.** Run 193 records `presents=67 removed=1` and `removal 0x887A0005, reason 0x887A0001` (`docs/evidence/2026-12-03/2026-12-03-native-format-86-zero-clear-and-dispatch.md:24-27`); Run 480 records `removed=0` over 1,837 presents (`docs/evidence/2026-12-05/2026-12-05-steady-state-counters.md:5`).

### timeout=

**Definition.** `timeout=` is the launcher's wall result from `tools/run-bounded.ps1`: `true` when `WaitForExit` reached `-TimeoutSeconds` and the launcher killed the process, `false` when the title exited before the wall. `true` is the normal end of a bounded capture and is not a failure; `false` means the process ended on its own (crash, exit or breakpoint), so the recorded wall is shorter than the requested timeout.

**Source.** `tools/run-bounded.ps1:217-221`; `docs/live-runs.md:81-82` and `:170-171`.

**Example.** Run 87 records `timeout=False` (`docs/evidence/2026-12-02/2026-12-02-cpp-throw.md:8`).

## Project vocabulary

### N0-N6

**Definition.** N0 to N6 are the seven project milestones, from booting the title through the final memory and visual polish, and each one answers a single question with evidence.

**Source.** `docs/PLAN.md:32-229`.

**Example.** Issue #582 adds live GPU-local and peak-RSS telemetry for the N6 report.

### ADR

**Definition.** An ADR is an architecture decision record, a numbered file in `docs/decisions/` that states a decision, the alternatives and the evidence behind it.

**Source.** `docs/decisions/0000-template.md:1-31`; `README.md:168`.

**Example.** Issue #770 asks for ADR 0027 for the volatile-hop workaround.

### CI gate

**Definition.** A CI gate is a check that must pass before a change is accepted, such as the evidence-header check or the payload guard.

**Source.** `.github/workflows/ci.yml:31-77`.

**Example.** Issue #986 changes the evidence-header gate so that a new incomplete file fails while 187 legacy files stay on the allowlist.

### Claim

**Definition.** A claim is a GitHub issue labelled `claim`, titled `[claim] ...`, or carrying an assignee, as defined in [`tools/claim_state.py`](../tools/claim_state.py), that reserves a slice and its files to one owner before work starts.

**Source.** `PROCESS.md:20-37`; `CONTRIBUTING.md:60-84`.

**Example.** Issue #991 is the claim for this glossary.

### Evidence file

**Definition.** An evidence file is a dated Markdown note under `docs/evidence/` that carries the command, date, host and result fields for a run or offline check.

**Source.** `docs/evidence/README.md:6-28`.

**Example.** Issue #986 backfills the four required header fields in existing evidence files.
