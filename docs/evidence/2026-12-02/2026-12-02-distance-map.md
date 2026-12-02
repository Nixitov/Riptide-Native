# Distance map from `+0x247af2d`

Static analysis of the user-supplied Scarlett executable (`sha256` prefix
`e95020b2`). Port baseline: `36eb99e`. No title or reference translator run
was made for this note. The earlier reference run presented frames
([creation-path evidence](2026-12-02-creation-av-determinism.md), runs 71 and
73); it does not establish the first call sites or their order.

## What the static path proves

1. Assume `0x247ad10` gets past its span assert. This is not a proposal to
   skip it. The success-side continuation calls `0x5c8fa70` at `0x247af38`
   with the same callback address as the earlier registration. It returns
   at `0x247af57` to `0x2479430`.
2. The initializer optionally constructs `XboxBvhBuilder` at `0x247944f`,
   calls `0x247af60` and `0x1f770d0` at `0x247945c` and `0x2479461`, and makes
   five `CreateCommandSignature` calls. `RCX` is the device from `0x8759d00`.
   All five must return a nonnegative HRESULT. The tail calls `0x5904dc0`,
   `0x5cabb50`, and `0x5cabbb0`, sets the success flag at `0x247967a`, and
   returns to `0x19f4f54` (call at `0x19f4f4f`). `0x5cabbb0` registers
   `0x247b500`; the callback sets a flag and is not a first-frame routine.
3. The success branch at `0x19f4f56` goes to `0x19f4f59`. The caller makes
   eleven calls to `0x1d65750`, sets up state at `0x19f5144` and `0x19f5198`,
   and makes six calls to `0xb5a5d0` from `0x19f51f7` through `0x19f526e`.
   The latter can build graphics PSOs immediately (`0xb5ac2b`), or enqueue
   a job with callback `0x2479f10` (`0xb5abff`–`0xb5ac21`). That callback
   calls the same builder at `0x2479f1c`. In the builder, `0x24799c2` tries
   the derived PSO path if the cache object exists.
   A non-null result skips the stream creation at `0x2479a87`.
4. The consumer thread starts **before** the assert: `0x2478465` calls
   `0x5caba60`, which loads `0x2481e90` at `0x5caba65` and passes it to
   `0x1ad0ef0` at `0x5caba97`. `0x1ad0f59` calls `0x1ad0fd0`;
   `0x1ad1033` stores the callback and `0x1ad1070` calls `CreateThread`
   with trampoline `0x2215ea0`. The trampoline invokes the stored callback
   at `0x2215ec8`. This establishes the submit/present **consumer**, not
   the first frame's command-list producer.
5. The consumer gets its `ID3D12CommandQueue` receiver in `R15` at
   `0x2481fd6` from a work packet. Producer `0x1f6330` writes the queue
   pointer at `0x1f64a4` into the ring based at `0x75df298`, the same ring
   passed to the thread by `0x5caba6c`. The consumer can batch lists and
   call `ExecuteCommandListsX` at `0x24821dd` or submit one list via
   `0x2482689`. For the present packet path, it passes that queue, a plane
   count, a plane array and a parameters pointer to `PresentX` at
   `0x24824c1`. This is not an imported DXGI `Present`. `0x2483f40` is a
   frame-boundary producer candidate: it calls `0x2484180`, whose path to
   `0x24844d0` enqueues frame-token work via `0x2484523`. Another producer at
   `0xcd7552` enqueues a one-entry packet on the same direct queue.
   It sets the present packet kind at `0xcd742f` and fills its plane data
   at `0xcd74c9`–`0xcd7505`; the consumer routes it through `0x2482261`
   to `PresentX`. Neither edge identifies the first packet that the
   consumer processes.
6. `0x248cf8c` is a direct `DrawIndexedInstanced` candidate: `R14` holds the
   list from the recording context (`0x248ce36` on the acquire path);
   `R10` holds its vtable, and the call passes the five draw arguments in
   addition to `this`. It is a fallback when the inline path at `0x248cfa2`
   cannot be used. There are also `ExecuteIndirect` candidates. The call
   at `0x248cdef` reads the signature written by `0x24795c6` (type `0x69`,
   single-pass dispatch in the reference translator, `list.rs:2143–2149`).
   The calls at `0x248cbba` and `0x248cd09` use the signature written by
   `0x2479605` (dispatch). These identify recording paths, **not** which
   path records the first draw or dispatch.

## Call and wall inventory

