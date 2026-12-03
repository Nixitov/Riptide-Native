# #483: the per-frame getter returns 0 and the title exits at Game Init Frame 0

**Status:** object, field, virtual method and null condition named. The
main-return path is explained from the state and the refused init work; the
exact return branch is not logged.

Follow-on to #482 (merged `848d1e4`).

- Baseline run: 25.
- Field probe run: 28 (`RIPTIDE_WATCH_SLOT=0x76b4260`).
- Pack run: 29 (`RIPTIDE_WATCH_SLOT=0x76b4260`, `RIPTIDE_NATIVE_PACK=<ui-release.hsh>`).

| run | report | log |
|---|---|---|
| 28 | `%TEMP%\opencode\riptide-wall-28\wall-report.md` | `%TEMP%\opencode\riptide-wall-28\stderr.log` |
| 29 | `%TEMP%\opencode\riptide-wall-29\wall-report.md` | `%TEMP%\opencode\riptide-wall-29\stderr.log`; crash log `cache\temp\run-20261203-162344-22488.crash.log` |
| 30 | `%TEMP%\opencode\riptide-wall-30\wall-report.md` | `%TEMP%\opencode\riptide-wall-30\stderr.log`; crash log `cache\temp\run-20261203-163214-23388.crash.log` |

Run 29: exit `3221225477` (`0xC0000005`), 37 presents, no device removal,
`draws=0`, `SetPipelineState=0`, `native_refused=2682`.

## Live checklist

