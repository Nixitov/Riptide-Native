# N3 entry: the first real device and queue

- Status: historical — original 2026-12-02 N3 entry design and run-by-run record through
  run 19 (first resource identified as the translator's 174 MB constants/skinning span,
  write-heavy backing in ADR 0016). For the current N3 frontier, see
  [`docs/STATUS.md`](../STATUS.md) (native shader front end ported at line 163; queue
  submit and present real at run 113 at line 169; present image copied into swapchain at
  run 157 in [`docs/evidence/2026-12-03/2026-12-03-native-present-image-copy.md`](../evidence/2026-12-03/2026-12-03-native-present-image-copy.md)).
- Trigger: live run 12 (`docs/evidence/2026-12-02/2026-12-02-loader-live-12.md`)
- Predecessor: ADR 0012 boot device; decisions ADR 0013, ADR 0014, ADR 0015, ADR 0016

## What the title has asked for, in order

The instrument only let through what the title actually calls. That list is the
specification, and it is short:

```text
run 1   D3D12ConfigureVirtualMemoryX      implemented (graphics range)
run 11  D3D12XboxCreateDevice             implemented (boot instrument)
run 12  Device.GetCustomHeapProperties    slot 26, [rax+0xd0], caller +0x2478713
run 12  Device.CreateCommandQueue         slot 8,  [rax+0x40], caller +0x247878d
```

`D3D12XboxCreateDevice` succeeded in run 12; the first device calls returned
`E_NOTIMPL` and the assert stayed at `+0x19f4f58`. This is the N0/N3 boundary: the
title wants a device it can query for heap properties and give a command queue before
it creates resources.

## N3 requirements

In this order:

1. **Real host device behind a switch.** `D3D12XboxCreateDevice` creates a host
   `ID3D12Device` with `D3D12CreateDevice` (feature level 12_0, the adapter the host
   picks, debug layer off) and returns a console-shaped object whose first 27 slots
   forward to it. The console slot table is kept, not replaced by host vtable
   pointers: the title calls console slots, and unimplemented slots still fail by
   name. The boot instrument stays the default (`RIPTIDE_D3D12_REAL` unset); the real
   path is selected with `RIPTIDE_D3D12_REAL=1` (or `tools/run-bounded.ps1
   -RealDevice`).
2. **`GetCustomHeapProperties` (slot 26)** answers honestly with host defaults: a
   custom heap type, CPU-visible (`WRITE_BACK`), no L0 residency (`pool = 0`) and the
   requested node mask. The arguments and the returned fields are logged. This is a
   query, not a fabricated allocation. Heap alignment is chosen when a heap is
   created (64 KiB, the `riptide-mem` page), not by this call.
3. **`CreateCommandQueue` (slot 8)** creates one real host `ID3D12CommandQueue` from
   the console 16-byte description and returns a console-headed queue object. It has
   real `IUnknown`, a real host queue for `GetTimestampFrequency`, and the console
   description at slot 26. `ParentDevice` returns the console device wrapper.
   `ExecuteCommandLists` keeps failing by name while command lists are instrumented;
   `Queue.Signal` is real only for our fence objects, and `Queue.Wait` stays named
   until there is a host list to submit.
4. **The next resource method the title calls** is the next requirement. The next run's
   first `MISSING-D3D12` line names it.

## Run 13 result: the next two requirements

Run 13 (`docs/evidence/2026-12-02/2026-12-02-loader-live-13.md`) met the first slice:
a real host device was created, the heap query was answered for kinds 1, 2 and 3, and
the direct queue (`kind=0`) was created from the console descriptor. The title then
asserted at `+0x2478826` because `call [rax+0x180]` returns `E_NOTIMPL`; that is slot
48, `CreateCommandQueueX`, with the console compute-queue description
`{kind=2, flags=0, engine=1, queue=0}`. In the same interval it also called
`call [rax+0x120]` (slot 36, `CreateFence`) from `+0x1d0b300`.

The next requirements, both real device objects and neither a resource:

1. **`CreateFence` (slot 36)** must create a real host `ID3D12Fence` from the console
   initial value and flags and return a console-headed fence object with real
   `IUnknown`, `GetCompletedValue`, `SetEventOnCompletion`, `Signal` (for CPU-side
   signalling) and the host fence behind it. `Queue.Signal`/`Queue.Wait` may then
   forward fence objects that are ours; until then they keep failing by name.