Offsets are in bytes; the console slot is the offset divided by 8.
**Yes** means a real port handler exists, not that this title path has been
tested. A named stub is **No**. Port references below are to
[`d3d12_xs.rs`](../../../crates/riptide-loader/src/hle/d3d12_xs.rs) unless
otherwise stated. Do not use the `pc` module (line 480) to decode title slots:
it indexes host objects. The reference translator's console names come from
`device.rs:554–607`, `queue.rs:1483–1509`, and `list.rs:2665–2750`.

| Startup call RVA(s) | Object | Offset / slot | Console method | Implemented in the port? |
|---|---|---|---|---|
| `0x247954e`, `0x247958a`, `0x24795c6`, `0x2479605`, `0x2479646` | Device | `0x148` / 41 | `CreateCommandSignature` | **Yes**, `create_command_signature`:2542 and registration at 5259 (`86a2eec`). This supersedes the earlier slot-41 note's missing status. |
| `0x2481b2b` | Device | `0x138` / 39 | `CreateQueryHeap` | **No**, named stub at 762. `0x247af60` requests the matching query kind four times (`0x247b0e8`, `0x247b0fc`, `0x247b110`, `0x247b124`). `0x19f48e0` reaches the heap call in `0x2481aa0` if allocation and query-pool setup succeed. It tests the HRESULT; `0x247af60` stores the resulting pointer without a check at those call sites. |
| `0x2481bce` | Device | `0xd8` / 27 | `CreateCommittedResource` | **No**, named stub at 760. Query readback buffer; the preceding query heap must succeed. This is not `CreateCommittedResource3` (slot 127). |
| `0x1c7453f` | Device | `0x70` / 14 | `CreateDescriptorHeap` | **Yes**, `create_descriptor_heap`:3713; conditional path from `0x247b249` through `0x1b4d9f0`. |
| `0x1c74559` | Descriptor heap | `0x48` / 9 | `GetCPUDescriptorHandleForHeapStart` | **Yes**, `heap_cpu_start`:3579. Object comes from the preceding slot 14 out parameter. |
| `0x1c7456b` | Device | `0x78` / 15 | `GetDescriptorHandleIncrementSize` | **Yes**, table at 5246. |
| `0x247a5c2` | Device | `0x1b8` / 55 | `CreateDerivedPipelineState` (reference translator `pipeline::create_derived`) | **No**, default at 5236. Conditional derived/cache path from `0x24799c2`. |
| `0x2479a87` | Device | `0x2b0` / 86 | `CreatePipelineState` (stream) | **No**, default at 5236. `RCX` is from `0x75df000`, a device alias set at `0x2478613`; the call passes a stream description, pipeline-state IID and out pointer. |
| `0xfa0b34` | Device | `0x80` / 16 | `CreateRootSignature` | **No**, named stub at 759. Conditional cache-miss path `0x19f4f8a` → `0x1d65750` → `0x2476e20` → `0xfa09f0`; blob pointer, size, IID and out pointer are passed to the device at `0x8759d00`. |
| `0x1e6c2bb` | Device | `0x250` / 74 | `RegisterPagePool` | **No**, default at 5236; checked HRESULT. Conditional `0x19f51a7` → `0x5c4ceb0` → `0x1e6c110` path. |
| `0x1e6c2ef` | Device | `0x40` / 8 | `CreateCommandQueue` | **Yes**, table at 5241; follows page-pool registration on that branch. |

The error-only branch of the HRESULT helper (`0x4e9b688` → `0x2474500`)
also calls device slots 50 (`0x24745cf`) and 132 (`0x24745e4`), both
unassigned in the port. Their names were not resolved. They are not in the
success-path inventory.

| Recording candidate RVA(s) | Object | Offset / slot | Console method | Implemented in the port? |
|---|---|---|---|---|
| `0x248c33b`, `0x248c72e` | List | `0xc8` / 25 | `SetPipelineState` | **No**, named stub at 3172. |
| `0x248c373`, `0x248c74a` | List | `0x108` / 33 | `SetComputeRootSignature` | **No**, named stub at 3178. |
| `0x248c465`, `0x248c825` | List | `0x118` / 35 | `SetComputeRootDescriptorTable` | **No**, named stub at 3180. |
| `0x248c528`, `0x248c8e5` | List | `0x158` / 43 | `SetComputeRootShaderResourceView` | **No**, default at 3210. |
| `0x248c5a6`, `0x248c960` | List | `0x168` / 45 | `SetComputeRootUnorderedAccessView` | **No**, default at 3210. |
| `0x248c600`, `0x248c9b7` | List | `0x138` / 39 | `SetComputeRoot32BitConstants` | **No**, named stub at 3184. |
| `0x248cbba`, `0x248cd09`, `0x248cdef` | List | `0x1e8` / 61 | `ExecuteIndirect` | **No**, default at 3210. Newer list layout; not PC slot 59. |
| `0x248cf8c` | List | `0x68` / 13 | `DrawIndexedInstanced` | **No**, `list_draw_indexed`:3103 counts the call and returns `E_NOTIMPL`. |