- [x] Populate store named (#482): `0x2913480` `mov [rsi+0x10], rax` writes `0x76b4260`/`0x76b4300`.
- [x] Object and fields named: `[record]` -> title wrapper, `[object+8]` -> inner wrapper, `[inner+0x18]` = 0, `[inner+0x20]` -> host `ResourceObject`.
- [x] Virtual method named: `[f20]` -> resource vtable, `[vt+0x58]` -> `riptide_loader::hle::d3d12_xs::resource_gpu_address` (ResourceVTable slot 11).
- [x] Mapping named: `0x9e1dad0` base `0x700000000`, `0x9e1dac8` size `0x600000000`, `0x9e1dac0` offset `0x100000000`.
- [x] Null condition named: the host resource is a 256x256 TEXTURE2D, so `GetGPUVirtualAddress` (buffer-only) is 0; the wrapper's `+0x18` is also 0, and 0 is outside the mapping range.
- [x] Resource-type decision: the title's parsed descriptor is `dimension=3` TEXTURE2D 256x256 format 41; the zero VA is correct, so the exit cause is elsewhere.
- [x] First refused init call named: the first `Dispatch` at run-30 line 67383, from `+0x1236d2`, on the task path `+0x2215eca -> +0x23cf104 -> +0x23cf210 -> +0x4fd1ae5 -> +0x4fd1c3e -> +0x122216 -> +0x1236d2`.
- [x] Bind reason named: no slot-25 call (`SetPipelineState=0`), no `SetPipelineState1`/state object, and no bind on another list; the title has no PSO because `Device.CreateGraphicsPipelineStateX` (slot 57) is a loader stub (`E_NOTIMPL`, first hit `+0x247757e`, run 30 line 5521) and the compute shaders are not in the UI pack (`SHADER-PREPARE ... (Cs) is not in the pack`, `native_refused=2682`).
- [x] Main-return explanation: the title-main thread waits for the init/streaming task; the refused dispatch leaves 5 streaming requests outstanding and the Game Init exit follows.
- [ ] Exact title-main return branch (the first refused call and task path are named; the return branch is not logged).
- [x] Re-run with the field probe (28), the UI pack (29) and the dispatch stack probe (30).
- [x] Depth-53 UAV skip, slot 25, identity, pack/profile and phase guard kept.

## The getter object and field (run 28)

The field probe runs at the populate store, after the record's `+0`/`+8`
fields are set, and reads the record chain:

```text
SLOT-RECORD record=0x7ff8d1254250 object=0xd1e465fe0 inner=0xd1ee84420
  f18=0x0 f20=0x2077696fb30 vt=0x7ff76cfa1928 method=0x7ff76ce2a600
SLOT-RECORD map base=0x700000000 size=0x600000000 off=0x100000000 f18_in_range=false
SLOT-RECORD resource title=0xd1ee90000 gpu=0x0 dimension=3 width=256 height=256 format=41
```

`f20` is a host `ResourceObject` (the HLE console resource). The symbolizer
(`dbghelp!SymFromAddr` on `run.pdb`, run-28 module base) names the method at
`vt+0x58` as `riptide_loader::hle::d3d12_xs::resource_gpu_address`; the source
sets it as `ResourceVTable` slot 11 (`table[11] = resource_gpu_address`).

The method returns `ResourceObject.gpu_address`, which is `+0x60` of the
object. The probe reads the object's description at `+0x10`:

```text
title_address +0x58 = 0xd1ee90000
gpu_address   +0x60 = 0x0
desc +0x10: dimension=3 width=256 height=256 format=41
```

Run 29 sees the same structure on the same record with `title=0xd1ee60000`,
`gpu=0`, `dimension=3 256x256 format=41`.

## The mapping and the null condition

`0x4fd2980` chooses the value: `[object+0x18]` (here 0) when `[object+0x20]`
is null, otherwise the `[rdx+0x58]` virtual result. Here `[object+0x20]` is the
`ResourceObject`, so it calls `resource_gpu_address` and gets `gpu_address = 0`.

`0x4fd2940` then maps that value through:

```text
base 0x9e1dad0 = 0x700000000
size 0x9e1dac8 = 0x600000000
off  0x9e1dac0 = 0x100000000
```

The rule is `va - base + off` when `va` is in `[base, base + size)`, otherwise
`va` unchanged. Both inputs are `0`: `f18 = 0` is outside the range, and the
virtual result `gpu_address = 0` is outside. So the getter returns `0`.

The condition is a **texture resource**: `ResourceObject.desc.dimension == 3`.
D3D12's `GetGPUVirtualAddress` is defined for buffers only; for a texture it
returns 0. Our `finish_resource` stores `gpu(host_resource)` in
`ResourceObject.gpu_address`, so a texture stores 0. The title wrapper's own
`+0x18` (the title/console VA field) is also 0. The per-frame record therefore
receives a null pointer and the exit destructor memsets it.

### Is the 256x256 resource meant to be a buffer?

No. The title's own request, as parsed from its `CreateCommittedResource`
record, is `dimension=3` (TEXTURE2D), `width=256 height=256`, `format=41`,
`flags=0x300005`, `console_layout=0x100` (run 30 line 108128). The title's
allocation-info call is `game_scarlett_master.exe+0x344188` and the
`GetResourceAllocationInfo2` call is `+0xabfe0d`; the same committed-resource
device method at `+0x193e1ba` is the caller named by the earlier
`CreateCommittedResource3` failures. There is no dimension mismatch: the
resource is a texture, and a zero host GPU address is correct for a texture.

The getter's expected type is the remaining mismatch: the per-frame record's
destructor treats the getter result as a CPU pointer, but `resource_gpu_address`
returns the host GPU address, which is 0 for this texture. The title wrapper's
`+0x18` CPU/console VA field is also 0. That is a separate address-type gap, not
a "should have been a buffer" descriptor error; it is not patched here.

This is not a size mistaken for a pointer and not an uninitialised global: the
populate store ran, and the value it stored is the host texture's
`gpu_address`, which is 0 by API.

## Why the title is on the CRT/exit path at Game Init Frame 0 (run 29)

The title's own crash log records:

```text
Game Running Time: 0h:0m:0s
Game State: Game Init [T:176871353]
Frame: 0
Streaming Requests: 5
```

The crashing thread is the loader's `title-main` thread (the title entry
thread); the render/present thread is separate (tid 6972 in run 29). The stack
is `0x5ebea10 <- 0x5b82eb0 <- 0x5b82dd0 <- 0x2620a8b`: the CRT exit cleanup
after the title's `main` returned. The render thread was still presenting
(37 frames), so the teardown raced the game.

The init work was still refused at that point:

- `SetPipelineState=0` and 25 `Dispatch without a bound host pipeline
  (SetPipelineState missing) -> E_NOTIMPL` from `game_scarlett_master.exe+0x1236d2`.