2. **`CreateCommandQueueX` (slot 48)** must map the console descriptor
   (`kind/flags/engine_or_pipe/queue`) to a real host command queue, the same object
   shape as slot 8. The observed description is a COMPUTE queue with engine 1, queue 0.

No descriptor heap, allocator, resource or swapchain is created until the title names
one. The next run's first `MISSING-D3D12` line decides whether these two suffice.

## Implemented: `CreateFence` and `CreateCommandQueueX`

Both are real host objects behind the same console table and the same
`RIPTIDE_D3D12_REAL=1` switch; the instrument still fails by name.

- **Fence (slot 36).** A host `ID3D12Fence` is created from the console initial value
  and flags. The wrapper keeps the console header, the value at `+0x10` (the title
  reads it directly), the flags, the initial value and the host pointer.
  `GetCompletedValue` (slot 8), `SetEventOnCompletion` (slot 9) and `Signal` (slot 10)
  forward to the host; `GetCreationFlags` (11) and `GPUAddress` (12) return the kept
  description and the address of the mirrored value. `Release` takes the wrapper out
  of the fence registry and releases the host fence.
- **Console queue (slot 48).** The console description
  `{kind, flags, engine_or_pipe, queue}` maps its list kind to the host
  `D3D12_COMMAND_QUEUE_DESC`; priority is 0 and node mask 1. The host has no
  engine/pipe or queue-index concept, so those are logged, not invented. The object is
  the same shape as slot 8: console header, list kind at `+0x10`, the description at
  slot 26, real host queue for `GetTimestampFrequency`, `ParentDevice`, `IUnknown`.
- **Mapping log.** Each distinct console mapping is logged once:
  `D3D12-QUEUE map source=CreateCommandQueueX console kind=2 (COMPUTE) engine=1 queue=0
  -> host type=2 (COMPUTE) priority=0 flags=0 node_mask=1`. A copy queue later shows as
  `kind=3 (COPY)` in the same line, so a wrong mapping is visible before it becomes a
  hang.
- **Queue signal.** A queue may signal a fence that is in the fence registry; the host
  queue takes the host fence and the mirrored value is updated. Any other pointer keeps
  `Queue.Signal` named. `Queue.Wait` stays named until a host command list exists.

## Run 14 result: the next requirement is `CreateCommandAllocator`

Run 14 (`docs/evidence/2026-12-02/2026-12-02-loader-live-14.md`) accepted the fence and
console-queue slice: five shared host fences (`initial=0, flags=0x1`) and four real host
compute queues (console engines 1, 2, 3 and engine 0/queue 1, all COMPUTE). The title
then called

```text
call [rax+0x48]   ; return +0x2478b30 -> CreateCommandAllocator (slot 9)
                  ; edx = 0 (DIRECT), IID in r8, out in r9
MISSING-D3D12 Device.CreateCommandAllocator ... -> E_NOTIMPL
```

and asserted at `+0x2478b34`. **The first object on the resource path is the command
allocator.** It is not itself a GPU-memory resource: an allocator backs command lists.
The first object that holds actual GPU memory will be a committed/placed resource or a
swapchain, and the N3 plan names that when the title asks for it.

Next requirement, in this order:

1. **`CreateCommandAllocator` (slot 9)** from the console list type (`DIRECT` here):
   a real host `ID3D12CommandAllocator` behind a console-headed object with real
   `IUnknown`, `Reset` and the list type kept alongside.
2. The next command/resource method the title names after it (likely
   `CreateCommandList`, slot 12). Do not create a resource, heap or swapchain before it
   is named.

No run 15 is requested until the allocator slice exists.

## Implemented: `CreateCommandAllocator`

Slot 9 creates a real host `ID3D12CommandAllocator` from the console list kind. The
wrapper keeps the console header, the console kind at `+0x10`, the host type next to it,
and the host pointer. `Reset` (slot 8) forwards to the host; the console's extra
allocation-callback method (slot 9) fails by name. The mapping is logged once:

```text
D3D12-ALLOCATOR map console kind=0 (DIRECT) -> host type=0 (DIRECT)
```

**Queue-kind pairing.** Host allocators are bound to a list type at creation, so the
mapping is per kind, not just a pass-through. When command lists land,
`CreateCommandListX`/`Reset` must compare the list kind with the allocator's kind
(console and host) before calling the host, and fail loudly with both kinds if they
differ. A COMPUTE list reset against a DIRECT allocator is a pairing error, not a host
`E_INVALIDARG` to be mistaken for a title bug.