| Frame/consumer RVA(s) | Object | Offset / slot | Console method | Implemented in the port? |
|---|---|---|---|---|
| `0x24821dd`, `0x2482689` | Queue | `0x118` / 35 | `ExecuteCommandListsX` | **No**, `queue_missing_unknown`:1880. The batch call uses `R15`, `EDX=count`, `R8=lists`, `R9=token` and a stack flags argument. |
| `0x2481cd3` | Device | `0x0` / 0 | `QueryInterface` (`IDXGIDevice`) | **Yes**, table at 5237. The display-mode probe can take its failure path. |
| `0x247abd8`, `0x247abfc` | Device | `0x270` / 78, `0x278` / 79 | `SetFrameIntervalX`, `ScheduleFrameEventX` | **Yes**, host-clock pacing, 5076/5109. Not a swapchain. |
| `0x2482405`, `0x2482448`, `0x2484637` | Device | `0x280` / 80 | `WaitFrameEventX` | **Yes**, host-clock handler at 5141. `RCX` comes from `0x8759d00`, not the queue. |
| `0x2482710` | Device | `0x288` / 81 | `GetFrameStatisticsX` | **No real statistics**, the handler at 5201 returns an empty result. |
| `0x24824c1` | Queue | `0x100` / 32 | `PresentX` | **No**, default at 1895. Same slot at `0x248b68a` in the shutdown path (not counted). |
| `0x2482608` | Queue | `0x80` / 16 | `Signal(fence, value)` | **No — port slot mismatch (correctness bug)**. `RCX=R15` is the packet's queue; `RDX` is the packet's non-null fence and `R8` the value. The worker passes `EAX` to the HRESULT helper at `0x2482610`. Port slot 16 is `queue_timestamp_frequency`, which treats the fence pointer as an output pointer; the real `queue_signal` is installed at 14 (1901–1903). |
| `0x24841a6` | Queue | `0x90` / 18 | `GetTimestampFrequency` | **No**, default at 1895. `RCX` is the direct queue from `0x8759ff8` (out pointer at `0x2478774`, `CreateCommandQueue` at `0x247878a`). `RDX` points to a zeroed stack `u64`; the title checks both HRESULT and nonzero frequency. |
| `0x24843b0`, `0x2484434` | List | `0xf0` / 30 | `ResolveQueryData` | **No**, named stub at 3176; conditional list work from the frame helper `0x2483f40`. |

The two queue call shapes establish the newer layout, not merely a shared
offset. The reference translator maps newer `Wait` to 17 (`0x88`) and queue
`GetDesc` to 28 (`0xe0`); the port still uses 15 and 26. No typed `Wait`
or `GetDesc` site was resolved on this path. The port's queue slot 10
(`0x50`, ordinary `ExecuteCommandLists`) is only a named submission stub
(`queue_execute`:1767); no call to it on an identified queue was found in
the bounded walk. In particular, `0x86f9be` passes a byte buffer and length
and checks the returned length. Do not count that stream-interface call as
submission.

The optional `IDXGIDevice` probe also uses `GetAdapter` at `0x2481d08`,
`EnumOutputs` at `0x2481d40` (both slot 7 on their own interfaces), and an
output mode-list call at slot 21 (`0x2481d97`, `0x2481dd0`). See the
[slot 41 evidence](2026-12-02-slot41-command-signature.md) for the PC/console
ABI caveat. These are not swapchain calls.

### Imports