- With the UI pack loaded (`RIPTIDE_NATIVE_PACK`), the "has no translation"
  lines drop to 0, but `native_refused=2682`, so many graphics PSOs are still
  not in the pack.
- The title's state is still `Game Init`, `Frame: 0`, with 5 streaming
  requests outstanding.

The first refused init call is the first `Dispatch` (run 30 line 67383). Its
stack is a command-list worker task, not the title-main thread:

```text
DISPATCH-REFUSED frame 0 +0x1236d2  list Dispatch wrapper
DISPATCH-REFUSED frame 1 +0x122216  job/list flush
DISPATCH-REFUSED frame 2 +0x4fd1c3e  job dispatcher
DISPATCH-REFUSED frame 3 +0x4fd1ae5  job wrapper
DISPATCH-REFUSED frame 4 +0x23cf247  command-list task
DISPATCH-REFUSED frame 5 +0x23cf104  task loop
DISPATCH-REFUSED frame 6 +0x2215eca  thread entry
DISPATCH-REFUSED frame 7 KERNEL32 thread start
DISPATCH-REFUSED frame 8 ntdll thread start
```

The title-main thread (tid 9984) separately waits for the init/streaming work.
The refused dispatch means the GPU work and its fence never complete, the five
streaming requests remain, and the Game Init exit follows that wait. This names
the first refused call and its task path; the exact title-main return branch is
still not logged.

## Why no host pipeline is bound at the first Dispatch (run 30)

The title never calls slot 25:

- Report `SetPipelineState=0`; the log has no `NATIVE-BIND pipeline` and no
  `D3D12-LIST pipeline` line.
- No `SetPipelineState1`/state-object call appears in the log. The console list
  vtable slot 25 is the bind (`list_vtable` table[25] = `list_pipeline`); the
  list calls before the first dispatch are slots 44/47/48/50/70/75/126, and the
  `0x31d50` phase guard has 0 hits.
- It is not a bind on a different list: the slot-25 counter is global 0 and the
  first dispatch's list has no `native` pipeline.

The bind is skipped because the title has no PSO to bind:

- `Device.CreateGraphicsPipelineStateX` (console slot 57) is a loader stub:
  `create_graphics_pipeline_state_x` returns `E_NOTIMPL` by design (the console
  description is not decoded yet; source around `d3d12_xs.rs:2257-2281`). Its
  first hit is `game_scarlett_master.exe+0x247757e` (run 30 line 5521).
- The compute shaders are not in the UI pack:
  `SHADER-PREPARE native console shader ... (Cs) is not in the pack` (run 30
  lines ~5480-5540), and `native_refused=2682`.
- With no registered host PSO, the title's `[rax+0xc8]` bind path is skipped
  (see #88): `SetPipelineState=0`, the phase guard stays 0, and the 25
  dispatches are recorded on a list with no host pipeline and refused.

So the first Dispatch is not a title that forgot to call slot 25: the title's
PSO creation was refused before it, by the slot-57 stub and the compute pack
misses, so the bind never happens.

The evidence supports the title taking its Game Init exit path because the
pipeline/dispatch/streaming work never completed: the compute dispatches are
refused, the streaming requests remain, and the game never reaches the first
frame. The exact return branch is not logged (there is no title fatal message
before the AV); the timeout/stall wording is the best-supported reading, not a
proven timer.

The exit cleanup then re-populates the per-frame record, calls
`resource_gpu_address` on the 256x256 texture, gets 0, and the destructor
memsets 0 at `0x76b4260`; VCRUNTIME aligns it to `0x40` (see #482).

## Wall state

- Run 29: 37 presents, no device removal, `draws=0`, `SetPipelineState=0`,
  `native_refused=2682`; the same `0x40` AV.
- The depth-53 UAV stays skipped as a named deviation; slot 25 and the
  `0x31d50` phase guard are untouched.
- #88 stays open: this is still a Game Init teardown, not the pipeline bind or
  a draw. The getter's 0 is named; the next work is to make the host texture's
  address available to the title (or to explain why the title treats a texture
  as a buffer), without patching the memset or fabricating a pointer.