## Run 15 result: the next requirement is `CreateCommandListX`

Run 15 (`docs/evidence/2026-12-02/2026-12-02-loader-live-15.md`) accepted the real
DIRECT allocator and immediately asked for its list:

```text
call [rax+0x248]   ; return +0x2478b77 -> CreateCommandListX (slot 73)
                  ; desc={kind=0 DIRECT, flags=2, nodes=1, barrier_batch=0}
                  ; allocator = the DIRECT allocator just created, pipeline = null
MISSING-D3D12 Device.CreateCommandListX ... -> E_NOTIMPL
```

The allocator kind and list kind agree (both DIRECT), so the pairing check the next
slice adds will pass here. The next requirement is **`CreateCommandListX` (slot 73)**:
create the real host graphics command list from the console description, the allocator
and the null pipeline, keep the console description, and add `Reset`/`Close` with the
kind-pairing check. The first object that holds actual GPU memory is still later (a
resource or swapchain), and the N3 resource policy is written before wrapping it.

No run 16 is requested until the command-list slice exists.

## Implemented: `CreateCommandListX`, Close/Reset and the stream counters

Device slot 73 creates a real host `ID3D12GraphicsCommandList` over the console
description `{kind, flags, nodes, barrier_batch}` and the DIRECT allocator. The wrapper
keeps the console prefix: `kind` at `+0x10`, put/limits at `+0x18..+0x40` all zero (so
every inline record reaches the table), the console layout through `+0x560`, and our
fields from `+0x960` (description, host list, allocator, call count).

- **Kind mapping.** The console list kind maps to the host `D3D12_COMMAND_LIST_TYPE`;
  host node mask 0. `nodes` is the console multi-node count (1 here); `barrier_batch=0`
  means no explicit batching.
- **Flags are decoded, not passed.** The host `CreateCommandList` has no flags argument.
  The recovered console enum is `NONE=0`, `ENABLE_IB_CHAINING=1`; the observed `flags=2`
  is neither, so it is logged as an unrecovered console-only recording hint. If a later
  measurement shows it changes barrier promotion or batching, the barrier policy must
  account for it; it cannot be slipped into a host call.
- **Pairing check.** `Reset` compares the list kind with the allocator's console kind
  before the host call and fails `E_INVALIDARG` with both kinds and the caller RVA on a
  mismatch. `CreateCommandListX` does the same check, so a COMPUTE list cannot be built
  over a DIRECT allocator.
- **Close/Reset.** `Close` (slot 9) forwards to host slot 9. `Reset` forwards to host
  slot 10 from both the older slot 10 and the measured console slot 139. A non-null
  initial pipeline is a named failure until PSOs are real.
- **Stream counters.** Calls per list, lists created, draws, dispatches and copies are
  counted; the first list's first twenty calls are logged with callers. `frames` stays
  0 until `PresentX` is implemented, so `lists_per_frame` is reported as unavailable
  rather than divided by zero. The known recording slots are named failures for this
  slice (draw, dispatch, copy, pipeline, barrier, heaps, root signatures).

## Run 16 attempt 1: blocked by the game lock