| Call RVA(s) | Import | Port evidence |
|---|---|---|
| `0x1e1cfe0`, `0x24785b7` (before the stop) | `D3D12ConfigureVirtualMemoryX`, `D3D12XboxCreateDevice` via `0x5f3fd60`, `0x5f3fd80` | Local HLE exports, 5377–5390. |
| `0x24786b9` (before the stop); `0x1e6c1a6`, `0x1e6c1cb`, `0x1e6c273` (conditional startup) | `XMemVirtualAlloc` via `0x5f3fcc0` | `xmem.rs:879`; presence of a handler does not resolve the trace allocation. |
| `0x1e6c22d`, `0x1e6c295`, `0x1e6c32d` (conditional startup) | `XMemAllocatePhysicalPages`, `XMemMapPhysicalPages`, `XMemFreePhysicalPages` via `0x5f3fcd0`, `0x5f3fce0`, `0x5f3fd10` | `xmem.rs:863–875`. |
| `0x247944f` | `XboxBvhBuilder` constructor (IAT `0x6793f78`) | Title DLL, not a port D3D12 slot. Passes the device from `0x75df048`; the walk stops at the import. |
| `0x1ad1070` (consumer setup before the stop) | `CreateThread` (IAT `0x67934a0`) | Host import. Retry at `0x1ad10ab` uses the same IAT entry through `R12`. |
| `0x247fc80`, `0x55ac80a` | `D3D12SerializeVersionedRootSignature` via `0x5f3fdb0` | Host alias, `boot.rs:113` and `bind.rs:135`. The second site is in the `0xfa09f0` root helper's `0x55ac630` branch. Serialization is not device root-signature creation. |

The PE has no direct `xgameruntime.dll` import and no `Present` import. The
port serves `QueryApiImpl` in `xgameruntime.rs:143`; no post-stop dynamic
resolution or provider call was tied to this rendering corridor.

## Counts and limits

Slots count distinct `(object type, console slot)` pairs. Resource and PSO
counts are static create **sites**, not objects created at runtime.

| Scope | `N slots / M resources / P PSO calls` | Roots and presentation |
|---|---|---|
| Proven successful initializer suffix | **1 slot / 0 resources / 0 PSO calls** | Slot 41 at five sites; no root signature or swapchain call in the identified suffix. This is the ordered prefix, not the distance to a frame. |
| Startup and recording candidate inventory (first two slot tables) | **19 slots / 1 resource / 2 PSO calls** | One device root-create site, two list root-signature bind sites (slot 33), and no present site. Slots 35, 39, 43, and 45 set root parameters. |
| Same inventory plus the frame/consumer table | **29 slots / 1 resource / 2 PSO calls** | One `PresentX` site; no DXGI swapchain creation identified. The three pacing slots are separate. |

The inventories are **not** a total or a lower bound to the first draw or
first present: paths are conditional, can repeat, and are not ordered across
threads. The exact distance to the first draw, first submission and first
present remains unknown. The two back buffers from device slot 127 in the
initializer precede the starting assert and are excluded.

### Open branches

- The packet ring joins work from `0xcd7552`, `0x2484523` and
  `0x50bb340`/`0x50bb3d3`. Indirect packet callbacks at `0x2482201` and
  `0x2482242`, and the producer job entry at `0x50bb3e6`, prevent a static
  ordering of the first packets. The first-frame producer and its thread
  or job registration were not identified. A clear/upload submit or
  a present without a draw can go through the consumer.
- The startup's indirect call at `0x1d65c51`, deferred graphics PSO work
  from `0xb5ac21`, and the caller's registration dispatch at `0x19f5564`
  (`R12`) and `0x19f57e6` (`R13`) are open. Direct edges do not show when
  registered jobs run.
- A draw can go through inline recording instead of the vtable fallback.
  The draw-indexed and indirect-dispatch sites above are candidates; no
  path proves which recording occurs first. No standalone `Dispatch` or
  ordinary `ExecuteCommandLists` site was selected as first from a slot
  offset alone.

## Reproduce locally

GNU `objdump` 2.47, Python 3 with `pefile` 2024.8.26. These commands print
instructions without instruction bytes. Run them outside the title tree:

```sh
export TMPDIR=/arboretum/riptide-distmap-scratch
mkdir -p "$TMPDIR"
export exe=/mnt/games/gta6/GTA6.Xbox.v1.0.2.1-DUMP/game_scarlett_master.exe
sha256sum "$exe"
objdump -p "$exe" | awk '/The Function Table/{exit} /DLL Name:|D3D12|XMem|CreateThread|Present/'
rva() {
  objdump -d -M intel --no-show-raw-insn --adjust-vma=-0x140000000 \
    --start-address="$1" --stop-address="$2" "$exe"
}
rva 0x2478440 0x2479682
rva 0x247ad10 0x247af58
rva 0x19f4df0 0x19f5297
rva 0x5cabbb0 0x5cabbe0
rva 0x5f3fcc0 0x5f3fdc0
rva 0x2481e90 0x2482695
rva 0x248c2a0 0x248cffd
```