The first run-16 attempt rebuilt the runner
(`sha256=719D2454179BB98C85F99B567FFECACF9F4B721E010F8E8801C2A0B72BB30062`) and stopped
at `LOCK HELD` before `Start-Process`. The lock is active (PID 22804,
`lift-capture`), so it was not removed. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-run16-blocked.md`. The lock cleared and run
16 then ran; see below.

## Run 16: 581 lists, frame pacing is the next requirement

Run 16 (`docs/evidence/2026-12-02/2026-12-02-loader-live-16.md`) accepted the command
list: 581 lists were created and closed, DIRECT and COMPUTE, with the allocator kind
matching every time. The first list's calls were:

```text
1  slot 132 SyncBottomOfPipeX  caller +0x2478ba4
2  slot 131 SyncTopOfPipeX     caller +0x2478bc5
3  slot 9   Close              caller +0x2478bd0
```

No `Reset` was called; the title creates a list per use and closes it. The stream
counters after the loop: **lists=581, calls=591, draws=0, dispatches=0, copies=0**. No
recording call has arrived yet. The first list is DIRECT with `flags=0x2`; the later ones
are COMPUTE with `flags=0x6`.

The assert is frame pacing, not a recording call:

```text
call [rax+0x270]  ; slot 78, SetFrameIntervalX (returned E_NOTIMPL, handled)
call [rax+0x278]  ; slot 79, ScheduleFrameEventX (fails, assert +0x2478dee)
```

`Device.QueryInterface` at `+0x2481cd5` asked for the console IID
`37c55d5a-b6af-efb0-6476-b2652a2dfdef`; it returned `E_NOINTERFACE` and the title
proceeded, so it is optional for now.

Next requirements at that point were frame pacing (slots 78-81).

## Implemented: frame pacing (slots 78-81)

`SetFrameIntervalX` (78), `ScheduleFrameEventX` (79), `WaitFrameEventX` (80) and
`GetFrameStatisticsX` (81) are a host clock (ADR 0014), not GPU objects:

- The interval is the console `length_us` (`0` = 16,667 us); the clock ticks absolutely
  from the set time, so lateness does not accumulate.
- Scheduling records each kind's offset. The observed offsets are zero; a non-zero
  offset is a host delay on the next tick, not a GPU fence. Console-only kinds get their
  own tick slot and are named.
- An origin wait (kind 0) increments the frame counter and writes the frame token;
  tokens count frames, not ticks. Every kind has its own last-tick, so two waits for the
  same kind do not end on the same tick.
- `GetFrameStatisticsX` returns count 0: the host keeps no console statistics.
- Per-frame deltas (`lists_frame`, `draws_frame`, ...) and the cumulative
  `lists_per_frame` are logged at the first five frames and every 60th. No swapchain is
  presented yet, so this is a timer, not a present interval.

## Run 17 result: descriptor increment size is the next query

Run 17 (`docs/evidence/2026-12-02/2026-12-02-loader-live-17.md`) accepted the pacing
calls: a 33,333 us interval, origin (kind 0) and flip (kind 2) scheduled at offset 0.
It did **not** call `WaitFrameEventX`: the next call is
`GetDescriptorHandleIncrementSize` (device slot 15, heap type 0), which the boot table
does not name. Its `E_NOTIMPL` was used as a size, and the title asserted in the
graphics path at `+0x19f4f58`.

The next requirement is **`GetDescriptorHandleIncrementSize` (slot 15)**: forward the
heap type to the host device (host slot 15), return the real increment size, and log the
heap type and size. A zero or `E_NOTIMPL` answer is not a size. After it, the descriptor
heap creation (slot 14) and then the first recording call are next.

### Probed interfaces

| IID | caller | result | interpretation |
|---|---|---|---|
| `37c55d5a-b6af-efb0-6476-b2652a2dfdef` | `+0x2481cd5` | `E_NOINTERFACE`; the title proceeded | optional console probe once; not required |

An interface the title probes once and moves on from is not a requirement. A later
probe with a different IID is a new fact and gets its own row.

No run 18 is requested until the increment-size query exists.

## Implemented: increment size and descriptor heaps

- `GetDescriptorHandleIncrementSize` (slot 15) forwards the heap type to the host device
  and returns the host's own size; the console kind and host size are logged once. Run
  18 saw `kind=0 (CBV_SRV_UAV) -> host size=32`.
- `CreateDescriptorHeap` (slot 14) creates a real host `ID3D12DescriptorHeap` with the
  console description kept (kind, count, flags, nodes) and the shader-visible bit
  preserved. The wrapper keeps the CPU start at `+0x20`; the methods return the host CPU
  and GPU handles (not assumed equal). No descriptor copy or restride: the title writes
  through the host CPU handle, and our copy count is zero. Descriptor heaps, CPU/GPU
  handle calls and the heap count are logged.

## Run 18 result: the first GPU-memory resource

Run 18 (`docs/evidence/2026-12-02/2026-12-02-loader-live-18.md`) accepted the increment
size (host 32) and then called `CreatePlacedResourceX` (device slot 133) at a title VA,
state `0xffffffff` (UNDEFINED), before any descriptor heap:

```text
call [r10+0x428]   ; return +0x1e86853 -> slot 133, CreatePlacedResourceX
MISSING-D3D12 Device.CreatePlacedResourceX ... -> E_NOTIMPL
```

This is the first GPU-memory resource. Per the standing rule, it was not wrapped. The
N3 resource policy is written first:

- `docs/plans/N3-resource-policy.md`
- ADR 0015

The next requirement is **`CreatePlacedResourceX` (slot 133)** under that policy: decode
the console 56-byte description, map the title VA through `riptide-mem`, and create a
real placed host resource over the title's pages. If placement is unavailable, return the
named `RESOURCE-PLACEMENT` failure and count it; no silent committed copy. A debug
stand-in is opt-in (`RIPTIDE_DEBUG_RESOURCE_COPY=1`), labelled and counted, never used
for evidence.

No run 19 is requested until the first-resource slice exists.

## Run 19 result: the first resource is write-heavy

Run 19 (`docs/evidence/2026-12-02/2026-12-02-loader-live-19.md`) reached slot 133 with
a 174 MiB **buffer** at title VA `0x162f0000`:

```text
dimension=1 width=182452224 format=0 flags=0x20004 console_layout=1
initial_layout=0xffffffff UNDEFINED
class=WriteHeavy (ALLOW_UNORDERED_ACCESS)
RESOURCE-PLACEMENT ... -> E_NOTIMPL
```

The policy refused it: no host resource, no copy; the title asserted at `+0x19f4f58`.
The buffer is the translator's 174 MB constants/skinning span: the size is exactly
`0xAE00000`, and the call is inside the routine `port.rs:4-5` identifies at `+0x1e86440`.
The `copied from 0x...+0xae00000` traffic line is an **upload source**
(`copystat.rs:186-188`, `:1423-1435`), not a readback: the title writes 17 MB a frame in
~600 pieces (`port.rs:20-21`). CPU reads of GPU-written bytes are unproven; the
translator's copy-back is defensive (`riptide-journal.md:222-240`).

ADR 0016 chooses a real GPU-local resource with a watched, counted sync. The write path
still crosses PCIe (the title writes its VA, not a `Map` pointer, so `GPU_UPLOAD` does not
remove the copy); the read path copies back only pages the title actually reads. In-place
placement stays rejected by measurement (`riptide-journal.md:355-372`: fps 18.9 -> 7.6).

No run 20 is requested until ADR 0016 is approved and its slice 1 exists: GPU-local
creation plus access telemetry. Upload and readback land with `ExecuteCommandLists`.

## Design inputs

- **Host device:** D3D12 on the existing adapter; no Xbox-specific allocator yet. The
  page mapper is `riptide-mem`; resource placement policy is ADR 0004 (no copy
  fallback). Low-memory profile from N1 is an input (ADR 0007).
- **Queue mapping:** the console descriptor is the same 16 bytes as
  `D3D12_COMMAND_QUEUE_DESC` (`kind/priority/flags/node_mask`); it is passed to the
  host unchanged and logged. One direct queue for the first run; a host failure is
  returned, not papered over.
- **Heap properties:** the console custom-heap query is answered with values the host
  can honour; no memory is reserved. The first real heap creation maps the console
  pool/type to host `D3D12_HEAP_PROPERTIES`.
- **Instrument boundary:** the ADR 0012 table stays for every method not yet real. It
  must not grow into a second renderer; N3 replaces methods one named surface at a
  time.
- **No fabrication:** no resource, descriptor, fence, completion or command list is
  returned as if it existed. Named failures remain until the real implementation
  lands.

## Acceptance for the first N3 slice

- With `RIPTIDE_D3D12_REAL=1`, `D3D12XboxCreateDevice` returns a console-shaped
  device backed by a real host device with one node.
- `GetCustomHeapProperties` logs its inputs and returns custom/CPU-visible/no-L0
  properties; `CreateCommandQueue` returns a queue backed by a real host queue.
- `CreateFence` returns a fence backed by a real host fence; `CreateCommandQueueX`
  returns a real host compute queue from the console descriptor.
- The next `MISSING-D3D12` line names the first real resource method; no frame,
  pipeline or resource content is claimed.
- Without the switch, the instrument path is unchanged and still names the same
  methods.
- Tests cover both prefixes, the heap answer, the queue/fence descriptions and the
  instrument failure path; clippy clean.

## Non-goals

Swapchain, command lists/bundles, allocators, root signatures, pipelines, shaders,
descriptor heaps, BCPack decompression, queue waits and the N4 replay path. Those are
later slices; the entry only makes the device, queues, fence, allocator, command list and
pacing real enough for the title to ask the next question.

## Evidence

- `docs/evidence/2026-12-02/2026-12-02-loader-live-12.md` (call sites and order).
- ADR 0012 (boot instrument and replacement rule).
- `victory-gpu/src/device.rs:125-180, 500-554` (creation and table).
- `victory-gpu/src/queue.rs:27-45, 491-580, 1250-1300` (queue description and table).
- `victory-gpu/src/resource.rs:3859-3889` (custom heap query).