The bounded walk used `.pdata` begin/end RVAs (12-byte x64 runtime-function
entries), not guessed prologues. Start at the continuation of each known
frame. Follow direct calls and inter-function tail jumps breadth first;
record indirect calls without following them. This scans both sides of
conditional control flow within each range, so discovery is not proof of
reachability. Range starts without a `.pdata` row remain open unless
independently identified (for example, a leaf import thunk). The main
pass used depth 3 and at most 200 functions (132 visited). The parent
continuation pass used depth 3 and at most 140 functions (54 visited).
The focused commands run separately to resolve selected corridors and
show their actual arguments. To repeat both passes and the focused range
reads:

```sh
python3 - "$exe" <<'PY'
from bisect import bisect_right
from collections import deque
from functools import lru_cache
import re, struct, subprocess, sys
import pefile

exe = sys.argv[1]
p = pefile.PE(exe, fast_load=True)
sections = {s.Name.rstrip(b'\0'): s for s in p.sections}
size = p.OPTIONAL_HEADER.DATA_DIRECTORY[3].Size
rows = [r[:2] for r in struct.iter_unpack("<III", sections[b'.pdata'].get_data()[:size])]
starts = [a for a, _ in rows]
text = sections[b'.text']
def bounds(r):
    i = bisect_right(starts, r) - 1
    return rows[i] if i >= 0 and r < rows[i][1] else None

@lru_cache(maxsize=None)
def dis(a, b):
    return subprocess.check_output(["objdump", "-d", "-M", "intel",
        "--no-show-raw-insn", "--adjust-vma=-0x140000000",
        f"--start-address={a:#x}", f"--stop-address={b:#x}", exe], text=True)

def walk(seeds, limit):
    todo, seen = deque((r, 0) for r in seeds), set()
    while todo and len(seen) < limit:
        r, depth = todo.popleft()
        span = bounds(r)
        if span is None or span in seen:
            continue
        seen.add(span)
        a, b = span
        print(f"function {a:#x}..{b:#x}, depth {depth}")
        for line in dis(r, b).splitlines():
            m = re.match(r"\s*[0-9a-f]+:\s+(?:call|jmp)\s+(\S+)", line)
            if m is None:
                continue
            target = m[1]
            if not target.startswith("0x"):
                print(line)
                continue
            t = int(target, 16)
            if (depth < 3 and not a <= t < b
                and text.VirtualAddress <= t < text.VirtualAddress + text.Misc_VirtualSize):
                todo.append((t, depth + 1))
    print("visited", len(seen))

walk([0x247af2e, 0x2479430, 0x19f4f59, 0x580437e], 200)
walk([0x43a4911], 140)
for x in """247942b 5c8fa70 247af60 1f770d0 5904dc0 5cabb50 1b0bc20
    5caba60 1ad0ef0 1ad0fd0 2215ea0 1f6330 cd7552 50bb340 2484523
    2483f40 24841a6 2482608 2482689 2482710 24843b0 2484637 2481ca0 247abd8
    19f48e0 2481b2b 2479760 2479f10 247a5c2 b5abff 1d65750 2476e20
    fa0b34 247fc80 55ac80a 1e6c2bb 1c7453f 4e9b688 2474500
    248c2a0 248c6b0 248cbba 248cd09 248cdef 248cf8c 86f9be 248b68a 1e1cfe0""".split():
    print(dis(*bounds(int(x, 16))))
PY
```

## Which prep track matters next

1. **Trace unblock (#13), then queue ABI and real submission.** Do not
   change the assert on this evidence. Align the title's queue slots
   before feeding any real lists to the queue; slot 16 can call the wrong
   host operation today. On the initializer thread, query heap creation
   and its readback resource are the nearest identified missing graphics
   methods, before the five implemented signature calls.
2. **#30 pack, plus root and PSO creation.** The startup can demand PSOs
   before frame recording, and device root creation is a stub even though
   the serializer import resolves. The pack is useful preparation, not a
   replacement for those device paths or shader translation.
3. **#29 bind.** There are real descriptor-table bind sites in the compute
   recording paths. The range cache is useful once those list thunks
   forward state. No first-bind order or descriptor range is proven here.
4. **#31 swapchain.** The title-facing `PresentX` slot is known. Keep the
   host DXGI layer independent and pair it later with the queue and frame
   token path. This is a wall to a presented frame, not proof of a
   prerequisite to a first recorded draw.
