```text
command: target\release\examples\run.exe --exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe --cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-wall-142\cache --runner-hash A71CB6FDC6EE073448EB0202675E6459C599B8D6E939624AAF8119DCE1FCD7C4
date: 2026-12-03
host: Windows, NVIDIA RTX 5070, real D3D12 device (RIPTIDE_D3D12_REAL=1)
result: exit 3221225477 (0xC0000005); presents=74 draws=223 pso=60145; terminal is the #88 memset(NULL,0,0x3ffc0).
```
# Present-target instruments: the UI draws do bind the present planes, and both targets read zero

**Runs 62-63, 2026-12-03.** Pack `%TEMP%\opencode\riptide-native-mesh2-release.hsh`
(363,133,831 bytes). Logs under `%TEMP%\opencode\riptide-wall-62`, `-63`; no
title data in the repository.

## What was added

- `RIPTIDE_RTV_RESOURCES=1`: at every draw, log the list's last target title
  handles, the resolved host resources, the RTV view formats, and the bound
  PSO's RTV/DSV formats (`RTV_RESOURCES ...`).
- `RIPTIDE_READBACK_OFFSCREEN=1`: the present path keeps a third readback; it
  copies the last target whose PSO names a depth format (the offscreen world
  pass) and logs its `nonzero`/hash after the present fence.
- `describe_caller` on the `D3D12-RESOURCE request`/`class`, the page-pool
  title-pool/committed/on-demand lines, the present plane, the clear and both
  draw handlers.
- The slot-70 probe now names `c` as the target resource at `resource + 0x200`.

## Run 63: the draw targets

The per-draw probe resolves the targets (unique sets over 229 draws):

```text
153 x res=0x1bc6a804090 view=28 rtv=28 dsv=20   (offscreen world pass)
 38 x res=0x1ba31e3d9e0 view=28 rtv=28 dsv=0    (present plane A)
 38 x res=0x1ba31e3d0a0 view=28 rtv=28 dsv=0    (present plane B)
```

So the UI draws **do** bind the two present planes; only the depth pass binds
the offscreen. The R1 log-inference that all draws bind the offscreen is
superseded by this direct probe.

The `rtv=87` PSOs created around the offscreen (`D3D12-PSO graphics object ...
rtv=87 dsv=0`) are **not drawn** in these frames: every `RTV_RESOURCES` line
reports `view=28 rtv=28`. The 87 is a different pipeline created from the same
stream; the drawn format matches the resource (28).

## The outputs are zero on both targets

The present readback and the offscreen readback are both the zero clear:

```text
D3D12-PRESENT image ... nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325
D3D12-PRESENT offscreen resource=0x1bc6a804090 nonzero=0 bytes=33177600 hash=0x7f2c361deb0f2325
```

The offscreen is the `dsv=20` target; the present planes are the `dsv=0` UI
targets. Neither draw writes a non-zero pixel. This separates the two cases the
R1 map could not: the targets are right and the **shaders/descriptors produce
zero**, not a missing copy or a fence fault.

## Call sites

- offscreen resource `va=0xd5d6a0000`: `D3D12-RESOURCE request ... from=game_scarlett_master.exe+0x193e2db`;
  the `D3D12-PAGE-POOL title-pool` line carries the same RVA. (The
  `D3D12-RESOURCE backing` line logs `from=0x0`: it is emitted from the loader's
  `finish_resource`, not the title's frame; the request line is the creator.)
- present plane `PresentX`: `from=game_scarlett_master.exe+0x24824c7`.
- clear: `from=game_scarlett_master.exe+0x50a62de`.
- UI draw: `from=game_scarlett_master.exe+0xbff06`.
- slot 70: `c = target resource + 0x200` (`0x1bc6a804290` = offscreen
  `0x1bc6a804090` + 0x200; `0x1ba31e3dbe0` = plane `0x1ba31e3d9e0` + 0x200).
  It is the per-resource context pointer, not a field of `b`.

## Run 63 counters

```text
presents=76
draws=229
Game State: Game Init
result: exit 3221225477 (0xC0000005)
```

The `0x40` AV at Game Init still caps the run (the compute-PSO `_com_error`
abort in #515 is separate and still open).

## Next

1. Why the UI and offscreen shaders write zero: the bound root SRV/descriptor
   tables and `b0` for the `dsv=0` UI draw and the `dsv=20` world draw, or the
   shader's own output.
2. Keep #500 draft; O4 #515 continues on the 390 compute PSO refusals.

## Rules kept

- No runtime translation; the AOT pack is the only shader source.
- Slot 57 stays a documented `E_NOTIMPL`.
- The 3 residual Cs, depth-53 UAV skip, slot 25, identity, pack/profile and
  phase guard are unchanged. #490 stays draft.
## Follow-up: the first mismatch is the heap start (runs 64-66)

`RIPTIDE_DRAW_BIND_DUMP=1` logs the first `dsv=0` (UI) and first `dsv!=0`
(world) draw: the translated stage declarations, the recorded title roots, the
`b0` dwords and the descriptor words behind each table.

Run 64, before the fix:

```text
DRAW-BIND UI shader=VS ... user_data=[UserData { index: 8, slot: 0, root: Table, dword: 0 }] dwords=12
DRAW-BIND UI b0=[]
DRAW-BIND UI table slot=0 offset=0x5658ffb82dea0 heap_start=0x1fa06330000 ... words=None
NATIVE-BIND graphics table a title table at root 0 has byte offset 0x5658ffb82ef00, which does not fit 32 bits -> E_NOTIMPL
```

The binding heap start was `DescriptorHeapObject::host_start`, the host **CPU**
start (`GetCPUDescriptorHandleForHeapStart`). The title's table handles are the
host **GPU** handles: the heap's `GetGPUDescriptorHandleForHeapStart` reports
`0x5678a01000000` for the same CBV/SRV/UAV heap. The CPU start produced a
bogus offset, `dwords()` failed and `b0` stayed empty.

**Fix (test first).** `readable_wrappers_are_still_recognized` now builds a fake
host heap whose GPU handle is `0x5678a01000000` and asserts
`descriptor_heap_parts` returns it. Red:

```text
left:  Some((host, 0x1122))
right: Some((host, 0x5678a01000000))
```

`host_heap_gpu_start` calls `GetGPUDescriptorHandleForHeapStart`, and
`descriptor_heap_parts` returns that GPU start; the test and the loader suite
pass (244).

Run 66, after the fix:

```text
NATIVE-BIND heap host_gpu_start=0x5678a01000000
DRAW-BIND UI b0=[..., 00b5dea0, ...]
DRAW-BIND UI table slot=0 offset=0xb5dea0 heap_start=0x5678a01000000 host_cpu=0x19b86ad0000 stride=32
  words=Some(["00000000", "00000000", "00000000", "00000000", "00000000", "00000000", "00000000", "00000000"])
```

The offset now fits and `b0` carries it, but the descriptor at slot
`0xb5dea0/32 = 372661` is **all zero**. The placed shadow is 327,680 slots
(`DESC-INDEX-MAX index=327679`); the title's table sits past it, in the host
heap's 1,000,000-slot tail. The title populates that tail by a descriptor copy,
not by a direct view create (`view_handle` refuses past the shadow), and
`CopyDescriptorsSimple`/`CopyDescriptors` (device slot 24) is still
`Device.Unknown`/`E_NOTIMPL`.

**Next fix (test first):** implement the descriptor copy for the device, with a
regression test that a copy into the host heap's tail lands the source
descriptor there, then re-run the UI draw and check `b0`/descriptor words and
the present content.
## Slot 24 `CopyDescriptorsSimple` (run 69)

Implemented the device slot-24 handler with the copy mapping that allows the
host tail (`descriptor_copy_handle`; red first: the same helper delegating to
`view_handle` returned `None` for slot 6 of an 8-slot host heap whose shadow has
4 slots, `crates/riptide-loader/src/hle/d3d12_xs.rs`
`a_descriptor_copy_maps_the_host_tail`). The handler calls the host
`CopyDescriptorsSimple`, copies the title shadow when both ranges are committed,
and carries copied RTV registries.

Run 69 with `RIPTIDE_DRAW_BIND_DUMP=1`, `RIPTIDE_RTV_RESOURCES=1`,
`RIPTIDE_READBACK_OFFSCREEN=1`:

```text
D3D12-VIEW CopyDescriptorsSimple count=1 dst=0x1f6620aff00->0x1f6620aff00 src=0x1f6378a64a0->0x1f6378a64a0 kind=1
... 8 logged, all kind=1 (samplers)
DRAW-BIND UI b0=[..., 00b5dea0, ...]
DRAW-BIND UI table slot=0 offset=0xb5dea0 ... words=Some(["00000000", ...])
present/offscreen nonzero=0
MISSING-D3D12 Device.Unknown from game_scarlett_master.exe+0x12b981e -> E_NOTIMPL
```

So slot 24 is the **sampler** copy; the UI table tail is still copied by a
different device method. The remaining unknown call site `+0x12b981e` is
device slot 23 (`CopyDescriptors`, the ranged form), which is still
`device_missing_unknown`. The table tail stays zero and the present stays zero.

**Next (failing test first):** implement device slot 23 `CopyDescriptors` with
the range start/size arrays mapped through `descriptor_copy_handle`, re-run and
check the table words. The `CopyDescriptorsSimple` handler stays (it fixes the
sampler copies).
## Slot 23 and the unknown at `+0x12b981e` (run 70)

Added device slot 23 `CopyDescriptors` (the ranged form) on top of slot 24.
Both map every range start through `descriptor_copy_handle`. The vtable test
`the_device_copy_slots_are_the_copy_handlers` was red first (slot 23 was
`device_missing_unknown`) and green after `table[23]`.

Run 70: the slot-23 handler is **never called**, and the slot-24 log (8 lines)
is still all `kind=1` (samplers). The UI table tail at `0xb5dea0` is still:

```text
DRAW-BIND UI table slot=0 offset=0xb5dea0 ... words=Some(["00000000", ...])
present/offscreen nonzero=0
MISSING-D3D12 Device.Unknown from game_scarlett_master.exe+0x12b981e -> E_NOTIMPL
```

Disassembling the title at `+0x12b9818` names the remaining call:

```text
0x12b9815: mov rax, qword ptr [rcx]
0x12b9818: call qword ptr [rax + 0x1e8]
0x12b981e: mov rcx, rsi
```

`0x1e8 / 8 = 61`, the reference's **`CreateSamplerX`** (console sampler,
27 dwords), which the loader still leaves as `device_missing_unknown`. It is
not a descriptor copy. So the UI table tail is not written by slot 24 or slot
23 in these frames; the next named handler is device slot 61.

**Next (failing test first):** implement `CreateSamplerX` (device slot 61) and
the plain sampler slot 22 if the title uses it, then re-check the table words
and the present. The copy handlers stay (they fix the sampler descriptors and
the ranged copies).
## Console samplers and the table-writer watch (runs 71-72)

Implemented the console sampler form: device slot **61** (`0x1e8`)
`CreateSamplerX` (27 words) and slot **22** `CreateSampler` (13 words), ported
from the reference `sampler::console` (same word indices: mag 1, min 2, mip 3,
mode 5, address 6-8, LODs 9-10, bias 11, anisotropy 13, compare 16, border
17-20). TDD: `the_device_sampler_slots_are_the_sampler_handlers` was red
before `table[22]`/`table[61]`; `a_console_sampler_decodes_to_the_host_filter`
pins `filter=0x5` for min point, mag/mip linear.

Run 71 (`RIPTIDE_DRAW_BIND_DUMP=1`, `RIPTIDE_READBACK_OFFSCREEN=1`): slot 61
fires four times from the old unknown site, and `+0x12b981e` is gone:

```text
D3D12-VIEW Device.CreateSamplerX n=27 handle=0x... filter=0x15|0x55 from=game_scarlett_master.exe+0x12b981e
MISSING-D3D12 Device.Unknown from game_scarlett_master.exe+0x24800db -> E_NOTIMPL
DRAW-BIND UI table slot=0 offset=0xb5dea0 ... words=Some(["00000000", ...])
present/offscreen nonzero=0
```

The new unknown at `+0x24800db` is `call qword ptr [rax + 0x218]` = device
slot **67**, which the reference also registers as `unknown_pipeline::<0x218>`
and refuses; it is not a sampler or a copy.

### The table slot has no intercepted writer

Added `RIPTIDE_WATCH_DESC=<bytes>`: every view create and both descriptor copy
handlers log `DESC-WATCH` when their destination range covers that heap offset,
with the host words at the instant of the call. Run 72 with
`RIPTIDE_WATCH_DESC=0xb5dea0` produced **0** `DESC-WATCH` lines, and the table
stayed zero:

```text
DESC-WATCH lines=0
DRAW-BIND UI table slot=0 offset=0xb5dea0 heap_start=0x5678a01000000 host_cpu=0x18406c40000 stride=32 words=Some(["00000000", ...])
NATIVE-BIND graphics table b0=[..., 00b5dea0, ...]
NATIVE-BIND graphics table b0=[..., 00b5ef00, ...]
NATIVE-BIND graphics table b0=[..., 00b7dea0, ...]
NATIVE-BIND graphics table b0=[..., 00b7ef00, ...]
```

So **no `Create*View` and no `CopyDescriptors`/`CopyDescriptorsSimple` writes
the UI table**, and there is no `DESC-SHADOW-BOUNDS`/`DESC-SHADOW-AV` line for
it either. The bound tables are all above the 10 MiB shadow: the heap requests
1,245,184 slots, the host cap is 1,000,000 and the shadow backs 327,680
(`0xA00000` bytes); `0xb5dea0` = 11,923,104 is in the unbacked mid-tail
(`DESC-HEAP-SHADOW ... backed=10485760`, `DESC-HEAP-TAIL ...`), while still
inside the host heap (`327,597 < 1,000,000`). The title therefore never
reaches the slot through any CPU path the loader intercepts; it computes the
bound handles from the heap start but does not create or copy into them.

**Next:** name the fill path rather than adding copy code. The candidates are
(a) the title writing the shadow tail directly (would raise `DESC-SHADOW-AV`;
none seen) or (b) a GPU-side fill of its own descriptor memory, or (c) the
table being read from a source other than `record.host_start + offset`.
Backing the full logical shadow (or the host cap) and mirroring title writes
is the experiment that separates them, with the slot-24 sampler copies and the
slot-61/22 handlers kept.
## The descriptor fill path above the shadow (runs 73-76)

The bound UI tables sit above the 10 MiB shadow because the title writes them
by CPU; the loader had only watched the backed shadow, and the tail pages were
committed by another allocation so the write never faulted.

### Runs 73-74 are invalid (stale pack)

After the rebase, master's `configure_host_waves` keys the pack with the host
wave limit. Runs 73-74 still used `riptide-native-mesh2-release.hsh`
(`host_max_wave=0`), so under `WAVE-HOST vendor=0x10de wave_max=32` they
created 0 graphics PSOs (53 compute) and crashed before any draw
(`draws=0`). Re-running with `riptide-native-wave32.hsh` restored setup
(run 75/76: 2,722 compute and 57,421 graphics PSO objects). The slot watch in
run 73 was not the cause of that early stop.

### The cell is committed outside the shadow, and the title cell is non-zero

`DESC-TABLE-CELL` (from `RIPTIDE_WATCH_DESC=0xb5dea0`) names the address:

```text
DESC-TABLE-CELL start=0x39fc0000 host_start=0x19e86cd0000 offset=0xb5dea0
  cell=0x3ab1dea0 host_cell=0x19e8782dea0 shadow_backed_end=0x3a9c0000
  cell_mbi=Some((984731648, 984350720, 27930624, 0x1000, 0x104))
```

`0xb5dea0` = 11,923,104 is past the 10,485,760-byte shadow but inside a
committed region (`state=0x1000`, `protect=0x104` under the resource watch),
so a title write there does not raise `DESC-SHADOW-AV`.

At the first UI draw (run 75), the shader-visible host cell is zero while the
title cell holds a real descriptor:

```text
DRAW-BIND UI table slot=0 offset=0xb5dea0 host_cpu=0x18c06ff0000 shadow_at=0x1f35dea0
  words=Some(["00000000", ... 8 zeros])
  shadow_words=Some(["1fc76000", "00000000", "0000001f", "504f6c02", "80000000", "00000080", "1fc76000", "00000000"])
  shadow_mbi=Some((... state=0x1000 protect=0x4))
```

### The exact writer: a direct CPU 32-byte descriptor copy

`RIPTIDE_WATCH_TABLE=1` arms a read-only slot watch at the cell. Run 76
(wave32 pack, 220 draws) catches the store:

```text
SLOT-WRITE #2 target=0x3ab1dea0 at=0x3ab1dea0
  rip=game_scarlett_master.exe+0x4d9f059 old=0x0
SLOT-NOW target=0x3ab1dea0 value=0x1fc76000
```

The instruction at `+0x4d9f059` is a 32-byte AVX store, copying a descriptor
from the title's table:

```text
04d9f04f: and      ecx, 0x7fe0
04d9f055: vmovups  ymm0, ymmword ptr [rax]
04d9f059: vmovups  ymmword ptr [rcx + rsi], ymm0   <== cell store
```

So the fill is **(a) a direct CPU write through the title's heap pointer**, not
a GPU dispatch/copy and not a different heap: the title copies 32-byte
descriptors into `heap start + index*32`; above the backed shadow those stores
land in committed pages and are invisible to the loader. The reader is the
host heap (`host_cpu + offset`), which the loader only fills from its own
create/copy handlers, so it stays zero and the shader samples a zero SRV.

**Not changed:** the shadow/mirroring policy is untouched. The instrumentation
(`DESC-TABLE-CELL`, the `RIPTIDE_WATCH_TABLE` cell watch, and `shadow_words` in
`DRAW-BIND`) is logging only. The named next step is to mirror the title-written
descriptor cell into the host heap at bind/read time (or back the shadow fully),
after a decision on the policy.
## Bind-time table mirror (run 77)

Implemented the bind-time mirror chosen for the slice: at
`SetGraphicsRootDescriptorTable` / `SetComputeRootDescriptorTable`, after
`record_table`, `mirror_table_cells` copies the bound 32-byte descriptor
cell(s) from the title heap (`record.start + offset`) into the shader-visible
host heap (`record.host_start + offset`). The title cell is kept; the copy is
verbatim because the title's cell already holds host-form words (its first
qword is the host resource's GPU VA, `D3D12-RESOURCE ... gpu=0x1fc76000`).
No per-draw copy, no full-shadow backing.

TDD: `a_bound_table_cell_mirrors_from_the_title_heap` and
`a_bound_table_range_mirrors_every_cell` were red against a `0` stub and green
after the copy; `a_table_mirror_refuses_a_range_past_the_logical_heap` pins the
logical bound. The counter is `DESC-TABLE-MIRROR`.

Run 77 (wave32 pack, 229 draws):

```text
DESC-TABLE-MIRROR offset=0xb5dea0 cells=1 total=4 title=0x254edea0 host=0x1be879edea0
  words=[1fc76000, 00000000, 0000001f, 504f6c02, 80000000, 00000080, 1fc76000, 00000000]
DRAW-BIND UI table slot=0 offset=0xb5dea0 host_cpu=0x1be86e90000 shadow_at=0x254edea0
  words=Some(["1fc76000", "00000000", "0000001f", "504f6c02", "80000000", "00000080", "1fc76000", "00000000"])
  shadow_words=Some(same)
```

So after the bind the host cell **matches** the title cell, and the UI table
words are no longer zero. The mirror covered the four observed tables
(`0xb3dea0`, `0xb5dea0`, `0xb7dea0`, `0xb9dea0` and their `0x...ef00` pairs);
0 skipped.

**Present is still zero** (`nonzero=0`, identical hash
`0x7f2c361deb0f2325` for present and offscreen). The descriptor gap is closed,
so the remaining zero output is downstream: the SRV resource content (the
descriptor references `gpu=0x1fc76000`) or the draw/shader path, not the table
cell.
## The bound SRV resource (runs 78-79)

`DESC-TABLE-SRV` resolves the descriptor's host GPU VA to the resource and
dumps the title's bytes. The four bound UI tables split into two kinds:

- `0xb3dea0` / `0xb5dea0` (and their `...ef00` pairs) point at the 128-byte
  buffers; the two `...ef00` cells point at GPU VAs `0x1fc72000`/`0x1fc75000`
  with no matching `ResourceObject` in the registry (different descriptor
  shape, not resolved by this probe).
- The target `gpu=0x1fc76000` is the 128-byte buffer:

```text
D3D12-RESOURCE request va=0x1fabde20 dimension=1 width=128 height=1 depth=1 mips=1 format=0 flags=0x0
D3D12-RESOURCE class ... class=ReadOccasionally reason=buffer with no write flags (constants, vertex/index or sampled data)
D3D12-RESOURCE backing va=0x1fabde20 ... host=0x... gpu=0x1fc76000 size=0x10000 ... watch=false debug_copies=0
DESC-PLACED-RESOURCE created address=0x1fabde20 ... (on demand from the resource record; named deviation until the title's creator call is implemented)
DESC-TABLE-SRV offset=0xb5dea0 gpu=0x1fc76000 title_va=0x1fabde20 dimension=1 width=128 format=0
  nonzero=16 hash=0x93a338274b712ce5 all=0000803f...0000803f
```

The title's 128 bytes are **populated**: two 4x4 identity matrices (1.0 at
word indices 0/5/10/15 and 16/21/26/31). The descriptor cell is the
host-form buffer SRV (`1fc76000, 0, 1f, 504f6c02, 80000000, 80, 1fc76000, 0`);
`d5=0x80` matches the 128-byte buffer. The PS is the consumer:

```text
DRAW-BIND UI shader=PS stage=Ps user_data=[UserData { index: 8, slot: 0, root: Table, dword: 0 }] dwords=12 ... dxil=3237
DRAW-BIND UI table slot=0 ... words=Some([1fc76000, 0, 1f, 504f6c02, 80000000, 80, 1fc76000, 0]) shadow_words=Some(same)
```

### The host resource has no upload

The title's bytes live at the title VA (`0x1fabde20`), but the shader reads the
host resource at `0x1fc76000`. `create_gpu_local_resource` creates a DEFAULT
heap resource and states "No copy is made here"; `debug_copies=0`; the CPU
watch on the title VA is only a counter (and was pending, since the pages are
mapped after creation). So the shader's buffer is empty even though the
source is valid.

The title path that fills the source is the CPU write after
`XMemMapPhysicalPages` at `va=0x1fabde20` (the loader logs
`RESOURCE-WATCH pending ... bytes=128` and later the data is present); the
loader never copies those 128 bytes to the host resource. That upload is the
next gap.

### The 19 PSO failures

The logged refusal is compute-only:

```text
D3D12-PSO compute failed hr=0x8007000e ... blake3=7f61193d2c0e5f22   (#526)
```

The 16 wave32 refusals are also compute (fork #854). The UI draw is graphics:
it executes (199 draws, 66 presents) with the PS table bound, and the abort is
still the known Game Init teardown frame `game+0x5ebea38`. So the 19 refusals
do not gate the UI draw and are not what triggers the `0xC0000005`; the
remaining zero output is the missing host upload.
## One-time SRV upload (run 80)

At the first bound-table SRV use, `upload_bound_table_srv` copies the title
VA's bytes into a staging UPLOAD buffer and records on the current list:

```text
COMMON -> COPY_DEST -> CopyBufferRegion -> COMMON
```

Dedupe is by the host resource; the counter is `DESC-SRV-UPLOAD`. TDD:
`a_small_read_occasionally_buffer_uploads_once` was red against a `false`
stub and green after; eligibility is a `ReadOccasionally` buffer with
`0 < width <= 64 KiB`. No per-draw copy.

Run 80:

```text
DESC-SRV-UPLOAD graphics table offset=0xb5dea0 title_va=0x115ede20 host=0x1b3209ca2f0 bytes=128 hash=0x93a338274b712ce5 total=2
... 68 one-time uploads, one per buffer; no DESC-SRV-STALE
DRAW-BIND UI table slot=0 ... words=Some([1fc77000, 0, 1f, 504f6c02, 80000000, 80, 1fc77000, 0]) shadow_words=Some(same)
present/offscreen nonzero=0
```

The PS table now reads the uploaded identity matrices. **The present is
still zero** (same hash `0x7f2c361deb0f2325`).

### Update path

No `DESC-SRV-STALE` line appeared, so the title did not rewrite these buffers
after their first bind in this run (the double-buffered resources each get
their own one-time upload). The probe is in place: if the same host resource's
title hash changes later, it logs `DESC-SRV-STALE` and names the class as
needing a re-upload (not implemented for the one-time slice).

### The two unresolved cells

The VS shares root slot 0 (`Table`, `dxil=4481`) and binds the `0x...ef00`
cells; the PS binds the `0x...dea0` buffer cells. The unresolved cells at
`0x1fc72000`/`0x1fc75000` still report `no-resource` under the buffer-base
match. The nearest host allocation is `gpu=0x1fc70000` (64 KiB title-pool,
logical width 192), so the descriptor is not a buffer SRV at a registered
resource base; its shape (`d0 == d4`, `d2=0x100`, `d7=0x800000`) differs from
the 128-byte buffer SRV. The VS geometry source is therefore still
unresolved/unuploaded, which is the next candidate for the zero output.

The 19 PSO failures are unchanged and compute-only; the UI draw still executes.
## The VS geometry source (runs 81-83)

The VS geometry is **not** the `0x...ef00` table. `D3D12-IA` names the
`IASetVertexBuffers` views:

```text
D3D12-IA IASetVertexBuffers address=0x1530ef30 location=0x1463ef30 size=4080 stride=24
  title_va=0x1530ef30 dimension=1 width=182452224 readable=true nonzero=30
  all=000080bf0000803f00000000ffffffff...   (float vertex positions)
```

So it is a 4080-byte, stride-24 vertex view inside the 174 MiB UI resource
(`dimension=1 width=182452224 flags=0x20004`), whose host backing was a
GPU-local resource with no upload. The `0x...ef00` cells are a different
descriptor: their nearest registered base is a 16-byte write-heavy buffer at
`0x1fc71000`, gap `0x1000`, all zero; the shape (`d0 == d4`, `d2=0x100`,
`d7=0x800000`) is not a buffer SRV base. The `0x1fc70000` 64 KiB allocation is
the 192-byte `va=0xd579c6f00` buffer (`width=192 format=0`, ReadOccasionally);
its dumped contents are a small integer/float table (`nonzero=78`,
`view0=0x0`), not vertex positions.

### One-time IA upload

`upload_ia_buffer` runs at the first `IASetVertexBuffers`/`IASetIndexBuffer`
view: it copies the bound title range into a staging UPLOAD buffer and records
`COMMON -> COPY_DEST -> CopyBufferRegion(dst, offset) -> COMMON` on the current
list. Eligibility: `0 < size <= 64 KiB` (the containing resource may be large
and write-heavy). Dedupe by `(host resource, offset, size)`; counter
`IA-UPLOAD`; the stale probe is `IA-STALE`. TDD:
`a_small_read_occasionally_buffer_uploads_once` now also pins
`ia_upload_eligible(4080)` and the one-time key (red against a `false` stub,
green after).

Run 82/83:

```text
IA-UPLOAD IASetVertexBuffers address=0x1530ef30 location=0x1463ef30 host=0x... offset=0x3ef30 size=4080 hash=0xa9994e0771d49cc total=1
... 136/140 one-time ranges; 2 per frame pair; no IA-STALE
```

The VS input is now populated; the host buffer receives the same 24-byte
vertex data. **Present/offscreen are still `nonzero=0`** (same hash
`0x7f2c361deb0f2325`).

So the descriptor table, the PS constants (two identity matrices), and the VS
vertex ranges are all valid on the host. The remaining zero output is the
draw/shader path (PSO/root signature/RTV/viewport or shader output), not the
resource content. The 19 PSO failures remain compute-only.
## The first dsv=0 UI draw state and a post-draw readback (runs 84-86)

`DRAW-STATE` logs the first depth-less UI draw and its PSO/RTV/RS state:

```text
DRAW-STATE kind=UI indexed=false vertices=3 instances=1 first=0
  pso_rtv=28 pso_dsv=0 blend=true write_mask=15 depth=false primitive=3
  fill=3 cull=1 front_ccw=true depth_clip=true
  root=0x... title_root=0x... targets=1 handle=0x... resource=0x...
  view_format=28 viewport=[0.0, 0.0, 3840.0, 2160.0, 0.0, 1.0]
  scissor=[0, 0, 3840, 2160] topology=4 first_mismatch=none
```

(The PSO summary now carries blend enable, write mask, depth enable, primitive
type and the rasterizer state; the list stores the last viewport, scissor and
topology.)

Every fixed-function expectation matches: RTV format 28 vs view 28; no depth;
blend on with write mask 15; triangle topology (4) and PSO primitive 3; solid
fill, no cull; full viewport/scissor; root signature and title root set; 3
vertices, 1 instance.

### The draw writes nothing

A one-shot readback is recorded on the **same list immediately after the first
UI draw** (RTV RENDER_TARGET -> COPY_SOURCE -> CopyTextureRegion -> readback ->
RENDER_TARGET) and mapped at the next present:

```text
D3D12-POST-DRAW-ARM resource=0x24b35d8e2d0 width=3840 height=2160 format=28 row_pitch=15360 bytes=33177600 readback=0x24de3020750
D3D12-POST-DRAW resource=0x24de3020750 bytes=33177600 nonzero=0 hash=0x7f2c361deb0f2325
D3D12-PRESENT image ... nonzero=0 equal=true hash=0x7f2c361deb0f2325
```

So the draw executes with matching state and writes no colour; the later
present is zero for the same reason. The first mismatch is therefore **not**
the PSO/RTV/viewport/scissor/topology/draw-parameter state: it is the
shader/vertex-input/data path (input layout vs the uploaded IA streams, the
VS output, or the PS descriptor type/value). The 19 PSO failures remain
compute-only.
## Target identity and vertex reality (runs 87-89)

`DRAW-STATE` now carries the input layout:

```text
input_layout=[("POSITION", 0, 0, 0), ("COLOR", 0, 0, 12), ("TEXCOORD", 0, 0, 16)]
```

and `IA-REALITY` decodes the bound range at `first * stride`:

```text
IA-REALITY address=0x232df10 stride=24 first=0 start=0x232df10 len=72
  v0=[0.0, 0.0, 0.0, NaN, 0.0, 0.0]
  v1=[0.0, 2160.0, 0.0, NaN, 0.0, 1.0]
  v2=[3840.0, 2160.0, 0.0, NaN, 1.0, 1.0]
IA-REALITY offset=0 points=[(0,0,0),(0,2160,0),(3840,2160,0)] finite=true nan=false
  x=[0,3840] y=[0,2160] z=[0,0] area=4147200
IA-REALITY offset=12 ... nan=true   (COLOR at byte 12, not POSITION)
```

So the position stream is **not** NaN/padding: at the PSO's POSITION offset 0
the three vertices are pixel-space `(0,0)`, `(0,2160)`, `(3840,2160)` (a
full-screen triangle). The NaN bytes at offset 12 belong to the COLOR element;
the TEXCOORD is at offset 16. The triangle's pixel-space X/Y range is the whole
target; it needs the VS pixel-to-NDC transform, but the geometry itself is
finite and non-degenerate.

### The target-identity test fails

```text
D3D12-TARGET-IDENTITY first_ui=0x1d32ab2e2c0 last_ui=0x1d32ab2e2c0
  plane=0x1d321cdddc0 plane_identity=Some((0,0))
  offscreen=0x1d5b0784180 offscreen_identity=Some((57401802752,0))
  same_plane=false same_last_plane=false same_offscreen=false
```

The first and last depth-less UI draws target host resource `0x1d32ab2e2c0`;
the present copy reads `0x1d321cdddc0` and the offscreen is a third resource
`0x1d5b0784180`. The draw target has no `ResourceObject` identity
(`rtv_title=0`, `rtv_gpu=0`), while the present plane is a registry entry with
zero ids. **The UI draw writes a resource the present never copies** — this is
the named wall. The one-shot post-draw readback of the draw's own target is
also zero, so even that target receives no colour; the identity mismatch alone
means the present path cannot show the draw.

(Run 88 timed out at 90 s with the extra 33 MiB post-draw copy; run 89
completed. The 19 PSO failures remain compute-only.)
## Present-plane identity resolution (run 90)

The three host resources are registered, but they are **distinct** title
resources:

```text
RESOURCE-IDENTITY first_ui host=0x20334e1e6c0 registered=true title=0x0 gpu=0x0
  dimension=3 width=3840 height=2160 depth=1 mips=1 format=28 flags=0x300005
RESOURCE-IDENTITY plane host=0x2032df6e1c0 registered=true title=0x0 gpu=0x0
  dimension=3 width=3840 height=2160 depth=1 mips=1 format=28 flags=0x300005
RESOURCE-IDENTITY offscreen host=0x205b06443c0 registered=true title=0xd5d6a0000 gpu=0x0
  dimension=3 width=3840 height=2160 depth=1 mips=1 format=28 flags=0x300001
RESOURCE-IDENTITY shared_nonzero_title=[("first_ui", None), ("plane", None), ("offscreen", Some(0xd5d6a0000))]
```

Creation records: both planes are `CreateCommittedResource3 ... dim=3
3840x2160 format=28 flags=0x300005` from `game+0x193e1ba` (host
`0x20334e1e6c0` / `0x2032df6e1c0`), and both are wrapped as present planes
(`D3D12-PRESENT plane wrapper=...` from `game+0x24824c7`). The offscreen is a
title-pool resource at `va=0xd5d6a0000`.

So the draw RTV and the present source are the **two planes of the title's
double buffer**, not one title resource registered twice: both have title 0
(no console VA), distinct host allocations, and no nonzero shared title
identity. The offscreen is a third title resource.

The RTV's `rtv_title=0` / `rtv_gpu=0` is therefore **not** the cause of a
separate host resource: the resource was created by `CreateCommittedResource3`
(a host committed texture with no console VA), and a texture has no GPU
virtual address. The first cause of the pointer difference is the
double-buffered present-plane rotation (the immediate present after the draw
selects the other plane).

No title `CopyResource`/`CopyTextureRegion`/resolve between the planes appears
in the log; they are alternate present buffers, so there is no title-requested
copy to implement. The draw's own plane is presented at later presents and
those readbacks are also zero; the one-shot post-draw readback of the draw's
plane is zero too. The remaining zero output is the draw-write path (the VS
must map the pixel-space positions to NDC), not the target identity.
## The VS transform from the bound DXIL (runs 91-95)

`UI-VS-DUMP` writes the bound UI VS container and DXIL. The bound container
hash is `0602c2384acbb3b2373a34c881114928edb35b98d8441d76b7dcd18f49471f77`
(dxil 4481); the loader prepared that title container and the pack hit, so the
bound VS is the requested one. `dxc -dumpbin` decompiles it.

`@main` forms SV_Position as:

```text
%13 = b0[8]                                   ; user-data table byte offset
SRV  = createHandleFromHeap(b0[8] >> 5)       ; table cell 0, ByteAddressBuffer
       rawBufferLoad offsets 0,4,8, 32,36,40, 16,20,24, 48,52,56  (3x4 matrix)
CBV  = createHandleFromHeap((b0[8]+64) >> 5)  ; table cell 2, CBuffer
       cbufferLoadLegacy reg 22..25           ; bytes 352..415 (4x4 matrix)
SV_Position = CBV(4x4) * SRV(3x4) * POSITION  ; FMAD chain, then storeOutput
```

The SRV is the 128-byte identity buffer; the CBV is the projection. The CBV
fill is the title constant upload at `title=0xe0cdc40 size=480/512`, and the
4x4 at bytes 352 is the pixel-to-NDC matrix:

```text
CBV-DATA gpu=0x1fc78000 title=0xe0cdc40 size=480 host_bytes=512
  m352=[0.00052083336, 0, 0, 0,
        0, -0.0009259259, 0, 0,
        0, 0, -1, 0,
        -1, 1, 0, 1]
```

i.e. scale `2/3840`, `-2/2160`, `z=-1`, translate `(-1, 1)`. So the shader
**expects pixel-space input and a pixel-to-NDC CBV**; the pixel-space vertex
positions are correct, and the identity SRV (model matrix) is correct.

### The missing descriptor

The table range is three descriptors (cell 0 SRV buffer, cell 1 PS Texture2D,
cell 2 VS CBV). The loader mirrored only cell 0; the CBV descriptor at
`table+64` was zero, so the VS read a zero projection. Fixed by mirroring 4
cells and uploading each cell's resource: `DESC-TABLE-CELLS` now shows cell 2
present in both heaps (`1fc78000 ... 00000200 ... 01000000`), and the CBV data
is the projection above.

### The PS is the next wall

The bound PS (dxil 3237) samples a `Texture2D<4xF32>` from table **cell 1**
(`createHandleFromHeap((b0[8]+32) >> 5)`) with a sampler and multiplies the
sample by the vertex COLOR. The table cell 1 descriptor is mirrored and
non-zero, but the sampled texture's content is the next variable. Present stays
zero after the VS fix; the remaining output path is the PS sample/color, not
the VS transform.
## Range mirror and the PS texture (runs 96-98)

The title root signature declares **one** descriptor at this table slot
(`declared=1`), but the bound shaders read adjacent heap cells: the VS reads
cell 0 (SRV) and cell 2 (`+64`, CBV), the PS reads cell 1 (`+32`,
Texture2D). The mirror therefore covers the shader window of 4 cells, once per
table per frame:

```text
DESC-TABLE-RANGE graphics table slot=0 declared=1 cells=4 mirrored=4 cached=false skipped=[]
```

Repeat binds in the same frame log `cached=true`; there is no full-table
shadow and no per-draw rebuild.

### VS fix (its own entry)

`CBV-DATA gpu=0x1fc78000 title=0xe0cdc40 size=480` prints the projection at
CBV bytes 352 (`m352=[2/3840, -2/2160, -1, translate(-1,1)]`); cell 2 (`+64`)
is mirrored in both heaps. The VS transform is correct.

### PS-bound SRV and the sampled texture

Cell 1 (`b0[8]+32`, host cell e.g. `0x2620764dec0`) resolves through the SRV
descriptor map:

```text
DESC-SRV-TEXTURE cell=1 host_cell=0x2620764dec0 host_resource=0x263b112bfc0
  title=0xd5d6a0000 dimension=3 width=3840 height=2160 format=28
  readable=true len=64 nonzero=0
```

The sampled texture is the **offscreen/UI texture** at `va=0xd5d6a0000`
(3840x2160, format 28), and its title bytes are zero. Present after the draw
is still zero.

The PS DXIL (`dxc -dumpbin`) confirms the path:
`createHandleFromHeap((b0[8]+32)>>5)` -> `Texture2D<4xF32>`,
`sample(srv, sampler, UV) * COLOR`; the descriptor at cell 1 matches. The
sample is zero because the sampled texture is empty; the producer (the
offscreen/world draws into `0xd5d6a0000`) is the next wall, not the UI PS.
## The offscreen producer (runs 99-100)

`OFFSCREEN-IDENTITY` names the sampled texture: `title=0xd5d6a0000 host=... dimension=3 width=3840 height=2160 format=28`.

Every draw whose RTV binds it is counted per present, plus clears:

```text
OFFSCREEN-PRODUCER-FIRST frame=3 stage=Ps dsv=20 rtv=28 target=0x... title=0xd5d6a0000
  viewport=[0,0,3840,2160,0,1] scissor=[0,0,3840,2160] topology=4
OFFSCREEN-PRODUCER frame=74 title=0xd5d6a0000 rtv_draws=2 clears=0
```

So the producer pass exists: two `dsv=20` graphics draws per frame bind the
offscreen RTV (full viewport/scissor, triangle list). **The title does not
clear the offscreen** (`clears=0`), so the zero offscreen means "not produced",
not "cleared".

### The first mismatch: the world VS root SRV

The world PSO has `VS srvs=[0]` (a **root SRV**, not a table) and no user data;
the PS has no resource bindings. `ROOT-SRV` resolves the root descriptor:

```text
ROOT-SRV root=0 address=0x1467ff80 title=0x3e8a0000 offset=0x7ff80
  dimension=1 width=182452224 format=0 readable=true nonzero=14
```

The root SRV is the 174 MiB UI buffer at title `0x3e8a0000` (offset
`0x7ff80`); the title source bytes are non-zero, but the host resource is not
uploaded for root SRVs (only `IASetVertexBuffers` ranges and table SRVs are
covered). The world VS therefore reads an empty host buffer, the producer
writes nothing, and the present offscreen readback stays zero. The
fixed-function state (dsv 20, rtv 28, triangle, full viewport) matches; the
first mismatch is the root SRV resource content.
## Root-SRV upload and the offscreen producer (run 102)

`root_srv_range` derives the range from the vertex-layout header (position
nibble 3 at byte 0, second stream nibble 4 at byte 12: byte base and stride)
and the draw's vertex count. `try_upload_root_srv` copies that range into a
staging buffer and records the copy into the host resource **before** the
producer draw; it is deduped per `(host, offset)`:

```text
ROOT-SRV-UPLOAD resource=0x1e73a7be0c0 title=0x3170000 offset=0x7ff80 bytes=100
  vertices=3 header=[e3,08,00,00,00,00,00,00,00,00,00,00,e4,0e,00,00] nonzero=22
```

The producer still binds the offscreen (two `dsv=20` draws per frame,
`clears=0`), and the offscreen readback is now populated:

```text
D3D12-PRESENT offscreen resource=0x1e9af70caf0 nonzero=4147200 bytes=33177600 hash=0xa374632a16076d25
```

The world producer's VS/PS therefore work with the uploaded root SRV.

The UI composite/present is still zero: the UI PS samples the same offscreen
host (`DESC-SRV-TEXTURE cell=1 host_resource=0x1e9af70caf0`, now populated), but
the UI draw's post-draw readback remains zero and `D3D12-PRESENT image` stays
zero. The next mismatch is the UI composite side (its PS sample/color or the
UI draw order), not the producer.
## UI draw internals (run 103)

**Blend state (exact):**
```text
src=2 (ONE) dest=6 (INV_SRC_ALPHA) op=1 (ADD)
src_a=2 (ONE) dest_a=6 (INV_SRC_ALPHA) op_a=1 (ADD)
write_mask=15 alpha_to_coverage=false blend=true
```
Colour is written; no zero source factor.

**PS sampler:** a host static sampler exists, not defaulted:
```text
StaticSampler { filter: 0x55 (anisotropic), address: [1,1,1] (WRAP),
  max_anisotropy: 4, comparison: 1, min_lod: 0, max_lod: 12 }
```

**TEXCOORD (offset 16):** the first UI draw's three vertices are `(0,0)`,
`(0,1)`, `(1,1)` in UV (the upper-right half of the unit square); the position
triangle is the left-bottom half of the viewport. `UI-DRAW #0/#1` alternate the
two present-plane targets with `vertices=3 first=0`; the other half's `first=3`
draw is not among the first four.

**PS DXIL:** `sample(srv, sampler, uv) * COLOR`, no discard/clip; the `select`
guards only turn a zero multiply into zero. COLOR `0xffffffff` enters as the
vertex COLOR output.

**UI SRV at the draw:** cell 1 maps to the offscreen host/title
(`title=0xd5d6a0000`, dimension=3 3840x2160 format=28).

**The first mismatch:** the offscreen's first non-zero pixel is
`first_rgba=[0,0,0,255]` — the offscreen is populated only in alpha; its RGB is
black. The UI composite correctly samples that black texture; the present is
zero because the sampled colour is black, not because of the UI blend, sampler,
UV, or descriptor mapping. The next wall is the world producer's colour (the
offscreen RGB), not the UI.
## Black offscreen vs zero present (run 104)

**Producer PS:** `dxc -dumpbin` shows `SV_Target = the vertex TEXCOORD pass-through`
(the PS loads input 1 and stores it to output 0). The world VS writes the
second-stream vertex data to TEXCOORD, which is `(0,0,0,1)`; black RGB with
alpha 1 is therefore the title's vertex colour for this pass, not a constant
clear. The real colour pass is elsewhere (the UI element draws).

**Alpha reconciliation fails at the UI target, not the plane:**
- The UI target read immediately after the first UI draw is **fully zero**:
  `D3D12-POST-DRAW ... nonzero=0 first_rgba=None` (not `[0,0,0,255]`). With
  `src=ONE`, `dst=INV_SRC_ALPHA`, and a sampled alpha of 1, the target alpha
  should be 255; it is zero, so the UI draw is not writing the sampled quad.
- The per-present plane pairing is **`same=true` for every frame**:
  ```text
  PLANE-PAIR frame=67 last_ui=0x269b062e2c0 plane=0x269b062e2c0 same=true
  ...
  PLANE-PAIR frame=74 last_ui=0x269b553e0c0 plane=0x269b553e0c0 same=true
  ```
  The present copies the plane the UI drew; the swapchain-plane selection is
  **not** the wall.

**Remaining UI elements:** the UI draws after the first 3-vertex fullscreen
quad include the text/quads; they run before the Game Init return. The first
quad samples the black offscreen, but its target is zero, so the next wall is
the UI draw's sample/target path (UV coverage, sampler/texture at the draw, or
the draw not reaching the target), not the producer/plane.

The offscreen is `first_rgba=[0,0,0,255]` (black RGB, alpha 1); the UI target
being zero despite the correct plane and blend is the first unresolved
mismatch.
## UI winding, coverage and the missing half (runs 105-106)

**Winding (post-transform, viewport Y flip):**
```text
UI-WINDING m352=[2/3840, -2/2160, -1, translate(-1,1)]
  screen=[(0,0),(0,2160),(3840,2160)] area=-8294400
  front_ccw=true cull=1 (NONE) culled=false
```
The Y flip makes the signed area negative; with `FrontCounterClockwise=true` the
PSO would treat this as back-facing, but the cull mode is **NONE (1)**, so the
quad is not culled. The disable-cull diagnostic is therefore moot.

**Coverage samples from the offscreen readback:**
```text
covered=[0,0,0,0]      (u=0.25, v=0.75)
uncovered=[0,0,0,255]  (u=0.75, v=0.25)
```
The world producer wrote the **u >= v** half of the offscreen (alpha 255); the
UI's first triangle UVs `(0,0),(0,1),(1,1)` cover **u <= v**, the empty half.
The sample path is proven: the covered half is non-zero.

**UI-DRAW:** sixteen consecutive depth-less draws are all
`vertices=3 first=0`, alternating the two present-plane targets; there is no
`first=3`/complementary triangle and no different vertex range. The only UI
triangle samples the empty half of the offscreen; the second half of the quad
is absent from the translated draw stream.

So the first mismatch is the **UI triangle's UV coverage/half** (and the
missing complementary triangle), not culling, blend, sampler, mip or
plane selection. The present is zero because the drawn half samples the empty
half of the offscreen.
## Half-coverage resolved: the 2619/2873 half-screen pass (runs 108-116)

**Frame pass order** (`RIPTIDE_DRAW_TRACE`, run 116):
```text
DRAW-TRACE #0 dsv=20 rtv=28 vs=3035 ps=1983 target=<offscreen> blend=false depth=false mask=15 cull=1
DRAW-TRACE #1 dsv=20 rtv=28 vs=3035 ps=1983 target=<offscreen> blend=false depth=false mask=15 cull=1
DRAW-TRACE #2 dsv=20 rtv=28 vs=2619 ps=2873 target=<offscreen> blend=false depth=false mask=15 cull=3
DRAW-TRACE #3 dsv=0  rtv=28 vs=4481 ps=3237 target=<plane>     blend=true  src=2 dst=6 mask=15 cull=1
```

**1) Both producer draws are the fullscreen triangle, not a half:**
`ROOT-SRV-VERT` decodes the position stream (header `e3 08 ... e4 0e`;
position base 16/stride 28, second stream base 28/stride 28, and the
100-byte range is exactly right, not one short):
```text
positions=[[-1.0, 1.0, 0.0], [-1.0, -3.0, 0.0], [3.0, 1.0, 0.0]]
second=[[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]]
```
Both producer draws use the same 100 bytes (same hash) and overlap
completely; the VS stores the clip positions with `w=1` and the PS is a
`SV_Target = TEXCOORD` pass-through, so `(0,0,0,1)` is written over the
whole viewport. The one-shot readback armed immediately after the first
producer draw confirms it: `D3D12-POST-DRAW ... nonzero=8294400
first_rgba=[0,0,0,255]` (all pixels alpha 255).

**2) The half is written by the third offscreen pass, not the producer:**
PSO `first=2619 ps=2873` (VS pass-through, PS `COLOR * cbuffer tint`)
draws `vertices=3` with IA
```text
v0=[-1,1,0] v1=[-1,-1,0] v2=[1,-1,0]   (UV (0,0),(0,1),(1,1))
```
i.e. exactly the lower-left `u <= v` triangle the UI samples, and it
targets the **same offscreen** (`rtv=28 dsv=20`). Its PS output is
transparent black and `blend=false`, so it overwrites that half to
alpha 0. There is no Y flip: the producer covers the full viewport and
the hole is the 2619 pass's own triangle.

**3) The complementary UI triangle is absent:** all 16 logged UI draws
are `first=0 vertices=3`; none is `first=3`. With the 2619 pass skipped
(`RIPTIDE_SKIP_VS=2619`, one variable, run 113) the offscreen stays full
(`nonzero=8294400`, hash unchanged) and the present becomes non-zero:
`D3D12-PRESENT image ... nonzero=4147200 ... hash=0x29997076c90fad25`
(the lower-left triangle at alpha 255; RGB is still 0). So the missing
second triangle is a separate, real wall: only half the screen is ever
composited.

**4) The producer's second draw is not skipped:** `rtv_draws=2` and both
`ROOT-SRV-VERT` lines are identical. The gate is the 2619/2873 pass
overwriting the UI-sampled half.

**Two remaining walls for colour:** the world pass is a pass-through of
`(0,0,0,1)` (black RGB is the title's vertex colour), and the 2619/2873
pass writes `COLOR * tint` with the tint effectively zero (its cbuffer
descriptor is reached through a heap indirection, `(%8)>>5`), so the
real content that should replace black is not being produced.
## Draw 2's tint: resolved to a deliberate zero mask (runs 117-124)

**Exact indirection.** The `2619/2873` PS is
`SV_Target = COLOR * tint`, and its IR reads:
```text
%b0 = cbufferLoadLegacy(CB0, 2)          ; b0 root constants, bytes 32..47
%idx = %b0[0] >> 5                       ; descriptor index
handle = createHandleFromHeap(%idx, false, false)
tint = cbufferLoadLegacy(handle, 2)      ; bytes 32..47 of the tint CBV
```
Resolved at the draw:
```text
roots=[Some(Table { offset: 0xB5EF00 })] descriptors=0
b0 dwords[8]=0x00b5ef00  -> index=372600 (offset 0xB5EF00)
heap_start=0x5678a01000000 stride=32 host shadow readable
cell 0 (host and title shadow) = [1fc78000, 0, 0x100, 1bcb6b7d, 1fc78000, 0, 0x7f1e00, 0x800000]
  -> CBV BufferLocation=0x1fc78000 (host upload), declared size=96 (descriptor 0x100)
upload title=0x...ff20 size=96 host_bytes=256
```
`%8` is the title root table offset (`b0[8]`), so `(%8)>>5` is the table's **cell 0**,
i.e. the tint CBV is the table's first descriptor, not a separate root CBV.

**The tint bytes are genuinely zero.** The title VA is inside the same 174 MiB
title buffer as the root-SRV data (title base `0x...0000`, gpu `0x14600000`,
size `182452224`, host CPU-readable). Across 8 consecutive frames:
```text
title_bytes title=0x...ff20 dwords=[0 x16]     ; 96 bytes read, all zero
host_bytes  at=...          dwords=[0 x24]     ; same buffer via host mapping, all zero
upload      title=0x...ff20 dwords=[0 x16]     ; loader's constant upload, all zero
```
The adjacent vertex data at the same buffer `+0x60` is nonzero (`e3 08 ... e4 0e`),
so the loader's upload path is working; the title simply writes zero into the
tint region every frame. The loader already keeps this CBV in
`constant_uploads()` (deduped by title/size/handle, refreshed at submit), so no
new upload is needed: the source is zero.

**Conclusion.** Draw 2 is a deliberate transparent-black mask; its geometry is
the same `u<=v` triangle the UI samples. There is no title tint to show.

**The content pass is not reached.** The run draws only the four-pass composite
loop (217 draws over 73 frames; `draws=217 skipped_draws=0 dispatches=28
skipped_views=4282 copies=0`). During Game Init the title creates 2,921
mesh-shader PSOs (`stage=Ms`; e.g. 1,660 `rtv=0 dsv=55`, 433 `rtv=41 dsv=55`,
383 `rtv=29 dsv=0`, 201 `rtv=0 dsv=20`), but none is drawn; the title then
crashes (Breakpad minidump) at Game Init. The later content pass is that
mesh-shader scene set, not a colour to guess.

## Missing `first=3` UI triangle: not a loader gate (run 124)

- The stream has exactly one `DrawInstanced(vertices=3, instances=1, first=0)`
  per frame from `game_scarlett_master.exe+0xbff06`; `skipped_draws=0`, and the
  handler calls the host draw unconditionally. No loader gate drops a draw.
- Reading six vertices of the UI IA buffer shows only three are populated:
  ```text
  v0=[0,0,0] v1=[0,2160,0] v2=[3840,2160,0]
  v3=[0,0,0] v4=[0,0,0] v5=[0,0,0]
  ```
  The complementary triangle is absent from the buffer as well as the draw
  stream, so it is not a dropped `first=3` draw: the title never submits it.
- This is a title-side wall separate from the tint: the UI layer is a single
  half-screen triangle during Game Init.
## Crash/exit wall: compute PSO E_OUTOFMEMORY, no mesh draws (run 124)

**Fault capture.** The terminating event is a C++ `_com_error` (MSVC
`0xE06D7363`) with `HRESULT 0x8007000E` (`E_OUTOFMEMORY`) from the host
D3D12 runtime, not the breakpad upload:
```text
CPP-THROW type=Some(".?AV_com_error@@") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW #1 image=Some("d3d12.dll+0x1a750") words=[..., 0x8007000e, ...]
CPP-THROW com_error hr=0x8007000e
frames: run.exe+0x3747 (COM call), ntdll, KERNELBASE, ucrtbase,
        d3d12.dll+0x187b, D3D12Core.dll+0x21980/+0x7783/+0xd896c,
        run.exe+0x92f44, run.exe+0x8d70f, riptide-image-*.dll+...
```
The last HLE call is the loader's compute PSO creation:
```text
D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 cs=0xa17d7cdb90
  bytes=3484 magic=[44,58,42,43] (DXBC) blake3=7f61193d2c0e5f22 node_mask=1
```
The loader catches the host exception and returns the HRESULT (`error.0`);
it does not throw or suppress it. The title does not handle the failure: it
hits its Breakpad `__debugbreak` (frames 0..11) and terminates.

**Minidump:** `<out>/cache/temp/a449ee33-6f65-41bd-b330-86a417c1b13c.dmp`
(26,887,861 bytes) plus `run-20261203-235111-20496.crash.log`. The breakpad
upload to `submit.backtrace.io` is refused (`ERROR_WINHTTP_NAME_NOT_RESOLVED`)
and is handled, but it is a consequence of the crash, not the trigger.

**This is the known #526 E_OUTOFMEMORY**, not a null/surface getter: the
loader returned the correct `E_OUTOFMEMORY` HRESULT; the title aborts on it.

**DrawMeshTasks records: 0.** The log contains no `DrawMeshTasks`,
`DispatchMesh`, `DISPATCH_MESH` or `ExecuteIndirect` records; only the four
composite-loop `DrawInstanced` calls (217 draws, 28 direct compute
dispatches). The indirect argument decoder maps type `0xa` to
`DISPATCH_MESH` (stride 12) and `EXECUTE_INDIRECT` is slot 59, but neither is
exercised before the crash. So the crash is the gate: the 2,921 `stage=Ms`
PSOs never draw.

**Exit path.** It terminates; the title does not continue past the Breakpad
report. The process exit is `0xC0000005` (3221225477); no draw or mesh record
follows the dump, so mesh draws do not resume. The run-wall verdict
`E_NOTIMPL wall` is a heuristic from the `table user-data 5 ... E_NOTIMPL`
lines; the actual terminal event is the compute PSO `E_OUTOFMEMORY`.
## #526 resolved to the translated DXIL body, not stage/root/memory (runs 125-131)

**Container validation.** The failing `cs=...` is a standard DXIL container
(`DXBC`, chunks SFI0/ISG1/OSG1/PSV0/HASH/DXIL/PRIV). Its program header is
`version=0x00050066`: kind `5` = **compute**, SM 6.6, DXIL 1.6. The translated
DXIL reports `; Compute Shader`, `NumThreads=(32,1,1)`, `!dx.shaderModel =
{"cs", 6, 6}`. The console program is wave64; the translator lowers it to
`WaveSize=32` on the NVIDIA host. It is **not** a mesh/amplification shader.
Resource demand: 8 root-constant dwords (`user_data_dwords=8`), 2 descriptor
tables addressed through b0, 11 `createHandleFromHeap` resources, one
group-shared `[131 x i32]` array, 22 `waveReadLaneFirst`, 2 `waveAllTrue`,
3 `waveGetLaneIndex`, one `dx.op.barrier(9)`.

**Isolation on a fresh device (RTX 5070, 10de:2f04).** A new `gpu_pso_526`
test creates a D3D12 device and the compute PSO from the exact 6276-byte
translated DXIL and a captured translated root signature
(`p1-s0`, 1 param of 8 constants, 0 samplers, flags 0xc01; root is
`ROOT-FOR ... user_data_dwords=8 cbvs=[] srvs=[] uavs=[] samplers=0 static=0`):
```text
gpu_pso_526: ERR HRESULT 0x8007000e commit_before=74387456 commit_after=78880768
gpu_pso_526: ERR HRESULT 0x8007000e commit_before=74633216 commit_after=78868480
gpu_pso_526: ERR HRESULT 0x8007000e commit_before=73756672 commit_after=78024704
```
Three of the four distinct `p1-s0` layouts reproduce `E_OUTOFMEMORY` at
**~74 MB committed** (the fourth is a different constants layout and returns
`E_INVALIDARG`). Correcting the metadata does not help: rebuilding with SM 6.8
still returns `E_OUTOFMEMORY`, and removing the `WaveSize` attribute still
returns `E_OUTOFMEMORY`. So the failure is not memory, not the root signature,
not the stage, and not the `WaveSize`/shader-model metadata: it is the
translated DXIL body that the NVIDIA driver rejects with `E_OUTOFMEMORY`.

**In-game memory at the failure (for the record).**
`D3D12-PSO compute failed ... committed=23542530048 working_set=19691200512
resource_bytes=394502144 gpu_local=112 placed=0`. The process is at 23.5 GB of
a 32.5 GB machine, but the 74 MB isolation proves that is not the cause.

**DrawMeshTasks:** still 0; the crash precedes every mesh draw.

**#854:** the console shader is wave64 and is lowered to host wave32. The
failure is `E_OUTOFMEMORY` on a fresh device, not the wave-size refusal
(`E_INVALIDARG`, which the title handles without a breakpoint). The current
lowering is a candidate, but #854 stays separate until the paired-lane form is
tested against this exact DXIL.
## #526 bisect: the named body constructs are not the trigger (runs 126-132)

**Validators.** `riptide-verify` reports ok (6276 B, `dxil-ms-dx`, cs 6.6, no
diagnostics). `dxc -dumpbin` from both the Vulkan SDK 1.4.363 and the Windows
SDK 10.0.26100 parses it with no errors/warnings (only the note about wave
operations and descriptor-heap indexing). `dxc -recompile` is not usable on
the console-native container (no debug info: "Invalid argument"), so the
official validator gives no error text; NVIDIA's `E_OUTOFMEMORY` is the only
signal.

**Oracle.** `gpu_pso_526` with the exact translated root blob
`root-...-92-38.bin` (1 param: 32-bit constants at b0, 8 dwords; 0 samplers;
flags 0xc01) and the 6276-byte DXIL:

```text
baseline (barrier 9)                     E_OUTOFMEMORY  6276 B
VICTORY_GROUP_SYNC=0 (barrier 8)         E_OUTOFMEMORY  6272 B
VICTORY_SHADER_OPT=0 (optimizer off)     E_OUTOFMEMORY  7936 B
waveReadLaneFirst/waveAllTrue flattened  E_OUTOFMEMORY  5916 B
LDS reads zeroed / writes dropped        E_OUTOFMEMORY  6260 B
LDS + wave ops stripped                  E_OUTOFMEMORY  5900 B
VICTORY_SHADER_LOOP_LIMIT=1/4/16         E_OUTOFMEMORY  6276 B (unchanged)
```

So the barrier mode, the optimizer, the cross-lane wave ops, the LDS accesses
and the loop bound are all ruled out; the failure is in the remaining body
(the 11 `createHandleFromHeap` plus the raw/typed buffer access set). That is
the next strip.

**#854.** The console program's thread group is 32 (`NumThreads=(32,1,1)`), so
`one_wave` holds and `lower.rs:1949-2017` takes `wave=32` without `split_lds`
(requires group > 32) or `exchange` (requires `crosses`). The current
translation is the plain wave32 form, not the paired-lane form; #854 is not the
path for this shader.

**In-game memory at the failure.** `committed=23,530,446,848
working_set=19,669,688,320 resource_bytes=394,502,144 gpu_local=112 placed=0`;
the 75 MB isolation shows these are unrelated.
## #526 root-signature flags: already present, not the trigger (run 133)

**Flag values.** The installed Windows SDK 10.0.26100 `d3d12.h` defines
`D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED = 0x400` and
`D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED = 0x800` (0x10000 /
0x20000 are not these flags). The translated root signature carries
`0xc01 = 0x400 | 0x800 | 0x1`, so **both** heap-direct flags are already set.
The serialized blob's `RTS0` version is `2` (root signature 1.1), which is the
version that supports heap indexing, and the loader builds it with
`version: 2` (`native_bind.rs:190`).

**Flag toggle, one `gpu_pso_526` run each** (same 6276-byte DXIL, flags patched
in the captured blob with the DXBC checksum recomputed):

```text
0xc01 (CBV/SRV/UAV + sampler + IA)   E_OUTOFMEMORY
0x401 (no sampler heap flag)         E_OUTOFMEMORY
0x801 (no CBV/SRV/UAV heap flag)     E_INVALIDARG
0x1   (neither heap flag)            E_INVALIDARG
0xc01 on root signature version 1.0  E_OUTOFMEMORY (loader uses version 2)
```

Removing the CBV/SRV/UAV flag changes `E_OUTOFMEMORY` to `E_INVALIDARG`, which
proves the flag is present and required; removing the sampler flag changes
nothing (the shader uses no samplers). No flag addition can succeed because
the flags are already correct.

**Bound heaps.** The host creates the CBV/SRV/UAV heap with
`shader_visible=true` (kind=0, count 1,245,184) and the sampler heap with
`shader_visible=true`; the descriptor heaps are the shader-visible ones.

**Heap strip.** Collapsing all 11 `createHandleFromHeap` indexes to descriptor
0 changes the failure to `E_INVALIDARG` (`5916`-class body, 5716 B), so the
indexed-descriptor set is part of the trigger; it does not yet succeed. The
next step is per-access bisection of the 11 indexes.
## #526 heap-access bisect: not the trigger (run 134)

The `translate` binary must be run with `RIPTIDE_HOST_MAX_WAVE=32` to match the
loader's wave32 translation; without it the output is the wave64 6044-byte
body (which returns `E_INVALIDARG` — a false signal, not the game's shader).
With the host wave cap the instrumented baseline is exactly 6276 B and
`E_OUTOFMEMORY`, matching the game.

The translator runs two form passes (46 heap-handle emissions; the final
container keeps 11 after CSE). Zeroing the heap index of one access at a time
(`RIPTIDE_HEAP_ZERO=n`, n=1..46) leaves `E_OUTOFMEMORY` for every n. Zeroing
all of them (`RIPTIDE_HEAP_ZERO=all`, 5948 B) also leaves `E_OUTOFMEMORY`. So
neither a single access nor the set is the trigger on the wave32 body; the
earlier all-zero `E_INVALIDARG` was the wave64 6044-byte body.

The remaining body is the buffer load/store set and the control flow; that is
the next strip. Switches restored; the pack is valid (19 misses) and the game
still reaches the #526 failure at `committed=23,558,828,032`.
## #526 adapter/emission tests: NVIDIA-only, AMD creates the same body (run 134)

**Adapter (decisive).** The same 6276-byte wave32 DXIL + the exact p1-s0 root:
```text
NVIDIA GeForce RTX 5070 (10de:2f04): E_OUTOFMEMORY (0x8007000e)
AMD Radeon(TM) Graphics (1002:13c0): OK, bytes=6276
```
So the shader, signature, metadata and root signature are valid; the failure is
an NVIDIA driver/compiler behavior on our emitted body, not a loader or DXIL
validity error.

**#854 paired-lane.** No `#854` branch is on origin. The current
`exchange`/`split_lds`/`pairs` path is gated off for this key (group=32), and
forcing `crosses` (`RIPTIDE_FORCE_PAIRS=1`) produced the same 6276-byte body
(`@lds` still `[131 x i32]`), still `E_OUTOFMEMORY`. The paired-lane form was
not produced by the current code; the plain wave32 body is in use.

**Alternate emission.** `RIPTIDE_HOST_NVIDIA`, `RIPTIDE_HOST_RDNA`,
`VICTORY_FIRST_HALF=0`, `VICTORY_HELPER_OWN=0`, `VICTORY_WAVE_OWN_BITS=0`,
`VICTORY_WAVE_WIDE=1`, `VICTORY_F16_NEAREST=1`, `VICTORY_LDS_BOUNDS=0`,
`VICTORY_LDS_FIRST_INIT=0`, `VICTORY_GROUP_SYNC=1` — all `E_OUTOFMEMORY`
(6160-6276 B). `dxc -recompile` is unavailable (console-native, no debug info).

**Graft (dxc, same p1-s0 root).** trivial `void main()` 2064 B, LDS+barrier
2432 B, wave intrinsics 2340 B, `ResourceDescriptorHeap` 2608 B, loop 2064 B —
all **create OK on NVIDIA**. The individual construct groups are not the
trigger; our combined body is.

**Pack.** The master merge `51483b0` (commit `299ac2e`,
`crates/riptide-shader/src/dxbc.rs`) moved the translator source hash the
build script embeds; the pre-merge `riptide-native-wave32.hsh` now misses all
shaders (60,112 misses), so the game no longer reaches #526. The `gpu_pso_526`
oracle is unaffected. A pack rebuild is the next offline step.

## Pack rebuild at master: 60,112 -> 3 offline (no game run)

**Cause.** `51483b0` merged `299ac2e` (`crates/riptide-shader/src/dxbc.rs`), which
is inside the translator source hash (`crates/riptide-shader/build.rs`). The
pre-merge `riptide-native-wave32.hsh` therefore missed every shader (run 134:
60,112 `is not in the translation pack` lines) and the game no longer reached
#526.

**Rebuild.** One-entry base pack at the current fingerprint, then
`native_pack --merge-manifest` over `missing-all-wave32-nokey.tsv` (7,641
containers; each row keeps the `D3D12-PSO compute call` `node_mask`/`flags`,
`tools/missing-cs.py:191-192`):

```text
NATIVE-PACK manifest merged=7638 failed=3 mismatch=0 duplicate=0 pack=363127419
```

**Verification (offline).** The same 7,641-row manifest against the rebuilt pack
as `existing`:

```text
NATIVE-PACK manifest merged=0 failed=3 mismatch=0 duplicate=7638
```

The output pack is byte-identical (`sha256=60527461ce250f987329e5f9fb53061c3119d2131696ad2b2974c0e25427ed40`,
363,127,419 B), so all 7,638 packable containers are keyed at the current
fingerprint and the same three containers fail.

**The 19 baseline misses.** Runs 132/133 logged 19 pack misses, all `(Cs)`,
`node_mask=1 flags=0x0` (the manifest rows are the game's own call values,
`tools/missing-cs.py:11-18`). The same 19 containers against the rebuilt pack:

```text
NATIVE-PACK manifest merged=0 failed=3 mismatch=0 duplicate=16
```

16 are now present at `(1,0)`; only the three untranslatable/unverifiable
containers remain. The old pack did not hold those `(1,0)` keys (run 133 missed
them); the single `(0,0)` merge path (`native_pack.rs:290`) is the documented
way that happens, and the manifest merge now uses each row's key
(`native_pack.rs:451`).

Failures (identical in both runs):

- `riptide-cs-dump-31\dbdbf36298727135.bin` - translate: `GFX10 code at 0xae80:
  a lane mask holding lanes elsewhere read as data is not supported`
- `riptide-cs-dump-31\02384a60fda6f2d0.bin` - verify: `ModuleParse: unknown
  instruction record code 46`
- `riptide-cs-dump-31\22338086ea4c5364.bin` - verify: `ModuleParse: unknown
  instruction record code 46`

**Pack.** `riptide-native-wave32.hsh` = 363,127,419 B,
`sha256=60527461ce250f987329e5f9fb53061c3119d2131696ad2b2974c0e25427ed40`,
fingerprint prefix `30316363386237356135343637316339` (`fp_len=855`). Previous:
`riptide-native-wave32-premerge.hsh` = 365,334,557 B,
`sha256=bc3fdcaa338b75e34a363cec0332a2a69105d405f786c2ccf836737fbaf6f18c`.
Record: `%TEMP%\opencode\riptide-native-wave32.manifest.txt`.

**Expected in-game misses: 3, not 19** (offline equivalence; no game run this
turn). The three are translator limits, not key or fingerprint problems.


## #526 paired-lane request: the body already takes the exchange form (offline)

**Fork #854.** None of the three forks (`omarelshamy25x/Riptide-Native`,
`AltewamaPrime/Riptide-Native`, `Quat3rnion/Riptide-Native`) has a #854
branch, pull request, or issue. There is nothing to port.

**Correction to the earlier reading.** Instrumenting the gate at
`host_max_wave=32` gives `wave64=true wave=64 group=32 one_wave=true lds=128`
(`console_lanes` false in the first form pass, true in the second). The final
body's `@lds` is `[131 x i32]` = 128 program dwords + 1 `halves` dword
(`lower.rs:2063-2066`) + 2 exchange dwords (`lower.rs:2012-2013`). So
`exchange = Some(..)` with `small = true` (group <= 32) **is already taken**;
forcing it changed nothing because it was already on. The earlier statement
that exchange was not engaged was wrong.

**The transform cannot change this body.** #854 is defined as "one host thread
carries console lanes n and n+32". A group of 32 threads has no lanes 32..63,
and `exchange_halves` returns `(mine, 0)` for `small` (`lower.rs:5146-5148`).
Emitting the single-wave form (`VICTORY_SINGLE_WAVE=1`) gives 6272 B and
`@lds [129 x i32]`; the dxc disassembly differs from the 6276 B body in exactly
four lines, all the LDS array size and indices. There is no code-level
paired-lane transformation left to emit for group=32.

**One-variable oracle runs** (exact p1-s0 root, same DXIL per row):

```text
baseline 6276 (@lds 131)      NVIDIA E_OUTOFMEMORY 0x8007000e   AMD OK 6276
single-wave 6272 (@lds 129)   NVIDIA E_OUTOFMEMORY 0x8007000e   AMD OK 6272
no WaveSize 6032              NVIDIA E_OUTOFMEMORY 0x8007000e   AMD OK 6032
valver 1.9 6284               NVIDIA E_OUTOFMEMORY 0x8007000e   AMD OK 6284
dxc graft, 11 heap handles
  + root CBV, 4016            NVIDIA OK, 4016                   AMD OK 4016
```

The dxc graft emits `createHandleFromBinding` + 12 `createHandleFromHeap`
handles of the same buffer forms and creates on NVIDIA, so the heap-handle
count, the `WaveSize` attribute and the validator version are not the trigger.
The trigger is inside the emitter's combined buffer/arithmetic body.

**Pack untouched.** The temporary switches were restored and the 19-row check
re-run: `duplicate=16 failed=3`, pack 363,127,419 B, same fingerprint as the
job-1 rebuild.


## Pack rebuilt again at master 2d62b6c (three newer master commits)

`ebbd574` (#590) touched `crates/riptide-shader/src/emit/mod.rs` and
`emit/pack.rs`, moving the translator fingerprint again (prefix
`35346439613464666465653837326633`, `fp_len=855`). The same 7,641-row manifest
was rebuilt:

```text
merge:  merged=7638 failed=3 mismatch=0 duplicate=0 pack=363127419
verify: merged=0 failed=3 mismatch=0 duplicate=7638
19-row: merged=0 failed=3 mismatch=0 duplicate=16
```

The verify output is byte-identical to the rebuild
(`sha256=d78fdfd7bc7264b2653142c64f72e4bfba9793cc634d73dd70522f113696db8d`,
363,127,419 B). The canonical `riptide-native-wave32.hsh` is this pack; the
earlier rebuilds are kept as `riptide-native-wave32-rebuild-76a108a.hsh`
(`60527461...`) and `riptide-native-wave32-premerge.hsh` (`bc3fdcaa...`). The
same three containers fail and the same 16 of the 19 baseline misses are
present at `(1,0)`.


## Live run 139: the real irreducible set is 19, and #526 is reached

**Wave-0 pack bug (the reason run 136/137 missed 60,111).**
`native_pack --merge-manifest` did not call
`riptide_render::host::configure_default()` (unlike `--merge` and the
single-entry path, `native_pack.rs:231,485`), so it translated and keyed at
`host_settings = [0, ..]` while the runtime uses the adapter's 32. The runtime
fingerprint matched (`fp=35346439...`), the pack loaded, and every key missed.
The duplicate checks were manifest-against-itself (wave 0 vs wave 0) and passed
falsely. Fix: configure the host profile at the start of `merge_manifest`
(`native_pack.rs:349`).

**Rebuild at wave 32.** Single-entry base (wave 32) + the 7,641-row manifest:

```text
merged=7621 failed=19 mismatch=0 duplicate=1 pack=365330454
```

The 19 failures are the 16 `#854` wave-32 refusals (group=64 wave64 LDS:
`18d9`, `1d43`, `2889`, `3b02`, `6832`, `6871`, `6b82`, `888a`, `98fe`,
`9fe7`, `a09f`, `a40a`, `a4cb`, `aeac`, `f38f`, `ffa3`) plus the three known
(`dbdb` GFX10; `02384`, `22338` record 46). The 4,959-row graphics manifest
(Vs 508, Ps 2,887, Ms 1,564) is fully covered (`duplicate=4959`); it is the
manifest's `node_mask=0` half. The live `Vs` key `bfa26075...`
(`dfafaf385b2f94e8.bin`) now verifies (`duplicate=1`, no mismatch). Canonical
pack: 365,330,454 B,
`sha256=3ff88b093c7891e04e28f9a9d4ddf3dfdb01aaa77e711a81d5fc4c8e48f57013`.

**Live run 139** (RTX 5070, this pack):

```text
pack_misses=19
D3D12-PSO compute failed hr=0x8007000e ... blake3=7f61193d2c0e5f22
  node_mask=1 flags=0x0 committed=23545708544 working_set=19693228032
Game State: Game Init
draws=220 presents=73 SetPipelineState=247 translated=2670 native_refused=19
```

**Correction.** The irreducible set is **19**, not 3: the wave-0 pack hid the
16 `#854` refusals. The run still reaches #526; no earlier miss aborts it.

**Strip control.** A dxc graft with 12 `createHandleFromHeap`, a root CBV, raw
and typed buffer stores, and FFMA/unary arithmetic (4,360 B) creates **OK on
NVIDIA and AMD** with the same p1-s0 root. The remaining construct set is not
the trigger; the trigger is the emitter's combined body/encoding.

## Run 139 frame is still black (73/73)

Every `D3D12-PRESENT image` line in run 139 reports
`nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325
plane_hash=0x7f2c361deb0f2325`. **73 of 73 presents have no non-zero pixel.**
The colour wall stays separate from the pack/#526 work.

## #526 encoding bisect: container sections and metadata ruled out

The dxc graft creates (4,360 B); the emitter body returns `E_OUTOFMEMORY`.
Container parts: emitter `SFI0 ISG1 OSG1 PSV0 HASH DXIL` (6); dxc adds `STAT`
(7). Both directions were tested after recomputing the container digest with
the emitter's own hash (`emit/container.rs:335-368`, a modified MD5; the temp
reimplementation matched all four known containers):

```text
bodygraft - STAT (2,720 B)   NVIDIA OK        AMD OK
real + STAT (7,916 B)        NVIDIA OOM        AMD OK
```

So `STAT` is neither required nor the trigger. The named metadata
(`dx.resources`, `dx.version`, `dx.valver`, `dx.shaderModel`, `dx.entryPoints`,
`llvm.ident`), the datalayout, the triple and the DXIL types are identical
except the CBV resource type: emitter `%UserData = { [8 x i32] }` vs dxc
`%C = { [2 x <4 x i32>] }`. `dx.valver=1.9` and `WaveSize` were already ruled
out. **No container or metadata difference flips the OOM.** The remaining axis
is the bitcode body/instruction mix (17 `rawBufferLoad`, 24 `tertiary`, 12
`unary`, 11 heap handles); the next control is a dxc graft with that exact mix.

## #854 and the 19 runtime misses

Run 139's 19 miss blake3s are exactly the 19 merge failures: the 16 `#854` keys
(`18d9 1d43 2889 3b02 6832 6871 6b82 888a 98fe 9fe7 a09f a40a a4cb aeac f38f
ffa3`) plus `dbdb`, `02384`, `22338`. **The 19 runtime misses include all 16.**

A safe paired-lane lowering for group=64 is **not present**. The existing
`exchange` is two host waves of 32 (one console lane each), which is the form
that refuses the "LDS read and write in one lane-branch region" case; `pairs`
requires `group > 64` (`lower.rs:2067-2069`); `split_lds` refuses that case
(`WAVE64-WHY group=64 lds=true [LDS in a group over 32, an LDS read and write
in one lane-branch region]`). The #854 form (one host thread carries lanes n
and n+32) is a new lowering; issue 560's stop condition forbids a best-effort
transform that changes observable semantics. Named limitation recorded;
**#854 stays separate from #526.**

## #526 encoding bisect: CBV type and bitcode mix ruled out

**CBV resource type (metadata-only).** Emitting `%UserData = { [2 x <4 x i32>] }`
(the dxc `%C` shape) instead of `{ [8 x i32] }` gives 6,280 B and dxc parses it.
NVIDIA still returns `E_OUTOFMEMORY` (0x8007000e); AMD creates it (6,280 B). The
type is not the trigger.

**Bitcode mix.** A dxc graft with 12 `createHandleFromHeap`, 2
`createHandleFromBinding`, 18 `rawBufferLoad`, 6 `rawBufferStore`, 30
`bufferLoad`, 15 `bufferStore`, 97 `tertiary`, 61 `unary`, 2 barriers, wave ops
and the same `i64 0x40080000` flags (8,384 B) creates **OK on NVIDIA and AMD**.
The instruction mix, counts, module size, flags and resource forms are not the
trigger.

**Named result.** No container section (STAT), named metadata, datalayout,
triple, DXIL type, `dx.valver`, `WaveSize`, CBV type, flag or instruction-mix
difference flips the OOM. The first remaining difference is the emitter's
bitcode module structure/encoding itself. The next control is a round-trip of
the emitter's 6,276 B module through the DXIL parser/writer (or dxc reassembly):
if the re-emitted module creates, the encoding is the trigger; if it still
OOMs, the IR semantics are.

**Black frame (separate wall).** Run 139 has 73/73 presents with `nonzero=0`;
this is recorded as its own wall and is not part of #526.

**#854 (separate).** The group=64 named limitation stands; no best-effort
transform was attempted and the 16 misses remain in issue 560's scope.

## #526 round-trip: blocked by an invalid writer re-emission

The DXIL part is 6,040 B (24-byte header + 6,008 B bitcode).
`riptide_dxil::Module::parse` reads it as 17 values / 16 functions;
`lower_with(TypedLoadLowering::Keep)` re-emits 5,916 B, and our own reader
reparses it as 17 / 16. The part and container were rebuilt with the emitter's
MD5 (6,184 B, digest `c482eba5e69dfe9793b685988b6f1cae`).

```text
dxc -dumpbin 526-roundtrip.dxil   error: Invalid record   exit 1
original 6276                      NVIDIA OOM 0x8007000e   AMD OK 6,276
```

The re-emitted module is **not LLVM-3.7 valid**, so the round-trip neither
creates nor OOMs and the encoding-vs-semantics comparison cannot be made. The
IR-level splice in the next step uses the same writer and is **blocked by the
same invalid record**; no splice was attempted. Named gap: `riptide-dxil-writer`
re-emission of this module is invalid (92 B shorter; self-consistent to
`riptide-dxil`, rejected by dxc). The writer must first re-emit this module
validly; that is a separate task from #526.

The black frame (73/73 `nonzero=0`) and the group=64 `#854` limitation remain
separate and unchanged.

## #526 round-trip fixed: LLVM 3.7 code 38 is atomicrmw, not SIToFP

The re-emitted module was invalid because `riptide-dxil` decoded instruction
record 38 as the console new-style `SIToFP` (two operands). In the PC emitter
module (LLVM 3.7), record 38 is `atomicrmw` (six operands): the original has
`%7 = atomicrmw add i32 addrspace(3)* %3, i32 %6 seq_cst` at line 74 of the
disassembly. The lowering had no atomic arm, so the atomic was misparsed and
later operands dangled; dxc reported `Invalid record`.

**Fix.** `function.rs` dispatches code 38 on the operand count (six ->
`Op::AtomicRmw`, two -> `SIToFP`), adds `Op::CmpXchg` (46) and its result
types; `lower.rs` emits `target.atomic` / `target.cmpxchg`, which the writer
already encoded. `examples/uses.rs` lists the new operands.

**Round-trip.** Bitcode 6,008 -> 5,924 B; part 5,948 B; container 6,192 B
(digest `ee84a1fd...`). `dxc -dumpbin` exits 0; `riptide_dxil` re-reads 17
values / 16 functions; both `R38 n6` atomicrmw records survive.

**Test.** `crates/riptide-dxil/tests/roundtrip_pc.rs` (`#[ignore]`, needs
`RIPTIDE_PSO526_DXIL` and `RIPTIDE_DXC`): re-emits the part, rebuilds the
container with the emitter's hash, asserts dxc parses it and the reader
re-reads 17 / 16. It passes; it was red before the fix (dxc `Invalid record`).

**Create round-trip** (same p1-s0 root): original 6,276 B -> NVIDIA
`E_OUTOFMEMORY`, AMD OK; round-trip 6,192 B -> NVIDIA `E_OUTOFMEMORY`, AMD OK.
The encoding differences are semantically equivalent and are not the #526
trigger.

**Emitter output unchanged.** The fix is in the reader/lowering
(`riptide-dxil`), not `riptide-shader`; the #526 body, key and pack fingerprint
are unchanged and the OOM does not flip. The black frame (73/73 `nonzero=0`)
and the group=64 `#854` limitation remain separate.

## #526 splice control: the function body carries the OOM

A function body's operands are value IDs into its own module's types, globals
and declarations, so a raw body transplant between two different modules is
not a valid module. The separable control is a body-clear: keep the whole
module structure (types, globals, declarations, metadata, entry point) and
reduce `@main` to `ret void`.

```text
emitter module structure + empty body   1,716 B   NVIDIA OK   AMD OK
dxc host (mix) with its full body       8,384 B   NVIDIA OK   AMD OK
```

**The module structure does not carry the OOM.** The failing emitter body does.
The dxc-host empty-body control could not be built (the reader refuses one of
that module's constants, `Unknown(11)`), which does not affect the conclusion:
the dxc host with its full body already creates.

**Group status of the emitter body.** The previously measured single-group
drops do not flip the OOM: heap indices zeroed/all (5,948 B), wave+LDS stripped
(5,900/5,916 B), loop bound 1/4/16 (6,276 B). The one group not yet dropped is
the raw/typed buffer plus `tertiary`/`unary` arithmetic body; that is the
smallest unexcluded group, and a flip still requires dropping it at the IR
level. The dxc host with more of the same mix (18 raw loads, 6 raw stores, 15
typed stores, 97 tertiary, 61 unary) creates on both adapters, so the group
counts and forms are not the trigger by themselves.

The black frame (73/73 `nonzero=0`) and the group=64 `#854` limitation remain
separate.

## #526 body bisect: one read-only ByteAddressBuffer load flips the OOM

**Pass.** `crates/riptide-dxil/src/pass.rs` adds `drop_calls` and
`drop_calls_window`: drop named calls and the extracts of their results,
replace float results with an existing float constant (no value-ID
renumbering), and fail if a dropped non-float result escapes. The window form
drops only `limit` matching calls after `skip`. `tests/drop_group.rs`
(`#[ignore]`, fixture) checks the full group is gone, the window drops exactly
one load and its extract, and the writer re-emits a module the reader
re-parses. Baseline parsed `rawBufferLoad.f32` calls = 16 (the 17 disassembly
matches include the `declare`).

**Structure/body.** Emitter structure + empty `@main` = 1,716 B, creates on
NVIDIA and AMD. The body carries the OOM.

**Group bisect** (NVIDIA; AMD creates every variant):

```text
all (buffers+arith)        5,176 B  OK
arithmetic                 5,724 B  OOM
buffers                    5,644 B  OK
loads                      5,872 B  OK
stores                     5,964 B  OOM
tertiary                   5,896 B  OOM
unary                      6,076 B  OOM
binary                     6,144 B  OOM
```

**Single-load sweep** (one load removed per run): only the 11th call (index
10) flips NVIDIA to OK (6,172 B); the other 15 removals still OOM. The load is:

```text
%446 = rawBufferLoad.f32(139, %445, %444, undef, 1, 4)
%445 = annotateHandle(%442, { i32 11, i32 0 })   ; read-only ByteAddressBuffer
%444 = add %443, 4
%447 = extractvalue %446, 0
%448 = bitcast float %447 to i32
```

The other loads use handle `%50` with `ResourceProperties { i32 4107/4106 }`
(RW byte/typed). The trigger is this specific **read-only buffer load and its
i32 use**, not the group counts. The dxc host with the same mix (8,384 B) still
creates on both adapters.

Next control: inside this load, the read-only vs RW annotation/type, the
`%443+4` address, the mask/alignment, and the `bitcast`-to-i32 use.

The black frame (73/73 `nonzero=0`) and the group=64 `#854` limitation remain
separate.

## #526 load controls: the loaded value's use flips the OOM

Controls on the 11th `rawBufferLoad.f32` (`%446`), one variable per run:

```text
annotation RWByteAddressBuffer {4107,0}      NVIDIA OOM   AMD OK
annotation RWTypedBuffer {4106,1033}         NVIDIA OOM   AMD OK
address %443+0                               NVIDIA OOM   AMD OK
address %443+8                               NVIDIA OOM   AMD OK
address %443+1                               NVIDIA OOM   AMD OK
no use of the result                         NVIDIA OK    AMD OK (6,188 B)
```

The no-use form removes the `extractvalue` and its `bitcast`-to-i32, replacing
the i32 consumers with zero; the load remains, unused. The use chain is:

```text
%446 = rawBufferLoad.f32(139, %445 read-only ByteAddressBuffer, %444=%443+4, undef, 1, 4)
%447 = extractvalue %446, 0
%448 = bitcast float %447 to i32
%450 = sub i32 0, %448
%453 = atomicrmw add i32 addrspace(3)* @lds[0], %450 seq_cst
%455 = icmp slt i32 %453, %448
%456 = select i1 %455, i32 %453, i32 %448
```

The handle type and the address are not the trigger; the **dependency from the
read-only f32 raw load into the LDS i32 atomic/compare chain** is.

**Minimal emitter change.** When a loaded dword is consumed only as an integer,
emit `dx.op.rawBufferLoad.i32` (the emitter/lower already has `HOST_RAW_LOAD`
and opcode 139) and drop the `extractvalue`/`bitcast`, or otherwise materialize
the value into an i32 register before the LDS atomic. The float load path is
what feeds the failing chain.

The dxc host mix still creates on both. The black frame (73/73 `nonzero=0`) and
the group=64 `#854` limitation remain separate.

## #526 integer-load fix: exact, but the dependency is the trigger

**Test-first.** `crates/riptide-shader/tests/raw_dword_i32.rs` (ignored,
`RIPTIDE_526_CONTAINER` + `RIPTIDE_DXC`) was red before: 16
`rawBufferLoad.f32` calls / 0 i32. After the emitter change (untyped
`buffer_load_dword` -> `rawBufferLoad.i32` + `ResRet.i32`; typed
`format_*` keeps `bufferLoad.f32`), it is green: the counter is
`rawBufferLoad.i32` with no `bitcast`, 13 mixed float loads keep `.f32`, and
the LDS atomic remains.

**First attempt was a false signal.** The fixture test without
`set_host_max_wave(32)` emitted the wave64 form (PSV0 64/64), which NVIDIA
refuses with `E_INVALIDARG`. With the cap, the wave32 body is 6,360 B.

**Create.** Wave32 i32 body:

```text
%444 = rawBufferLoad.i32(139, %443 read-only ByteAddressBuffer, %442=%441+4, undef, 1, 4)
%445 = extractvalue %444, 0
%447 = sub i32 0, %445
%450 = atomicrmw add i32 addrspace(3)* @lds[0], %447 seq_cst
%... = icmp/select
```

NVIDIA still returns `E_OUTOFMEMORY` (0x8007000e); AMD creates (6,360 B).
Removing the `bitcast` does not avoid the trigger. The `nouse` control remains
the only flip, so the trigger is the **data dependency from the loaded limit
into the LDS atomic/compare**, not the load's float form.

The i32 emitter change is semantically exact for untyped dwords but does not
clear #526; it was **reverted** so the installed pack stays valid (the pack
fingerprint covers `riptide-shader/src`). No pack rebuild and no live run.

**Next control:** break the dependency semantically (a host-private
materialization/spill of the loaded limit before the atomic), rather than
changing the load form. The black frame (73/73 `nonzero=0`) and the group=64
`#854` limitation remain separate.

## Live run 142: #526 clears and the mesh PSOs are created

The emitter workaround (volatile private hop before the LDS atomic) is in the
pack: 365,353,921 B, `sha256=cfed3a26...`, merge `merged=7622 failed=18
duplicate=1`.

Live:

```text
SHADER-TRANSLATED original=3484 dxil=6208 stage=Cs ... blake3=7f61193d2c0e5f22
NATIVE-PSO registered pso=... blake3=7f61193d2c0e5f22
D3D12-PSO compute failed lines: 0
pack_misses=18 (all Cs)
D3D12-PSO graphics ... stage=Ms: 2,921 objects created
presents=74 draws=223 dispatches=26 SetPipelineState=249
translated=2671 native_refused=18 pso=60145
```

#526 is **cleared**: it translates, registers and creates, with no
`D3D12-PSO compute failed` line. The 18 remaining misses are `(Cs)` (the #854
set and the residual Cs limits), and the 2,921 `Ms` graphics PSOs are created.

All 74 presents are still `nonzero=0` (black); the run still exits
3221225477 at Game Init (Breakpad minidump). The black frame and the group=64
`#854` limitation remain separate.

## Run 142 terminal event: the gate is the title's Game Init exit, not a mesh dispatch

**Exception.** `0xc0000005` at `rip=0x7ff96018e250` (`VCRUNTIME140.dll+0x1e250`),
fault address `0x40`; the slot guard logs
`SLOT-AV at=0x40 rip=0x7ff96018e250 target=0x7ff8d1254260 value=0x0`. The stack
return is `game+0x5ebea38` (the `memset` call at `0x5ebea33`), then
`0x5b82eb0 -> 0x5b82dd0 -> 0x2620a8b`: the CRT exit cleanup. Minidump
`riptide-wall-142\cache\temp\b224c141-1f60-4750-a5e9-f419f23cbeb5.dmp`; crash log
`run-20261204-031901-10528.crash.log` (`Game State: Game Init`, Frame 0,
0h0m0s).

**After the mesh PSOs, before any mesh dispatch.** 2,921
`D3D12-PSO graphics ... stage=Ms` objects are created. The run records
`DrawMeshTasks=0`, `DispatchMesh=0`, `ExecuteIndirect=0`; the last
`D3D12-STREAM` is `dispatches=26 draws=223`. The mesh PSOs are created but never
dispatched: the exit is the gate.

**Named cause.** This is the known #88 getter-null: the title's `main` returned
during Game Init; the CRT cleanup getter `0x4fd2940` returns 0 for the per-frame
record at `0x76b4250` (field `0x76b4260`), and the destructor calls
`memset(0, 0, 0x40000)`. The last named HLE failure before it is
`NATIVE-BIND table user-data 5 comes from title root 1, which the title has not
set -> E_NOTIMPL` (line 175898); the last successful HLE calls are the
resource/view creations (`CreateUnorderedAccessView`, `CreatePlacedSRVX`). The
last resources before the exit are created with `gpu=0x0` and
`RESOURCE-WATCH pending` (not mapped), the lead for the getter's null object.

No new mesh/dispatch handler was reached and the exception was not suppressed.
The fix belongs to #88 (the record object / resource mapping and why `main`
returns), not the mesh path. The black frame (74/74 `nonzero=0`) and the
group=64 `#854` limitation remain separate.

## Run 142: the last textures are backed; the return is the #490 title branch

**The `gpu=0x0` resources are textures, not unmapped buffers.** The last five
resources before the exit are `0xd1f1d0000`, `0xd1f180000`, `0xd1f0f0000`,
`0xd1f0a0000` and `0xd1f010000`: all `dimension=3`, 256x256, 1 mip,
`flags=0x300005`, `console_layout=0x100`, formats 16/41, sizes 0x40000/0x80000,
from `game+0x193e2db`. They take the
`D3D12-PAGE-POOL committed ... outside every registered pool` fallback and are
created as `committed/outside-pool` host resources (`refused=0`).
`gpu=0x0` is D3D12 `GetGPUVirtualAddress` on a **texture**, which is always 0;
the last **buffers** (`dimension=1`) report a real GPU VA (`gpu=0x373...`). The
`RESOURCE-WATCH pending` lines are the title page watch for the host copy, not a
missing GPU mapping.

**Main return.** The stack is `0x5ebea10 <- 0x5b82eb0 <- 0x5b82dd0 <-
0x2620a8b`: `__scrt_common_main_seh`/`main` returning to the loader entry after
the title's `main` returned during Game Init (#490). The last root-1 user-data
E_NOTIMPL (line 175898) is followed by the b0 bind
(`b0[5]=0x13bf340`) and the last textures (177500+), so the title continues past
it; it is not the call that makes `main` return. No HLE failure in the log is
the return trigger; the title-side Game Init return is.

**Root-1 user data.** The root is p1-s0 (`root=0x275fc245400`: one parameter,
8 dwords at b0, no root 1). The shader's user-data 5 is declared from title
root 1, which that signature does not contain; the title sets b0 dword 5
(`0x13bf340`) and never sets root 1. It is a remap gap (the value is in b0 dword
5), **not** the `main`-return cause. It was not changed here; the fix is a
roots/remap change, separate from #490.

The mesh gate (0 DrawMeshTasks/DispatchMesh/ExecuteIndirect), the black frame
(74/74 `nonzero=0`) and #854 remain separate.

## Correction: the run-142 exit is unconditional init, not a main return

**No title-side return check.** `0x26205c0` is a module-initializer body, called
once from `0x1dc76fa` in `0x1dc7650` with `ecx=2` (the wrapper `0x5bc2e90` is
`sub rsp,0x28; call 0x1dc7650; mov al,1; ret`, address-taken at `0x5b47cef`).
The `ecx=2` path runs from `0x2620636` to `0x2620d16` and reaches
`0x2620a86 call 0x5b82dd0` unconditionally; the preceding `0x2620a81 call
0x2e7a650` result is not tested. The only branch in the path is
`0x2620a1c call 0x6c7060; test al,al; je 0x2620a81`, which only skips four
`0x15ddf70` registrations. No return code, flag or failed HLE result gates the
call.

**The chain.** `0x5b82dd0` -> `0x5b82e21 call 0x5b82eb0` ->
`0x5b82eb4 call 0x1d957b0` -> `0x1d959cd jmp 0x5ebea10`. `0x1d957b0` lazily
registers six records at `0x76b4250..0x76b42f0`; `0x2913410` calls
`0x4fd2940`, and `0x2913480 mov [rsi+0x10], rax` writes the first record's
pointer at `0x76b4260`. SLOT-WRITE #7 (run 142) is exactly that write:
`at=0x7ff8d1254260 rip=0x7ff8cc4b3480 game+0x2913480 rax=0x0`, so the slot is
NULL. `0x4fd2940` calls `0x4fd2980`, whose `mov rax,[rdx]; call [rax+0x58]`
returned 0 for the title object `rdx=0x278578d3890`. This is a title-side
virtual lookup miss, not an HLE `E_NOTIMPL`.

**The AV is `memset(NULL, 0, 0x3ffc0)`.** `0x5ebea10` reads its first
destination from `0x76b4260` and its size from `dword[0x76b41d8] *
dword[0x76b41dc] * 4`. Run 143d regs: `r8=0x3ffc0`; the fault shows
`rcx=0x40 rdx=0x40 r9=0xffffffffffffffc0`. VCRUNTIME140+0x1e250 (`01e20a`) is
`mov r9,rcx; and r9,0x3f; sub r9,0x40; sub rcx,r9; sub rdx,r9`, then
`01e250 vmovdqa64 [rcx], zmm0`: a NULL destination aligns up to `0x40` before
the first store, so `info1=0x40` is the aligned NULL, not an object pointer.
The exception is the #88 lazy record (`0x76b4260`) still NULL, not a mesh or
dispatch handler.

**Correction.** The earlier "#490 title main returned" framing is not supported
by the code: the path is an unconditional module-initializer call, and the AV
is inside it. The null object (#88) is the first record's lazy registry value;
the title's `main` return is not the gate.

## user-data 5 is a table, not constants: defer the b0 upload

**Diagnostic.** A temporary `ROOT-MAP missing` line in `map_user_data` printed
`index=5 slot=1 dword=0 roots=[Some(Table { offset: 0xA1DE00 })]` on run 143e.
So the declaration is `UserData { index: 5, slot: 1, root: Table, dword: 0 }`;
the b0 dword 5 is the slot-1 **table offset** (`0x13bf340` in run 142), not a
constants dword.

**Ordering.** The title binds compute root tables in two calls:
`DESC-TABLE-RANGE compute table slot=0` then `slot=1`. The slot 0 bind calls
`set_translated_b0`, but the declaration's slot 1 is not recorded yet, so
`BindingState::dwords()` returned `MissingTitle { index: 5, slot: 1 }` and the
bind returned `E_NOTIMPL` (44 times in run 143d). The later slot 1 bind records
the table, and the b0 upload has `b0[5]=0x12df340` (run 143d) / `0x13bf340`
(run 142).

**Fix.** `BindingState::dwords_for_bind` returns `BindDwords::Deferred` on
`MissingTitle`; `set_translated_b0` logs `NATIVE-BIND <label> b0 deferred: a
declared root is not bound yet` and returns S_OK without uploading. The bind
that provides the missing table uploads the complete b0. `KindMismatch`,
`OutOfRange`, `Duplicate` and `Unsupported` stay fatal. `dwords()` itself stays
strict for callers that need a complete set.

**Test.** `a_bind_before_a_declared_table_defers_until_the_table_is_bound`
(red before `BindDwords`/`dwords_for_bind`, green after): record table 0,
assert `Deferred`, record table 1 at `0x1060`, assert `dwords[5]==0x60`.

## Run 143g: the user-data 5 deferral clears the E_NOTIMPL

**Pack.** Rebuilt at the rebased fingerprint with `native_pack
--merge-manifest` over `missing-all-wave32-nokey.tsv` (7,641 rows):
`merged=7622 failed=18 mismatch=0 duplicate=1 pack=365353921`,
`sha256=7273f5e8ccce16fcb645d466dfcc0b6afd125c8acd613c5b74341d73ddac9847`

**Run.** `tools/run-wall.py --timeout 90`, `RIPTIDE_NATIVE_PACK` = the rebuilt
pack, `RIPTIDE_D3D12_REAL=1`, fresh cache `riptide-wall-143g`. Counters:
`pso=60144 presents=97 draws=292 SetPipelineState=331 translated=2671
native_refused=18`; the black frame stays 97/97 `nonzero=0`.

**Remap.** `NATIVE-BIND ... user-data 5 comes from title root 1 ... has not set`
= 0 (44 in run 143d); `NATIVE-BIND ... b0 deferred: a declared root is not bound
yet` = 39 (the first table bind of each dispatch set); the last compute b0 is
`[0,0,0,0,0,0x175f340,0,0]` (the slot-1 table offset). The terminal AV is still
the #88 `memset(NULL, 0, 0x3ffc0)` at `0x40` (`rcx=0x40 r8=0x3ffc0
r9=0xffffffffffffffc0`). The mesh gate (0 mesh records), the black frame and
#854 remain separate; #500 stays draft.

## Run 143h/i: the #88 record expects a console GPU VA

**Who writes the slot.** `0x2913480 mov [rsi+0x10], rax` writes `0x76b4260`
from `0x4fd2940`. The getter calls `0x4fd2980`, which calls the
`ResourceObject` vtable slot 11 (`0x58` = `resource_gpu_address`) on the mapped
value `[[record]+8]+0x20`, then translates the result through the GPU/CPU base
pair (`0x9e1dad0`, `0x9e1dac8`, `0x9e1dac0`).

**The object (run 143h).** SLOT-WRITE #7: `rdx=0x20bcba322a0`, object
`vtable=0x7ff7b9cb19d8` (the loader's `ResourceObject`). Fields:
`title_address=0xd1ee10000`, `gpu_address=0`, desc `dimension=3 width=256
height=256 format=41 layout=0x100 flags=0x300005`, `host=0x20ce76ddd10`,
`device=0x208ce9581b0`. It is the 256x256 texture from the last
`D3D12-RESOURCE` lines, so `GetGPUVirtualAddress` is 0 (a texture has no host
GPU VA). The getter returns 0, the store writes 0, and `0x5ebea10` calls
`memset(NULL, 0, 0x3ffc0)`.

**What the getter expects.** `0x4fd2940` translates a console GPU VA to a CPU
pointer: `rax = GetGPUVirtualAddress(object)`; if `[0x9e1dad0] <= rax <
[0x9e1dad0]+[0x9e1dac8]`, it returns `rax - base + [0x9e1dac0]`. A console VA
in the title's GPU heap is required; a texture's host GPU VA (0) is not.

**Experiment (reverted).** `resource_gpu_address` returned the non-zero
`title_address` instead of the host `gpu_address`; its unit test
(`the_gpu_address_the_title_reads_is_the_console_address`) was red before and
green after. Run 143i then hit `RESOURCE-BACKING address=0xd5cdc0000
reason="host CreateCommittedResource failed"` and a debug `int3` at
`0x1647d03` (operator new returned 0) during graphics PSO creation, before the
record. So the console VA alone is not enough; the title's GPU-to-CPU page
mapping or the resource's CPU backing is the next gap. The change and test are
reverted; the tree is back to the run-143g behavior.

**Remaining HLE failures.** Run 143g has no `E_NOTIMPL`/`MISSING-*` on the
crashing thread after the user-data 5 fix; the last `CPP-THROW` is a caught
`_com_error` at line 138454, and the terminal event is the null memset.

**Main path.** `0x53ebea0` (event/vtable dispatcher) -> `0x53ebfe0` (handler
switch) -> `0x81b270` -> `0x21b8960`, which waits on `0x5ea6930`
(`[global] == 2`; it is 2) and then calls `0x5bf0b10` -> `0x1decc30` ->
`0x5b41260` -> `0x5b47ce0` -> callback `0x5bc2e90` -> `0x1dc7650`
(`mov ecx,2`) -> `0x26205c0`. The `ecx=2` is a fixed argument, not a branch or
global. The record is written in this startup handler, not a render loop; the
wait condition became true, so there is no never-true loop gating the write.
WinMain does not return before the AV.

## Run 143k: the getter returns the console VA, and the #88 AV clears

**Real base pair.** The corrected probe reads the title's GPU/CPU pair at
`0x9e1dad0`/`0x9e1dac8`/`0x9e1dac0`: `gpu_base=0x700000000`,
`gpu_size=0x600000000`, `cpu_base=0x100000000` (sources `0x71bf970`/
`0x71bf978`/`0x71bf980`, guard `0x1`). The 256x256 texture at `0xd1ee10000` is
above the GPU range (`0x700000000..0xd00000000`), so `0x4fd2940` returns its
input unchanged; the input was 0 because `resource_gpu_address` returned the
host texture GPU VA (0).

**Fix.** `resource_gpu_address` returns the console `title_address` only when
the caller is the getter (`0x4fd2980`'s return address `0x4fd2995`); every
other caller keeps the host `gpu_address`. The getter is the only caller that
treats the result as a CPU pointer; returning the console VA to the descriptor
and PSO paths caused the run-143i `host CreateCommittedResource`/operator-new
failure.

**Run 143k.** `SLOT-WRITE #7 rax=0xd1ee10000`; `SLOT-NOW value=0xd1ee10000`;
no `0x40` AV; `host CreateCommittedResource failed`=0; operator-new int3=0.
Counters: `pso=60145 presents=101 draws=301 SetPipelineState=345
translated=2671 native_refused=18`; black 101/101 `nonzero=0`.

**New terminal.** `BREAKPOINT at 0x2219650` after
`MISSING-D3D12 Device.CreateStream ... E_NOTIMPL` (line 180091). The #88
`memset` AV is cleared; the next wall is the stream/pipeline path. The mesh
gate, black frame and #854 remain separate.

## Device.CreateStream (slot 0x2b0): implemented; the pack was the gate

**The title call.** At `0x2479a87` the title executes
`call [device_vtable+0x2b0]` with `rcx=device`, `rdx=&StreamDesc{size=0x2b0
(688), stream=rbp-0x80}`, `r8=&IID`, `r9=&out` (`rbp+0x658`). On success it
stores the object at `[rsi+0x38]` and sets `[rsi+0x1d] |= 0x80`
(`0x2479ad0`). The slot is the console device slot 86 (`0x2b0`).

**The handler.** `create_stream` (`d3d12_xs.rs`) reads the stream and calls
`stream_pipeline`, which parses the subobjects and builds the host graphics
PSO through the translated VS/PS and root signature, returning the host
object in `out`. It is not a missing stub.

**Why run 143k failed.** `stream_pipeline` -> `prepare_with_state` ->
`native console shader ... is not in the translation pack` for the stream's
VS/PS containers, so the handler returned `E_NOTIMPL` (`D3D12-PSO graphics
stream failed hr=0x80004001 size=688 readable=true`). The fix is to key those
shaders in the pack; the method then returns a valid host stream/PSO.

**Breakpoint 0x2219650.** Function `0x2219620` calls `[rax+0x30]` and then
executes an unconditional `int3`; the CreateStream wrapper's error check at
`0x2479ee4` reads the pending COM error at `[TEB]+0x798` and jumps to the
raise path. In run 143k it followed the only named failure (the failed
CreateStream). Run 143u, after the stream shaders were keyed, CreateStream
succeeds but the raise still occurs: it is not an assertion on CreateStream,
but the shared unhandled-exception filter (`0x4fac3c0`) calling the
terminate/report helper `0x2219620`; it is not CreateStream-specific.

**Run 143u.** With `riptide-native-wave32-gfx143.hsh` (the gfx-138 set plus the
8,564 run-143s dumps; +871 new translations), `Device.CreateStream` returns
S_OK: no `D3D12-PSO graphics stream failed`, `pso=60667` (from 60145),
`presents=172`, `draws=517`, `SetPipelineState=633`, `translated=2671`,
`native_refused=18`; the present image is still black (`nonzero=0`). The
`0x2219650` raise persists, after `D3D12-ALLOC2 size=2490368`, with no HLE
`E_NOTIMPL` before it; it is the unhandled-exception path (filter
`0x4fac3c0`), not CreateStream.

## Run 143u/v/w/x terminal: the CPU-mirror flag, not VirtualAlloc

**Exception.** `EXCEPTION_BREAKPOINT` (0x80000003) at title RVA `0x2219650`
(the terminate/report `int3`), thread `0x5570`; minidump
`e190aab4-cdb2-47f8-a1ce-37062e3510c1.dmp`; crash log
`run-20261204-052104-25376.crash.log` (`Game Init`, Frame 0, TileHeap
177/6236 MB).

**Stack.** `0x2219650` <- `0x4fac413` (terminate filter `0x4fac3c0`) <-
`0x193e248` (CreateResource wrapper `0x193de10`) <- `0x34c001` <- `0x1647b18`
<- `0x1647a0c` <- `0x1eef1b1` <- `0x5b696b6`.

**Last HLE.** `D3D12-ALLOC2 size=2490368` (GetResourceAllocationInfo2, slot
108, from `0xabfe0d`) succeeded; the next step is the title's own
CreateResource/mirror allocation.

**Throw site.** `0x193e243 call 0x2474690` (throw/terminate helper);
`0x24746d0` -> `0x4fac3c0` (terminate) -> `0x2219620` `int3`. This is a title
C++ throw/terminate, not an HLE `E_NOTIMPL`.

**Condition (corrected, runs 143w/143x).** The thunk `0x5f3fcc0` is
`xmem.dll!XMemVirtualAlloc`, not host `VirtualAlloc`. The XMem trace has no
`size=0x260000` request: `0x193e1f9 test byte [rsi+0x45],4; je 0x193e230`
takes the throw path because the flag byte at `+0x45` (the descriptor byte
`+0xd`) has bit 2 clear; it carries the validator-mandated bit 1 and not
bit 0 (e.g. 0x02). The title never attempts the mirror allocation; the throw helper
`0x193e243 -> 0x2474690` -> `0x4fac3c0` -> `0x2219620` terminates. The
condition is the missing CPU-mirror flag `[rsi+0x45] & 4`, not a failed
VirtualAlloc.

**The descriptor at the frame.** size 0x260000, alignment 0x10000, dimension
3, 0x3c0 x 0x21c (960x540), format 42, layout 0x102, flags 0x300004.

**Expected backing.** The 2,490,368-byte/64 KiB, 960x540, format 42,
flags 0x300004 resource is expected (the allocation query succeeded; TileHeap
177/6236 MB, not OOM). The missing state is the CPU-visible mirror flag on
the resource context, which the HLE GPU-local heap mapping does not set.
The VirtualAlloc fallback is implemented and tested (and now bound:
`hle=55 host=460`), but it is not the gate for this resource. Run 143y
shows the flag is opt-in and clear for this resource by construction; the
next fix is the title dimension>1 heap backing (see below), not the flag.

**Run 143u counters.** `pso=60667 presents=172 draws=517
SetPipelineState=633 translated=2671 native_refused=18`; black 172/172
`nonzero=0`.

**Run 143x.** With the API-set `VirtualAlloc` replacement bound
(`api-ms-win-core-memory-l1-1-0.dll!VirtualAlloc`, `hle=55 host=460`), the
run still terminates at `0x2219650` with no `VIRTUALALLOC-LARGE-FALLBACK`
and no `size=0x260000` XMem request. `pso=60676 presents=102 draws=307
SetPipelineState=355 translated=2671 native_refused=18`; black 102/102
`nonzero=0`. The next terminal is the `[rsi+0x45] & 4` CPU-mirror flag gate.

## Run 143y: the flag is opt-in; the dimension>1 heap returns 0

**The heap query is a probe, not the flag source.** The three startup
`GetCustomHeapProperties` calls (`D3D12-HEAP ... from=+0x2478713`,
`+0x2478737`, `+0x247875e`) all write the same stack buffer
`out=0xe476bff330` at `[rsp+0xd0]`; `0x2478783` overwrites that buffer with
`vmovaps` before any read. The returned `cpu_pages=3` is discarded, so it
cannot set `+0x45`/`+0xd` bit 2. This rules out the heap-query mapping.

**Where the flag lives and who sets it.** The validator `0x2478140` reads the
internal descriptor byte `+0xd`: bit 1 must be set, bit 0 must be clear, and
bit 2 is the CPU mirror. The constructor `0x501f4a0` always stores `0` at
`+0xd`; callers OR in the class bits. The engine sets the mirror only for its
own resources (`0xcc3cb9 or byte [r15+0xd], 6`); the game-resource builder
does not. So this resource is expected to carry `+0xd & 4 == 0` on console as
well; the flag is a per-resource opt-in, not a heap property or the external
`flags` (0x300004) copied through.

**The terminal, restated.** `0x193e243 call 0x2474690` with `r8=0x260000`,
`r9=0x10000`, `dl=[rsi+0x10]&3=3` (>1) takes `0x24746c5 -> 0x24746d0`.
`0x24746d0` calls `0x4fc99c0(cl, dl=0)`, which returns a heap object from the
title's region table at `0xaad45b0`; `0x4fac3c0` then calls that object's
allocator at `[obj]`. The allocator returned 0: `test rax,rax; setne cl` and
`test rdi,rdi` reach `0x4fac3f1` only for `rax==0, size!=0`, and
`0x5970([obj+0x18])&1` then raises at `0x2219620`. The dim<=1 path is the
same dispatch with `dl=2`.

**The table.** `0xaad45b0` is BSS; `0x1e1cf60` fills entries at `+8..+0x48`
(9 per class) by reserving each region with `XMemVirtualAlloc` (`0x5f3fcc0`,
`0x20003000`/`0x22004`) and storing the heap object at
`[rbx+table+8]=r12`. The failing `dl=0` entry is the dimension>1 heap, so the
next fix is the XMem region/heap backing for that slot, not forcing
`[rsi+0x45] & 4`.

**Run 143y counters.** `pso=60676 presents=102 draws=307
SetPipelineState=355 translated=2671 native_refused=18`; black 102/102
`nonzero=0`; same `0x2219650`.

## Run 144a-c: the dim>1 heap is the 0xd49400000 pool, and it is full

`0x24746d0` calls `0x4fc99c0` with hardcoded `cl=0, dl=0`, which returns the
heap object from the title's runtime region table. At the crash the object is
`0x7ff8d0d62808` (vtable `0x61883a0`, allocator `0x221a620`), with base
`0xd49400000` and size `0x89700000`. The allocator calls `0x10ca6d0` with
`size=0x260000`, `align=0x10000`; when it cannot place the block it returns
`0xffffffff` and `0x4fac3c0` raises at `0x2219620`.

The object's last free block starts at `0x896d4560` (`base + 0x896d4560 =
0xdd2ad4560`) while the pool ends at `0xdd2b00000`, so the block is
`0x2baa0` (178 KiB), far below the `0x260000` (2.5 MiB) request; field
`+0x80` holds `0x1f400000`. The allocator returns no fit for 2.5 MiB in
this heap; the run has backed 6,136 resources (`bytes=2756907008`). This is
the title-pool free state, not a refused `VirtualAlloc` and not the `+0x45`
flag.

Implication: the mirror path (`[rsi+0x45] & 4` -> `XMemVirtualAlloc`) would
allocate the 2.5 MiB from system pages and bypass the full pool, but the flag
is title-side and opt-in. The next lever is either the title resource-free
path (reclaim pool VA) or a named-deviation desc patch that sets `+0xd & 4`.

**Run 144c counters.** `pso=60676 presents=103 draws=307
SetPipelineState=353 translated=2671 native_refused=18`; black 103/103
`nonzero=0`; same `0x2219650`.

## Runs 145-146: the title pool was over-reserved by the host size

**Free path (named).** The dim>1 heap is the region heap object `0x221a620`;
its free counterpart is vtable[2] `0x53ea000` -> `0x53ea050`
(`offset = ptr - [obj+0x20]`, then insert). The insert accepts an offset that
is not `0xffffffff` and is aligned to `[state+0x30]`; that field is 16 bytes on
this heap and the tile offsets are 16-byte aligned, so the insert is not
dropping the frees. The heap is not losing reclaimed blocks.

**The gate that runs instead.** `GetResourceAllocationInfo` and
`GetResourceAllocationInfo2` answered the console title with the **host**
allocation computed from `host_resource_desc` (PC tiling and stand-ins), not
the console tiled size. The title reserves that answer in its own
`0xd49400000` pool. Run 145c for 960x540 format 42 layout 0x102:
console `size=2088960 align=256`, host `size=2490368 align=65536` (delta
`0x62000`, 19%). Across 6102 resources the host-sized reservations fill the
2.3 GB pool, so the tile allocator's last free block is only `0x2baa0` and
`0x10ca6d0` returns `0xffffffff`.

**Fix.** `xg::console_allocation` exposes the layout library's console size for
a console description; `title_allocation_info` answers a single console
description with that size/alignment (falling back to the host answer when the
layout is unknown); `CreateResourceX` still creates the host resource with the
host size. Tests:
`the_allocation_answer_uses_the_console_size_for_a_console_target`
(2,088,960/256), `a_description_without_a_console_layout_keeps_the_host_answer`,
and the format-86 stand-in test now asserts the console-tiled answer. 274
loader tests pass.

**Run 146a (fix).** The `0x2219650` pool terminal is gone (0 occurrences). The
run reaches a new wall at `0x131a2ad`: `CreateCommittedResource3` host create
failed `hr=0x80070057` for va `0xfd97e0000`, 1024x1024 format 118 flags
`0x1800002`; D3D12Core throws a C++ `_com_error` (`0xe06d7363`) and the title's
filter `int3`s at `0x131a2ad`. Counters: `pso=60676 presents=108 draws=319
SetPipelineState=366 translated=2671 native_refused=18`; black 108/108
`nonzero=0`.

## Runs 147-150: console depth 118 clear value, then Map device removal

**The 1024x1024 format-118 failure.** `create_gpu_local_resource` builds the
host description `format 118 -> 45` (`D24_UNORM_S8_UINT`), `flags 0x1800002 ->
0x2` (`ALLOW_DEPTH_STENCIL`), layout UNKNOWN, and passes the console clear
value unchanged. The console `D3D12_CLEAR_VALUE.Format` is 118 while the host
resource format is 45; the host rejects a clear value whose format differs
from the resource with `hr=0x80070057` (`E_INVALIDARG`). Run 147b:
`desc_fmt=118 host_fmt=45 flags=0x1800002 host_flags=0x2
clear_format=Some(118) layout=0xffffffff state=0x0`.

**Fix.** `host_clear_for` omits the optimized clear whenever the console clear
format differs from the host resource format (the format-86 target keeps its
host zero-colour clear; a null clear stays null). The title's explicit clears
still run. Test: `a_mismatched_console_clear_value_is_omitted_for_the_host`
(118->45 omitted, a matching format kept, 86->28 host clear kept, null stays
null). 275 loader tests pass.

**Run 150a.** The 118 resource backs: `format 118 -> host 45`,
`size=0x500000`, `created_total=6444 refused=0`; `+0x131a2ad` is gone (0
occurrences). The next terminal is `+0x2474606`: `Map` returns
`hr=0x887a0005` (`DXGI_ERROR_DEVICE_REMOVED`), thrown by D3D12Core as a
`_com_error` (`0xe06d7363`). Counters: `pso=60676 presents=102 draws=301
SetPipelineState=345 translated=2671 native_refused=18`; black 102/102.

**Residual, separate.** Seven `CreateCommittedResource3` calls still return
`E_INVALIDARG` for UPLOAD/READBACK buffers (`dim1 ... fmt0 layout1 flags0`,
`clear_null=true`). They are non-fatal; the title continues. Their initial
state is COMMON, which the host forbids for UPLOAD/READBACK; a corrected
COPY_DEST/GENERIC_READ run (149b) still failed, so another field precedes it.
This is a separate gap from the format-118 fix.

## Runs 151-155: Map device removal, the 118 uses, and the committed3 buffers

**The removal is an invalid use, not a TDR (run 151a).**
`GetDeviceRemovedReason` returns `0x887a0001` (`DXGI_ERROR_INVALID_CALL`) and
the debug layer prints `D3D12: Removing Device.` The first transition is seq
26111, tid 21144, at `Device.CreateUnorderedAccessView`; the reason was S_OK at
seq 26110 and `0x887a0001` after seq 26111. The `Map` that reports
`0x887a0005` is a 19,680-byte READBACK buffer (`title=0`, `gpu=0x144c7000`,
format 0, heap 3, state COPY_DEST) - a consequence, not the cause.

**The first offending operation.** `CreateUnorderedAccessView` on
`title_va=0xfc8020000`, 2560x1440, console format `0x13`, flags `0x1800006`
(depth + UAV). The host resource is format `0x29` with flags `0x2`: the loader
drops UAV from a depth target because the colour twin is not implemented. A UAV
view on a resource without `ALLOW_UNORDERED_ACCESS` is the invalid call the
debug layer removes the device for.

**The 118 depth resource is used correctly.** `title_va=0xfd97e0000`,
1024x1024, console 118 -> host 45 (`D24_UNORM_S8_UINT`). Its uses are two SRVs
(stencil planes, view formats 120/119 -> host 47/46) and one DSV (format 118 ->
host 45). No UAV and no colour use; it is not the removal cause.

**The 7 UPLOAD/READBACK committed3 buffers.** The descriptor is a 768-byte
buffer (dim1, format 0, layout ROW_MAJOR, flags 0), heap 2/3, and every field is
canonical: `initial=COPY_SOURCE/COPY_DEST`, `align=0`, `clear_null=true`,
`protected_null=true`, `castable=0`, reserved words cleared. The Device10
`CreateCommittedResource3` still returns `E_INVALIDARG`; the legacy
`CreateCommittedResource` accepts the same descriptor. Fix: forward
UPLOAD/READBACK committed3 calls to the legacy method (the reference's
`create_committed3` forwards to `create_committed`). Run 155a: 7 legacy
fallbacks, 0 `E_INVALIDARG`; the non-fatal failures are gone.

**Run 155a counters.** `pso=60676 presents=127 draws=376 SetPipelineState=442
translated=2671 native_refused=18`; `removed=1`. The terminal is still
`+0x2474606` (the UAV-on-depth removal).

## Runs 156-158: the depth colour twin

**The twin.** For a texture with `flags & 6 == 6` (depth + UAV) the loader
creates the depth-plane colour twin in the depth family's typeless format (R32
39 for console 19/44/39/40; R16 53 for 118-120/53) and, when the console format
has a stencil plane (19, 44, 118-120), an R8 (60) stencil twin. Each twin is a
DEFAULT-heap `CreateCommittedResource` with `ALLOW_UNORDERED_ACCESS`, the same
width/height/depth/mips, initial state UNORDERED_ACCESS. The depth resource
keeps its DSV/SRV. Twins are keyed by the resource wrapper and released with
it. Counters: `BEHAVIOR depth_twins=... depth_twin_missing=... depth_twin_uavs=...`.
`D3D12-TWIN create` names the console depth format, the twin formats and the
host pointers; `D3D12-TWIN uav` names the title VA, twin and view format.

**The plane choice.** A UAV view binds by its format family: R8 (60..64) to the
stencil twin, R32 (39..43) to the R32 depth twin, R16 (53..59) to the R16 depth
twin. The twin is a single-plane resource, so the host view's `PlaneSlice` is
zeroed (a console stencil UAV names 1 on the depth-stencil texture). No
compatible twin format is a named failure
(`D3D12-TWIN no compatible colour format ...`) and is counted; the view is left
null, not silently created.

**Run 158a.** The device survives: no `D3D12: Removing Device.`, no
`DEVICE-REMOVED-TRANSITION`, `removed=absent`. 315 depth+UAV resources made
twins, 0 missing, 316 UAV views bound; the 2560x1440 console-19 depth binds its
UAV (view 0x29) to the R32 twin and the 2560x1440 console-118 depth binds its
stencil UAV (view 0x3e) to the R8 twin. Counters: `pso=60676 presents=133
draws=400 SetPipelineState=483 translated=2671 native_refused=18`.

**Next terminal.** `EXCEPTION first code=0xc0000005 rip=+0x13360a3`
(`info0=0x0 info1=0xffffffffffffffff`) right after
`D3D12-LIST SyncTopOfPipeX ... address=0x0 size=0xffffffffff00 -> UAV barrier`.
The device and the UAV are no longer the wall; the next slice is the title's
post-barrier use at `+0x13360a3`. The reference copies between a twin and its
depth plane when either is used after the other; that copy is not implemented
yet and is a suspect for the new AV.

## Runs 159: the twin side state and the +0x13360a3 AV

**The AV is a data-as-pointer fault, not the barrier.** The faulting instruction
at `+0x13360a3` is `call qword ptr [rax + 0xb0]`; the captured context has
`rsi=0xdfa139440`, `rax=[rsi]=0x3f8000003f800000` (two `1.0f`), `r15=0x393b5fef10`,
`rdi=0xdf9480f40`. The object's first qword is a float pair, not a vtable, so the
title calls a method through data. The access violation is a read
(`info0=0`) at `0xffffffffffffffff` (`info1`), i.e. the vtable slot load faults;
it is not the barrier address. The function `0x1335a20..0x13361ed` is the
title's container/target pass; the `jne 0x133609a` at `0x1335c46` is
`r15 != [rsi+0x50]+0x18`.

**The barrier mapping.** `SyncTopOfPipeX flags=0xc280 control=0x20000
address=0x0 size=0xffffffffff00` maps to a global UAV barrier
(`kind=2`, null resource), because the loader's `list_sync` always emits
`UAV_BARRIER`. With `address=0` that is the right shape: the host UAV barrier
names no resource, and the console `size` is a cache-range sentinel, not a host
size or a pointer the title expects back. A resource-named sync (address != 0)
would need a resource barrier; none appears.

**Twin side state (reference `TwinUse`).** `twin_transition` tracks
`behind[0]` (depth stale) / `behind[1]` (twin stale) and `writing`, matching the
reference: a depth write marks the twin behind, a twin write sets `writing`
(the depth is copied when the list closes), and a use of a behind side needs a
copy from the other. `twin_use` is hooked at the SRV (depth read), DSV (depth
write) and UAV (twin write) view creation. Test
`twin_use_tracks_which_side_is_ahead`; counters
`BEHAVIOR depth_twins=... depth_twin_syncs=...`.

**Run 159a.** 6+ `D3D12-TWIN sync ... -> copy depth->twin` lines; the device
still survives (`removed=absent`), presents=139, draws=418, SetPipelineState=497.
The AV at `+0x13360a3` persists with the same `[rsi]=1.0f`.

**Named limitation.** The copy itself is not recorded: the reference's
`twin_copy` / `pass_plane` needs a prebuilt plane-pass PSO and shader
(`record_plane_pass`: an SRV of the R32/R16 twin and a DSV of the depth plane)
that the loader does not have. Without it, a value the UAV writes to the twin
is not in the depth plane the title reads, so the title reads the clear `1.0f`
and dereferences it. The state machine, counters and named sync are landed; the
plane pass is the next slice.

## Run 160: the AV object is depth data, and the plane-pass asset gap

**Causality.** `AV-DUMP rsi=0xdfa139440` over 0x100 bytes is all `1.0f`:
`rsi+0`/`+0x10`/... = `0x3f8000003f800000`, `rsi+8`/`+0x18`/... = `0x3f800000`,
every value `owner=unmapped`. There is no vtable or code pointer anywhere; it is
a float array of the depth clear value. It is not a title object, so the AV is
the title using GPU depth/clear data as a pointer. The host twins of the 0x13
resource are `0x24bec6929d0` / `0x24cc72236e0` (and `0x24cdd010640` for the 0x76
stencil), not `0xdfa139440` (a title VA). The value the UAV writes to the twin
is not in the depth plane the title reads, so the missing twin->depth copy is
the cause, not a corrupted title object.

**The plane-pass asset gap.** The reference pass is not a prebuilt DXIL/PSO: it
is HLSL compiled at runtime by the system compiler, in
`public-v082/crates/victory-gpu/src/host.rs`: `PLANE_CORNERS` (an
`SV_VertexID` full-screen triangle), `PLANE_STEPS` (`Texture2DArray<uint>` as
`SV_Depth`, step x 1/65535) and `PLANE_FLOATS` (`Texture2DArray<float>` as
`SV_Depth`), with
`DescriptorTable(SRV(t0), visibility = SHADER_VISIBILITY_PIXEL)`.
`record_plane_pass` makes an SRV of the twin per mip/slice, a DSV of the depth
plane, sets the PSO (depth test always, no stencil), and draws
`DrawInstanced(3, 1, 0, 0)` at list close. The loader has no runtime HLSL
compiler (`D3DCompile`/DXC); `shader.rs` only parses/emits DXIL. Porting the pass
therefore needs a runtime compiler plus PSO/root-signature/descriptor-heap
creation and list-close command injection, none of which exist. The depth is not
faked; the pass is the named gap.

**Run 160b.** Same wall: the AV at `+0x13360a3`, `[rsi]` = `1.0f` data. The
twin state machine (`15502e2`) still reports its syncs; the AV waits on the
plane pass.

## Run 166-179: the plane pass, compiled offline, and the AV it does not fix

**The three reference shaders, offline.** dxc 1.9.0 accepted all three with no
rejected construct: `corner` (vs_6_0), `plane_float` (ps_6_0) and `plane_uint`
(ps_6_0) compile to DXIL without a warning. The same HLSL also compiles with
fxc to SM 5.1 DXBC, the form the reference's `D3DCompile` produces; both
containers carry the 68-byte `RTS0` root signature. Both are checked in under
`crates/riptide-loader/assets/plane-pass/`; `RIPTIDE_PLANE_DXBC` selects DXBC.
The 68-byte `RTS0` payload is not a standalone serialized root signature:
`CreateRootSignature` on it returns `E_INVALIDARG` (0x80070057). The full
container is the correct input.

**The pass.** `record_plane_pass` mirrors the reference: the pixel shader's
embedded `[RootSignature(DescriptorTable(SRV(t0), PS))]` root signature, a
depth-always PSO with `SV_Depth`, one `Texture2DArray` SRV of the twin and one
DSV of the depth per mip and slice, an empty RTV set, the mip's viewport and
scissor, and `DrawInstanced(3,1,0,0)`. It is recorded at list close after a
dispatch (`queue_written_plane_passes`/`run_plane_passes_at_close`), the point
the reference copies `twins_to_depth`.

**The DSV dimension is the device-removal bug.** A `TEXTURE2DARRAY` DSV with
`ArraySize=1` on a one-slice `TEXTURE2D` resource removed the device
(`DXGI_ERROR_INVALID_CALL`, 0x887A0001). Bisection: run 166 (full pass) and 167
(no draw) both removed it; 168 (`stage=0`, no list commands) still removed it;
174 with only the SRV created did not, with only the DSV did; 175 with a
`TEXTURE2D` DSV did not. The pass now uses `TEXTURE2D` for a one-slice resource
and `TEXTURE2DARRAY` for an array. Run 176 (39 draws) and run 179 (48 draws,
presents=123) record the pass with no device removal.

**The AV survives the pass.** Run 179 still faults at `+0x13360a3`: 48 plane
passes ran, 315 twins, 316 UAVs, 312 syncs, no device removal, and the title
still reads `1.0f` at the object. So the missing twin->depth copy was not the
AV's cause, or the pass's timing does not reach the read; the pass is landed as
its own slice and the AV is a separate wall.

**The readback.** `RIPTIDE_PLANE_READBACK=1` creates two READBACK buffers,
copies a 64x64 region of the depth and of the twin after the first pass, and
compares the first written texel. Run 178 (first pass) printed `found=0`; run 180 with
`RIPTIDE_PLANE_READBACK_AT=40` never reached 40 passes (39, the AV);
run 181 at 20 armed on the steps twin and printed `found=0 matched=0`
before the run ended. The probe perturbs the run, and the copied region
held no written twin texel. A standalone device test was
written and removed: `SetGraphicsRootDescriptorTable` AVs inside the driver on
the default adapter for this root signature (the call's target function
matches the list vtable slot), so it is adapter-specific, not a loader fault.
The readback proof is therefore not complete; it is named, not faked.

## Run 182-193: the AV object is a title page, and the 1.0f writer is the title's memcpy

**The fault VA is not ours.** Run 182's AV probe reports
`rsi=0xdfa139440 page=Committed { backing: 63987, offset: 0 } resource=None`:
the page is a private committed title page, not a registered resource, and not a
`Mapped` GPU page. The loader's deferred writes never touch it (754 applied
writes, none to `0xdfa`/`0xdf9`, none `value=0x3f800000`), and its CPU copies
read title memory, not write it. Our depth resource placement does not alias
this VA.

**The object.** The entry hook at `+0x1335a20` (set from `rcx`, which is `rsi`)
shows `[rcx]` is a real vtable, `game_scarlett_master.exe+0x658da80`, for every
entry. A hardware write watchpoint (DR0, 8 bytes, set from the entry exception
context) catches the overwrite: `watched=0xdfa139440 value_now=0x3f8000003f800000`
at `VCRUNTIME140.dll+0x1c531`, the AVX-512 `memcpy` loop's
`vmovdqu8 %zmm1,(%rcx)` (the function's export is `memcpy` at `+0x1f020`). The
return address is `game_scarlett_master.exe+0x550e613`; the call at
`+0x550e60f` is an indirect `memcpy` with `rcx=rbx` (destination),
`rdx=rsp+0x10e0` (a **title stack buffer**) and `r8=[r14+0x38]<<4`. The title
copies a stack buffer of 1.0f into the object (and its neighbours), losing the
vtable.

**The copy is not the AV's cause.** The writer is the title's own `memcpy` at
`+0x550e60f`, not the depth clear, not a host copy, and not our mapping. The
reference calls `twins_to_depth()` at `close()` (`host.rs:7775`), the same point
the loader uses, so the pass timing matches the reference; the AV object is
independent of it. Stopping the shader work here: the next trigger is the
title's `memcpy` at `+0x550e60f` overwriting a record another path treats as a
vtable object, a title-side aliasing/initialization fault.

## Run 190-196: the upload and the flag-selected variant

**The upload.** `0x550e2d0` (pdata `0x550e2d0..0x550e6f8`) is the copy routine
selected by the resource variant. Entry `r14=rcx` is the record, and the loop at
`0x550e5f4` does `r8d=[r14+0x38]<<4`, `rcx=rbx`, `rdx=rsp+0x10e0`, `r9=0`,
`call [rsp+0x38]` with `esi < [r14+0x3c]`. The source `rsp+0x10e0` is built by
`0x13368f0` from the descriptor `rdi`: it writes `[rdi]` float4s
(`0x13369f7 vmovups [rsi+rcx]`) whose channels come from `[rdx+4..]`. The 1.0
values are the default/identity float4 array (`0x3f800000` per channel), so the
copy initializes an array of `[r14+0x38]` float4s (a palette/transform block),
`[r14+0x3c]` times. The hardware watch on the object catches
`VCRUNTIME140!memcpy` (`0x1c531`, `vmovdqu8 %zmm1,(%rcx)`) with `rcx=0xdfa139440`
(the object), `rdx=rsp+0x10e0`, return `0x550e613`.

**The object is a variant.** The fault object `rsi` has vtable
`0x658da80`; `0x186170` is its vtable slot 1 and calls `0x1335a20` when
`[rsi+0x30] != 0`. The `[+0x30]` member is a **runtime-typed sub-object**: for
entries 0/1 its vtable is `0x6631250` and `[+0x28]`'s element type is 2; for
entry 2 (the fault) its vtable is `0x66314b0` (the copy class, whose slot 8 is
`0x550e2d0`) and the element type is 3. `0x1335a20` calls `[r10+0x40]` on that
sub-object with `rdx=r15`, which lands in `0x550e2d0`; the copy's descriptor
element `+0x18` is the object itself. So the record is a flag-selected union
(resource vs upload variant) and the upload variant's descriptor points its
destination at the object, overwriting the vtable.

**Not our object.** `0xdfa139440` is in a `MEM_PRIVATE` title allocation
`0xdf6000000+0x212c7000`, and `resource_at_title` is `None` for both the object
and its `[+0x30]` sub-object. The array elements are title vtables
(`0x658db60`, `0x658dc68`), not host COM pointers or host GPU addresses. The
wrong pointer is the title's variant descriptor `+0x18` (the branch selected by
the `[+0x30]` vtable `0x66314b0` and the element type 3), not a host pointer the
loader returned. The plane pass timing is unchanged (it matches
`twins_to_depth` at `host.rs:7775`); the depth readback `found=0` stays a
separate open item.

## Run 196+: the variant selector is a title command type

**The two constructors.** The `[+0x30]` sub-object is built by one of two title
constructors. The resource variant `0x56c0d10` installs vtable `0x6631250` and
writes the constant `9` at `[+0x28]`. The copy variant `0x1854d0` installs
vtable `0x66314b0`, writes `[+0x38]=0x100000001` (or `0x185fc0`'s size when
`[rdi+0x10]` is nonzero) and `[+0x30]=rdi` (the resource). The object constructor
`0x185570` installs `0x658da80` and stores `[+0x30]=r15` (the already-built
sub-object), `[+0x44]=bl` (an argument flag) and `[+0x46]=bp`. The element
constructor `0x1dc6c00` installs the element vtables `0x658db60`/`0x658dc68`.

**The selector is a title constant, not an HLE return.** The element/command
type at `[+0x28]`'s element `+8` is written by title code: `1` at
`0x1d4af41` (`mov [r14+8], ecx`), `2` at `0x5bc2980` (`mov [r8+8], ecx`), and
the copy handler allocates with type `3` at `0x1852b6` (`mov dword [r9], 3`)
before calling `0x1854d0`. Type 2 takes the resource sub-object
(`0x56c0d10`), type 3 the copy sub-object (`0x1854d0`), which is the entry that
writes the 1.0 array. The field comes from the title's command handler, not from
a resource format/flag or a host pointer the loader returns. Both the object and
its sub-object are title `MEM_PRIVATE` objects (`resource_at_title=None`).

**Decision.** Only title-side data drives the selection, so no HLE mapping is
changed and title code is not patched. The copy path is a type-3 command
handler reached for the title's render content (frame ~120), not a first-frame
path; it is legitimate content and cannot be avoided without changing the
title's stream. The named limitation: the title's type-3 command selects the
copy variant whose descriptor `+0x18` points at the object, overwriting the
vtable. The plane pass stays as is (it matches `twins_to_depth` at
`host.rs:7775`); the depth readback `found=0` remains separate.

## Run 196+: the copy is the type-5 command, and the deviation proposal

**The dispatcher.** `0x1836d0` reads the command type `[rdx]`. Type 3 takes
`0x1836e5` -> `0x183b70`, a resource cache/creation handler that hashes the
descriptor (`[rdx]`, `[rdx+4]`, bytes `[rdx+8..0xb]`, `[rdx+0x10]`,
`[rdx+0x18]`, `[rdx+0x20]`) and builds a 0x48-byte object with vtable
`0x6631ef0`. Type 5 is the branch at `0x18374e`: it reads the resource
`[rdx+8]`, sets `r15/rbx`, and calls `0x1851d0` at `0x183767`. So the copy
variant is the **type-5 command**; the dispatcher's type 3 is a different
resource-cache command. The `[+0x28]` element type 3 seen on the object is the
element/record type, set by the title's command builder, not the dispatcher
opcode.

**The descriptor.** `0x1851d0` receives `rdi=[rdx+8]` (the resource). On a cache
miss it allocates 0x48 bytes with the allocator type `3` (`0x1852b6`) and calls
the copy ctor `0x1854d0`: vtable `0x66314b0`, `[+0x30]=rdi` (resource),
`[+0x38]/[+0x3c]` = `0x100`/`1` (or `0x185fc0`'s size when `[rdi+0x10]` is
nonzero), `[+0x40]` the float. The copy destination is the descriptor element
`+0x18`.

**Any HLE result?** No. The dispatcher's condition is the title command type
`[rdx]`; the resource pointer `[rdx+8]` is the title's command record. The copy
handler's cache keys (`0x185400`/`0x185450`) read title resource fields, not an
HLE return. This is unconditional title content (a type-5 command in the render
stream). No mapping is changed.

**Named-deviation proposal only (not applied).** Two binary patch options on a
copy of the title image, both requiring approval:

- **A: dispatcher branch, narrow.** Site `0x18374e`, bytes
  `c5 fa 10 94 24 b0 00 00 00` -> `e9 d0 ff ff ff` (`jmp 0x183723`, the
  post-command return). Effect: the dispatcher's type-5 command is ignored and
  no copy object is built. Risk: only the `0x1836d0` path is covered; the
  `0x456...` type-5 paths still call `0x1851d0`, and every dispatcher type-5
  command loses its upload.
- **B: handler entry, complete.** Site `0x1851d0`, bytes
  `41 57 41` -> `31 c0 c3` (`xor eax,eax; ret`). Effect: every caller gets
  null, the copy ctor never runs, and the object's vtable is not overwritten.
  Risk: callers that store the result without a null check (the `0x456...`
  sites) may fault elsewhere; all type-5 uploads are skipped.

Focused test for either: run the patched copy, confirm `+0x13360a3` is gone,
confirm `0x1854d0` is never entered/the copy destination is unchanged, and
compare the present/draw counters and a resource-content read against the
unpatched run; for B also assert the `0x456...` callers handle null. Not
applied; the unpatched run is unchanged. The plane pass and the depth readback
`found=0` stay separate.

## Run 197-199: the copy destination is title data

**The container.** At the `0x1335a20` entry the object's `[+0x50]` is null
(`obj50=0`). The function builds it; the upload call at `0x1335be6` uses
`r15=[rsi+0x50]` as `arg1`, and the accessor `0x13367a0` copies the 0x20-byte
element at `[arg1+0x10]`; the destination is `element[+0x18]`, which is
`0xdfa139440` (the object). So the destination is the object, not a buffer
inside the resource. The object ctor `0x185570` initialises `[+0x50]=0`; the
container is title-built inside `0x1335a20`.

**The CPU backing.** The object's `[+0x58]` is `0xdf947f240`, the resource CPU
pointer the copy checks; `resource_at_title` is `None` for it, and for the
object and its `[+0x30]` sub-object. All are title `MEM_PRIVATE` allocations
(`0xdf6000000+0x212c7000`). The loader's host pointers/mappings are outside
these VAs, so the destination is not derived from a loader `Map`/placement. The
`[+0x48]` CPU-mirror flag is `0` (bit 2 clear; `0x1335b3c` takes the non-mirror
path), so the title did not build a mirror for this entry. A second data
breakpoint (DR1) on `[+0x50]` caught only the copy itself (`VCRUNTIME140`
writing `0x3f8000003f800000` over the object and `[+0x50]`); the container was
already built before it.

**Conclusion.** The destination is purely title data and wrong: the container
element `+0x18` points at the object instead of the resource's CPU buffer
(`[+0x58]`, a title VA). There is no loader CPU pointer or mapping in the
chain, so no HLE mapping fix applies. The title patches A/B are not applied
(they would drop every type-5 upload); any future patch must be minimal and
comes only after this destination trace. The plane pass and the depth readback
`found=0` stay separate.

## Run 201-202: the minimal copy-size deviation

**Why the destination load is not the site.** The destination load is
`0x550e343` (`48 8b 5b 18`, `mov rbx,[rbx+0x18]`). At the fault it yields
`dest=0xdfa13e560`, a resource buffer, not the object. The object is
`0xdfa13f440`, `+0x8e0` later. The copy ctor `0x1854d0` takes the
`[rdi+0x10]==0` default: `[+0x38]=0x100` (float4s), `[+0x3c]=1`, so the first
copy writes `0x1000` bytes from `0xdfa13e560` and runs into the object at
`+0x8e0`. Pointing the destination at `[rsi+0x58]` (a different resource,
`0xdf947f240`) would not fix the overrun; the minimal site is the default size.

**The named deviation.** `IMAGE-PATCH` (new `hle/image_patch.rs`) is a
byte-checked, env-gated table. The one entry:
`id=av-copy-size-8e`, site `0x185560`, original `b8 00 01 00 00`
(`mov eax,0x100`), patched `b8 8e 00 00 00` (`mov eax,0x8e`, 0x8e0 bytes), env
`RIPTIDE_PATCH_AV_COPY_SIZE`, effect "the default copy size stops before the
object", removal "when the fault descriptor [+0x10] is nonzero (the 0x185fc0
size path) or the buffer size is known from the resource". The apply refuses
and logs on any byte mismatch; it logs `IMAGE-PATCH applied id=... site=...
original=... patched=... effect=... removal=...` on success.

**Test.** Run 201 (with the AV hooks): `IMAGE-PATCH applied`, the copy ran
(`AV-DEST-LOAD ... out0=0x10000008e`, the copy object exists), `+0x13360a3` is
gone, and a new wall appears at `+0x515b037` (`info0=1`). Run 202 (clean,
patched): `presents=118`, `draws=355` (baseline 179: 123/370), the old AV is
gone and the new wall is `+0x515b037`; the type-5 upload still runs and the
counters advance. The fixed `0x8e` is the fault buffer's size, so a
zero-descriptor resource with a different buffer could be under-copied; the env
gate keeps it opt-in. Plane pass and the depth readback stay separate.

## Run 201-203: the new wall is separate, and the size is the object boundary

**The new wall.** `+0x515b037` is inside `0x515af00..0x515b128`, a hash/bucket
insert: `mov [r10-0x10], rcx` with `r10=0x11f21394e0`, so the write to
`0x11f21394d0` faults (`info0=1`). `rsi=0xdfa1394e0` is the object plus 0xa0
(the hash header), not the copy destination. With the diagnostic hooks run 203
hit a different hash site, `+0x538d738`, whose `r10`/`info1` are title-image
addresses (`+0x9e30740`/`+0x6639ac8`, read-only). Both are bucket inserts on
invalid bucket bases (one host-like/unmapped, one image const), **not** the copy
destination `0xdfa13e560` or its buffer; the shortened copy does not write the
object or its hash. The new wall is separate from the copy, not missing copy
data.

**The size.** The destination load yields `dest=0xdfa13e560`; the object is at
`+0x8e0`. The words before `dest` are `[dest-0x10]=dest`, `[dest-8]=0`; the
object's `[0]` is `0xdfa139bc0`. The ctor's `[+0x38]=0x100` float4s,
`[+0x3c]=1` (the title expects 0x1000 bytes) because the resource descriptor
`[+0x10]` is zero. `0x8e0` is the object boundary, not a proven buffer length;
the `0x8e` constant is the boundary's float4 count and can under-copy a larger
buffer. The deviation text now says so.

**Long-term option (proposed, not applied).** A hook at `0x1854d0` (or the copy
routine) that sets `[+0x38]`/`[+0x3c]` from the destination allocation's float4
count in the loader's memory model, or a resource property that makes
`[+0x10]` nonzero so `0x185fc0` computes the size. The hook is cleaner: actual
length, no title constant, every type-5 upload preserved. It needs approval.

**Deviation posture.** `av-copy-size-8e` stays off by default (`RIPTIDE_PATCH_AV_COPY_SIZE`),
byte-checked (refuses on mismatch and logs), and has a table test
(`the_av_copy_size_deviation_is_well_formed_and_off_by_default`). The plane pass
and the depth readback stay separate.

**Post-merge confirmation (run 204).** After merging origin/master, the same run
with RIPTIDE_PATCH_AV_COPY_SIZE=1 logs IMAGE-PATCH applied, loses the old
+0x13360a3 wall, hits the same separate +0x515b037 bucket insert, and records
presents=126 draws=379. The deviation's site is unchanged by the merge.

## Run 204-209: the new wall is separate, and 0x8e0 is not the buffer length

**Correction.** The run-201-203 note called 0x8e0 the object boundary. Runs
205-209 show it is not: the AV object (the one whose `[+0x30]` is the copy
object) has been at dest+0xd20 (run 208) and dest+0xee0 (run 200), so 0x8e0 is
a conservative stop below the object, not a measured buffer length.

**The new wall is a separate hash insert.** With the 0x8e deviation, the first
fault is `+0x515b037` inside `0x515af00..0x515b128`: `mov [r10-0x10], rcx`
where `r10-rsi=0x3f8000000`. The bucket pointer `rcx` is the title-image
address `0x7ff896249ac0` (`+0x6639ac0`), whose first dword is `0x3f800000`
(1.0f); the node `rsi=dest+0xdc0` has `[rsi]` equal to the same address and
`[rsi+0x48]=0x10000008e` (the copy element size), so the node is the AV
object's field, not a hole in the destination buffer. With size 0xee (run 208)
or 0xde (run 209) the old `+0x13360a3` AV returns at `rsi=0xdfa139440` =
dest+0xd20. The short copy stops before that object and exposes its bad bucket
array; it is not missing destination bytes. A full 0x100-size copy into a host
scratch (run 206) moved the wall to `+0x538d68e` with `rsi=dest`, showing the
title also hashes the buffer, but the first wall with the real short copy is
the AV object's table.

**The size.** The title expects 0x100 float4s (0x1000 bytes) from the
zero-descriptor default; the AV object starts at dest+0xd20, so the copy must
stop below it. 0x8e (0x8e0) is safe but under-copies; 0xde/0xee hit the object
and restore `+0x13360a3`. The destination allocation length is still not in the
title's resource object `res30` (`[+0x10]=0`, `[+0x1c]=2`,
`[+0x20]=0xdf9726690`); the buffer length is not proven. The long-term fix is a
hook at `0x185535`/`0x185560` that takes the size from the destination
allocation's float4 count. Forcing `[+0x10]` nonzero is not cleaner: `0x185fc0`
reads `[+0x10]` as a format (`cmp 2` at `0x1860db`) and computes a texture size,
not a buffer length.

**Deviation.** `av-copy-size-8e` stays off by default
(`RIPTIDE_PATCH_AV_COPY_SIZE`), byte-checked, and recorded with the corrected
effect/removal text. Runs: 204 post-merge presents=126 draws=379; 207 (0xee)
presents=119 draws=355; 209 (0xde) presents=130 draws=391; 0xde/0xee end at the
old `+0x13360a3`, and 204 ends at the separate `+0x515b037`.
## Run 210-216: the copy block ends at the SBA page; the AV object is a separate page

**The allocation.** The destination is in SBA page `0xdfa138000`; the page
header at `dest & !0xfff` is `0x390800025fc0` (low 16 bits `0x5fc0`, flags
`0x3908`). The AV object is in the next SBA page `0xdfa139000`; its header is
`0x398800095fc0` (magic `0x5fc0`, flags `0x3988`). The two are separate 4 KiB
SBA pages, not one block. The destination block ends at `0xdfa139000`, so its
usable length is `0x8e0` bytes (`0x8e` float4s); the `0x1000`-byte default
crosses the next page header and the independent object.

**The dynamic hook.** `hle/copy_size.rs` (id `av-copy-size-page`, site
`0x550e343`) reads the SBA page header, requires magic `0x5fc0`, and sets the
copy object's size to `(0x1000 - (dest & 0xfff)) / 0x10` and count 1; it is
enabled only by `RIPTIDE_DYNAMIC_COPY_SIZE`. The ctor sites `0x185535`/
`0x185560` cannot see the destination (only the resource, whose `[+0x10]` is
a format, not a length), so the hook is at the destination load where `dest`
and the copy object are both live. Run 216: `COPY-SIZE applied ... size=0x8e
old=0x100`, the old `+0x13360a3` AV is gone, and the first wall is the
separate `+0x515b037`; `presents=122 draws=367`. Run 215 (inline page check)
gave the same size and wall (`presents=130 draws=391`). The fixed deviation
`av-copy-size-8e` stays off by default and now records the page remainder; it
is the fallback, not the fix.

**Overrun evidence.** The object-offset size `0xd2` (`0xd20`) crosses into the
next page and the first fault moves to `+0x515acf5` (`info1=0x18`, read of
`[0+0x18]`); `0xde` (`0xde0`) and `0xee` (`0xee0`) restore the old
`+0x13360a3` AV. The destination redirect to the object's `+0x58`
(`0xdf947f240`, a separate allocation, backing 63783 vs 63987) moved the wall
to `+0x538d68e`, so the destination pointer is not the fix.

**The object's init path.** The object at dest+0xd20 has vtable `0x658da80`;
it is constructed by `0x185570` (called from `0x184f2f`), which zeroes
`+0x10..+0x20` and `+0x50..` and sets `+0x30` to the copy object and `+0x58`
to `0xdf947f240`. The caller then runs `0x1856d0`, which links the object into
the container's list at `container+0xa0` (writes object `+0x10`/`+0x18` and
`container+0xb0`). At the destination-load hook the object's `+0x10`/`+0x18`
are still 0, and its `+0xa0` is the map/list sub-object (vtable `0x6631b10`).
The fault insert is `0x515ae70 -> 0x515af00` on `container+0x18` with the
static sentinel `0x6639ac0`; the list/tree is empty and the insert
dereferences the sentinel or a null root. The under-copy does not leave it
uninitialized: the object is in the next SBA page and the `0x8e` copy ends at
`0xdfa139000` before that page header. The real fix is the object/list
initialization (`0x1856d0`) or skipping the insert for an empty list, not the
copy size.
## Run 217-221: the link is called but object vt8 faults before it

**The link call.** `0x1856d0` is called for our object
(`LINK-object-init container=0xdf9480f40 object=0xdfa139440 flags=0x1`,
object vtable `0x658da80`). For the 30 earlier objects the link block
executes (`LINK-object-link`: object `+0x10` = old head, `+0x18` =
`container+0xa0`, `container+0xb0` = object). Our object is the last init and
has no link log.

**The gates.** `LINK-GATE gate-vt10` shows object vtable `+0x10`
(`0x1858e0`, `[object+0x60]!=0`) passes: `object+0x60=0xdfa1394a8`, `al=1`.
`LINK-GATE gate-vt48` shows container vtable `+0x48` (`0x4584360`) passes
(`al=1`). `LINK-GATE object-vt8` shows object vtable `+8` (`0x186170`) is
entered (`object=0xdfa139440`, `+0x10/+0x18=0`, `+0x60=0xdfa1394a8`), and there
is no `gate-vt8` return log: the first AV is `+0x515b037` inside that call.
The link block at `0x185761` is after the vt8 call, so it never runs:
`+0x10/+0x18` stay 0 and `container+0xb0` stays the previous head
(`0xdf9ae91d0`, then `0xdfa0119b0` after the vt48 call).

**Which step sets the list head.** The explicit link in `0x1856d0` at
`0x185761` writes `container+0xb0 = object`, `object+0x10 = old head`,
`object+0x18 = container+0xa0` (the list sentinel). It is part of the
**type-5 command's object registration** (`0x184f2f -> 0x1856d0`), not the
type-5 copy (`0x550e2d0`/`0x550e343`). The object's `+0xa0` is its list/map
sub-object (init log `0xdfa1394e4`, later vtable `0x6631b10`); object vt8
(`0x186170`) performs the registration insert before that link, and the insert
uses the static sentinel `0x6639ac0`.

**Named limitation (title-side).** `object-registration-order`: the type-5
command calls object vt8 (`0x186170`) before the container link
(`0x1856d0 @ 0x185761`); vt8's insert at `0x515ae70/0x515af00` faults on the
unlinked object/list (bucket pointer is the empty-list sentinel). The gates are
title fields and vtables (`+0x60`, container `+0x48`, object `+8`); there is no
HLE-visible condition. The dynamic copy size (page remainder `0x8e`) is applied
and the old `+0x13360a3` AV is gone; the copy is not the gate.

**Minimal patch evaluation (not applied).** (a) Reorder the link block
(`0x185761..0x185787`) before the vt8 call (`0x185738`): it sets
`object+0x10/+0x18` and `container+0xb0` before the insert. This is a
control-flow rewrite, not a single fixed-byte deviation, and needs a test to
see whether vt8's insert then succeeds. (b) Skip the insert when the bucket
pointer is the sentinel `0x6639ac0` (`0x515af00`/`0x599a6e`): it avoids the AV
but leaves the object unregistered. (c) Initialize the container head from the
loader at the copy hook: the copy hook precedes the link init, but the loader
does not have the container pointer in a named field, so it is not viable
without more tracing. Recommendation: evaluate (a) as a named deviation after
approval; do not apply it blindly.

**Trace hygiene.** Runs 219/220 with a hook on the `0x599a6e` call site exited
`0x80000003` (an unhandled breakpoint from nesting an int3 hook on a call
target); the call-site hook was removed. Run 221 with the 15-hook trace is
stable: `COPY-SIZE applied ... size=0x8e old=0x100`, `presents=123 draws=370`,
and the same `+0x515b037` wall.
## Run 222-224: flags do not reorder the link; prelink does not fix the insert

**Flag trace.** `0x1856d0` tests the registration flags only once, at
`0x185789` (`bt ebx,8`, after the link). There is no flag branch before the
object vt8 call at `0x185738`, so no flag value links before vt8. The creation
site for our object is `0x1847d8` (`LINK-CREATE rcx=0xdf9480f40 rdx=0xa
flags=0x1 caller=game_scarlett_master.exe+0x1847d8`); the other creation sites
(`0x5b132d3`, `0x5b1337b`, `0x5b13440`) pass `0x500`. The flag is the fourth
stack argument at `0x184eb0` (`[rsp+0x28]` at entry, `stack28=0x9200000001`)
from the type-5 command; it is title-side and does not change the link order.
The loader has no HLE resource/command property that sets it. In run 222 the
`flags=0x1` object did link after vt8 returned (`LINK-object-link`,
`contB0=object`) and the first wall moved to `+0x538d738`; in runs 221/224 vt8
faulted before the link. The order is fixed; the insert result is
heap/timing-dependent.

**Prelink test (negative).** `RIPTIDE_PRELINK` at `0x185738` executes the
`0x185761` link block before vt8: `PRELINK object=0xdfa139440
head=0xdf9ae91d0 sentinel=0xdf9480fe0`, `obj10=head`, `obj18=sentinel`. The
insert still faults at `+0x515b037` (`info1=0x11f21394d0`); run 224
`presents=122 draws=367`. The container head is valid but the insert does not
use it.

**The sentinel.** The fault insert's bucket pointer is the static title-image
sentinel `0x6639ac0` (the empty bucket array). The container list sentinel is
a different heap object (`container+0xa0`, `0xdf9480fe0`). The insert expects
the node (`object+0xA0`) to belong to the table it is given; the node is not
in that table, so the bucket index is computed from a foreign node and the
write faults. The container head being zero or the list sentinel does not
satisfy the insert. A minimal fix would skip the insert when the node is
outside the table (or register the node in that table), not reorder the
container link.

**Status.** The dynamic copy-size hook stays (page remainder `0x8e`). #500 is
draft.
## Run 232-235: the insert is legitimate; the copy overwrote its bucket array

**The insert's table and node range.** At the `+0x515b037` fault the insert's
out record (on the caller stack) is `bucket=0xdfa138fb0`, `begin=0xdfa138720`
(=dest), `end=0xdfa139720` (=dest+0x1000). The node is `0xdfa1394e0`, which is
inside `[begin,end)`: `foreign=false`. The node's first qword is the static
title-image value `0x7ff896249ac0` (`+0x6639ac0`, first dword `0x3f800000`);
it is the node's empty metadata, not a foreign-node marker. The insert assumes
the node lies in `[begin,end)` and that the bucket array at `out+0x10` is a
valid array. Here the bucket array is `dest+0x890`, the page end minus 0x50,
and the 0x8e0 copy wrote over it, so its bucket metadata is resource float
data (1.0f) and the computed bucket is huge. The range check is not the
condition that fails; a "skip foreign node" guard would skip nothing.

**The fix.** The copy must stop at the table bucket array: `dest+0x890`, i.e.
the page end minus 0x50, or 0x89 float4s. `hle/copy_size.rs` now has
`TABLE_RESERVE=0x50` and `float4s = (0x1000 - (dest & 0xfff) - 0x50)/0x10`;
the fixed deviation is renamed `av-copy-size-89` (`b8 89 00 00 00`, 0x890
bytes) and stays off by default. The insert itself remains untouched and every
legitimate insert runs.

**Test.** Run 234 with the fixed 0x89 patch and run 235 with
`RIPTIDE_DYNAMIC_COPY_SIZE` both log the 0x89 size; the old `+0x515b037` fault
is gone and the first wall moves to `+0x538d68e`. Run 235:
`COPY-SIZE applied ... size=0x89 old=0x100`, `presents=109 draws=328`. The
object is registered by the insert (no skip); the next wall is the separate
`+0x538d68e` insert. The insert guard/prelink probes were disproven and are
not part of the fix.

**The sentinel.** The insert does not expect the container head to be the
static sentinel `0x6639ac0`; that value is the node's current metadata. It
expects the bucket array (at `dest+0x890`) to be intact; preserving that array
is the fix.
## Run 234-235: the next wall is the table erase, not the copy size

With the 0x89 copy the `+0x515b037` insert fault is gone. The first AV is
`+0x538d68e` inside `0x538d410..0x538d6b4`, a hash erase/unlink:
`rsi=rdx=0xdfa138720` (the table begin and destination), `rax=0xdfa138fb0`
(`dest+0x890`, the bucket array), `rbp` negative, and the fault is
`and dword [rax + r9*4], ecx` with an underflowed node index (`r9` derived
from the node's metadata/index). It is the same table/buffer (`begin=dest`,
`bucket=dest+0x890`) but a different operation (erase), not the copy
destination write.

The 0x89 copy preserves the bucket array; the erase's node index underflows
because the node at the table begin carries resource data / inconsistent
metadata. It is not caused by the 0x89 under-copy: a different copy length
would not fix the erase, and the exact copy length remains `0x89` (0x890
bytes = page end minus the `0x50` table reserve). The first offender is the
erase's node-index computation at `+0x538d68e` on the node at `dest`
(`0xdfa138720`); the next fix is the table/node initialization, not the copy
size. Runs 234/235: old `+0x515b037` gone, next `+0x538d68e`,
`presents=119/358` and `109/328`.

**Status.** The 0x89 fix and the dynamic copy-size hook stay; the insert is
untouched. #500 is draft.
## Run 236-237: the erase uses the table node at dest; the copy overwrote its header

**Table layout.** The node stride is 0x10 (`index = (node - begin) >> 4`). The
erase out record is `begin=0xdfa138720` (=dest), `end=0xdfa139720`
(=dest+0x1000), `bucket=0xdfa138fb0` (=dest+0x890). The bucket array (0x50
bytes) sits inside the node range; the 0x89 copy fills the nodes before it and
preserves the bucket array. The node at `dest` (index 0) is the table's first
node/sentinel.

**The erase node.** At `+0x538d68e` the erase's node is `0xdfa138720` (dest).
Its header is `node0=0x3f8000003f800003`, `node8=0x3fffffffffffffff`,
`node10=0x3f8000003f800000` - resource float data, not a table node header.
`rbp=0xffffffffffffff3` and `r9=0x100000000000000`: the node index underflows
because the header is not a valid node. The node is the lookup result at the
table begin, not a node initialized by the insert; its membership is invalid.
The erase is a different operation on the same table/buffer, not the copy
destination write.

**Intent and init/isolation.** The alias is intentional for the table storage:
the copy payload is the node array, and the bucket array is the tail at
`dest+0x890`. The copy must leave the table node header at `dest` intact (or
the header must be initialized after the copy). The init step is the table's
sentinel/node-header initialization after the copy; a loader-side variant is a
named preserve hook (`av-node-header-preserve`: capture the 0x10 bytes at dest
at `0x550e343` and restore them before the erase at `0x538d410`). Destination
isolation is not the fix: run 213 redirected the copy to `0xdf947f240` and
still reached the same `+0x538d68e` erase wall.

**Status.** The 0x89 copy and dynamic hook stay; the insert is untouched;
runs 236/237 record `presents=111 draws=334` and the same `+0x538d68e` wall.
#500 is draft.
## Run 238-243: the table sentinel header is 0x20; the next wall is another table

**The header.** Before the copy, the table node/sentinel at `dest` holds
`[dest]=dest+9` (`0xdfa138729`), `[dest+8]=dest+8` (`0xdfa138728`),
`[dest+0x10]=0xdfa0119b0` (owner/table), `[dest+0x18]=dest+0x10`
(`0xdfa138730`). The sentinel header is 0x20 bytes, not 0x10. The payload
therefore starts at `dest+0x20`; the shifted copy length to the bucket array
(`dest+0x890`) is 0x87 float4s (0x870 bytes), not 0x88.

**Shift test.** Run 243 shifts the destination by 0x20 and uses size 0x87:
`COPY-SHIFT dest=0xdfa138720 shifted=0xdfa138740 size=0x87`. The sentinel
fields at +0x10 are preserved, but the erase still faults at `+0x538d68e`
because its unlink writes the key/value floats into node0/node8 and computes a
negative index from the key. The copy shift alone does not fix the erase.

**Restore test.** Run 242 captures the pre-copy 0x20-byte header and restores
it at the erase entry: `HEADER-RESTORE dest=0xdfa138720 new0=0xdfa138729
new8=0xdfa138728 new10=0xdfa0119b0 new18=0xdfa138730`. The dest table's erase
now passes; the next wall is the same erase function on a different table:
node=0xdf9ff0fe0, begin=0xdf9ff0c80, end=0xdf9ff1c80, bucket=0xdf9ff1010,
node0=0x6, node8=0xffffffffffffff, node10=0x3787001a5fc0, rbp negative and r9
underflowed. The next offender is that table's node/key, not the copy
destination.

**Status.** The 0x89 dynamic hook remains the baseline; the 0x20 shift (0x87)
and the 0x20 restore are env-gated probes. The table sentinel must be preserved
or initialized with its 0x20-byte header; the payload starts after it. #500 is
draft.
## Run 244: the 0x20 restore fixes the type-5 table; the next tables are other container kinds

After the 0x20 restore passes the type-5 table's erase, the next `+0x538d68e`
wall is the same erase function on a different container:
`0xdf983c440..0xdf983d440`, `bucket=begin+0xB70`, node `0xdf983cc40`,
`begin0=0x7ff8962414a8` (title vtable `0x66314a8`), `begin8=0xd00000001`,
`begin10=0`, `begin18=0x200000000`, `node0=0xdf983ccf6`,
`node8=0xffffffffffffff`, `node10=0x7ff896242ee0` (a vtable). The second table
from run 242 (`0xdf9ff0c80..0xdf9ff1c80`, `bucket=begin+0x390`, node
`begin+0x360`, `node0=0x6`, `node8=0xff..`, `node10=0x3787001a5fc0`) is
likewise a different node kind, not the type-5 0x20 sentinel.

These tables begin with a vtable/pointer node, not the self-link/owner sentinel
of the type-5 table (`[begin]=begin+9`, `[begin+8]=begin+8`,
`[begin+0x10]=owner`). The type-5 copy destination is `0xdfa138720`; it does
not touch these tables. Their erase lookup matched a non-member/free node, so
the node index underflows. The invariant is that a valid hash node must belong
to the table's node array and match the table's node class; the type-5 table's
sentinel is the 0x20 header, while the other containers have vtable/pointer
nodes and need their own constructor/iterator init.

**Generalization.** Classify by `[begin]`: the type-5 table gets the 0x20
sentinel/payload design (payload at `dest+0x20`, size `0x87`, or the 0x20
restore); vtable-node containers get their own node/iterator init. Do not
apply the 0x20 restore to every table. The 0x89 dynamic hook remains the
baseline; the 0x87 shift and 0x20 restore are type-5 probes.
## Run 242-245: the other tables are resource/copy containers, not hash tables

The second table (`0xdf9ff0c80..0xdf9ff1c80`, `bucket=begin+0x390`) and the
third (`0xdf983c440..0xdf983d440`, `bucket=begin+0xB70`) begin with
vtables/pointers, not the type-5 sentinel: `begin0=0x7ff8962414a8` (title
`0x66314a8`, the copy-resource class), `node10=0x7ff896242ee0` (a vtable), and
headers such as `node0=0x6`, `node8=0xff..`, `node10=0x3787001a5fc0`. Their
node layouts and bucket offsets differ from the type-5 table. The type-5 copy
destination is `0xdfa138720`; it does not touch these tables. The lookup/erase
returns a node because the table object is a resource/copy container, not a
hash table; the "node" is an object field (pointer/vtable), not a free hash
node.

The title's free/empty skip is `cmp ecx,3; jb 0x538d697` at `0x538d454` (the
packed node metadata below 3). It is not taken because the object field's
metadata is huge (>3), so the erase treats it as a live node and the index
underflows (`rbp` negative, `r9` huge). The class is title-side: the vtable
`0x66314a8` is the copy-resource class set by the copy constructor `0x1854d0`;
no HLE flag or resource field selects it. Named limitation:
`resource-container-class-mismatch`.

**Minimal patch evaluation (not applied).** (P1) At `0x538d410`, check the
table object's class/vtable and skip the erase for resource/copy containers;
this is the narrow class check. (P2) At `0x538d454`, treat non-node metadata
(>3) as free/invalid and take the skip path; broader and may hide real nodes.
Both are title-side; P1 is preferred only after the container class is proven.
The type-5 table keeps the 0x20 sentinel/payload at `dest+0x20` (0x87) or the
0x20 restore; vtable containers need their own init, not the 0x20 restore. The
0x89 dynamic baseline stays.
## Run 246: P1 resource-class skip is defined and byte-checked, but the generic erase entry does not expose the class

**P1.** Site `0x538d410`, prologue bytes
`41 57 41 56 41 55 41 54 56 57 55 53`; the resource/copy class vtables are
`0x66314a8`, `0x66314b0`, `0x6631250`. The correct skip is the function's
`ret` at `0x538d539` with `RAX=0` and the out fields `+0x30/+0x38` zeroed.
The named deviation is `resource-container-class-mismatch`
(`hle/resource_container.rs`, env `RIPTIDE_SKIP_RESOURCE_ERASE`), byte-checked
against the 12-byte prologue; the focused test
`only_the_resource_vtables_are_classified` passes.

**Run 246.** With `RIPTIDE_PRESERVE_HEADER` and
`RIPTIDE_SKIP_RESOURCE_ERASE`, the generic erase entry checks all show
`table=0xdf94730f0` and a small/zero `begin` (`0xa0f0`, `0x0`, ...), class
`0x0`: `resource=false`, no `RESOURCE-ERASE-SKIP`. The first wall is
`+0x258b000` (`info1=0x0`, a null write), earlier than the resource erase;
counters `presents=53 draws=154`. The `out+0x18` begin used by the probe is
not the resource table for these calls, so P1 does not classify the resource
container at this entry. The real class check needs the resource call site's
table object/vtable, not the generic erase out record.

**Status.** The probe is env-gated and off by default; real hash-table erases
were not skipped (all checks `resource=false`), and the type-5 0x20 restore
still passes its table in runs 242/244. Named limitation:
`resource-container-class-mismatch`; removal when the title's erase path
distinguishes container classes or the HLE exposes the container kind. The
0x89 baseline and the type-5 0x20/0x87 design stay.
## Run 247-248: the wrapper class check does not expose the resource vtable

The erase wrapper `0x538d330` receives the container in `rcx`, builds
`r14=rcx+0x18` as the erase table, and calls `0x538d410`. The new hook at
`0x538d330` checks `[rcx]` (run 247) and then `[rcx+0x18]` (run 248):

- Run 247: `container=0xe0fe730d8`, `vtable=0x101791c20`, `resource=false` for
  every check; no `RESOURCE-ERASE-SKIP`; the first AV is `+0x538d68e`;
  `presents=81 draws=241`.
- Run 248: `container=0xdf94730d8`, `[container+0x18]` is
  `0x0`/`0xc000...`/`0x9000...`; `resource=false`; no skip; the process exits
  `0x80000004` (unhandled single-step), `presents=52 draws=154`, with no
  `EXCEPTION first`. The wrapper hook is unstable at this hot site.

The resource class `0x66314a8` is in the generic erase's out begin (the
table metadata), not in the wrapper's container/table fields. Moving the check
to the wrapper therefore does not identify the resource erase; the correct
class check would have to run after the generic erase's out record is filled,
or at the caller that builds that record. The probe stays env-gated/off; the
named limitation `resource-container-class-mismatch` remains. The 0x89
baseline and the type-5 0x20/0x87 design stay.
## Run 249: the class point is 0x538d477; the trampoline runs real erases but no resource skip

The out record is filled by the `call 0x515b130` at `0x538d46f`; on return at
`0x538d477` the class is available as `begin = [rbx+0x18]`, `class = [begin]`.
The trampoline at `0x538d477` (5-byte E9, 125-byte page at `0x7ff8afc10000`)
checks that class against `0x66314a8`/`0x66314b0`/`0x6631250`; on a match it
increments the skip counter and returns null through the function epilogue
`0x538d529`. The normal path executes the original `mov [rbx+0x30],r12;
mov eax,[rsi+8]` and resumes at `0x538d47e`.

Run 249 (`RIPTIDE_RESOURCE_ERASE_TRAMPOLINE` + preserve + dynamic) installs the
trampoline and reports `skips=0 normals=29`: real erases ran through the normal
path, no resource class matched at this point. The first AV is `+0x185048`
(`info1=0x9`), `presents=absent draws=0`. The class point is exact, but the
observed early erases do not carry the resource class at `[begin]`; the
resource erase is not reached before `+0x185048`, or its class appears at a
different point. The trampoline is env-gated/off and not a stable fix yet;
stop here rather than guessing. The 0x89 baseline and the type-5 0x20/0x87
design stay.
## Run 242-249: the faulting node is not the copy-resource class; the table begin is

At the resource-table erase, the table begin carries the resource class but the
node does not:

- Table `0xdf983c440`: `begin=0xdf983c440`, `[begin]=0x7ff8962414a8` = title
  `0x66314a8` (copy-resource class). Node `0xdf983cc40`:
  `[node]=0xdf983ccf6` (a pointer), `[node+8]=0xffffffffffffff`,
  `[node+0x10]=0x7ff896242ee0` = title `0x6632ee0` (a different vtable).
  The node's first qword is not `0x66314a8`/`0x66314b0`/`0x6631250`.
- Table `0xdf9ff0c80`: node `0xdf9ff0fe0` has `[0]=0x6`,
  `[8]=0xffffffffffffff`, `[0x10]=0x3787001a5fc0` (not a title vtable).

So the class is in the table begin, not the faulting node. The node is a
different container/map node (its `+0x10` is another vtable `0x6632ee0` or an
uninitialized pointer), while the generic erase expects the 2-bit hash-node
metadata and a node from the table's node array. A node-class skip would not
match; the table-begin point `0x538d477` is the correct class point, but in run
249 the resource erase was not reached before `+0x185048` (the trampoline
reported `normals=29`, `skips=0`). The node/table class mismatch is named;
stopping rather than guessing. The 0x89 baseline and the type-5 0x20/0x87
design stay.
## Run 250-251: the true baseline wall is +0x538d68e; the caller is the container table

**Baseline.** Run 250 (dynamic env, no `RIPTIDE_AV_ENTRY`) does not install the
dest-load hook, so the 0x89 size is not applied and the old `+0x13360a3` AV
returns (`presents=119 draws=358`). Run 251 (`RIPTIDE_DYNAMIC_COPY_SIZE` +
`RIPTIDE_AV_ENTRY`, all erase probes off) logs `COPY-SIZE size=0x89` and the
true first wall is `+0x538d68e` (`presents=111 draws=334`). The probe's
`+0x185048` is an artifact of the erase probes, not the baseline.

**The caller.** The generic erase `0x538d410` is called only from the wrapper
`0x538d330` (`0x538d367`/`0x538d3df`). The wrapper has no E8 caller and no
absolute vtable slot in the title image; it is reached through the container's
vtable. In run 247 the container is `0xe0fe730d8` (`vtable=0x101791c20`, a host
pointer), and its `+0x18` table is the copy-resource object `0xdf983c440`
(vtable `0x66314a8`), not a hash table. The type-5 registration path
(`0x184f2f -> 0x185570` ctor -> `0x1856d0` -> object vt8 `0x186170`) builds and
stores the copy resource; the container later erases that table as if it were
a hash table. The first wrong object/class is the container's `+0x18` table
field holding the copy-resource object (`0x66314a8`); the container expects a
hash table. The container vtable is host (`0x101791c20`), so the construction
may be HLE-visible, but the type-5 registration is the path that stores the
copy resource. Stop patching the erase; the next trace is the loader/container
construction at `0x101791c20` and the type-5 registration.

**Status.** The 0x89 baseline and the type-5 0x20/0x87 design stay; the erase
probes are off. #500 is draft.
## Run 252: the container is a title hash table; container+0x18 is not the copy resource

At the wrapper `0x538d330` the first containers are `0xdf94730d8` with
`container_vtable=0xd01591c20` (module unknown; region
`0xdf6000000+0x21f8d000`, `MEM_PRIVATE`), and `container+0x18` is
`0x0`/`0xc000...`/`0x9000...`, not the copy resource. The vtable slot scan for
`0x538d330` is 0; the wrapper is reached indirectly, and the vtable is a
title-heap/console copy, not a module export. In run 247 the same wrapper saw
`container=0xe0fe730d8` with `vtable=0x101791c20` (a host pointer), so the
container vtable varies with allocation; it is a title object with a copied
heap vtable, not a stable HLE module object.

The copy-resource object `0xdf983c440` (vtable `0x66314a8`) is in the generic
erase's **out record begin**, derived from the node's `+0x10` table
(`0x6632ee0`/pointer), not from `container+0x18`. The premise that
`container+0x18` holds the copy resource is false for this run. The container
itself is a hash table; the first wrong object is the erase node's `+0x10`
table object / the out begin `0xdf983c440`, not the container. The wrapper
hook is unstable (`presents=52 draws=151`, no `EXCEPTION first`), so the erase
probe is not a fix. The class point `0x538d477` (out begin/class) remains the
correct table-begin check; the resource erase was not reached before the early
wall.

**Status.** The 0x89 baseline and the type-5 0x20/0x87 design stay; the erase
probes are off. The container type is not the wrong object here; the node/table
class is. #500 is draft.
## Run 254: the trampoline reaches the class (46 skips) and removes +0x538d68e, but the old AV returns

The trampoline's normal jump was fixed to an indirect `jmp qword ptr [rip+0]`
so the `EAX` from `mov eax,[rsi+8]` is preserved; the skip path uses the same
indirect jump with `RAX=0`. Run 254 installs it and reports `skips=46
normals=104031`: the faulting invocation is the same function, is seen at
`0x538d477`, and its resource class is derivable; the `+0x538d68e` erase is
gone. The first wall is now the old `+0x13360a3` (`presents=114 draws=343`):
skipping the 46 resource erases leaves the copy object's lifecycle/registration
broken, so the original AV returns. Real hash erases still ran
(`normals=104031`), but the resource skips are not safe.

The class point and the skip are correct mechanically; the erase is not
optional for the resource/copy object. The root cause remains the
table/node class mismatch (the copy resource stored where a hash table is
expected), not the erase itself. Stop skipping; the next wall with the probe is
`+0x13360a3`. The 0x89 baseline and the type-5 0x20/0x87 design stay.
## Run 256-257: the offscreen has content; presenting it yields a non-zero image

**Named limitation (erase).** The copy resource is stored where a hash table
is expected; the erase is required, so skipping it breaks the copy object's
lifecycle and restores `+0x13360a3`. The run survives ~114 frames before the
AV. The erase probes are off; the 0x89 dynamic and type-5 0x20/0x87 designs
stay.

**Offscreen readback (run 256).** With `RIPTIDE_READBACK_OFFSCREEN`, the last
offscreen target `0x1e52bf6b790` is non-zero: `nonzero=4147200` bytes,
`first_rgba=[0,0,0,255]`, `covered=[0,0,0,0]`,
`uncovered=[0,0,0,255]`. The presented plane is zero
(`D3D12-PRESENT image nonzero=0`). The UI draws target the two planes
(`0x1e12247e4c0`/`0x1e11f50d0a0`) and each is cleared to `[0,0,0,0]`; the
offscreen is a separate RT (`OMSetRenderTargets resource=0x1e52bf6b790`), not
the plane. The first zero/bypass is the plane clear plus the present copy
using the UI plane instead of the offscreen; the UI draw's source is not the
offscreen scene.

**Present the offscreen (run 257).** `RIPTIDE_PRESENT_OFFSCREEN` sets the
present copy source to `LAST_OFFSCREEN_TARGET`: `PRESENT-SOURCE source=<offscreen>`;
`D3D12-PRESENT image nonzero=4147200 equal=true hash=0xa374632a16076d25` before
the AV (`+0x538d68e`, frame 109, `presents=108 draws=325`). That is a
non-zero presented image (the offscreen), i.e. the first non-zero present.
The offscreen is opaque black (`RGB=0`, `A=255`), so the next fix is the scene
color/UI composite (make the offscreen color non-zero or composite the UI
scene onto it), not the present source. Exact fix tested: source =
`LAST_OFFSCREEN_TARGET` at the present copy (env-gated).
## Run 256-257: the offscreen is a coverage mask; the UI source is not the colour scene

The offscreen `0x1e52bf6b790` has `RGB=0`, `A=255` (nonzero=4,147,200),
`covered=[0,0,0,0]`, `uncovered=[0,0,0,255]`: it is an **alpha coverage mask**,
not the scene colour. The UI draws are 3-vertex fullscreen triangles targeting
the two UI planes (`0x1e12247e4c0`/`0x1e11f50d0a0`); each plane is cleared to
`[0,0,0,0]`, and the present plane is zero. The only logged root SRV for the
UI draw is the 3-vertex vertex buffer (`ROOT-SRV-UPLOAD`); no descriptor-table
SRV is logged, so the UI pixel source is a root SRV/black texture or a solid
black PS, not the scene colour. The present copy uses the UI plane, not the
offscreen.

The title's composite structure is therefore: offscreen coverage mask
(`0x1e52bf6b790`) and UI planes (`0x1e12247e4c0`/`0x1e11f50d0a0`) -> present;
the colour scene resource is not in the chain (or is the zero UI plane). The
mesh colour pass is missing or gated by the type-5/erase AV before the frame;
the UI composite is the only content before the AV, and it is black. The
present-offscreen diagnostic (`RIPTIDE_PRESENT_OFFSCREEN`) yields a non-zero
present (4,147,200 alpha) but RGB 0; the exact fix for a visible frame is the
scene colour pass (mesh/PS) or a correct UI SRV/colour composite, not the
present source. The diagnostic stays env-gated.
## Run 258-261: the UI/draw PS is a COLOR*tint pass; both factors are zero

**Draw sequence (run 258).** Each frame has three 3-vertex full-screen passes:
`#0/#1` to the offscreen `0xd5cd70000` (host target) with `dsv=20 rtv=28
vs=3035 ps=1983`, layout empty; `#2` to the same target with `vs=2619 ps=2873`,
layout POSITION/COLOR/TEXCOORD, `cull=3`; and `#3` to the UI planes
(`0x...a76e2d0`/`0x...c70d0b0`) with `dsv=0 rtv=28 vs=4481 ps=3237`,
`blend=true src=2 dst=6`, layout POSITION/COLOR/TEXCOORD. There are no mesh
draws (all draws are 3 vertices). The colour pass is present and runs before
the AV; it is not skipped.

**UI state (run 259).** `UI-STATE target=<plane> dsv=0 rtv=28 blend=true
src=2 dst=6 mask=15 ps_len=3237 ps_hash=0x2bdacc12c355f9c9 vs_len=4481
samples=0 texloads=0 loadinput=0 cbuffer=0 roots=[Some(Table{offset:0xb5dea0})]`.
The PS has no sample/textureLoad/loadInput/cbuffer in its DXIL (a tint/constant
pass), and the only root SRV is the 3-vertex vertex buffer (dim=1, first
`[e3,08,...]`). The UI source is not a scene texture.

**PS opcode.** The offscreen pass `ps-2873` disassembly (dumped offline) loads
the COLOR input and a tint CBV (`cbufferLoadLegacy` reg 2, then
`createHandleFromHeap`), multiplies them (`fmul`) and `storeOutput`s; there is no
texture sample. The UI PS 3237 has the same no-sample pattern in the DXIL scan.

**First offender.** `TINT-RESOLVE` (run 260) shows the tint CBV all zero:
`title=0x28ecff20` 96 bytes all zero, upload dwords all zero, `tint gpu=0x1fc78000
unreadable/not registered`. `RIPTIDE_TINT_FORCE` (run 261) writes red into the
CBV upload/title, but the offscreen stays `first_rgba=[0,0,0,255]` and the
present plane remains zero: the COLOR input is also zero, and `COLOR * tint`
is zero. The colour pass is present but black (zero COLOR and zero tint), not
missing or AV-gated. To get non-zero RGB, fix the title's COLOR input/tint
(vertex/constant data), not the present source. The present-offscreen
diagnostic stays env-gated; the 0x89 baseline and type-5 0x20/0x87 design stay.
## Run 262-263: VS 4481/PS 3237; the UI samples a 128-byte buffer, not the scene texture

**VS 4481 / input layout.** Input signature: POSITION (xyz), COLOR (xyzw),
TEXCOORD (xy), SV_InstanceID (x). Output: SV_Position, COLOR, TEXCOORD. The
bound input layout is `POSITION offset 0, COLOR offset 12, TEXCOORD offset 16`.
The 128-byte root buffer is a 16-byte header plus three 32-byte vertices:
positions `(-1,1,·)`, `(0,0,·)`, `(1,3,·)`; the COLOR at `+12` is `0` and the
TEXCOORD at `+16` is `0` for the entries. The VS does write COLOR/TEXCOORD; the
COLOR is zero.

**PS 3237.** The disassembly shows `loadInput` TEXCOORD (inputSigId 2), a
`dx.op.sample` of a texture handle obtained from the descriptor heap, `loadInput`
COLOR (inputSigId 1), `fmul` sample × COLOR, and `storeOutput`. The earlier
DXIL string scan was unreliable; the UI PS is a texture composite.

**The binding.** The UI descriptor table at `0xb5dea0` resolves to
`dimension=1 width=128 format=0 title_va=0x10c4de20`, first dwords four `1.0`
floats; `DESC-SRV-UPLOAD` copies that 128-byte buffer. It is a **buffer**, not
the offscreen scene texture (`dimension=3`, 3840×2160). The UI PS samples a
buffer as a texture, which is invalid/black; the COLOR input is also zero. The
first wrong object is the UI descriptor/SRV at `0xb5dea0` / title
`0x10c4de20`, not the tint CBV.

**Offscreen passes.** `ps-1983` (vs 3035, layout empty) passes TEXCOORD through
to the target (coverage/UV mask); `ps-2873` (vs 2619) computes COLOR × tint
(no sample). Both write the same offscreen RT sequentially; neither samples the
other. The colour pass is present and black by zero COLOR/tint, not AV-gated.

**Tint/CBV.** The 96-byte title `0x28ecff20` is zero and feeds the offscreen
`ps-2873` tint CBV (`b0[8]=0xb5ef00`); it is not the UI texture. The UI zero
comes from the wrong 128-byte buffer SRV plus zero COLOR. The fix is to bind
the offscreen scene texture at the UI table (or translate title `0x10c4de20`),
not to force constants. Present-offscreen stays env-gated; #500 draft.
## Run 262-263: PS 3237 samples Texture2D<4xF32>; the UI table binds a 128-byte buffer

**Corrected PS access.** The dxc disassembly of `ps-3237` shows
`dx.op.sample.f32` of a handle annotated `Texture2D<4xF32>`, with a
`SamplerState` S0, at the TEXCOORD input; it then loads COLOR (inputSigId 1),
`fmul` sample × COLOR, and `storeOutput`. The earlier string scan
(`samples=0/texloads=0`) was unreliable; the UI PS is a Texture2D sample, not a
bufferLoad and not a constant-only PS.

**Resource 0x10c4de20.** `PLACED-SMALL-BUFFER label=Device.CreatePlacedSRVX
address=0x10c4de20 width=128 view0=0x27 view1=0x1 view2=0x1688`;
`D3D12-RESOURCE backing ... va=0xe3cde20 ... gpu=0x1fc79000 size=0x10000`.
`DESC-TABLE-SRV offset=0xb5dea0` resolves it as `dimension=1 width=128
format=0 flags=0`, four 1.0 floats. It is the loader's placed small buffer (the
`CreatePlacedSRVX` HLE path), not a Texture2D; the 1.0 data is the title/HLE
small-buffer content.

**UI table 0xb5dea0.** The UI PS reads the descriptor-heap index from CB0 reg 2
(`b0[8]=0xb5dea0`); `DESC-TABLE-MIRROR offset=0xb5dea0 cells=4 mirrored=4
total=16 skipped=[]` and `DESC-SRV-UPLOAD title_va=0x10c4de20 bytes=128`
copy the small-buffer SRV. The table therefore binds a Buffer while the shader
declares Texture2D; the sample is invalid/black. The scene SRV (Texture2D,
3840×2160) is not in the UI table. The descriptor content is the first
offender, not the tint CBV.

**UI vertex buffer.** 128 bytes = 16-byte header + 3×32-byte vertices;
COLOR at `+12` is zero, TEXCOORD at `+16` is zero; positions at `+16` are
`(-1,1)`, `(0,0)`, `(1,3)`. The root SRV upload is 100 bytes from the title
buffer. The zero COLOR is secondary: the Texture2D/Buffer descriptor mismatch
makes the sample black first.

The tint CBV title `0x28ecff20` zero is the offscreen `ps-2873` tint, not the
UI texture. Present-offscreen stays env-gated; the 0x89 baseline and type-5
0x20/0x87 design stay. #500 is draft.
## Run 262-263: the UI table's four cells; the scene SRV is cell 3 with a null GPU

The UI table `0xb5dea0` declares one range and is mirrored as **four cells**
(`DESC-TABLE-RANGE graphics table slot=0 declared=1 cells=4`). The `total=16`
in the mirror log is cumulative across the four tables (`0xb3dea0`,
`0xb5ef00`, `0xb5dea0`, `0xb7dea0`), not 16 cells in one table.

The four cells at `0xb5dea0`:

- `+0x00`: buffer, title `0x10c4de20`, dim 1 width 128, four 1.0 floats.
- `+0x20`: buffer, title `0xd5cb90000`, dim 1 width 460800 flags 0x4, zero.
- `+0x40`: buffer, title `0x10c4de20`, four 1.0 floats.
- `+0x60`: **Texture2D**, dim 3 3840×2160 format 28 flags 0x300005,
  `title_va=0x0`, `gpu=0`, `readable=false` - the scene SRV, but with no
  GPU/resource.

The PS reads `b0[8]=0xb5dea0`, so its heap index is the table base = cell 0
(the buffer); it does not select cell 3. The scene Texture2D is present at
cell 3 but has a null GPU.

The loader's `mirror_bound_table` uses `range=declared.clamp(4,32)=4` and
`mirror_table_range` copies all four cells from the title heap; no cell is
skipped, dropped, shifted, or overwritten. The 16 total is cumulative over
tables. The title's CopyDescriptors range is the four-cell window; the loader
mirrors it faithfully.

`CreatePlacedSRVX 0x10c4de20` is `PLACED-SMALL-BUFFER width=128 view0=0x27
view1=1 view2=0x1688`; view1=1 is the buffer view, and the HLE creates the
128-byte buffer. This is title-intended, not a Texture2D misdecode. The UI PS
3237 declares Texture2D and TEXCOORD/COLOR and matches the UI draw; the PSO
choice is not the first offender.

**The first offender is the descriptor content:** cell 3 is the scene
Texture2D with GPU 0/unreadable, while the shader's `t0` selects cell 0 (the
128-byte buffer). The table copy, HLE buffer decode, and PSO choice are not the
first offender. The fix direction is to translate/register the scene cell's
GPU to title `0xd5cd70000` (and ensure the shader reads that cell, or copy the
scene descriptor to the selected cell), not to force constants. Present-
offscreen stays env-gated; #500 is draft.
## Run 264-267: the UI table is a CBV table at b27; the SRV is heap cell 1, the scene texture

**Correction.** The earlier claim that the UI PS selects table cell 0 (the
128-byte buffer) and that cell 3 is the scene was wrong. It came from
`bound_table_resource` (a GPU-registry match) and
`dump_nearest_table_resource` (the nearest registered resource, not the one the
descriptor names). The authoritative resolver is the descriptor-words map
(`UI-SRV` / `DESC-SRV-TEXTURE`).

**Root signature.** The bound UI root `0x20afc055220` is
`params=1 samplers=0 flags=0x1`: `param0 table visibility=ALL ranges=1`,
`range0 CBV num=1 reg=27 space=1 offset=0xffffffff` (APPEND). So the one
declared descriptor is a **CBV at b27 space1**, which is table cell 0 (the
128-byte buffer of four 1.0 floats). The scene SRV is not a member of this
range. The PS uses resource-descriptor-heap indexing (the DXIL note says so).

**Which cell the PS samples.** `ps-3237` computes
`createHandleFromHeap((b0[8] + 32) >> 5)`; `b0[8] = 0xb5dea0` (the table base),
so it reads table `+0x20` = **cell 1**, not cell 0 and not cell 3.
`UI-SRV table=0x... cell=1 words=[eb000000, 00000002, 00070020, 30080b1a, ...]
mapped=SrvRecord{ title=0xd5cd70000, dimension=3, width=3840, height=2160,
format=28 }` - the host-written scene SRV. The UI samples the scene texture.

**Cells and mirror.** `DESC-TABLE-CELLS`: cell 0 = buffer title `0x10c4de20`
(CBV, four 1.0); cell 1 = scene Texture2D `0xd5cd70000` (3840x2160); cell 2 =
buffer `0x10c4de20` at `+0x1000`; cell 3 = null (all zero, last dword
`0xffffffff`). `title_words == host_words` for all four cells: the mirror is an
identity copy, four cells, no reorder, drop, shift, or overwrite.

**Register mapping is not the offender.** `table_range_counts` reads only
`NumDescriptors`; it does not use `BaseShaderRegister`/`RegisterSpace`/`Offset`.
That is harmless: the loader maps the table base into `b0` and the translated
shader adds the console shader's table-relative descriptor offset (`0x20`,
from `resource.rs` `byte_offset`). It does not bind the table base to register
0, and the selection is correct.

**The scene is black.** `D3D12-PRESENT image width=3840 height=2160
bytes=33177600 nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325`: the
whole scene readback is zero. `RESOURCE-IDENTITY offscreen host=... title=
0xd5cd70000 gpu=0x0` is a tracked-GPU gap on the wrapper, but the descriptor is
the host-written scene SRV, so the descriptor is not the first offender.

**Vertex data.** The UI buffer is 16 header bytes (`0x8e3`, `0xee4`) plus
3x32-byte vertices; COLOR at `+12` is `(0,0,0,1)`, `(0,0,1,3)`, `(0,1,0,0)`
under stride 32, not uniformly zero or 1.0. The declared TEXCOORD offset `16`
overlaps COLOR (`12..28`); TEXCOORD should be `28`. This is a secondary layout
risk, not the cause: `sample (0) * COLOR = 0` regardless.

**First offender.** Not root-signature register mapping, not mirror ordering,
not null cell 3 (not selected). The UI samples a **fully black scene texture**
(`0xd5cd70000`); the colour pass/AV wall leaves it zero. No constants were
forced; present-offscreen stays env-gated; #500 is draft.
## Run 268-269: rtv=28 is a format; the scene is a coverage mask, not 33 MB of zero

**Correction.** `0xd5cd70000` is not 33 MB of zero. With
`RIPTIDE_PRESENT_OFFSCREEN=1` the readback of `0xd5cd70000` is
`nonzero=4,147,200 hash=0xa374632a16076d25` (half the pixels carry one nonzero
byte; the earlier channel dump was RGB 0 / A 255). The all-zero image
(`nonzero=0 hash=0x7f2c361deb0f2325`) is the default present **plane**, a
title-0 resource, not the scene. `rtv=28` is the RTV **format**
(R8G8B8A8_UNORM), not a descriptor slot.

**The 3-vertex passes, per PSO (`OFFSCREEN-PSO-STATE`).**

- `vs=3035 ps=1983 target=0xd5cd70000 rtv=28 dsv=20 viewport=[0,0,3840,2160,0,1]
  scissor=[0,0,3840,2160] topology=4 blend=false src=2 dst=1 op=1
  write_mask=15 depth=false depth_write=0 depth_func=8 fill=3 cull=1
  front_ccw=true depth_clip=false layout=[]`.
- `vs=2619 ps=2873 target=0xd5cd70000 rtv=28 dsv=20` same viewport/scissor/
  topology/blend/write mask/depth, `cull=3 depth_clip=true`
  `layout=[POSITION 0, COLOR 12, TEXCOORD 16]`.
- `vs=4481 ps=3237 target=0x... title=0x0 rtv=28 dsv=0` same viewport/scissor/
  topology, `blend=true src=2 dst=6` (`ONE`/`INV_SRC_ALPHA`), `depth=false
  depth_write=0 depth_func=8`, `layout` with TEXCOORD at 16.
- `vs=4305/5441 ps=3032 target=0x... title=0x1062120000 rtv=28 dsv=20`
  `blend=true src=5 dst=6` (`SRC_ALPHA`/`INV_SRC_ALPHA`), depth off.

So the offscreen (dsv=20) 3-vertex passes bind the RTV whose resource is
`0xd5cd70000`; the UI (dsv=0) pass binds a title-0 target (the plane).

**Writes to 0xd5cd70000.** `OFFSCREEN-PRODUCER` reports `rtv_draws=2` on every
`frame=2..96`, `clears=0`; it drops to 0 from frame 97. `ClearRenderTargetView`
only clears the two title-0 plane buffers to `(0,0,0,0)`, never `0xd5cd70000`.
No `ResolveSubresource` (the method is an unimplemented stub and is not called)
and no `CopyResource` to it is logged. So the scene is **written by the RTV
draws**, not cleared, resolved, or copied.

**What the passes write.** `vs=3035/ps=1983` outputs `TEXCOORD` (the VS derives
it from `SV_VertexID`/`SV_InstanceID`; the layout is empty), a coverage/UV mask.
`vs=2619/ps=2873` outputs `COLOR * tint`; `TINT-RESOLVE` shows the tint CBV
title `0x1a53ff20` all zero (upload and title bytes), so it writes zero. Neither
is discarded: depth is disabled (`depth_write=0 depth_func=8 ALWAYS`), blend is
disabled, `write_mask=15`, and the viewport/scissor are the full 3840x2160.

**The colour producer is a different pass.** `vs=4305/5441 ps=3032` writes
`0x1062120000` (3840x2160, created from the committed title page,
`created_total=6808`) with alpha blending. The UI pass samples the mask
`0xd5cd70000` (descriptor cell 1) and blends `ONE/INV_SRC_ALPHA` onto the
cleared plane; the colour target `0x1062120000` is never copied or resolved into
that plane, so the visible plane stays black while the mask itself is nonzero.

**Ordering.** The per-frame order is `ps=1983` (x2), `ps=2873` (both to
`0xd5cd70000`), then `ps=3237` (UI, to the title-0 plane); the colour pass
`ps=3032` runs in the same frame before present. The first `EXCEPTION`
(`rip=game_scarlett_master.exe+0x538d68e`) is at the end of the run, after 109
presents, so the scene and colour passes run **before** the AV, not after. Frame
109's `0xd5cd70000` is the frozen mask (`nonzero=4,147,200`); it never held the
game colour. `0x89`/`0x20`/`0x87` stay; present-offscreen is env-gated; #500 is
draft.
## Run 270-271: the colour target is also the mask; the missing link is CopyTextureRegionX (slot 85)

**Readback of `0x1062120000`.** `RIPTIDE_READBACK_VA=0x1062120000` reads it at
every present: `nonzero=4,147,200 first_rgba=Some([0,0,0,255])
hash=0xa374632a16076d25 bytes=33,177,600`, format 28, 3840x2160 -- **the same
coverage mask as `0xd5cd70000`**. It is not 33 MB of zero (an earlier
`POST-DRAW` sample showed zero because it armed on the first producer draw) and
it is not game colour: RGB is 0, alpha carries the mask.

**The title's copy is `CopyTextureRegionX`.** The only unknown list call is at
`game_scarlett_master.exe+0x4f4819`, `call qword ptr [r10 + 0x2a8]` (slot
`0x2a8/8 = 85`). The reference `victory-gpu/src/list.rs` maps old slot 83
`copy_texture_region_x` and old 84 `copy_resource_x`; newer lists shift >=59 by
two, so slot 85 = `copy_texture_region_x`. The call shape matches
`(this, dst*, x, y, z, src*, source_box*, flags)`: `rdx=&dst_location
[rsp+0x130]`, `r8/r9/z=[obj+0x20/24/28]`, `[rsp+0x28]=&src_location
[rsp+0x90]`, `[rsp+0x30]=0`, `[rsp+0x38]=0`. The loader's vtable has no slots
83-86, so slot 85 reaches `list_missing_unknown` -> `List.Unknown` E_NOTIMPL.
The base copy slots 15/16/17 map to `list_copy`, which is itself an E_NOTIMPL
stub. `ResolveSubresource` (slot 19) is a stub and is never called (no
`List.ResolveSubresource` and `List.Copy` count is 0).

**Descriptor cell 1.** `RIPTIDE_WATCH_DESC=0xb5dec0` logged no
`DESC-WATCH`: no view create or `CopyDescriptors` writes cell 1. The table
mirror copies the four cells by raw `copy_nonoverlapping`. Cell 1 therefore
stays the mask SRV `0xd5cd70000`; the title never rewrites it to
`0x1062120000`. The missing update is the console copy/descriptor write that
would retarget the UI source; the dropped slot-85 copy is the closest command.

**`ps=3032`.** `vs=4305/5441 ps=3032 target=0x1062120000 rtv=28 dsv=20`
viewport/scissor full 3840x2160, `topology=4`, `blend=true src=5 dst=6`
(`SRC_ALPHA`/`INV_SRC_ALPHA`), depth off, `write_mask=15`, `cull=1`,
`layout=[COLOR 0, COLOR 4, POSITION 8]`. The PS loads `COLOR0/COLOR1/
TEXCOORD0/TEXCOORD1`, does `FMad`/`FMax`, and stores four components; it samples
no texture. It is a full-screen vertex-colour composite into `0x1062120000`,
and its output is the mask-like image, not game colour.

**Minimal chain.** colour target `0x1062120000` -> `CopyTextureRegionX`
(slot 85) or a cell-1 descriptor retarget -> UI source `0xd5cd70000` (cell 1)
-> `ps=3237` -> plane. The first missing link is the **dropped console
`CopyTextureRegionX`** (unmapped HLE slot 85), not the D3D12
`ResolveSubresource` stub (never called) and not a title-side omission. The
copy is necessary but not sufficient: both `0x1062120000` and `0xd5cd70000`
currently hold the same coverage mask, so no colour producer is present yet.
No constants forced; present-offscreen stays env-gated; #500 is draft.

## Run 272-275: slot 85 CopyTextureRegionX runs; it is a 256x1 upload, not the colour link

**Slot 85 implemented.** `table[85] = list_copy_texture_region_x` (newer
layout; old slot 83). The handler maps `(dst*, x, y, z, src*, source_box*,
flags)`, accepts a subresource destination with a subresource or placed-footprint
source, maps both title resources to their hosts, swaps the location resources,
rewrites a placed footprint's format to the destination's host format, and calls
the host `CopyTextureRegion`. It counts `COPY_TEXTURE_REGION_X_CALLS` and logs
`COPY-TEXTURE-X #n dst=... dst_title=... WxH src=... src_title=... WxH x/y/z
box flags`. Tests: `the_unknown_list_slot_is_decoded_from_the_call_site` (slot
85 from `41 FF 92 A8 02 00 00`) and
`a_copy_x_location_keeps_the_subresource_and_swaps_the_resource`.

**The only slot-85 call is an upload.** `COPY-TEXTURE-X #1
dst_title=0xdcb788000 256x1 src_title=0x2a470000 182452224x1 x=0 y=0 z=0
box=full flags=0` (runs 273-275; the dst title changes per run). It is a
buffer-to-texture upload of a 256x1 texture, not a colour blit. Before the
placed-footprint path it was refused (`dst_kind=0 src_kind=1 unsupported`);
after it the copy executes.

**Readbacks after the copy.** `RIPTIDE_READBACK_VA=0x1062120000`:
`nonzero=4,147,200 hash=0xa374632a16076d25 first_rgba=[0,0,0,255]`.
`RIPTIDE_READBACK_OFFSCREEN` for `0xd5cd70000`:
`nonzero=4,147,200 hash=0xa374632a16076d25 first_rgba=[0,0,0,255]
covered=[0,0,0,0] uncovered=[0,0,0,255]`. Both are the same coverage mask; the
copy changed neither. The copy is necessary for the upload but is **not
sufficient** for colour, and this run claims no colour progress.

**Unimplemented slots hit.** After mapping 85, `LIST-MISSING-SLOT` is 0 and
no `List.Unknown` is logged. The remaining named list stub is slot 40
`List.SetGraphicsRoot32BitConstants` (`call [rax+0x140]` at +0x3246c, from
+0x32472). The base copy slots 15/16/17 (`List.Copy`) are not called; slots
83/84/86 and compute 39/41/43/45 are not hit. Device-side misses remain
`Device.Unknown` (+0x24800db) and `Device.CreateGraphicsPipelineStateX`
(+0x247757e). No dropped list command is the colour producer.

**Frame state.** Every draw is a 3-vertex full-screen pass (the unique
`DrawInstanced vertices=` value is 3); no indexed/mesh/dispatch draws appear.
The run opens RPF assets (`G:\navmeshes.rpf` via DStorage) and the first
`EXCEPTION` `rip=game_scarlett_master.exe+0x538d68e` is after the present loop.
This is a loading/menu mask that precedes the asset/scene load; the colour
scene is expected after the AV, so surviving `+0x538d68e` is the priority
again.

**ps=3032 layout risk (not fixed).** `vs=4305/5441` reads `COLOR` 0 float4
(16 bytes), `COLOR` 1 float4 (16 bytes), `POSITION` float2 (8 bytes), so the
host layout should be 0/16/32. The loader reports
`[("COLOR",0,0,0),("COLOR",1,0,4),("POSITION",0,0,8)]`; offsets 4/8 overlap the
float4/float2 elements. That is valid only if the elements are packed 4-byte
formats (the tuple omits the element format); with 16-byte formats it misreads
COLOR1/POSITION. Named as a layout risk; not fixed in this build.

## Run 276-277: the erase stack, the container class, and the type-5 sentinel preserve

**Full stack at `+0x538d68e`** (64-frame capture; title frames):
`+0x538d68e` (fault) <- `+0x538d36c` (wrapper 0x538d330) <- `+0x538d17d`
<- `+0x182bdc` (`call [rax+0x70]` at +0x182bd9) <- `+0x182ab2`
<- `+0x183aaf` (`call [r10+0x28]`) <- `+0x18435f` (`call 0x183190`) repeated
three times <- `+0x1826cb` (`call [r10+0x28]`) <- `+0x503d5f5` (`call [rax+8]`)
<- `+0x180f2d` (`call [rax+0x28]`) <- `+0x503ce73` <- `+0x41f3f8`
<- `+0x4039633` <- `+0x4fc68ba` <- `+0x4fc6849` <- `+0x11871d` <- `+0x118687`
<- `+0x22d3c33` <- `+0x124a89` <- `+0x4fd1de0` <- `+0x4fd1ae5` <- `+0x23cf247`
<- `+0x23cf104` <- `+0x2215eca`, then ntdll. The repeated
`+0x183aaf`/`+0x18435f` pair with `call [r10+0x28]` is a recursive container
erase; the run also opens RPF assets and the fault is after the present loop.
The high-level operation is a **resource/container eviction in a teardown
path**, not a render pass; it happens during the load/teardown phase, after the
scene frames.

**Container and resource.** `AV-CONTAINER container=0xdf94730d8
vtable=0xd01591c20` (a heap/custom vtable, `boot::describe` leaves it as an
address), `c8=0xdf9473020`, `c10=0x10`, `c18=0x800000000000000b` (flags/count,
not a pointer), `c20=0xdf983cc40`; `wrapper_slot=0xffffffffffffffff` (the
wrapper is not in this vtable). The wrapper is reached from
`+0x182bd9 call qword ptr [rax+0x70]`, i.e. **vtable slot 0x70** on the caller's
object, with the container as its argument. The wrapper's table
`r14=0xdf94730f0` (container+0x18) is `+0=0x800000000000000b`, `+8=0xdf983cc40`,
`+0x10=0xdfa139700` (bucket), `+0x18=0`, `+0x20=0xdfa130f70`. The resource
`0xdf983c440` is a copy-resource table: `[0] = title 0x66314a8` (the copy
resource class), node `0xdf983cc40` (begin+0x800) with `[0]=0xdf983ccf6`,
`[8]=0xffffffffffffff`, `[0x10]=title 0x6632ee0` (another vtable). It is a
title container, not a title hash table.

**Normal erases.** Run 254: `RESOURCE-ERASE-TRAMPOLINE counters skips=46
normals=104031`; the 104,031 are real hash tables, the 46 are the resource/copy
containers. A real hash node is a member of `[begin,end)` and carries the 2-bit
node metadata; the resource container's node is a title object/pointer
(`node0=0x6`/resource floats, `node8=0xff..`), so the erase computes an
underflowed index (`rbp` negative, `r9` huge). That is the violated invariant:
**the node is not a hash node of that table**.

**Decision.** The type-5 copy alias is ours: the copy payload overwrites the
table's 0x20-byte sentinel, and the proven narrow fix is the sentinel header
preserve. It is now **on by default** (`RIPTIDE_NO_PRESERVE_HEADER` opts out);
run 277 logs `HEADER-RESTORE dest=0xdfa138720 new0=0xdfa138729
new8=0xdfa138728 new10=0xdfa0119b0 new18=0xdfa138730`, the type-5 erase passes,
and the next wall moves to the container table `0xdf9ff0c80` (node
`0xdf9ff0fe0`, `begin0` a title vtable). That container class is title-side: the
vtable `0x66314a8` is the copy-resource class set by the title's copy
constructor `0x1854d0`, and no HLE flag/vtable selects the class. The
resource-specific destructor path is not implemented in this run: the
destructor/release slot of `0x6632ee0` is not proven, and a guessed virtual call
is unsafe. The 46 skips are **not** re-enabled. The slot-85 copy and the 0x89
dynamic baseline stay; present-offscreen stays env-gated; #500 is draft.

## Run 278-279: slot 0x70 is 0x538d040; the class-matched destructor is disproven in this form

**Slot 0x70.** `CALLER-OBJECT object=0xdf9473020 vtable=0x663bde0
slot70=0x538d040` (prologue `41 56 56 57 55 53 48 83`, not a thunk). The object
is the manager at container+8 (`0xdf94730d8 + 8`); its vtable is title data
`0x663bde0`, whose slot 0x70 is `0x538d040`. `0x538d040` is the outer tree-map
erase: it walks the tree, calls `0x538d220`, and `0x538d220` calls the wrapper
`0x538d330` (frame 6 `+0x538d17d` is the return from that call). It is not
`0x538d330` directly.

**Resource vtables.** `0x66314a8`: no slot in `0x538d3xx`; slot 0 `0x5e57250`
is the scalar deleting destructor (`call 0x1336710`; when `edx != 0`, free via
the allocator `[rax+0x60]`), slot 1 `0x183f60`, slot 2 `0x7d50f0`, ..., slot
0x70 `0x20fdec0`. `0x6632ee0`: no slot in `0x538d3xx`; slot 0 `0x5e57400` is
its scalar deleting destructor (`call 0x5390160`, same allocator free), slot 1
null. The class-matched release is slot 0 with the convention
`(rcx = object, edx = delete flag)`.

**Decision.** The manager, its vtable `0x663bde0`, and the copy-resource class
`0x66314a8` (constructor `0x1854d0`) are title data; the loader returns the
D3D12 resource and the title wraps it. The generic tree-map erase (slot 0x70
`0x538d040`) is correct for the manager; the found table `0xdf9ff0c80` is a
heterogeneous node whose `begin0` is a runtime-initialized title address
(`0x67e2900`; the static zero page is not its runtime content), not one of the
resource vtables. The class is title-side, not an HLE interface/vtable bug.

**Class-matched erase experiment.** `RIPTIDE_CLASS_ERASE` (off by default)
takes `node = [container+0x20]`, `node_class = [node+0x10]`, and when the class
matches the three resource vtables calls the class slot-0 scalar deleting
destructor `(node, 1)` and takes the not-found path. Run 279 faults at
`+0x515b4ab` inside the `0x5e57250` destructor chain
(`+0x5e57274 <- +0x515ac02 <- +0x515ae98 <- +0x515b0f5 <- +0x515b407 <-
+0x515b4ab`), before the `CLASS-ERASE-DESTROY` log; presents drop to 55 from
122. The container's `+0x20` node is not the object to destroy, and the
destructor's inner erase faults. The form is disproven; it stays off, the skip
stays off, and the baseline still faults at the generic erase on `0xdf9ff0c80`.

**Next evidence.** A runtime dump of the found table's class and node at the
class point `0x538d477` (`begin = [rbx+0x18]`, `class = [begin]`), plus the
allocator free path, before any destructor call. Slot 85, `0x89`/`0x20`/`0x87`,
and the present-offscreen gate stay; #500 is draft.

## Run 278-283: the class point, the resource graph, and the corrected destructor test

**Slot 0x70.** `CALLER-OBJECT object=0xdf9473020` (container `0xdf94730d8 + 8`),
vtable `0x663bde0`, `[vtable+0x70]=0x538d040` (prologue, not a thunk). The
chain is `0x538d040` (tree-map erase) -> `0x538d220` -> wrapper `0x538d330` ->
generic erase `0x538d410`; frame 6 `+0x538d17d` is the return from the
`0x538d220` call inside `0x538d040`.

**Class point `0x538d477`.** The hook dumps `begin=[rbx+0x18]`,
`end=[rbx+0x20]`, `bucket=[rbx+0x10]`, `class=[begin]`, `class0=[class]`,
`class8`, the found node and the `+-0x800`/`+-0x360` graph. The manager's own
tree: `begin=0xdf947e460 class=0x7ffea9727dc0` (title `0x6747dc0`),
`class0=0x7ffea71ca460` (title `0x41ea460`), `node-360` sometimes the manager
`0xdf9473020`; `node+800=0`. The INT3 class-point hook destabilised the run
(`presents=75`, exit `0x80000003`), so the trampoline is the usable probe.

**Fault graph.** Run 280 faults on a tree table (`begin=0xdf9ff0c80
class=0x7ffea97c2900`, `node-800` a pointer, `node+800=0`); run 282 faults on
the resource table: `node=0x7f983cc40 begin=0x7f983c440 class=0x7ffea97c14a8`
(title `0x66314a8`), `class0=0x7ffea8fe7250` (title `0x5e57250`),
`begin8=0x700000001 begin10=0 begin18=0x200000000`,
`node-800=begin`, `at-800=class`, `node+800=end 0x7f983d440`
(`at+800=0x2030f983d440`, tagged), key `rdx=begin`. So the resource table **embeds**
the class vtable at `begin`; the node is at `begin+0x800` and `node+0x800` is
the table end, not the resource. The class release slot is `0x5e57250`
(class A) / `0x5e57400` (class B); the scalar deleting destructor calls
`0x1336710`, then frees through `[allocator + 0x60]` when `edx != 0`.

**Corrected destructor test.** The trampoline at `0x538d477` now takes the
matched class and calls `[class]` slot 0 with `(begin, 1)` (the resource object,
not `container+0x20`), then the not-found epilogue. Run 283:
`RESOURCE-ERASE-TRAMPOLINE counters skips=16 normals=104001`,
`presents=121 draws=364`; the first fault is the **old `+0x13360a3`**. The
resource destructor ran 16 times but the old AV returns, so the class-matched
destructor does not remove it. The form is a negative result and stays off by
default (`RIPTIDE_RESOURCE_ERASE_TRAMPOLINE`); skip stays off.

**Manager destruction.** The manager `0xdf9473020` and its tree are in the
recursive teardown frames. If the manager is being destroyed, per-node unlink
is optional for the manager's arena, but destroying the resource at the tree
erase restores `+0x13360a3`, so the resource is still referenced by the copy
path. The next evidence is the `+0x13360a3` copy object (`[rsi]=1.0f`) and
whether the class-matched free releases an object the copy path still uses.
Slot 85, `0x89`/`0x20`/`0x87`, and the present-offscreen gate stay; #500 is
draft.

## Run 284-285: free vs defer; the copy's stale object and the lifetime fix

**Free on (`RIPTIDE_CLASS_ERASE_FREE=1`).** The trampoline calls the matched
class slot 0 with `(begin, 1)`; run 285: `skips=16 normals=103954`,
`presents=116 draws=349`, first fault `+0x13360a3`. `COPY-FAULT
rsi=0xdfa135220 at_rsi=0x3f8000003f800000 rsi8=0x3f800000
rax=0x3f8000003f800000 rdi=0xdf9480f40 at_rdi=0x7ffea971db60
r14=0xdfa11af40 at_r14=0x7ffea97c1b10 class_last=0xdf9a5eb70
rsi_in_freed=false`. The copy loads `[rsi]` into `rax` and calls
`[rax+0xb0]`; `[rsi]` is two 1.0 floats, so the call uses float data as a
vtable and faults. The last class-erase object (`0xdf9a5eb70`) is not `rsi`;
the copy's data object is one of the 16 resource-class frees (a ring buffer is
the next refinement), but the free on/off result is decisive.

**Free deferred (`RIPTIDE_CLASS_ERASE_FREE` off).** Run 284: the same 16
class-matched destructor calls without the free; `+0x13360a3` is gone,
`presents=122 draws=367` (vs 116/349 with the free), and the next wall is a
breakpoint at `+0x455a6c0` (the title's Breakpad crash path). So the free is
the cause of the old AV; deferring it lets the load proceed further.

**Ownership.** The title resource class `0x66314a8`: refcount at `+8`, AddRef
slot 2 `0x7d50f0` (`lock inc dword [rcx+8]`), scalar deleting destructors slot 0
`0x5e57250` / slot 1 `0x183f60`, slot 3 `0x183930` (the likely Release). The
loader `ResourceObject` has `refs: AtomicU32` and implements AddRef/Release
(vtable slots 1/2). The type-5 copy does not take a reference; the manager frees
the resource while the copy holds the raw pointer.

**Fix direction.** The copy holds a stale pointer; the correct fix is a
**reference** (AddRef at the copy start and Release after, using the title
refcount at `+8` / slot 2 `0x7d50f0`) or **defer the free until the copy
completes** (the run-284 experiment). The exact site is
`+0x13360a3 call [rax+0xb0]` with the object at `rsi` and the vtable at
`[rsi]`; eager copy or retargeting are alternatives but the copy is 0x89 float4s
from the resource. Slot 85, `0x89`/`0x20`/`0x87`, and the present-offscreen
gate stay; #500 is draft.

## Run 284-285: the defer-wall is an RPF path assert; the owner is the resource, not the buffer

**The `+0x455a6c0` trace (defer run).** The first fault under `edx=0` is **not**
`+0x13360a3`; it is `BREAKPOINT rip=+0x1884a` with the stack
`+0x1884a <- +0x284f37 <- ... <- +0x455aee4 <- +0x455ae77 <- +0x455a6c0`.
`+0x455a6c0` is a scalar deleting destructor (`push rsi/rdi; call 0x455ae60;
test edi,edi; free [rax+0x60]`), and `+0x1884a` is a deliberate `int3` after
`cmp dword [rax], eax; je 0x1884b` following `call 0x55aa4a0`. The breakpoint
handler prints the RPF path key buffer (`appdata0.rpf`, `data0.rpf`, ...), so
the check is the title's **RPF path/hash lookup assert** (a deliberate debug
break in the string/path code reached from the destructor), not a memory AV;
the title's Breakpad handler runs afterward.

**The copy object.** `rsi=0xdfa135220` with `[rsi]=0x3f8000003f800000` (two
`1.0` floats) is the **data buffer** the copy reads, not the owner. The owner is
the resource-class object at `begin = node - 0x800` (class `0x66314a8`), whose
refcount is at `+8` and whose AddRef is slot 2 `0x7d50f0` (`lock inc dword
[rcx+8]`). AddRef must be taken on the owner, not on the float buffer.

**What is missing for the reference fix.** The loader's 0x89 hook runs at the
dest-load (`0x550e343`, the copy start), not at the copy's completion, so there
is no Release site yet. A deferred-free queue would have to flush after the
copy (the next present/submit), using the allocator free at `[allocator+0x60]`
(allocator global `base+0xABCC310`). The `edx=0` defer proves `+0x13360a3` is
gone but leaks; it is a diagnostic, not the fix. The class-erase stays off by
default; skip stays off; slot 85, `0x89`/`0x20`/`0x87`, and the
present-offscreen gate stay; #500 is draft.

## Run 284-286: the defer-wall is the allocator assert; next-present is too early

**RPF read-only trace.** The mounted/opened archives are `appdata0.rpf`,
`common.rpf`, `movies.rpf`, `shaders.rpf`, `anim.rpf`, `data.rpf`,
`levels.rpf`, `navmeshes.rpf` (`DStorage file opened G:\appdata0.rpf` etc.).
The searched key `appdata0.rpf` is present; there is no missing, case, or
normalization gap. The breakpoint at `+0x1884a` is **not** an RPF lookup: it is
the allocator's free-list invariant, `cmp dword [rax], eax; je 0x1884b; int3`
after `call 0x55aa4a0` (a block-size helper), inside the heap `0x18800` code
(`[rdi+0x1238]`/`[rdi+0x1240]`, `[r14-0x10]`). The handler's
`appdata0.rpf`/`data0.rpf` strings are its own scan of the heap object, not the
lookup key. The title raises the assert deliberately; it is the allocator
invariant, not a mount gap or a real AV.

**Lifetime read-only trace.** The post-copy completion is **not** the next
present: the deferred-destructor experiment (run 286) queues the owners at the
class erase (`DEFER-DESTROY object=0xdf97bdbe0 / 0xdf9811110 / 0xdf9813130 /
0xdf9814140`, vtable `0x66314a8`, destructor `0x5e57250`) and drains them at the
next present. The free is too early: the first fault is an execute AV at
`0xdf981414e00` (`info0=0x8`) on the just-freed object, `presents=55 draws=163`
(vs 122 under the plain defer). The copy/owner is still used after the present,
so the completion point is later: the command-list execution/submit or a fence
signal, not the present.

**Decision.** The reference/deferred-free fix is not proven. The owner is the
resource object (class `0x66314a8`, refcount `+8`, Release candidate slot 3
`0x183930`), and the queue must be drained after the command list executes, not
at the next present. The current defer (and the next-present queue) are
diagnostics; the missing piece is the submit/fence completion hook. The
class-erase stays off by default; skip stays off; slot 85, `0x89`/`0x20`/`0x87`,
and the present-offscreen gate stay; #500 is draft.

## Run 287-288: the slot-85 copy is 256x1; the class-erase destructor is the heap writer

**Slot-85 extents (run 287, baseline).** `COPY-TEXTURE-X #1 dst_title=0xdcb788000
256x1 fmt=2 sub=0 src_title=0x29f10000 182452224x1 x=0 y=0 z=0 box=full
footprint=fmt=2 256x1x1 pitch=4096 off=0xf3cb00 flags=0`. The destination is
256x1, the placed footprint is exactly 256x1x1 at pitch 4096, offset
`0xf3cb00`; the copy is 4096 bytes, not the 182 MB source buffer. The 182 MB
is the source buffer's total width. The copy does **not** overrun; it is not the
heap corruptor.

**The allocator assert (run 288, inline `edx=0`).** `ALLOC-ASSERT
rax=0xdfa13ba30 expected=0xfa13ba30 block0=0x3f8000003f800000 rbx=0xdfa13aa20
r14=0xdfa13aa30 block_m10=0x1000fa13aa20 block_m8=0x1000000001430
block_m4=0xfa13b05c00010000 rdi=0xd040cf990 c1238=0xcb6f90 c1240=0x1b49060`.
The block's first dword is `0x3f800000` (two `1.0` floats - resource data), not
the expected allocator header; the caller stack is
`+0x1884a <- +0x284f37` (list insert) `<- +0x284eaa <- +0x515aef3 <-
+0x515ac02 <- +0x455aee4 <- +0x455ae77 <- +0x455a6c0` (a path-class scalar
deleting destructor). The operation is a free/insert treating the resource data
buffer as an allocator block.

**What is on.** Run 288 has the class-erase inline destructor **on** (the
`RIPTIDE_CLASS_ERASE_INLINE` probe) and the deferred queue **off**. The baseline
(run 287, all class-erase/queue off) has no `+0x1884a`; it faults at
`+0x538d68e` (`presents=121`). So the writer is the class-erase destructor path,
not another command: the resource object's destructor (and the skipped unlink)
leaves the container's resource data (the `1.0` payload) to be freed as an
allocator block.

**Next.** The heap writer is the class-erase destructor, so the lifetime
reference at the fence/submit cannot be added until the destructor/unlink
semantics are fixed. The slot-85 copy is correct and stays. The class-erase
stays off by default; skip stays off; `0x89`/`0x20`/`0x87` and the
present-offscreen gate stay; #500 is draft.

## Run 288: the first fatal failure is the missing graphics stream shader

**Earlier non-fatal misses.** The boot has optional API misses (`MISSING-QAPI`,
`MISSING-GAMEINPUT`) and the first missing shader at line 109878:
`SHADER-PREPARE ... cb3aa84d... (Cs) is not in the pack -> E_FAIL`, followed by
more compute-shader misses. The game continues through them (121 presents).

**The fatal load failure.** At line 290642 the title asks for the graphics
stream shader `193a208b327e2ea94250eb307f7e2312920d233d46d4cd3976a43adb7f5c1547`
(Vs) and the pack does not have it:
`D3D12-PSO graphics Vs native console shader: ... 193a208b... (Vs) is not in
the pack`; `D3D12-PSO graphics stream failed hr=0x80004001 size=688
stream=0x633f9ff410 readable=true from=game_scarlett_master.exe+0x2479a8d`;
`D3D12-STREAM Device.CreateStream failed hr=0x80004001 (stream shader not in the
pack)`. More stream VS containers (`f55eed6a...`, `8a2dcf7e...`, `2928bef7...`,
`69f88741...`) fail the same way. The `+0x1884a` breakpoint is at line 305059,
about 14,400 lines later.

**Operation and teardown.** The operation is a **failed graphics stream shader
load** (`Device.CreateStream`), not a normal eviction: the failed load leaves the
partial stream/path object to be torn down; the `+0x455a6c0` path-class
destructor frees its refcounted child at `+0x40` (`+0x455ae77`) and its array at
`+0x38` (`+0x455aee4`), and the cleanup then hits the `+0x1884a` allocator
assert. So the teardown is cleanup after a failed load, and the heap assert is
downstream of it.

**Next single variable.** The missing graphics stream shader translation (Vs
container `193a208b...`, and the other stream Vs), not the cleanup AV. The
class-erase, skip, slot 85, `0x89`/`0x20`/`0x87`, and the present-offscreen gate
stay as they are; #500 is draft.

## Run 146a/288: the stream Vs keys are absent; the containers are not in the dumps

**Pack check.** `lookup <pack> Vs <key>` for the five named keys
(`193a208b...`, `f55eed6a...`, `8a2dcf7e...`, `2928bef7...`, `69f88741...`)
returns `pipeline <key> (Vs) is not in the pack`. The key passed is the pack's
derived `PipelineKey` (the same `native container <key>` the loader logs), so
this is a genuine absence, not a stage/hash-input mismatch. The 146a log has
**35 unique Vs miss keys** and **59** `Device.CreateStream failed` lines
(`hr=0x80004001`).

**Containers.** The run that reached the stream shaders (`riptide-wall-146a`)
has no `SHADER-GRAPHICS stage=Vs blake3=... key=...` lines, i.e. it ran without
`RIPTIDE_SHADER_DUMP`. The available dumps (`riptide-gfx-dump-138`,
`riptide-gfx-dump-143s`) have no `SHADER-GRAPHICS` key for these stream Vs and
their logs do not contain the keys. The stream bytes are live-only
(`D3D12-PSO graphics stream failed hr=0x80004001 size=688 stream=0x633f9ff410
readable=true`). So there are no source containers to run the offline
`native_pack` front end on; the merge cannot be done from the current dumps.
`missing-cs.py --graphics` also reports 0 because its `GRAPHICS_PREPARE_RE`
expects `VS|PS|MS` while the log writes `Vs|Ps`; direct parsing is what gives
the 35 keys.

**Compute misses.** `missing-cs.py` reports 18 unique `Cs` misses, all
`node_mask=0 flags=0`, inferred (no dumps). They are compute shaders, separate
from the 35 Vs stream keys, and the run continues to 121 presents with them, so
they are not the immediate `CreateStream` blocker.

**Result.** No pack entry changed; `Device.CreateStream` still fails
`0x80004001` (59 occurrences), `presents=121 draws=364`. The remaining
irreducible stream keys are the 35 Vs keys (at least the five named) without
container dumps. The next step is a dump-only capture with
`RIPTIDE_SHADER_DUMP` to save the 35 containers, then
`missing-cs.py --graphics` (stage-case fixed) plus
`native_pack --merge-manifest`; no runtime translation. Class-erase off,
skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 291-292: the stream Vs containers captured and merged offline

**Tool.** `tools/missing-cs.py` `GRAPHICS_PREPARE_RE` now matches the log's
mixed-case stage (`(?i:VS|PS|MS)`); the focused test
`test_graphics_stage_is_case_insensitive` (Vs) passes with the suite (4 tests,
OK). Kept separate from the pack merge.

**Dump-only capture.** Run 291 with `RIPTIDE_SHADER_DUMP=<temp>/stream-vs-dump-291`
(no other change) wrote 11,298 containers and 115,490 `SHADER-GRAPHICS` lines;
`Device.CreateStream failed` 59, `presents=144 draws=433`. The dump hook does
cover `CreateStream`: `stream_pipeline` calls `note_graphics_shader(first_label,
first_container)` and `note_graphics_shader("Ps", ps)` before translation, so
the 146a omission was only the missing `RIPTIDE_SHADER_DUMP` env, not a hook
gap. The dump lives outside the repo.

**Inventory.** `missing-cs.py --graphics` reports 5,900 unique dumped graphics
keys (1,034 Vs, 3,297 Ps, 1,569 Ms), all dumps present, 35 missing lines. The
291 log's unique missing Vs set is 33; the 33 are all in the dump, and the
manifest was filtered to those 33 Vs keys (the dump itself is all graphics; the
`RIPTIDE_SHADER_DUMP_HASH` filter is single-prefix, so the bound is the
manifest).

**Merge.** `native_pack --merge-manifest <temp>/riptide-native-wave32-gfx143-stream.hsh
<existing> <filtered.tsv>` reports `merged=33 failed=0 mismatch=0 duplicate=0`,
pack `660,317,567` bytes (temp, not the repo).

**Re-run 292 (new pack).** `unique Vs misses=0`; the five/named and the full
291 Vs set are in the pack. `Device.CreateStream` still fails **50** times,
now on the **Ps** stage (48 `D3D12-PSO graphics PS ... (Ps) is not in the
pack`) and **Ms** (2); `presents=115 draws=346`; the first wall is
`+0x538d68e` (the erase), not `+0x13360a3`. So the stream Vs fix is complete;
the next wall is the stream Ps/Ms keys, then the erase wall.

Class-erase off, skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen
gate stay; #500 is draft.

## Run 293-294: the stream Ps/Ms pack merged; CreateStream reaches 0

**Inventory.** Run 292's stream Ps/Ms lines are 48 Ps occurrences = **33
unique Ps keys** plus **2 Ms keys** (35 unique). All 35 are present in the
run-291 dump (3,297 Ps, 1,569 Ms): no absent/irreducible key.

**First merge.** `native_pack --merge-manifest
<temp>/riptide-native-wave32-gfx143-stream-psms.hsh
<temp>/riptide-native-wave32-gfx143-stream.hsh
<temp>/stream-psms-292.tsv` reports `merged=35 failed=0 mismatch=0
duplicate=0`; pack 660,990,468 bytes, SHA256
`B2A1D9ACBE64DF6D7FC0E4D44342D6614D316EDED7792C3CA83A5AAE560E85A0` (temp).

**Run 293.** `Device.CreateStream failed` drops to **2**; the remaining
graphics misses are 2 **Ps** (`50e46aab...`, `ca70e25c...`), both present in the
291 dump; `presents=116 draws=349`; first wall `+0x538d68e`.

**Second merge.** The two new Ps keys are merged with the same path:
`merged=2 failed=0 mismatch=0 duplicate=0`; pack 661,000,726 bytes, SHA256
`5D1E425F3799364AB93408B15C3946ADBDBD89AD8E484B97B31DDF2BA2353947` (temp).

**Run 294.** `Device.CreateStream failed` = **0**; Vs/Ps/Ms graphics misses all
**0**; `presents=114 draws=343`; the first wall is still `+0x538d68e` (the
erase), not the colour scene. The load screen does not reach a colour frame;
the erase wall remains the first blocker.

No game data in the repo; the packs are in temp. Class-erase off, skip off,
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 294-295: the erase still follows the 18 Cs misses; they are wave64-only

**First failure before the erase.** The first substantive failure in run 294 is
the 18 compute misses at lines 109870..119072:
`SHADER-PREPARE native console shader: native container <key> ... (Cs) is not in
the pack ... -> E_FAIL` (18 occurrences, 18 unique). The `+0x538d68e` erase is
at line 304287, about 185k lines later. So the erase is **still cleanup after a
failed load** (the Cs shader translation), not a normal path yet.

**The 18 Cs are present in the dump, but irreducible.** `missing-cs.py` on the
run-291 log + dump reports 18 unique Cs, `dumps_present=18/0`; the manifest is
`stream-cs-294.tsv`. `native_pack --merge-manifest` reports
`merged=0 failed=18 mismatch=0 duplicate=0`: every container fails
`GFX10 code at 0x0: no wave32 lowering for this wave64 program is not
supported`. The pack is unchanged (661,000,726 bytes, SHA256
`5D1E425F3799364AB93408B15C3946ADBDBD89AD8E484B97B31DDF2BA2353947`).

The 18 keys: `07622d15.`, `097b53b1.`, `1f261857.`, `36ba054c.`,
`467fc260.`, `677f62ce.`, `6dbe84ec.`, `75a29b6f.`, `86302638.`,
`9c3c8843.`, `b6f46ee7.`, `cb3aa84d.`, `dea6eef3.`, `e0b94b1b.`,
`eaa1c052.`, `f36d09c8.`, `fe13881d.`, `fe2c797e.`.

**Re-run.** The pack is byte-identical to the run-294 pack, so the result is
unchanged: Cs misses 18, `Device.CreateStream failed` 0, `presents=114
draws=343`, first wall `+0x538d68e`. The next single variable is **wave64
lowering support in the translator** (these Cs are wave64 programs), not a pack
merge.

No game data in the repo; packs are in temp. Class-erase off, skip off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 294: the erase is a normal post-copy teardown, not Cs/stream cleanup

**Failure inventory before the erase (exception at line 304287).** The only
loader-shader failures are the 18 unique Cs containers
(`SHADER-PREPARE ... (Cs) is not in the pack -> E_FAIL`, lines 109870..119072);
there is no `D3D12-PSO ... failed`, no `Device.CreateStream failed`, no
`DEVICE-REMOVED`, and no missing Vs/Ps/Ms. The run presents 114 frames; the
last Cs miss is at line 119072 and 110 of the 114 presents are after it, so
the title continues after each Cs E_FAIL (it creates the following compute
PSOs and presents). The earlier "the game continues after Cs misses" note is
verified, not refuted. The wall report confirms `native_refused=18`.

**The nearest HRESULT failure is a non-fatal Map.** At line 304216 the 256x1
copy destination is created (`XG-TEXTURE create width=256 height=1 format=2
size=4096`) and `D3D12-RESOURCE map subresource=0 hr=0x80070057 ptr=0x0`
returns E_INVALIDARG; D3D12Core throws `_com_error` (lines 304226 and 304247),
the title catches it, and the slot-85 `COPY-TEXTURE-X #1` still runs (304265)
before the erase. The Map failure precedes the erase but does not abort the
load or the copy.

**Stack comparison.** Run 294 frames 4..17 are exactly run 282's
(stream-failure: 59 `Device.CreateStream failed`, 57 Vs misses, presents=117)
frames 4..17: `+0x538d68e <- +0x538d36c <- +0x538d17d <- +0x503e3c9 <-
+0x503d85f <- +0x503d656 <- +0x180f2d <- +0x503ce73 <- +0x41f3f8 <-
+0x4039633 <- +0x4fc68ba <- +0x4fc6849 <- +0x11871d <- +0x118687 ...`. The
run-251 baseline keeps frames 4..6 and differs at frame 7 (`+0x182bdc`). The
stream/Cs failures therefore do not select the erase; it is the same recursive
manager eviction in every run.

**Control.** The Cs misses are already non-fatal and the load is allowed to
continue; the erase still occurs at the same call chain. Nothing has to be
skipped to make the Cs non-fatal, and the Cs are therefore not causal.

**Operation and object.** The operation is the manager's recursive tree-map
erase: slot 0x70 of the manager vtable `0x663bde0` is `0x538d040` (tree-map
erase) -> `0x538d220` -> wrapper `0x538d330` -> generic hash erase `0x538d410`;
the fault `+0x538d68e` is `and dword [rax + r9*4], ecx` with
`r9=0x100000000000003`, a non-canonical address. Run 294's registers are
`rsi=0xdf9ff0fe0` (node), `rdx=0xdf9ff0c80` (begin), `rax=0xdf9ff1010`
(bucket), `r14=0xdf94730f0`, `r10=0xdfa138fa0`, `r13=4`, `r15=0xb0`. The
object is the container table `begin=0xdf9ff0c80 end=0xdf9ff1c80`
(`bucket=begin+0x390`, `node=begin+0x360`), the table the type-5 sentinel
preserve moved the wall to (run 242's second table: `node0=0x6`,
`node8=0xffffffffffffff`, `node10=0x3787001a5fc0`, `begin0` a title
vtable/pointer). It is not a hash node, so the index underflows. The manager is
`0xdf9473020` (container+8), the container `0xdf94730d8`
(`vtable=0xd01591c20`, `c8=0xdf9473020`, `c18=0x800000000000000b`,
`c20=0xdfa138fa0`); the resource class is `0x66314a8` (refcount +8, AddRef slot
2 `0x7d50f0`).

**Verdict.** The erase is a normal post-copy/teardown path (the loading
screen's container teardown after the slot-85 copy), not cleanup after a
failed load. The Cs are non-fatal and non-causal, so the wave64 port is not
started. The wall is the container table's node class: a resource/pointer node
is erased as a hash node. Patching the erase (class-erase, skip) remains
disproven: `+0x13360a3` returns, the `edx=0` inline hits the allocator assert
`+0x1884a`, and the next-present queue frees too early (execute AV
`0xdf981414e00`). The ownership evidence stands: the copy holds a raw pointer,
the owner refcount is at +8 (AddRef slot 2 `0x7d50f0`), and the completion
point is the command-list submit/fence, not the next present. The next single
variable is the container table's node construction/class (or a reference held
across the copy), not the erase.

No game data in the repo; the packs are in temp. Class-erase off, skip off,
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 298: the erase node is a title-side handle-map node, not the type-5 insert target

**Diagnostic run.** Run 298 keeps the run-294 pack and the retained settings and
adds only the read-only probes `RIPTIDE_CLASS_POINT`, `RIPTIDE_LINK_TRACE` and
`RIPTIDE_CALLER_OBJECT` (class-erase and skip stay off). It reproduces the
`+0x538d68e` fault (`presents=75 draws=223`; the probe overhead lowers the
frame count).

**The fault node.** The class point dumps the same fault the baseline does:

```
ERASE-FAULT node=0xdf9ff0fe0 node0=0x7ffeb84e01b7 node8=0xffffffffffffff
node10=0x360700185fc0 begin=0xdf9ff0c80 end=0xdf9ff1c80 bucket=0xdf9ff1010
class=0x7ffeb4ce2900 class0=0x7ffeb016be40 begin0=0x7ffeb4ce2900
begin8=0xdf9ff0c83 begin10=0xdf9ff08f0 begin18=0xdf9fedd50
node-800=0xdf9ff07e0 at-800=0xdf9ff0670 node-360=0xdf9ff0c80
at-360=0x7ffeb4ce2900 node+800=0xdf9ff17e0 at+800=0xdf9ff1790
rax=0xdf9ff1010 rbp=0xffffffffffffff7 r9=0x100000000000003
```

The node is at `begin+0x360`. `node0` is a live next pointer with low bits
`7`; `node8` is `0xffffffffffffff` (the map's end/free marker, not a live prev
pointer); `node10` is the packed value `0x360700185fc0`, not a pointer. The
table class is `0x67e2900` (title `0x67e2900`) and `begin8=begin+3` is a
low-bit tag. `AV-CONTAINER` names the same node: `c8=0xdf9473020`,
`c18=0x800000000000004d` (77 entries), `c20=0xdf9ff0fe0`.

**The insert target.** `LINK-*` (the type-5 registration path) targets a
different tree: `LINK-CREATE rcx=0xdf9480f40 ...`, `LINK-object-init
container=0xdf9480f40 object=0xdf947e610 flags=0x500 ... contB0=0xdf9480fe0`,
and `CLASS-POINT begin=0xdf947e460 end=0xdf947f460 bucket=0xdf947efb0
class=0x7ffeb4c47dc0` (title `0x6747dc0`). The type-5 registration's tree is
`0xdf947e460` (class `0x6747dc0`); it never touches `0xdf9ff0c80` (class
`0x67e2900`). The slot-85 copy destination is the 256x1 title texture
`0xdcb788000`; the type-5 copy destination is `0xdfa138720`. Neither is
`0xdf9ff0c80`, so the loader's two construction paths did not choose this
table/node.

**Working map node comparison.** The normal manager-tree class point is at
`begin+0x800`: `CLASS-POINT begin=0xdf947e460 end=0xdf947f460
class=0x7ffeb4c47dc0 node=0xdf947e6b0 node10=0xdf947d450 node-800=begin
node+800=end at-800=0 at+800=0`. Its class is `0x6747dc0`, its node sits at
`begin+0x800`, and its value is a pointer (`0xdf947d450`). The fault node is in
a different table (class `0x67e2900`) at `begin+0x360` with a packed-handle
value (`0x360700185fc0`) and the end/free marker in `node8`. So the fault node
is a map node in the title's `0x67e2900` handle map, not a resource/pointer
node inserted into the manager tree.

**Ownership.** Title-side. The container is in the title's own `0x67e2900`
handle map; the node is a live map node (valid `node0` next pointer) whose
`node8` is the end/free marker, so the erase's index (`M + node_index - 1`)
underflows instead of unlinking it. The loader's type-5 registration inserts
into the `0x6747dc0` tree (`0xdf947e460`), and the slot-85 copy writes
`0xdcb788000`; neither constructs the fault node. This is not the loader's
type-5/slot-85 object or offset choice; it is the title's handle map.

**Next single variable.** Trace the title's `0x67e2900` handle-map
insert/free (the `0x515ae70`/`0x515af30` path, read-only) to distinguish
"never inserted" from "inserted then freed early". If freed early, the parked
fence/lifetime is the fix; if never inserted, the title map/free-list
initialization is the target. No loader code change this turn: the evidence
does not yet support a loader-side node fix, and the erase/skip stay off.

No game data in the repo; the packs are in temp. Class-erase off, skip off,
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 298 dump: the handle is a title-packed copy descriptor; the node is inserted, not freed

**The dump.** The run-298 minidump (`riptide-wall-143n/cache/temp/25597050-...dmp`,
temp, not the repo) contains the table page: `0xdf9ff0b80..0xdf9ff1570`
covers `begin=0xdf9ff0c80`, the fault node `0xdf9ff0fe0` and the bucket
`0xdf9ff1010`. Reading the `MemoryList` gives the table header and node array.

**Handle decode.** `0x360700185fc0 = (0x3607 << 32) | 0x185fc0`. The low 32
bits `0x185fc0` are the copy-descriptor size the earlier evidence named for the
`0x1854d0` copy ctor (`[+0x38]`/`[+0x3c]` = `0x100000001`, or `0x185fc0`'s size
when the resource `[+0x10]` is nonzero). The high 32 bits `0x3607` are the
resource GPU-VA/ID high part. It is not a title-heap pointer and not a loader
handle.

**Valid values in the same map.** Walking `begin=0xdf9ff0c80` in the dump, the
map's values are pointers: `0xdf9fec910` (x5), `0xdf9fecaf0` (x5),
`0xdf9ff0e50` (x5), `0xdf9fedc50` (x4), `0xdf9473020` (x3),
`0x7ffeb4ce0ee0` (x3), `0x7ffeb84e01c0` (x3), `0x7ffeb84e01d0` (x3), plus
`0xdf9...`/`0x7ffe...` singletons. The packed `0x360700185fc0` appears only at
the table tail (indices `0x36..0x38`), next to the bucket at
`begin+0x390`. The table header is `begin0=0x7ffeb4ce2900` (title class),
`begin8=begin+3`, `begin10=0xdf9ff08f0`, `begin18=0xdf9fedd50`. So the handle
is a *descriptor value*, not a normal map pointer.

**Who creates/registers it.** The title's type-5 copy ctor `0x1854d0` writes
`[+0x38]`/`[+0x3c]` from the resource descriptor (`[rdi+0x10]` format ?
`0x185fc0` size), and the title's command handler inserts the descriptor into
the `0x67e2900` map. The loader's resource creation returns the
`ResourceObject` (`title_address`/`gpu_address`); it has no handle field and
does not register in the map. The handle is **title-registered**, not
loader-provided and not fabricated.

**Insert vs free.** The fault node `0xdf9ff0fe0` (index `0x36`) is
`n0=0x7ffeb84e01b7` (a live next pointer, low bits `0x7`),
`n8=0x00ffffffffffffff` (the bucket's end sentinel, not a free marker), and its
value at `+0x10` is `{0x360700185fc0, 0}`. The node is linked in the bucket, so
it was **inserted, not freed early**. The erase's metadata
`((n8 & 0xf) << 4) | (n0 & 0xf) = 0xf7` (247) disagrees with the node index
`0x36` (54), so the index arithmetic runs past the 0x390-byte node array into
the bucket and faults.

**Decision.** This is neither early-free (the fence is not the fix) nor an
unregistered loader handle (the handle is title-packed). The faulty node is
the title's packed copy descriptor in the title's `0x67e2900` map; the loader's
resource creation path does not own this handle, so there is no loader
handle-registration site to correct. No erase patch/skip; no loader code change
is justified by this evidence. The next single variable is title-side: the map
node's bucket-index/`n8` initialization or the `0x185fc0` size path (the title
copy ctor), not the loader.

No game data in the repo; the dump and packs are in temp. Class-erase off,
skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 298: the descriptor size path is title-side; the insert writes a hash node

**The size path.** The copy ctor `0x1854d0` checks the source resource's
`[+0x10]` (format). When it is zero it writes the default
`[+0x38]/[+0x3c] = 0x100000001` (`0x100` float4s, count 1). When it is
nonzero it calls `0x185fc0`, stores the returned `eax` into `[+0x38]` and
`[+0x3c]`, and that is the `0x185fc0` size path. The callee `0x185fc0` is the
title's **texture-size calculator**: it reads `[+0x1c]` (mip count), `[+0x20]`
(the mip array), `[+0x14]` (a flag), `[+0x10]` (the format) and `[+0x28]` (a
float), returns `0x40` when the mip count is below 2, and for format 2 takes
the texture branch at `0x18611a`. It is not a loader size function and it has
no loader call.

**The actual copy.** Run 298's copy is `src_title=0x19e0000 182452224x1`
(format 0, dimension 1 buffer) to `dst_title=0xdcb788000 256x1` (format 2,
dimension 3, mips 1). `AV-DEST-LOAD #1 ... out0=0x100000100` is the default
`{count 1, size 0x100}` path, so the source format is zero (the buffer) and the
`0x185fc0` texture path is **not** taken for this copy. The loader descriptors
are the title's own (buffer source, 256x1 format-2 destination); no wrong
format/dimension is present. The 256x1 texture has mips 1, so the size
calculator would return `0x40`, not `0x185fc0`.

**The handle.** `0x360700185fc0 = (0x3607 << 32) | 0x185fc0` is a map value
`{0x3607, size 0x185fc0}` for a mipmapped texture, not the 256x1 copy. I could
not match `0x185fc0` to a logged `D3D12-RESOURCE request` size (the nearest
buffers are `0x180000`/`0x1c2000`); it is a title-computed texture size, not a
loader field echoed into the map. So the descriptor size/format path is
title-side, not a loader format/dimension/size error.

**The insert.** `0x515ae70/0x515af00` writes the node header: `n0` low nibble
and `n8` low nibble take the bitmap slot/bucket bits, the high bits come from
the existing links (`mov [rsi], rcx` / `mov [rsi+8], r11`, then the mirrored
writes at `[r10-0x10]`/`[r10-8]`), and `[rsi+0x10] = rbx` writes the value
when the metadata is >= 3. It writes a **hash node** (`n0`/`n8` header plus
value at `+0x10`), not a value node. The map is homogeneous, so the generic
tree erase is the correct operation on it; the heterogeneous-map title
limitation is rejected.

**Decision.** The size/format path is title-side and correct for the copy
(buffer ? 256x1 texture); the insert writes a hash node, so there is no
title-side value-node limitation. The remaining fault is the hash node's
low-nibble/bitmap invariant (the erase's `meta + node_index - 1` index), and
the exact resource behind `0x360700185fc0` is still unnamed. No loader format
fix is justified, no erase patch/skip, and no named deviation is added (there
is no removal condition supported by this evidence yet). The next single
variable is the exact mipmapped resource behind `0x360700185fc0` and its
low-nibble/bitmap state, not the loader's copy descriptors.

No game data in the repo; the dump and packs are in temp. Class-erase off,
skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 298: the map bitmap says index 54 is free; the fault node is a pointer-map node

**The size path is not 0x185fc0.** `0x185fc0` is the title's mip-size helper:
the copy ctor `0x1854d0` calls it only when the source format `[+0x10]` is
nonzero, and it returns `table[mip]` from the 18-entry table at RVA
`0x6631460`, whose values are `0x10..0x100` (16/32/64/128/256). The helper's
return is at most `0x100`; it cannot produce `0x185fc0`. So the map value
`0x360700185fc0 = (0x3607 << 32) | 0x185fc0` is **not** a copy size and not the
helper's return. Its high 32 `0x3607` is not a logged
`D3D12-RESOURCE` VA/GPU VA/`created_total`, and its low 32 `0x185fc0` is not a
logged resource size. It is a title-computed descriptor, not a logged loader
resource or stand-in; the exact resource behind it is still unnamed.

**The bitmap/bucket.** The bucket at `0xdf9ff1010` starts
`0x5555575f, 0x3d555555, 0x5513d551, 0x3d55442d, 0x5513d550, ...`. For node
index 54 (`0x36`): word `3`, bit `12`, state `(0x3d55442d >> 12) & 3 = 0`.
The bitmap says the node is **free**. The node at `0xdf9ff0fe0` is
`n0=0x7ffeb84e01b7` (low nibble `0x7`), `n8=0x00ffffffffffffff` (low nibble
`0xf`), so the erase's metadata is `((n8 & 0xf) << 4) | (n0 & 0xf) = 0xf7`
(247) and its index is `247 + 54 - 1 = 300`, word 18 of a 16-word bucket.

**The insert encoding.** The insert `0x515ae70/0x515af00` writes the node
header: `n0` and `n8` low nibbles take the 2-bit bitmap state/slot
(`r11d = state` or `state + 3`, 0..5) with the high bits from the existing
links (mirrored at `[r10-0x10]`/`[r10-8]`), and `[+0x10] = rbx` (the value)
when the metadata is >= 3. It never writes `0x7`/`0xf`. So the fault node was
**not** produced by this hash insert; its `n0`/`n8` are full pointers.

**The invariant.** A valid hash node's `n0`/`n8` low nibbles must encode the
2-bit bitmap state (0..3) that matches the bucket; the manager tree's 104,031
normal erases satisfy it. The fault node's low nibbles are pointer bits
(`0x7`/`0xf`) while the bitmap says state `0`, so the node is not a hash node.
The `0x67e2900` child is a **pointer map** (`{next, prev, value}`), and the
generic hash erase `0x538d410` is reading it as a hash bitmap.

**Decision.** The map did not grow beyond its encoding (77 entries, index 54,
8-bit capacity), so the duplicate/extra-loader-insert branch is not supported;
the value is not a logged resource. The title-side limitation is: the manager
tree's child table at `0xdf9ff0c80` is a `0x67e2900` pointer map, and the
generic hash erase applies the 2-bit bitmap formula to it. No erase
patch/skip. A minimal removable deviation would be a class dispatch at the
child-table erase (named, not applied) or a loader guard that does not attach
the pointer-map child (no site found). The exact resource behind
`0x360700185fc0` remains unnamed.

No game data in the repo; the dump and packs are in temp. Class-erase off,
skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 298: the pointer-map class is 0x6632900, and its unlink takes the node, not the key

**Address correction.** The fault's `class=0x7ffeb4ce2900`; the dump's
ModuleList puts the title image (`riptide-image-b99f876b74d4a77f.dll`) at
`0x7ffeae6b0000`, so the class RVA is **0x6632900**, not the 0x67e2900 used
earlier. `class0=0x7ffeb016be40` is slot 0 of an **inline** vtable at
0x6632900 (RVA 0x1abbe40), not a vtable pointer; the on-disk class struct
starts `0x141abbe40`.

**The slots (inline vtable at 0x6632900).** Slot 0x00 `0x1abbe40` is the
**free** slot (scalar deleting destructor: `mov edi,edx; call 0x1abbe70;
test edi,edi; if nonzero call [allocator+0x60]`). The **clear** slots are
0x08 `0x4589870` (calls `0x181f60` on `[map+0x98]`/`map+0x70`, releases
`[map+0x98]`, resets `[map+0x82]`) and 0x1e `0x456a6c0` (iterates
`[rcx+0x60]..[rcx+0x78]` via `[node+0x18]`, calling `[node_vtable+0x60]`).
Slot 0x09 `0x4589810` clears one node at `map+0x70` by building
`{map+0x70,map+0x70,1}` and calling `0x181070`. The unlink primitives are
`0x181f60` (find-by-index; reads `[r9+0x12]` and calls `[map vtable+0x10]`
with `(map,index,1)`) and `0x181070`/`0x1810e0` (tree/range erase).

**The missing piece.** The erase wrapper `0x538d330` has
`(rcx = container, rdx = key, r8 = out)` and calls `0x538d410` with
`rcx = container+0x18, rdx = key, r8 = out`. The pointer-map unlink
primitives take the **node** (`0x181f60`) or the node index
(`[node+0x12]`), and no class slot takes the `(key, out)` signature. The
node is only available after the hash lookup, as `r12 = [rsi+0x10]` at the
class point `0x538d477`. So a class dispatch at the wrapper cannot unlink the
key without the node; the dispatch must be at the class point (where `r12`
is the node) or the wrapper needs a key-to-node find. Calling the whole-map
clear (`0x4589870`/`0x456a6c0`) or passing `out` as a flag would be wrong.

**Decision.** Stop at the missing piece rather than patch/skip the erase:
no code change this turn, no byte-checked dispatch, no env gate, no two-path
count. The next variable is a class dispatch at the class point `0x538d477`
with `r12` as the node (call the pointer-map unlink), or a documented
key-to-node find for the wrapper. No game data in the repo; the dump and
packs are in temp. Class-erase off, skip off, slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 303-304: the class point has the node/index, but not the map pointer (stop)

**Run 303 (register dump).** The class-point dump for the pointer-map class
(`class=0x7ffeb4ce2900`):

```
CLASS-POINT-PTR begin=0xdf9febc10 end=0xdf9fecc10 bucket=0xdf9fec010
class=0x7ffeb4ce2900 rcx=0xdf9fec000 rdx=0xfa14afeca0 r8=0xdf9fecc10
r9=0x3f0 rbx=0xfa14afeca0 rsi=<hash node> r12=0xdf9ea1370 node_idx=0xf947
node0=0xdf94732f8 node8=0xdf9ea0e10 node10=0xdf9473020 node18=0xdf9febc10
nodeA0=0xdf9ea0ab0 out=[df9febff0, df9fec000, df9fec010, df9febc10,
df9fecc10, df9fec000, 00, df9473020]
```

The **node** is `r12 = 0xdf9ea1370`; the **index** is `[r12+0x12] = 0xf947`.
`rcx = 0xdf9fec000` is `bucket - 0x10`, not the map; the container/map object is
not in the captured registers. The run-298 dump's container `0xdf94730d8` has
`[+0x98] = 0`, so the map is not `[container+0x98]` either.

**Run 304 (r14/map80/map98 added).** The class-point INT3 hook became unstable:
the run crashed at `presents=55 draws=163` with a write AV at `0x538d477`
(`info1=0x7ffeb3a3d477`), and `ERASE-FAULT` read the site's code bytes. The
extra reads/prints in the INT3 handler are not safe for this dispatch. Run
303's fault also moved to a different pointer-map class: `ERASE-FAULT
class=0x7ffeb4ce8ca0 node=0xdf9ae9180 node0=0x7 node8=0xffffffffffffff
node10=0x7ffeb4ce2ee0` (a second pointer-map variant, not 0x6632900).

**Stop.** The node/index is derivable (`r12`, `[r12+0x12]`), but the **map
pointer** is not: it is not `[container+0x98]` (that is 0), and the container
is not in the captured class-point registers. The class-point INT3 hook is
also not a stable dispatch site (run 304 crashed at the site), and the fault
class moves between pointer-map variants (0x6632900 vs 0x6638ca0). The missing
fields are the pointer-map object (the `map` for `0x181f60`) and a stable
capture; the trampoline page (title context) is the right place, not the INT3
handler. No dispatch was implemented, no erase patch/skip, and the diagnostic
`run.rs` change is reverted; the retained settings are unchanged.

No game data in the repo; the dumps and packs are in temp. Class-erase off,
skip off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 305: pointer-map-unlink-skip (two classes) is a negative result; the fault moves to class 0x1

**Implementation.** The stable trampoline at `0x538d477` now has
`RIPTIDE_POINTER_MAP_UNLINK_SKIP`: when set, it compares `[begin]` to
`base+0x6632900` and `base+0x6638ca0`; on a match it increments
`POINTER_MAP_SKIPS`, sets `RAX=0`, and jumps to the epilogue `0x538d529`
without calling the resource destructor and without the generic hash erase.
`class_probe=false` in that mode, so the resource classes and every other
class keep the normal hash unlink (class-erase off). Installed:
`RESOURCE-ERASE-TRAMPOLINE installed ... bytes=166 pointer_skip=true
class_probe=false`.

**Run 305.** `RESOURCE-ERASE-TRAMPOLINE counters skips=0 normals=104015
pointer_skips=12`; `presents=116 draws=349` (baseline 114/343). The run still
faults at `+0x538d68e`, but on a **third table**:

```
ERASE-FAULT node=0xdf9ff3fd0 node0=0x3 node8=0xffffffffffffff
node10=0xd00000000 begin=0xdf9ff3870 end=0xdf9ff4870 bucket=0xdf9ff4010
class=0x1 class0=0x0 begin0=0x1 begin8=0x7 begin10=0xffffffffffffffff
begin18=0x0
```

The table's `[begin]` is `1`, not one of the two pointer-map vtables, so the
two-class skip does not cover it: the erase metadata is
`((n8 & 0xf) << 4) | (n0 & 0xf) = 0xf3` and the index is
`0xf3 + 0x76 - 1 = 0x168`, past the bucket. `AV-CONTAINER ... c18=...4f
(79 entries) c20=0xdfa13d4f0`.

**Old walls / scene.** `+0x13360a3` and `+0x1884a` do **not** return (counts
0, so no revert for that reason). The scene/colour phase does **not** begin:
the last `D3D12-PRESENT image` is `nonzero=0 equal=true` (black) at
presents=116, then the wall.

**Verdict.** The two-class pointer-map-unlink-skip is a negative result: it
removes 12 nodes, but the fault family includes a third table whose `[begin]`
is `1`, and the run does not pass `+0x538d68e`. It is not the final fix. The
env-gated deviation stays off by default; **removal condition**: remove it
when the pointer-map unlink/map derivation is modeled, or when the class
dispatch covers the full heterogeneous family (including the `[begin]=1`
table). The next variable is that class-1 table (`begin=0xdf9ff3870`,
`node0=0x3`, `node8=0xffffffffffffff`, `node10=0xd00000000`) and the full
class set, not a wider skip.

No game data in the repo; the packs and dumps are in temp. Class-erase off,
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 305: the erase stack base is engine shutdown after WM_QUIT, not a load destructor

**The thread.** The run-305 dump (`riptide-wall-143n/cache/temp/d12fe633-...dmp`)
puts the fault thread at `tid=9736`, start address RVA `0x2215ea0` -- the
shared worker-thread thunk used by ~50 title threads. The main title thread is
`tid=12444`, start RVA `0x55e8b00`, created about 2 ms earlier. The fault
thread is a worker, but it is the one running the game loop.

**The stack base.** The game loop `+0x23cf0ef` calls `0x5441be0` and
`0x23cf210` (the frame) until `0x5441be0` returns true. `0x5441be0` is a
message pump (`xor edx,edx; call [rip+0x1351f34]; test eax,eax; sete al`): it
returns true when the pump returns 0, i.e. on `WM_QUIT`. On quit the loop calls
`[rsi+0xc0]` = the engine shutdown `0x4fd1ad0`, which sets the shutdown flag
and calls `0x4fd1b20` -> `0x4fd1d80` (`[+0x121a4]=1`, `0x11f830`,
`0x124760`) -> `0x124a20` (`0x22d3c20` -> `0x118560`, the CRT shutdown with the
5000 ms wait) -> the manager/resource teardown (`+0x182bdc` erase) -> the
`+0x538d68e` AV.

**Verdict.** This is **process/engine exit cleanup**: a `WM_QUIT` in the game
loop -> engine shutdown -> CRT exit -> manager destruction. It is not a normal
load-manager destructor after a completed load, and the process does not
continue after it; the AV is a symptom. Per the decision rule, stop patching
the teardown. The real blocker is the `WM_QUIT` before the menu: the next step
is to hook `PostQuitMessage`/the pump and log the caller (a title error path or
a window close), not a wider erase skip.

**The experiment.** The pointer-map-unlink-skip (commit 5e1b67c) is a teardown
patch: run 305 skipped 12 nodes, still faulted at `+0x538d68e` on a third
class-0x1 table, and neither `+0x13360a3` nor `+0x1884a` returned. It is now
**reverted** (`run.rs` restored to the pre-experiment state) and the evidence
stays for the record. Class-erase stays off; no erase patch/skip.

No game data in the repo; the dumps and packs are in temp. Slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 305: the loop waits on a title exit event, not WM_QUIT; the harness is not the quitter

**The pump is WaitForSingleObject.** `0x5441be0` is
`sub rsp,0x28; xor edx,edx; call [rip+0x1351f34]; test eax,eax; sete al;
ret`. The target global `0x6793b20` is the `WaitForSingleObject` IAT slot
(`0x146793b20` preferred VA); the run-305 dump reads it as
`KERNELBASE!WaitForSingleObject` (export RVA `0xC1BE0`). So the game loop
`+0x23cf0ef` calls `WaitForSingleObject([rsi+0x28], 0)` and exits when that
event is signaled (`WAIT_OBJECT_0`). It is not a `GetMessage`/`PeekMessage`/
`WM_QUIT` loop, so the `PostQuitMessage`/`PostMessageW` hooks are moot.

**The harness is not the quitter.** `tools/run-wall.py` only `kill_tree`s
(`taskkill /F /T`) when its `--timeout` expires (exit code 124); run 305 exits
with `0xC0000005` at ~35 s, not 124. `examples/run.rs` has no frame budget or
exit event (`SetEvent`/`CreateEvent` are absent; it loops/sleeps while the
title runs). The title imports `CreateEventA/W`, `ResetEvent`, `SetEvent`,
`WaitForSingleObject`; the exit event `[rsi+0x28]` is title-created and
title-signaled. The ~114-present consistency (~3.8 s) is the title's
loading-screen event, not a harness budget. **The harness-budget hypothesis is
refuted.**

**The next variable.** The quit is the title's exit event (`[rsi+0x28]`),
signaled by a title `SetEvent`. The next single variable is to hook the
`SetEvent` IAT slot (`0x6793b18`) and log the caller module/RVA and the handle;
the caller of the exit-event `SetEvent` is the title's exit condition
(loading-screen timer or error path). `PostQuitMessage` is not involved (the
title does not import it).

No game data in the repo; the dumps and packs are in temp. The teardown probe
stays reverted; class-erase off, slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 308-311: the exit is a title semaphore handshake, not WM_QUIT

**The hooks.** `RIPTIDE_EVENT_TRACE` patches the title's bound IAT slots for
`SetEvent` (`0x6793b18`), `WaitForSingleObject` (`0x6793b20`) and
`ReleaseSemaphore` (`0x6793b08`) after `bind_imports`, logs each caller's
stack, and resolves `NtQueryObject` to name the waited handle's type.

**The wait.** `EVENT-WAIT exit-handle=0x874 timeout=0 caller=+0x5441bec`;
`NtQueryObject` reports the handle as a **Semaphore**. The game loop
`+0x23cf0f3` calls `WaitForSingleObject([rsi+0x28], 0)` through the wrapper
`0x5441be0` and exits when it returns `WAIT_OBJECT_0` (`+0x23cf0fa`).

**The release.** `EVENT-RELEASE handle=0x874 count=1
stack=game_scarlett_master.exe+0x23cf0e5 <- +0x2215eca <- BaseThreadInitThunk
<- RtlUserThreadStart`. The release is from the game thread's timing/frame
function `0x4daa220` (a clock/sleep loop: `ebx += edx; cmp ebx,r8d; call
0x4daa2b0; vucomiss`) at the return address `+0x23cf0e5`. The `SetEvent` log
(handles `0x77c..0x7c0`, stacks `+0x4da42b6`/`+0x23cf0ef`/`+0x2215eca`) is the
per-frame events, not the exit; no `SetEvent(0x874)` occurs.

**Verdict.** The exit is a **title-internal semaphore handshake**: the game
thread releases semaphore `0x874` (`+0x23cf0e5`, from the `0x4daa220` timing
function) and the loop's `WaitForSingleObject(0x874, 0)` succeeds, so the loop
exits and runs the engine shutdown (`0x4fd1ad0`). It is not
`WM_QUIT`/`PostQuitMessage` (the title does not import it), not the harness
(`run-wall.py` only `taskkill`s on timeout; `run.rs` has no exit event or
budget), and not a device/PSO error. The high-level function is the game
thread `0x23cf...` (worker thunk `0x2215ea0`), and the state is the semaphore
count `0x874`. The next single variable is the game thread's exit decision
around `0x4daa220`/`0x23cf0e0` (why it releases the semaphore before the
menu), not the teardown.

The event trace is env-gated and off by default. No game data in the repo; the
dumps and packs are in temp. The teardown probe stays reverted; class-erase
off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 312: the exit loop releases and waits on the same semaphore (a shutdown handshake)

**Correction to run 308-311.** `0x4daa220` is not a frame limiter: it is
`jmp 0x7330`, and `0x7330` is `xor r8d,r8d; jmp [ReleaseSemaphore IAT]`. So
`0x23cf0e0 call 0x4daa220` is `ReleaseSemaphore([rsi+0x30], 1, NULL)`. The
clock/sleep function is the separate `0x4daa230`.

**Control flow.** `+0x23cf0d0`: `rcx=[rsi+0x30]`, `edx=1`, `call 0x4daa220`
(ReleaseSemaphore); then `+0x23cf0e5` a virtual `[rsi+8]+0x28`; then the loop
`+0x23cf0ef` does `WaitForSingleObject([rsi+0x28], 0)` (wrapper `0x5441be0`),
exits to `+0x23cf106` on `WAIT_OBJECT_0`, else calls the frame `0x23cf210` and
jumps back. `[rsi+0x28]` and `[rsi+0x30]` hold the same handle `0x874`, so the
loop releases the semaphore and then exits on it. The release has no
timeout/state branch around it; it is the loop's own handshake, not a
per-frame handshake.

**The semaphore.** The title imports `CreateSemaphoreW`/`CreateSemaphoreExW`
and `ReleaseSemaphore`. `0x1662430` is `CreateSemaphoreExW(NULL, ecx,
0x7FFF, NULL, 0, 0x100002)` (a counting semaphore, max 32767, initial = the
caller's count); `0x55e8840` is `CreateSemaphoreW(NULL, 0, 1, NULL)` (a binary
semaphore). The game thread is both the releaser (`+0x23cf0e0`) and the
waiter (`+0x23cf0f3`); the other `ReleaseSemaphore` sites (`0x55e8bdd`,
`0x55e904f`, `0x55e9349`, `0x55e945d`) are the thread-pool handoffs. There is
no second "menu ready" thread in this handshake.

**The frame state.** `0x23cf210` checks `[rsi+0xb8] | [rsi+0xa8]` (both zero
takes another path), `call [rsi+0xc0]`, `cmp byte [global], 2; je 0x23cf3cb`,
`call 0x23ceea0` (the load/update), `test bl` (its result), `cmp byte
[rsi+0xcd], 1`. The exit branch `+0x23cf106` runs the cleanup (`0x2483f40`,
`0xc9e5e0`, `0x5eb2a00`, `0x1f6e8e0`) and then the engine shutdown.

**Launch mode.** The runner passes only `--exe`/`--cache`/`--no-entry`; no
benchmark/QA/auto-exit argument is set. The exit is the title's own game-thread
handshake.

**Next variable.** The load-state decision that reaches this exit loop: the
global `== 2` check (`0x23cf247`), `bl` from `0x23ceea0`, and `[rsi+0xcd]`.
Read those at the release (or disassemble `0x23ceea0`/`0x23cf3cb`) to name the
load state (menu ready vs failure), not the teardown.

No game data in the repo; the dumps and packs are in temp. The event trace
stays env-gated/off; class-erase off, slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 312-315: the loop waits on semaphore 0x870, which is never released

**Corrections.** `0x23ceea0` is `jmp 0x5441be0` (the `WaitForSingleObject`
wrapper), so the frame body's `0x23cf254 call 0x23ceea0` is
`WaitForSingleObject([rsi+0x38], 0)`; `bl` is that wait's result, not a load
result. `0x23cf3cb` (`global == 2`) calls `0x5bfc340` and jumps to
`0x23cf254` (the `[rsi+0x38]` wait). The game loop's wait is on
`[rsi+0x28] = 0x870`, not the `0x874` the earlier trace misidentified: the
`0x874` was the startup wait (`0x23cef3e` on the global handle), and the
wrapper's internal return `0x5441bec` matches every caller.

**The boundary.** `STATE-POINT rsi=0x7ffeb6780cb8 bl=0xc0 global=0 cd=0 b8=0
a8=0 c0=0 h28=0x870 h30=0x874 h38=0x878`. The loop `+0x23cf0f3` waits on
`0x870`; `EVENT-WAIT exit-handle=0x870 timeout=0 caller=+0x5441bec;
type=Semaphore`. **No `ReleaseSemaphore(0x870)` occurs** (the release hook logs
none; the `0x23cf0e0` release is `0x874`, a different semaphore). The
`[rsi+0xb8] | [rsi+0xa8]` are zero (no work), `[rsi+0xcd] = 0`, `global = 0`.

**Verdict.** The loop waits for semaphore `0x870`, which never arrives. `0x870`
is the loop's **exit/transition** signal; `0x878` (`[rsi+0x38]`) is the frame
body's **menu/transition** wait; `0x874` is the game thread's own release (a
different semaphore). The `0x870` producer is not the title's
`ReleaseSemaphore` import; it should be a second thread or a DLL
(`xg_xs`/`chad`), or our model does not create it. The next single variable is
to hook `CreateSemaphore*`/`NtReleaseSemaphore` and the DLL release path to name
the `0x870` producer (the menu-ready signal), not the teardown.

The state-point hook (`RIPTIDE_STATE_POINT`) and event trace are env-gated and
off by default. No game data in the repo; the dumps and packs are in temp.
Class-erase off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 316-317: the 0x870 group is created by the title init on the harness thread

**Creation.** The new `SEM-CREATE` hooks caught the group:

```
SEM-CREATE ex handle=0x870 initial=0 max=32767 flags=0x0 access=0x100002
stack=0x166245a(CreateSemaphoreExW) <- 0x5ca7b5b <- 0x23ceeda <- 0x2241177
<- 0x81b253 <- 0x53ec04f <- 0x53ebf3a <- 0x661f0 <- 0x1d109c9 <- 0x5a91c0d
<- 0x56a1e5a(title) <- run.exe+0xd5e6e <- run.exe+0x362ba <- run.exe+0x16fe83
<- BaseThreadInitThunk
```

The same call creates `0x874` (`0x5ca7b69`) and `0x878` (`0x5ca7b77`); all
three are `CreateSemaphoreExW(NULL, 0, 32767, NULL, 0, 0x100002)` (initial 0,
max 32767). The creator is the title init `0x23ceed0` (`0x5ca7b50`), called on
the loader's game thread (`run.exe` is the thread entry, then the title
`0x56a1e5a`/`0x5a91c0d`/...).

**The init wait.** `0x23ceed0` then waits on the global handle
`[rip+0x7e41daa]` with a 10 ms sleep loop (`0x23cef37`..`0x23cef53`), then
sets `[rsi+0x1440]=1`, `[rip+0x7e41e0e]=1`, `[rip+0x7e41e09]=0`: the
startup/renderer handshake.

**The roles.** `0x870` (`[rsi+0x28]`) is the game loop's exit/transition;
`0x874` (`[rsi+0x30]`, released at `0x23cf0e0`) is a different semaphore;
`0x878` (`[rsi+0x38]`, the frame body's wait) is the menu/transition.
**No `ReleaseSemaphore(0x870)` occurs**; the producer is not the title's
`ReleaseSemaphore` import, and the harness thread (`run.exe`) only starts the
title init.

**Next variable.** Enumerate the title's threads/start functions (`0x55e8b00`
main vs the `0x2215ea0` workers) and check the `xg_xs`/`chad` release path and
the loader's `CreateThread` HLE. The missing producer is a second title thread
(renderer/streamer) or a DLL signal, not the teardown. The loop cannot leave
the `0x870` wait without it; the observed `+0x538d68e` exit is a separate
teardown/watchdog path.

The sem-create/event/state hooks are env-gated and off by default. No game
data in the repo; the dumps and packs are in temp. Class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 318-321: the 0x870 producer is the shutdown function, and the loop exits on a separate quit byte

**Correction to the earlier polarity.** `0x5441be0` is
`sub rsp,0x28; xor edx,edx; call [WaitForSingleObject]; test eax,eax; sete al`,
so it returns 1 when the wait is signaled and 0 on timeout. The game loop
`0x23cf0fa jne 0x23cf106` therefore leaves when `[rsi+0x28] = 0x870` is
**signaled**: `0x870` is a stop signal, not a work/ready gate. The new pump
trace shows every sampled wait timing out:
`EVENT-WAIT-PUMP handle=0x870 timeout=0x0 result=0x102 tid=<game loop>` at
`+0x5441bec <- +0x23cf0f8`. The loop renders while `0x870` is not signaled.

**Who produces 0x870.** The semaphore is created and stored by
`0x5ca7b50` at global `0xa210ce0` (`mov [rip+0x456917c],rax`, the first of four
`CreateSemaphoreExW(NULL,0,32767,NULL,0,0x100002)` calls). The only code that
releases it is `0x23cf5d0`:

```
0x23cf5d0 push rsi; sub rsp,0x20
0x23cf5d5 mov rcx,[0xa210ce0]        ; sem A = 0x870
0x23cf5dc mov edx,1
0x23cf5e1 lea rsi,[0xa210ce0]
0x23cf5e8 call 0x4daa220             ; ReleaseSemaphore(0x870,1,NULL)
0x23cf5ed call 0x1f6e540
0x23cf5f2 mov rcx,[0xa210d08]        ; the created game-loop thread handle
0x23cf5f9 call 0x5b32780             ; WaitForSingleObject(thread, INFINITE)
```

The function is called only from `0x26059ab`, inside the shutdown dispatcher
`0x2605980` mode 1 (`cmp ecx,1`). `0x2605980` has no direct, indirect, or
relocated caller in the image, so this path is not reached in the run. **No
`ReleaseSemaphore(0x870)` occurs**; the narrowed release hook now logs the
first three releases of each of `0x870/0x874/0x878/0x87c` and shows none for
`0x870`.

**The threads all exist.** The `CreateThread` IAT hook (`0x67934a0`) logs every
title thread with its start RVA, parameter, handle and OS tid:

```
CREATE-THREAD start=+0x55e8b00  tid=20600 creator=15364   (title game/main thread)
CREATE-THREAD start=+0x23cefb0  tid=19000 creator=15364   (via 0x23cef1f; game-loop body 0x23cefe0)
CREATE-THREAD start=+0x23cf4f2  tid=14288 creator=19000   (render/present thread; PRESENT image tid=14288)
CREATE-THREAD start=+0x2215ea0  tid=19172..22496 creator=15364 (CRT worker thunks)
```

`tid=15364` is the loader-spawned title entry thread (stack `0x56a1e5a` then
`run.exe` then `BaseThreadInitThunk`). The game loop is the `0x23cefb0` thread;
the presents are on the `0x23cf4f2` thread. Nothing is skipped or failed.

**xg_xs/chad do not signal it.** `xg_xs.dll` is imported for only
`XGCreateTextureComputer` and `XGSuggestSwizzleMode`; `chad.dll` for
`XDspActivate/ConnectWithMaximumStreamLimit/Deactivate/Disconnect/SubmitCommand`.
Neither imports a thread or semaphore API, so neither can release `0x870`.

**The actual exit is a separate quit byte.** The frame body consumes a global
quit byte at the end of every frame:

```
0x23cf2d8 xor eax,eax
0x23cf2da xchg byte [rip+0x51591a4],al   ; global 0x7528484
0x23cf2e0 test al,al
0x23cf2e2 jne 0x23cf323                  ; nonzero -> teardown
0x23cf2e4 ret                            ; normal frame
```

`0x23cf323` sets `[TLS+0x121a4]=1`, calls `0x9796d0`/`0x5eb2a00`, and enters
`0x4fd1ad0` engine shutdown -> `0x4fd1d80` -> CRT exit `0x124760`/`0x22d3c20`
-> manager teardown -> the `+0x538d68e` erase AV. This is the path the run
takes (presents stop after ~117 frames; fault `tid=16132`, the game-loop
thread, at `+0x538d68e`).

**Who sets the quit byte.** The new `QUIT-POINT` hook at the write
`0x23caa20` (`mov byte [rip+0x515da5d],1`) fires once, with `before=0`, on
`tid=6148` (the title entry/main thread):

```
QUIT-POINT before=0 quit=0x7ffeb3a98484 tid=6148
  +0x23caa20 <- +0x22572bc <- +0x21b8999 <- +0x81b2e8
  <- +0x53ec05e <- +0x53ebf3a <- +0x661f0 <- +0x1d109c9
  <- +0x5a91c0d <- +0x56a1e5a <- run.exe <- BaseThreadInitThunk
```

`0x22571e0` calls `0x23ca960` (the staged shutdown request); `0x23ca960` runs
the `0x23caa02`/`0x23caa20` stage that sets the quit byte. `0x23ca960` is
reached from `0x81b270` (a CRT exit/`atexit` destructor) via `0x21b8960`, on
the main thread's exit path. The `APP-STATE` hook at `0x661f0` shows the run
loop at `0x4eacc70` is still on its default dispatcher `0x661e0`
(`dispatcher=+0x661e0`, `state=0x1`, timing object `0x7122da0` zero), and the
quit is taken from inside that lifecycle/exit call.

**The init handshake is not waiting on 0x870.** `0x23ceed0` waits on
`[0xa210ce8] = 0x874` (`0x23cef37`), and the game loop releases `0x874` at
`0x23cf0e0` once at loop entry:
`EVENT-RELEASE handle=0x874 count=1 tid=19000 stack=+0x23cf0e5 <- +0x2215eca`.
So the startup handshake completes; it is not the missing producer.

**Verdict.** The producer of `0x870` is the shutdown function `0x23cf5d0`, on a
mode-1 shutdown path that is never taken. The game loop cannot leave the
`0x870` wait through that producer in this run; it leaves through the separate
global quit byte `0x7528484`, set by the title's own main-thread lifecycle /
CRT-exit path (`0x81b270 -> 0x21b8960 -> 0x22571e0 -> 0x23ca960 -> 0x23caa20`).
The observed process exit is therefore a separate lifecycle/exit path, not a
missing thread, a missing DLL release, or the `0x870` producer. The teardown
AV is the consequence of that quit, not the cause.

The `CreateThread`, group-release, `QUIT-POINT` and `APP-STATE` traces are all
env-gated (`RIPTIDE_EVENT_TRACE`, `RIPTIDE_QUIT_POINT`, `RIPTIDE_APP_STATE`)
and off by default. No game data in the repo; dumps/packs are in temp.
Class-erase off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 322-324: the entry never joins the game loop; the loop's frame sink is the exit

**Correction to the "quit byte" section.** The entry does not return, and the
process does not die from a thread join. In run 323/324 the main thread is
still inside its phase pump when the process faults: `PUMP-RESULT n=0..4` all
return `al=1` (continue), and the fault thread is the game-loop thread
(`EXC tid=5196` in run 323, `tid=18296` in run 324), not the main thread
(`tid=7820` / `21192`). The `0x7528484` byte is a request flag: the frame body
consumes it at `0x23cf2da`, and `0x23cf323` is a one-time TLS/refcount path
that returns to the loop (`0x23cf2e4 ret`). The loop continues afterwards:
`EVENT-RELEASE handle=0x87c` from `0x23cf2d3` on the game-loop thread, and the
presents keep coming (115-124). It is not the exit.

**1. The entry path has no wait or join.** `0x5a91bd0` is the CRT common main
(`__p___argc`/`__p___argv` are its only imports); it calls the title's `main`
at `0x1d109b0`:

```
0x1d109b0  sub rsp,0x28
0x1d109bb  call 0x221edc0          ; init: creates the 0x55e8b00 worker
0x1d109c0  test al,al
0x1d109c2  je 0x1d109d2            ; init failed -> return
0x1d109c4  call 0x4eacc70          ; pump -> 0x661e0 -> 0x53ebea0 phase machine
0x1d109c9  test al,al
0x1d109cb  jne 0x1d109c4
0x1d109cd  call 0x221ef90          ; shutdown
0x1d109d2  mov eax,[exit code]; ret
```

`0x5a91bd0`, `0x1d109b0`, `0x221edc0` and `0x221ef90` contain **no
`WaitForSingleObject`, `WaitForMultipleObjects` or thread join**. The only
wait in the init-created worker `0x55e8b00` is on its own task handle
`[rbx+0x118]` (`0x55e8b24`, INFINITE), not on `0xa210d08`. The only code that
reads the game-loop handle `0xa210d08` is the shutdown function `0x23cf5d0`
(`0x23cf5f2`), which is never called.

**2. No thread-handle wait occurs at all.** The `WaitForSingleObject` hook now
queries the object type and logs any Thread-type wait
(`EVENT-WAIT-THREAD`, with `stored_loop` and `match`). The run logs **no
`EVENT-WAIT-THREAD` lines**: no `WaitForSingleObject` on a Thread-type handle
happened before the fault. The loader's host thread handle is therefore not
being joined early, and changing thread-handle semantics would not alter the
run.

**3. `0xa210d08` is correct and joinable.** `0x23ceed0` stores the
`CreateThread` return value there (`0x23cef1f`); in run 324 that is handle
`0x884` for OS tid `18296`, the game-loop thread. The join site `0x23cf5f2`
reads the same global. The handle is a real host thread handle, and the only
waiter is the uncalled `0x23cf5d0`. The entry does not own or wait on it.

**4. What actually ends the run.** The phase pump runs `0 -> 1 -> 2 -> 3`:

```
PUMP-RESULT n=0..4  al=1        (all continue)
APP-STATE phase 0 -> want 1
APP-STATE phase 1 -> want 2     (0x81b200: engine start)
APP-STATE phase 2 -> want 3     (0x81b270: constructs the shutdown callback)
APP-STATE phase 3 (mode 0 external)
```

Phase 1 is the engine start: its create stack is
`0x23cef1f <- 0x2241177 <- 0x81b253 <- 0x53ec04f <- 0x53ebf3a <- 0x661f0 <-
0x1d109c9`, i.e. the game-loop thread is created from inside the state-1
handler. Phase 2 (`0x81b270 -> 0x21b8960 -> 0x22571e0`) builds a callback from
`0x4fd1ad0` (target) and `0x4fd1ab0` (thunk) and calls `0x23ca960`.

The game-loop thread then calls that sink every frame. The `FRAME-TICK` hook at
the call site `0x23cf241` (`call [rsi+0xc0]` with `rcx = rsi+0xa8`) shows:

```
FRAME-TICK rsi=base+0xa210cb8 b8=0x0 a8=base+0x4fd1ad0 c0=+0x4fd1ab0
```

`0x4fd1ab0` is a thunk: `mov rax,[rcx]; lea rcx,[0x4fd1ad0]; cmp rax,rcx;
je 0x4fd1ac2; jmp rax` - it calls `[rsi+0xa8]`, which still holds the base
`0x4fd1ad0`. `0x4fd1ad0` calls `0x4fd1b20`, whose chain reaches
`0x4fd1d80` (`[TLS+0x121a4]=1`), `0x124760`/`0x124a20`, `0x22d3c20` (CRT exit)
and the manager teardown erase at `+0x538d68e`. The fault stack of the
game-loop thread is exactly this:

```
EXC tid=18296 rip=+0x538d68e
 ... +0x503e94e ... +0x4fd1de0 <- +0x4e4ba89 <- +0x4fd1ae5
 <- +0x23cf247 (frame body after call [rsi+0xc0]) <- +0x23cf104
 <- +0x2215eca (thread start)
```

The render thread (`tid=12188`, created by the game loop at `0x23cf4f2`)
keeps presenting after the sink is installed. The process then dies of the
erase AV.

**Verdict.** The entry is not designed to return after spawning the loop, and
it is not blocked on a join. Its `main` phase pump is alive; the game-loop
thread is a child created by phase 1. The loop exits because phase 2 installs
the base `0x4fd1ad0` shutdown callback into the frame sink at
`0xa210d60` (`[rsi+0xa8]`), and the frame body invokes the sink
(`0x23cf241`) on the work branch. The correct process-lifetime mechanism is
the game-loop thread staying in its frame loop with a real tick; the next
single variable is the sink install: why phase 1 sets `want=2` (shutdown) and
who should replace the base `0x4fd1ad0` at `0xa210d60` before the loop runs.
Thread-handle semantics are not the variable.

The thread-wait, phase-dispatch, pump-result and frame-tick traces are
env-gated (`RIPTIDE_EVENT_TRACE`, `RIPTIDE_PHASE_DISPATCH`,
`RIPTIDE_PUMP_RESULT`, `RIPTIDE_FRAME_TICK`) and off by default. No game data
in the repo; dumps/packs are in temp. Class-erase off, slot 85, `0x89`/`0x20`/
`0x87`, present-offscreen gate stay; #500 is draft.

## Run 325: want=2 is the normal frame-begin phase; 0x4fd1ad0 is the present tick, not a shutdown

**Correction to "the frame sink is the exit".** `TICK-RETURN` (the hook after
`0x23cf241 call [rsi+0xc0]`) fires **64+ times** with the same object and
returns to the loop, while `FRAME-TICK` fires 32+ times on the game-loop
thread. `0x4fd1ad0` is the installed frame/present callback and it returns
every frame; it is not a one-shot shutdown. The run still presents 116 frames
and faults later in the same thread, so phase 2 is a normal stage and the
remaining failure is the resource erase, not a quit phase.

**1. Phase map and transitions.** The dispatch is `0x4eacc70 -> 0x661e0 ->
0x53ebea0`; `0x53ebfe0` switches on the phase byte and calls the handler, and
`0x813660` writes the next phase (`mov word [rcx+0x12], dx`):

```
phase 0 -> 0x810f00: mov dx,1; jmp 0x813660          -> want 1
phase 1 -> 0x81b200: engine start (0x222d390, 0x22161f0, 0x5ea68e0,
         0x2240da0); mov dx,2; jmp 0x813660          -> want 2   (unconditional)
phase 2 -> 0x81b270: 0x21b8960; mov dx,3; jmp 0x813660 -> want 3   (unconditional)
phase 3 -> 0x812620: checks 0x450920 / 0x38d7c0; runs the update
         calls; mov dx,4                             -> want 4
phase 4 -> 0x21b68d0: deletes the old callback, 0x21b6960,
         mov dx,2; jmp 0x813660                      -> want 2   (loop)
phase 5 -> 0x21b6910: mov dx,6                       -> want 6
phase 6 -> 0x21b6950: jmp 0x2246820
```

The steady loop is `2 -> 3 -> 4 -> 2` (begin/update/end); want=2 is the
normal frame-begin, not a quit. Phase 1's `mov dx,2` at `0x81b256` has no
conditional and no input check before it, so no boot/profile/entitlement check
selects it.

**2. Dumps.** `APP-STATE` and `PHASE-DISPATCH` at phase 1 show
`cur=1 want=2 b8=0 a8=0 c0=0` (the sink is still unset). After phase 2 runs,
`FRAME-TICK` shows `rsi=base+0xa210cb8 b8=0 a8=base+0x4fd1ad0
c0=+0x4fd1ab0`; `TICK-RETURN` shows the same values and returns. The phase-2
callee `0x21b8960` is the engine bring-up: it has a TLS/global init guard and
calls `0x5ea6930` in a sleep/retry loop, then starts the subsystem pointers,
`0x21b8b20`, `0x21b8bd0`, `0x21b8c80`, `0x228f870(2)`, `0x282f3c0`,
`0x282f810`, `0x26b1e60` and `0x1d67570`.

**3. The correct phase and sink.** Phase 3 (`0x812620`) is the update phase of
the `2->3->4->2` loop. The installed sink is the present path, not a base
that must be replaced: `0x4fd1ad0` calls `0x11f740` and `0x4fd1b20`;
`0x4fd1b20` calls `0x4fd2280` and the present/flip helpers `0x11f820` /
`0x11f810` / `0x11fa50` (`xchg` of the frame globals, prepare/present). It
returns on every sampled frame (`TICK-RETURN n=0..63+`). The `0x4fd1ab0`
thunk is the indirection that calls `[rsi+0xa8]`; the engine installed
`0x4fd1ad0` there, and there is no evidence of a missing game/menu sink.

**4. Launch/boot inputs.** The only launch inputs are the CRT
`__p___argc`/`__p___argv` values passed to `main` at `0x1d109b0`; the
`0x81b200 -> want 2` transition is unconditional. No failed profile,
entitlement, server or storage check selects a quit phase in this run.

**Verdict.** want=2 is normal; phase 2 installs the present tick and the tick
returns. The observed failure is not a quit and not a missing phase input. The
game-loop thread faults at `+0x538d68e` after ~116 frames inside the same
present/resource path, which is the original erase blocker. The next single
variable is the erase target/class reached from the present path (the fault
node and its owner), not the phase machine, thread handles, or an entitlement
check.

The tick-return and frame-tick traces are env-gated (`RIPTIDE_TICK_RETURN`,
`RIPTIDE_FRAME_TICK`). No game data in the repo; dumps/packs are in temp.
Class-erase off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 326-327: the metadata guard hits the type-5 table and stalls; state 0..3 is not the hash contract

**Guard implemented.** `install_erase_metadata_guard` (`RIPTIDE_ERASE_GUARD`,
off by default, id `hash-metadata-guard`) patches the five bytes at
`0x538d444` (`mov ecx,[rsi+8]; mov eax,[rsi]`) with a trampoline. The
trampoline computes `state = ((node8 & 0xf) << 4) | (node0 & 0xf)`; when
`state > 3` it logs the state/node/table/caller and returns the not-found path
`0x538d526` with `rsi=0` (no value read, no bucket index, no bitmap clear).
Valid nodes execute the original two instructions and resume at `0x538d449`.
The pure classifier is in
`crates/riptide-loader/src/hle/resource_container.rs` (`hash_state`,
`is_hash_metadata`, with a unit test).

**Measurement.** The guard fires immediately in the type-5 table, not at the
present-path fault:

```
ERASE-GUARD n=0 state=0x45 node=0xdf947f010 n0=0xdf947e465 n8=0xdf947e464
  n10=0xdf947d450 table=0xdf94730f0 t0=0x8000000000000000 t10=0 t18=0
ERASE-GUARD n=1 state=0x46 node=0xdf9480010 ...
ERASE-GUARD n=2 state=0x47 node=0xdf9481010 ...
... n=7 state=0x4c
```

The node links are ordinary heap links (`0xdf947e465`/`0xdf947e464`), not the
fault node's `n0=0x7ffeb84e01b7`, `n8=0x00ffffffffffffff`; the low nibbles are
the node metadata, and the state for these valid nodes is `0x45..0x4c`, not
`0..3`. Returning not-found for them stalls the load: the run timed out after
60 s with `presents=1`, `draws=0`, never reached the present path or
`+0x538d68e`, and did not reach `+0x13360a3`/`+0x1884a`. No colour/menu frame
appeared and there were no frames to measure for memory growth.

**Verdict.** `state 0..3` is not the valid hash metadata contract. The
observed valid type-5 nodes use `0x45..0x4c`; the fault node differs in its
**link values**, not merely its state: its `n8` is `0x00ffffffffffffff` (a
mask, not a heap pointer) and its `n0` is `0x7ffeb84e01b7` (a title-image
address). The metadata guard as specified is too broad and must stay off. Per
the stop rule, the guard hit another class/table (`0xdf94730f0`, nodes
`0xdf947f010`..) and is not widened. The next variable is the link-pointer
validity of the fault node (a node whose masked link is not in the table's
pool), not the low-nibble range.

The guard is `hash-metadata-guard`; removal is documented in
`resource_container.rs`. All other traces stay env-gated/off. No game data in
the repo; dumps are in temp. Class-erase off, slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 328-329: the sentinel marker is post-unlink; the out-struct fields are not the pool

**Sentinel-only guard (run 328).** The `hash-sentinel-guard` classifier
(`is_sentinel_node`: `n8` mask or a link outside the node's region) ran the
whole pass but recorded `hits=0 normals=103476`: it never classified the fault
node as a sentinel. The run still faulted at `+0x538d68e` with
`presents=76, draws=226`. The guard site is `0x538d444`, before the unlink;
the fault node's `n8` there is a normal heap link, not the mask.

**The fault node (INSERT-FAULT, run 328).**

```
node=0xdf983cc40 node0=0xdf983ccf6 node8=0xffffffffffffff
node10=0x7ffeb2ba2ee0 begin=0x0 end=0xdfa130f70 bucket=0xdfa11a690
foreign=true
```

`n8=0xffffffffffffff` (masked `0x00ff_ffff_ffff_fff0`) is the end/head marker,
and `n0=0xdf983ccf6` is a pool link. This marker is written by the unlink code
(`0x538d61f`, `mov [rsi+r15+8],rax`) **after** the guard, so the guard cannot
see it at `0x538d444`. The node is a data node at the guard and becomes the
list terminator during the unlink.

**Foreign/pool guard (run 329).** Adding `is_foreign_node(node, begin, end)`
with the out-struct fields `[rbx+0x18]`/`[rbx+0x20]` fired on the valid
type-5 nodes, not only the fault node:

```
ERASE-GUARD node=0xdf947f010 n0=0xdf947e465 n8=0xdf947e464 begin=0xa0f0 end=0x10
  foreign=true
ERASE-GUARD node=0xdf9480010 ... begin=0xa0f0 end=0x10 foreign=true
```

The out struct at the guard is not the table pool: valid type-5 nodes report
`begin=0xa0f0 end=0x10`, while the fault reports `begin=0x0
end=0xdfa130f70`. Returning not-found on `foreign` stalls the load:
`presents=1, draws=0`, timeout 120 s; no `+0x538d68e` pass, no
`+0x13360a3`/`+0x1884a`, no colour/menu frame.

**Verdict.** The fault is not a bucket-head/data-node distinction that can be
made at `0x538d444`: the sentinel marker appears only after the unlink, and the
out-struct `+0x18`/`+0x20` fields are not the pool `[begin,end)`. The failure
is the **post-unlink bitmap index/pool base**: the fault clears
`[bitmap + index]` with the index derived from the out struct's `begin` (0 in
this run; 300 in the earlier page dump) against a small bitmap, so the node
looks sentinel-like only after its links are rewritten. Per the stop rule, the
guard hit valid type-5 nodes and is not widened. Both classifiers stay off by
default; the run still faults at `+0x538d68e`.

The next variable is the out-struct/bitmap layout: identify the real pool
`[begin,end)` and bitmap capacity fields (the observed `+0x10/+0x18/+0x20`
are not it) before any sentinel or foreign guard is meaningful. No class
whitelist and no widening. No game data in the repo; dumps are in temp.
Class-erase off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 330-333: a bounded erase no-op reaches 124 presents, then the appdata0.rpf wall

**Bounded no-op.** `RIPTIDE_ERASE_NOOP` (off by default) makes the found-node
path at `0x538d444` return the not-found result for the first
`RIPTIDE_ERASE_NOOP_LIMIT` erases once `RIPTIDE_ERASE_NOOP_AFTER` presents have
been accepted. It is a reachability experiment, not a fix.

**Run 331 (after=100, limit=2048).** The no-op activates at present 100 and
skips the present-path nodes
(`node=0xdf9633eb0/0xdf9ff0f90/0xdf983cbf0/...`, table `0xdf94730f0`). The run
reaches **117 presents** and then faults at a **different site**:
`rip=+0x538d67b` (`and dword [rax+r13*4],ecx`, the first bitmap clear;
`info0=1`, `info1=0x37e854dc`), with `INSERT-FAULT node=0xdfa153290
begin=0xdfa3a1f80 end=0xdf9be16f0` (begin > end). The no-op moved the fault
from the second bitmap clear to the first; it did not remove it.

**Run 333 (counter fix, same bounds).** The no-op reaches **124 presents,
389 draws** and the erase fault does not occur. The run then hits a different
named wall: a C++ exception `0xe06d7363` on the game-loop thread and a
breakpoint at `+0x2474ce1` with `rsi=0x80070057` (E_INVALIDARG), owner
`memory`, path key buffers `appdata0.rpf` / `ppdata0.rpf`. Presents 122-124
are still the uniform mask (`nonzero=0`, `equal=true`); no colour/menu frame
appears. The bounded no-op therefore lets the present loop continue past 116
but the next wall is the `appdata0.rpf` file/path open, not the erase.

**Header comparison (run 332).** With the existing header-preserving shift
(`RIPTIDE_COPY_SHIFT_HEADER`, payload at `dest+0x20`, size `0x87` instead of
`0x89`), the run reaches **125 presents** and still faults at `+0x538d68e`
with `INSERT-FAULT node=0x7f9ff0fe0 node0=0x6 node8=0xffffffffffffff
begin=0x0 end=0x7fa130f70`. The shift does not change `begin=0`; the real pool
bounds are on the caller stack (`stack_b8=0x7f9ff0c80`,
`stack_c0=0x7f9ff1c80`). The erase reads `out+0x18` (`rbx+0x18`), which is 0,
not the stack's pool begin. The `0x89` copy is not the cause of the zero
begin; even the preserved-header copy leaves `out+0x18=0`.

**Verdict.** The no-op is a useful reachability probe but not a fix. It gets
past the erase fault to 124 presents and exposes the next wall
(`appdata0.rpf`, E_INVALIDARG 0x80070057, breakpoint `+0x2474ce1`). The
correct erase remains the task, and the immediate erase-side defect is the
out-struct `+0x18` pool begin being 0 while the caller stack carries the real
`begin/end` (`+0xb8`/`+0xc0`); the copy shift does not affect it. The no-op and
the copy shift stay off by default and named/removable. No colour/menu frame
appeared; presents are the uniform mask.

No game data in the repo; dumps are in temp. Class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 333-335: the appdata0.rpf "wall" is an open-list D3D12 reset, and the fix removes it

**Diagnosis (run 333).** The breakpoint at `+0x2474ce1` is preceded by a loader
failure, not a file open:

```
D3D12-LIST reset state ptr=0x21e408e6780 calls=307 reset_calls=228
  closed=0 kind=0 allocator=0x21e42881bc0
D3D12-LIST reset failed kind=0 hr=0x80070057
BREAKPOINT rip=+0x2474ce1 ... rsi=0x80070057 owner=memory
  path key buffer: appdata0.rpf / ppdata0.rpf
```

`0x80070057` is `E_INVALIDARG` from the **host command-list Reset**. The list
was open (`closed=0`) with 79 calls since the last reset; D3D12 refuses to
reset an open list. The `appdata0.rpf`/`ppdata0.rpf` strings are the title's
memory-owner/path-key labels at the assert, not the failing call. The earlier
`appdata0.rpf` mount is separate and succeeded: `GetFileAttributesW` and
`CreateFileW` both opened `G:\appdata0.rpf`, and the filesystem/DStorage HLE
did not reject a valid argument.

**Loader fix.** `list_reset` now closes an open list with pending calls before
the host reset (`list_close`, which also records the pending plane passes). The
fix is in `d3d12_xs.rs` and logs `D3D12-LIST reset close-open`; a failed close
returns its HRESULT.

**Run 334 (no-op after=100, limit=2048).** No `reset failed` lines and no
breakpoint; the resets report `closed=1` and the run reaches **119 presents**
before the erase fault returns at `+0x538d68e` (the no-op's 2048-skip bound was
exhausted). **Run 335 (limit=20000).** The no-op skips 20000 nodes and reaches
**114 presents** before the same erase family faults at `+0x538d67b` (first
bitmap clear) after the bound. The reset wall is gone; the erase remains the
next wall. No colour/menu frame appears; presents stay the uniform mask
(`nonzero=0`, `equal=true`).

**Header note (run 332).** The copy shift (`dest+0x20`, `0x87`) leaves the
erase's `begin=0`; the real pool bounds are on the caller stack
(`stack_b8=0x7f9ff0c80`, `stack_c0=0x7f9ff1c80`). The erase reads
`out+0x18` (`rbx+0x18`), which is 0. The copy is not the cause of the zero
begin.

The no-op and shift remain diagnostic/off by default. No game data in the
repo; dumps are in temp. Class-erase off, slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 336-337: out+0x18 == 0 is not the not-found contract; the caller stack begin distinguishes the fault

**Trace at 0x538d444 (run 336, trace+begin guard).** `out+0x18` is not
consistently nonzero on normal calls, and `out+0x18 == 0` also occurs on early
type-5 nodes:

```
ERASE-TRACE n=0 node=0xdf947f010 out18=0xa0f0 out20=0x10 key=0x60 stack_begin=0xa0f0 stack_end=0x10
ERASE-TRACE n=1 node=0xdf947f070 out18=0xdf947f470 out20=0x0 key=0x20 stack_begin=0xdf947f470
ERASE-TRACE n=2 node=0xdf947f090 out18=0x7ffeac5da0a6 out20=0xcc53eb040018188c key=0x70
ERASE-TRACE n=3 node=0xdf947f100 out18=0x290 out20=0x0 key=0x30
ERASE-TRACE n=4 node=0xdf947f130 out18=0x0 out20=0x0 key=0x10 stack_begin=0x0
ERASE-TRACE n=5 node=0xdf9482010 out18=0x0 out20=0x0 key=0x10 stack_begin=0x0
...
```

The values at `out+0x18` mirror the caller stack `[rsp+0xb8]`
(`stack_begin`). The early `out18=0` calls have `stack_begin=0`, `key=0x10`,
table `0xdf94730f0`; they are lookups with no caller pool.

**Begin guard result (run 336).** The guard
(`RIPTIDE_ERASE_BEGIN_GUARD`, `out+0x18 == 0` ? not-found) fired on those early
nodes (`ERASE-BEGIN-GUARD n=0..6 node=0xdf947f130/0xdf9482010/...`) and
stalled the load: `presents=1`, `draws=0`, timeout 180 s. The guard is too
broad and is not widened.

**Trace only (run 337).** The run reaches **119 presents, 358 draws** and
faults at `+0x538d68e`. `INSERT-FAULT node=0xdf983cc40 node0=0xdf983ccf6
node8=0xffffffffffffff node10=0x7ffeb2ba2ee0 begin=0x0 end=0xdfa130f70
bucket=0xdfa11a690 foreign=true stack_b8=0xdf983c440 stack_c0=0xdf983d440`.
The fault node **is inside** the caller stack pool
(`0xdf983c440..0xdf983d440`), but `out+0x18` is 0. So `out+0x18 == 0` is not
the title's not-found value for the fault: the caller stack carries the real
pool begin/end, while the out struct was not filled.

**Distinguishing field.** `[rsp+0xb8]` (caller pool begin, mirrored as
`stack_begin`) is the discriminator: the early `out18=0` lookups have
`stack_begin=0`; the fault has `out18=0` with `stack_begin=0xdf983c440` and
the node inside `[stack_begin, stack_end)`. The correct fix is either filling
`out+0x18` from the caller's `[rsp+0xb8]` when it is zero, or treating
`out18==0 && stack_begin!=0` as the fault case. Per the instruction to name
the field before changing anything, the guard is left as the off-by-default
`out+0x18 == 0` probe and is not widened.

No colour/menu frame appeared; `+0x13360a3`/`+0x1884a` never returned. Real
erases still happen in the trace-only run (the nonzero `out18` samples).
The trace/begin guard are env-gated/off; the no-op and copy shift remain off.
No game data in the repo; dumps are in temp. Class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 338-339: the out+0x18 fill does not fire; begin was never 0 at the erase

**Fill candidate.** `RIPTIDE_ERASE_FILL_BEGIN` (off by default) writes the
caller frame's `[rsp+0xb8]` into `out+0x18` when `out+0x18 == 0` and the caller
value is nonzero. It counts fills, existing-nonzero and no-caller cases. Run
338/339 recorded `fills=0 nonzero=99658 no_caller=4419`: the fill never
applied, and the run still faults at `+0x538d68e` (`presents=122`, `draws=367`).

**The real erase values (ERASE-FAULT, run 339).**

```
ERASE-FAULT node=0xdf983cc40 begin=0xdf983c440 end=0xdf983d440
  bucket=0xdf983cfb0 class=0x7ffeb2ba14a8 begin0=0x7ffeb2ba14a8
  begin8=0xd00000001 begin10=0x0 begin18=0x200000000
  guard_node=0xdf983cc40 guard_begin=0x0 guard_out=0xe81c2ff240 guard_key=0xb0
  rax=0xdf983cfb0 rbp=0xffffffffffffff6 r9=0x100000000000008
```

`out+0x18` is **0xdf983c440**, not 0; the node is inside
`[0xdf983c440, 0xdf983d440)`. The guard's `[rsp+0xb8]` (`guard_begin`) is 0,
so the fill condition (`out+0x18 == 0 && caller != 0`) is false. The earlier
`INSERT-FAULT begin=0` was a register mix-up: that log read `out` from `r14`
(the table) instead of `rbx` (the out struct). The `INSERT-FAULT` now reads
`rbx` for `out`; the `ERASE-FAULT` values above are the correct erase values.

**Verdict.** The begin=0 theory is retracted: the erase's pool begin is
nonzero and the node is inside the pool. The fault is the **bitmap index**:
`r9=0x100000000000008` (2^56+8) is used as `[rax + r9*4]`, far outside the
bitmap, with `rax=0xdf983cfb0` (the bucket). The fill candidate is not the fix
and stays off/named/removable. The next variable is the index computation
(`r9`/`r13`/`rbp` and the key `0xb0`), not the out begin.

No colour/menu frame; `+0x13360a3`/`+0x1884a` never returned; real erases still
happen (`nonzero=99658`). The fill/trace/begin guard and no-op/copy shift are
off by default. No game data in the repo; dumps are in temp. Class-erase off,
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 340: the index formula and the 2^56 high bits

**Formula (0x538d444..0x538d68e).** With `node = rsi`, `key = r15`,
`out = rbx`, `table = r14`:

```
state = ((node[8] & 0xf) << 4) | (node[0] & 0xf)
exact-key test: (state << 4) == key            ; 0x538d48e `sub rax,r15`
mismatch:      rax = (state << 4) - key        ; 64-bit, zero-extended state
               hb  = rax >> 8                  ; 0x538d5f0
               rbp = rax >> 4                  ; 0x538d5f4
node slot:     r13 = node + key
unlink:        writes node[key], node[key+8], node[key-0x10], node[key-8]
after 0x515b1d0:
  r13 = (node - out[0x18]) >> 4                 ; 0x538d65f
  r9  = ((rbp + r13) - 1) >> 4                  ; 0x538d66b..0x538d687
  bitmap = out[0x10]; and dword [bitmap + r9*4], ~(3 << 2*(...))
```

At the fault: `node=0xdf983cc40`, `begin=out[0x18]=0xdf983c440`,
`key=0xb0`, `node-begin=0x800`, expected index `0x80`, expected word
index `0x8`. The computed `r9=0x100000000000008` (2^56+8) comes from
**`shr rbp,4` / `shr rax,8` on a negative `(state<<4)-key` difference**:
the sign bit is shifted into the high bits, so `rbp` becomes `0x0fff...`
and the `lea r9,[rbp+r13-1]` carries 2^56 into the word index. The node is
inside `[0xdf983c440,0xdf983d440)`; its low bits are tagged
(`node0=0xdf983ccf6`, `node8=0xffffffffffffff`), so the correct node/link
mask is `& ~0xf`. The bug is treating the negative key delta as an unsigned
offset before the index.

**Test (run 340).** `RIPTIDE_ERASE_DELTA_GUARD` (off by default) returns
not-found when `(state<<4) < key` at the guard. It recorded no hits and the
run reached 68 presents, then hit a different wall: breakpoint `+0x2474ce1`
with `rsi=0x80004005` (E_FAIL), paths `appdata0.rpf`/`ppdata0.rpf`/
`pdata0.rpf`/`data0.rpf`. The guard-site metadata did not produce the
negative delta the fault sees later (the unlink rewrites the links), so the
guard is not the fix and stays off.

**Verdict.** The exact defect is the unsigned shift of the negative
`(state<<4)-key` value (`shr` at 0x538d5f0/0x538d5f4) feeding `r9`; the
correct index is 0x80 for the fault node. The next variable is the mismatch
branch: handle the negative delta (signed/insert/not-found) instead of
shifting it into the bitmap index. The delta guard is off/named/removable.

No colour/menu frame; `+0x13360a3`/`+0x1884a` never returned. Fill/trace/
begin/no-op/copy shift/delta guard are off; class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 341: skipping the negative delta moves the fault into the find path

**Fix probe.** `RIPTIDE_ERASE_DELTA_FIX` patches the six bytes at
`0x538d491` (`0f 85 4b 01 00 00`, the `jne` after `sub rax,r15`) with a
trampoline that keeps the exact-key (ZF=1) and positive-delta (ZF=0, CF=0)
paths and takes the not-found return when the borrow is set
(`jb`, `state<<4 < key`). The site is byte-checked and the trampoline is
installed at `0x7ffece860000` (46 bytes). The guard counted **2 hits**.

**Result.** The run reaches **117 presents, 352 draws**, then faults at a
different site: `+0x538d72e` (inside the find/lookup `0x538d6c0`), with
`node=0x10`, `rax=0xdfa13a7d0`, `r9=0xa4ffa4fd7d55ff60`; the erase context
fields are zero (`guard_node=0x0`, `guard_begin=0x0`). The two not-found
returns left the table/find state inconsistent, and the next lookup faulted.
No `+0x13360a3`/`+0x1884a`, no colour/menu frame; the presents stay the
uniform mask. Real erases still happen (the fix only skips the two negative
deltas).

**Verdict.** The negative delta is a valid unlink case, not a not-found case;
skipping it corrupts the table and moves the fault into the find path. The
probe is off/named/removable and is not the fix. The correct fix must correct
the **index computation** for the negative delta (use the node position
`(node-begin)>>4`, expected 0x80, instead of shifting the unsigned delta), not
return not-found. The underflow occurs rarely (2 cases in this run), so the
fix must preserve the unlink for those nodes.

No game data in the repo; dumps are in temp. All probes off by default;
hooks env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 342-343: signed shifts pass the erase fault, then the +0x181fba lookup

**Fix.** `RIPTIDE_ERASE_DELTA_SIGNED` (off by default) patches
`0x538d5f0` (`shr rax,8`, `48 c1 e8 08`) and `0x538d5f4` (`shr rbp,4`,
`48 c1 ed 04`) to `sar` (`48 c1 f8 08`, `48 c1 fd 04`). Run 342 refused
because the expected second-site bytes were wrong (`found=48c1ed04`); the
byte check was corrected and run 343 patched both sites.

**Result.** Run 343 reaches **122 presents, 367 draws**; the `+0x538d68e`
erase fault is **gone**. The next fault is `+0x181fba`
(`cmp qword [rcx + r10*8], r9`, a small-table lookup) with
`info0=0, info1=0xffffffffffffffff`. `+0x13360a3`/`+0x1884a` never returned;
no colour/menu frame (presents stay the uniform mask); real erases still
happen; memory was not measured. The generic ERASE-FAULT block printed stale
registers for the non-erase fault and is not used here.

**Expected vs computed.** For the fault node `node=0xdf983cc40`,
`begin=out[0x18]=0xdf983c440`, `node-begin=0x800` ? expected index **0x80**
(word 0x8). The original unsigned shifts produced `r9=0x100000000000008`
(2^56+8). `sar` removes the immediate AV, but the run is not clean: it hits
the `+0x181fba` lookup, and the sar index was not confirmed as 0x80 on a
clean pass. The node-position form `(node ? out[0x18]) >> 4` is the correct
computation for the negative-delta case; the signed-shift probe is a useful
diagnostic but not proven as the correct index.

**Verdict.** The signed-shift probe passes the erase fault but exposes the
next wall at `+0x181fba`. Per the instruction (if sar does not match 0x80,
stop and report the expected-vs-computed values), the probe stays off by
default and named/removable. The next variable is the `+0x181fba` small-table
lookup (`r9`/`r10`/`rcx`), and the erase fix should use the node-position
form.

No game data in the repo; dumps are in temp. All probes off by default;
hooks env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 344: the sar index is not 0x8 for the negative node; the begin is 0

**Signed trace (run 344, `RIPTIDE_ERASE_DELTA_SIGNED` + `RIPTIDE_ERASE_TRACE`).**

```
ERASE-SIGNED n=103464 node=0xdf9ff0fe0 begin=0x0 key=0xb0
  delta=-160 rbp=-10 r13=0xdf9ff0fe r9=0xdf9ff0f
  expected_bit=0x80 expected_word=0x8
```

The negative node in this run is `0xdf9ff0fe0` (the original fault node), not
`0xdf983cc40`. Its `out+0x18` (`begin`) is **0**, so the computed
`r13=(node-begin)>>4` is `node>>4 = 0xdf9ff0fe`, and with `delta=-160`
(`state=1`, `key=0xb0`) the sar result is `r9=0xdf9ff0f` - still a huge word
index, not 0x8. The run reaches **78 presents, 232 draws** and then faults at
`+0x181fba` (`cmp qword [rcx+r10*8], r9`), the small-table lookup.

**Correct index for this node.** With the real pool begin from the earlier
fault stack (`0xdf9ff0c80`), `node-begin=0x360`, index `0x36`, word `3`
(matching the earlier bitmap word 3). The guard's `out+0x18` is 0, so the
erase does not have the begin and the sar index cannot be 0x8.

**Verdict.** The sar index is **not** proven 0x80/0x8 for the negative node;
the node-position form also needs the true begin, and `out+0x18` is 0 at the
guard. Per the instruction, stop and report the expected-vs-computed values:
expected for `0xdf9ff0fe0` is index `0x36`/word `3` (with begin
`0xdf9ff0c80`); computed sar `r9=0xdf9ff0f`. The signed probe stays off by
default and named/removable. The next variable is the begin source for the
negative node (`out+0x18=0` while the caller stack carries the pool) and the
index; do not chase `+0x181fba` until the index is correct.

No colour/menu frame; `+0x13360a3`/`+0x1884a` never returned; real erases still
happen; memory not measured. All probes off by default; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 345: the fill site does not carry the real begin; stop

**Fill + signed (run 345).** `RIPTIDE_ERASE_FILL_BEGIN=1`,
`RIPTIDE_ERASE_DELTA_SIGNED=1`, `RIPTIDE_ERASE_TRACE=1`:

```
ERASE-FILL counters enabled=true fills=0 nonzero=98508 no_caller=4988
ERASE-SIGNED n=103494 node=0xdf9ae9180 begin=0x0 caller_begin=0x0
  fill=true key=0xa0 delta=-144 rbp=-9 r13=0xdf9ae918 r9=0xdf9ae90
  expected_bit=0x36 expected_word=0x3
```

The fill did **not** fire: the caller frame's `[rsp+0xb8]` is **0** at the
guard site, not `0xdf9ff0c80`. The negative node this run is `0xdf9ae9180`
(an earlier run had `0xdf9ff0fe0`), and its `out+0x18` is also 0. The signed
computation still yields a huge `r13` (`node>>4`) and `r9=0xdf9ae90`. The run
reaches **76 presents, 226 draws** and faults at `+0x515b22d` (the type-5
insert/lookup area), not the erase.

**Why the fill cannot work here.** The real pool begin `0xdf9ff0c80` seen in
the earlier fault stack is not present at the erase guard's `[rsp+0xb8]`; the
guard's caller frame carries 0 for these negative nodes. The begin source is
therefore not the guard's `[rsp+0xb8]` (or it is written after the guard, by
the unlink/lookup calls). The fill candidate has no source to copy.

**Verdict.** Per the instruction, if the caller frame does not carry the real
begin at the fill site, dump the real source and stop. The fill+signed
combination does not fire and does not fix the index; both stay off by
default and named/removable. The next variable is the real begin source for
the negative node (`out+0x18=0` and `[rsp+0xb8]=0` at the guard; the earlier
`0xdf9ff0c80` appears only later) and the index, not `+0x181fba`.

No colour/menu frame; `+0x13360a3`/`+0x1884a` never returned; real erases still
happen; memory not measured. All probes off by default; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 346: the table's first 0x48 bytes do not carry the pool begin

**Table dump at the negative node (run 346, trace only).**

```
ERASE-SIGNED n=103484 node=0xdf9ff0fe0 begin=0x0 caller_begin=0x0
  fill=false key=0xa0 delta=-144 rbp=-9 r13=0xdf9ff0fe r9=0xdf9ff0f
  expected_bit=0x36 expected_word=0x3
  table=0xdf94730f0 t0=0x4d t8=0xdf9ff0fe0 t10=0x0
  t18=0xdfa140f80 t20=0xdfa130850 t28=0x0 t30=0x0
  t38=0xdf9ae9870 t40=0x0
```

The table object at `0xdf94730f0` contains the node itself at `t8`
(`0xdf9ff0fe0`), `t0=0x4d`, and other pointers (`t18`, `t20`, `t38`), but
**no field equals or derives the real pool begin `0xdf9ff0c80`**. The node is
`0xdf9ff0fe0`; `node ? 0xdf9ff0c80 = 0x360` (index 0x36, word 3). The
candidate `t18/t20/t38` ranges do not contain the node, and `t8` is the node
pointer, not the begin. `out+0x18` is 0 and the caller's `[rsp+0xb8]` is 0.

**Verdict.** No begin source exists in the table's first 0x48 bytes, the out
struct, or the caller frame at the guard. Per the instruction, stop and report
the exact object dump; do not guess. The next variable is the full table
object beyond 0x48 (bucket header/pool descriptor) and the insertion record;
the begin may live there. The signed/fill probes stay off by default and
named/removable.

The run reaches 77 presents, 229 draws and faults at `+0x538d68e`; no
`+0x13360a3`/`+0x1884a`, no colour/menu frame. All probes off by default;
hooks env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 349: the table is empty after +0x40; the block header carries the begin candidate

**Full table (0xdf94730f0, run 349).**

```
q0=0x800000000000000b q8=0xdfa138fa0 q10=0xdfa11a690 q18=0x0
q20=0xdfa130f70 q28..q100=0
```

The table holds a node/bitmap pointer but **no field equals or derives the
real begin 0xdf983c440**; the entire region after +0x28 is zero.

**Page header / node block.** Node `0xdf983cc40`, page `0xdf983c000`:

```
page q0=0x1e82003e5fc0 (SBA magic 0x5fc0) q10=0x1 q18=0xd00000000
page+0x420=0xdf97b07e4 page+0x428=0xdf983d1f0
page+0x430=0x1000f983c430
page+0x438=0x401000000001010 page+0x440=0x7ffeb4e914a8
node-0x20..=0x7ffeb8690008 0xdf983cc01 0xdf9473568 0xdf983cc30
  0xdfa138fa1 0xdfa138fa0 0x7ffeb4e92ee0 0xd00000002
```

`0x1000f983c430` at `page+0x430` is a plausible **SBA block descriptor**:
size `0x1000` (high 32) and start `0xdf983c430` (low 32 combined with the
node's high 32). The node is inside `[0xdf983c430, 0xdf983d430)`, and the
payload begin would be `start + 0x10 = 0xdf983c440` - exactly the missing
begin (`node?begin=0x800`, index 0x80, word 8). The descriptor is at the block
start minus 0x10, a 0x10-byte block header.

**Insert 0x515af00.** It receives the table in `rcx`, the out struct in r9,
and the node in r8; it reads `[r14+0x18]` (begin) and `[r14+0x10]` (bitmap)
from the out struct. The table is not the begin source at insert time either;
the out struct's begin is supplied by the caller (find/insert), and it is 0
for the negative node.

**Verdict.** No confirmed begin field exists in the table (empty after +0x40),
the out struct (0), or the caller frame (0). The block descriptor at
`page+0x430` is a **candidate** (start 0xdf983c430, size 0x1000, begin
start+0x10 = 0xdf983c440), but its format is inferred from one qword. Also,
the signed index with the filled begin would still be word 7, not the
node-position word 8, because the code's `r9` uses `rbp` and a `-1`; the
correct form is the direct node-position word `(node?begin)>>8`. Per the
instruction not to guess, stop here and record the allocator limitation: the
SBA block descriptor is the likely begin source, and the index must be the
node-position word, not sar.

The probes stay off by default and named/removable. No colour/menu frame;
`+0x13360a3`/`+0x1884a` never returned; run 349 reaches 76 presents, 226
draws. No game data in the repo; dumps are in temp. Class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 350: the SBA block descriptor does not validate across pages

**Block scan (run 350).** The classifier scans the node's page for a
self-pointing block descriptor: a qword `q` at address `a` where
`(q & 0xffffffff) == (a & 0xffffffff)`, `size = q >> 32` is plausible, and
`a <= node < a + size`; the payload begin would be `a + 0x10`.

```
ERASE-BLOCK n=103496 node=0xdf9ae9180 page=0xdf9ae9000 matches=
```

For node `0xdf9ae9180` the scan found **no matches**. The earlier candidate
`page 0xdf983c000`, `page+0x430=0x1000f983c430` (size 0x1000, start
0xdf983c430, begin 0xdf983c440) is therefore not a universal block format:
the node's page uses a different descriptor layout, or the descriptor is not
self-pointing/at the scanned alignment.

**Table/out/caller.** The table at `0xdf94730f0` still has no begin
(`q0=0x4d`, `q8=node`, `q18=0`, `q20=0xdfa130f850`), `out+0x18=0`, and the
caller's `[rsp+0xb8]=0`.

**Verdict.** The block lookup cannot be validated across nodes; per the
instruction, stop and record the allocator limitation. Do not implement the
block candidate. The run reaches 77 presents, 229 draws and faults at
`+0x538d68e`; no `+0x13360a3`/`+0x1884a`, no colour/menu frame; real erases
still happen; memory not measured.

The block scan is part of the off-by-default `RIPTIDE_ERASE_TRACE`; all
probes stay off. No game data in the repo; dumps are in temp. Class-erase
off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Run 351: the no-op keeps presenting but stays the zero composite; the first gate is the compute dispatch

**Allocator limitation (recorded).** No validated begin source exists in the
table (`q0=0x4d`, `q8=node`, `q18=0`, `q20=0xdfa130f850`, empty after +0x40),
the out struct (`+0x18=0`), the caller frame (`[rsp+0xb8]=0`), or the SBA
block descriptor (the `0x1000f983c430` candidate works for one page and not
for `0xdf9ae9000`). The erase begin search is parked; all erase probes stay
off by default.

**Bounded no-op, long run.** `RIPTIDE_ERASE_NOOP` after=100, limit=200000,
reset fix on, timeout 60 s: **59 presents, 172 draws**, no fault (timeout).
Every `D3D12-PRESENT image` stays `nonzero=0 equal=true
hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325`; no colour/menu
frame. The loop keeps presenting without a new fault, but the image never
changes.

**First gate.** The frame is a fullscreen **PS composite**, not a scene:
every draw is `DrawInstanced vertices=3 stage=Ps from +0xbff06`
(`D3D12-STREAM draws=172, dispatches=0, copies=0`), and
`OFFSCREEN-PRODUCER rtv_draws=0 clears=0`. The title creates four COMPUTE
queues/lists (`D3D12-QUEUE ... kind=2 (COMPUTE)`, `CreateCommandAllocator
from +0x2478c3e`) and closes them, but **no Dispatch is recorded**
(`dispatches=0`), and no `DrawIndexedInstanced` mesh draw occurs. The
fullscreen composite samples an empty scene target, so the present is zero.
The first gate is therefore the **compute dispatch / GPU-driven scene
submit** (0 dispatches); its producer is the title's compute queue/list path
(four COMPUTE queues, closed empty) and the compute PSO set. The present/UI
composite producer is `+0xbff06`; it is downstream of the missing dispatch.

No `+0x538d68e` pass was attempted in this run (the no-op skips the erase);
the mask is the zero composite, not the erase. Memory was not measured; the
no-op itself leaks up to its bound, so growth is the probe's. All probes are
off by default; hooks env-gated/off; class-erase off; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 351-352: no Dispatch is ever called; the compute PSO creation at device slot 67 returns E_NOTIMPL

**Dispatch trace.** `list_dispatch` increments `DISPATCH_CALLS` before any
host call (`d3d12_xs.rs:12975-12990`); the stream logs
`dispatches=0` for the whole 60 s run. There is no
`D3D12-LIST dispatch` line and no `ExecuteIndirect` path call. The title
never reaches a Dispatch: the compute setup exists (four COMPUTE queues at
engines 1/2/3/0, COMPUTE command lists/allocators created from
`+0x2478c3e`), but those lists close empty and no other list carries a
dispatch.

**The first missing PSO.** The title's compute PSO creation calls the device
vtable at byte offset `0x218` (slot 67):

```
+0x24800db: call qword ptr [rax + 0x218]   ; device slot 67
  -> MISSING-D3D12 Device.Unknown from +0x24800db -> E_NOTIMPL
  -> returned object is null
```

The graphics PSO X at `+0x247757e` calls `[rax + 0x1c8]` (slot 57) and is
also `E_NOTIMPL` (`Device.CreateGraphicsPipelineStateX`). The HLE maps the
console `CreateComputePipelineStateX` at slot 62, but its implementation is a
stub:

```
create_compute_pipeline_state_x(...) -> note_missing_hr("Device.CreateComputePipelineStateX", E_NOTIMPL)
```

The title uses slot 67, so even that stub is not reached. The 18 wave64 Cs
compute PSOs therefore are never created; the compute queue stays empty and
the first Dispatch never issues. This is not a dropped/recorded dispatch: no
Dispatch call exists to drop.

**Decision.** The gate is the missing wave64 compute PSO support (console
compute-pipeline-X at device slot 67, plus the unimplemented compute X
handler). The next task is the paired-lane Cs port; do not add a dispatch
drop fix. The erase-begin limitation stays parked; all probes off by default.

No game data in the repo; dumps are in temp. Class-erase off, slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 352: slot 67 is the pipeline stream; compute PSOs already succeed, the stream shader is the miss

**Slot 67 mapping.** The call site `+0x24800db` sets
`rdx = desc, r8 = iid, r9 = out` and calls `[device vtable+0x218]` (slot 67).
That is the `(desc, iid, out)` **pipeline-stream** signature, not the six-arg
compute-desc handler at slot 62. Slot 67 is now mapped to `create_stream`;
the title's stream PSO creation reaches it.

**Compute-desc PSOs already succeed.** Slot 62
(`create_compute_pipeline_state_x`) is called and creates real host PSOs:

```
D3D12-PSO compute call #0..  root=0x1c6a3609150 cs=... bytes=5136 magic=[44,58,42,43]
D3D12-PSO compute object=0x1c6b627dac0 ...
```

64 calls were logged (the cap) and **2724** `compute object=` successes; no
named compute-desc failure appeared. The 18 wave64 Cs are not failing at the
compute-desc slot.

**The stream PSOs fail.** With slot 67 mapped, the title's generic stream
PSOs hit `stream_pipeline` and fail by name:

```
D3D12-STREAM Device.CreateStream failed hr=0x80070057
  (stream shader not in the pack)
```

Repeated many times. The stream carries a shader that is not in the pack (or a
CS subobject `stream_pipeline` does not handle), so the stream PSO is null.

**Dispatch/queue.** `dispatches=0` still; the four COMPUTE lists are created
and closed empty; there is no `List.Unknown`/Dispatch call. The compute queue
does not submit. Presents 59, draws 172, image still the zero composite
(`nonzero=0 equal=true hash=0x7f2c361deb0f2325`); no colour/menu, no new
fault (timeout 60 s).

**Verdict.** The compute-desc path is not the gate; the generic stream PSO at
slot 67 is, and it fails with `stream shader not in the pack`. The first
dispatch is still absent because the stream PSO that the title needs is not
created. Per the instruction, report the scene state and do not start the
paired-lane port until the stream path is understood; the next task is the
stream CS/shader miss (`stream_pipeline` / pack lookup), not another device
slot.

The slot-67 mapping is the one variable; the erase limitation stays parked
and all probes stay off by default. No game data in the repo; dumps are in
temp. Class-erase off, slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate
stay; #500 is draft.

## Run 357: the +0x24800db failure is device slot 67, a console pipeline description, not a stream

**The "stream shader" was a misrouted description.** The `+0x24800db` call is
`call [device vtable + 0x218]` (device slot 67) and passes `(desc, iid, out)`.
The previous mapping sent it to `create_stream`; the description's first word
is the **root signature object** (the immediately preceding `D3D12-ROOT-SIG
object=...` names the same pointer), not a stream size. `stream_pipeline` read
it as `StreamDesc.size` (`0x2d9fba6d920`, `0x15c7b30f9e0`, ...), failed
`desc_readable`, and printed the generic "stream shader not in the pack". No
subobject was parsed and no pack key was looked up, so there is no missing
stream key to name.

The slot-67 description is a console pipeline record of the same class as slot
57: the root signature word, then four `{address, length}` pairs. Run 357
(first eight calls):

```text
slot67 #1 pairs=4 sizes=[28, 20, 512, 344] magic=[7c, 7b, 80, d5] dxbc=false
slot67 #2 pairs=4 sizes=[28, 20, 384, 280] magic=[0c, 21, 80, d5] dxbc=false
slot67 #4 pairs=4 sizes=[28, 20, 704, 472] magic=[7f, 06, 80, d5] dxbc=false
slot67 #5 pairs=4 sizes=[28, 20, 832, 472] magic=[33, 9b, 80, d5] dxbc=false
slot67 #6 pairs=4 sizes=[28, 20, 512, 344] magic=[92, 0c, 80, d5] dxbc=false
slot67 #7 pairs=4 sizes=[28, 20, 384, 280] magic=[bf, ce, 80, d5] dxbc=false
```

The third pair is console GPU machine code (the `XX XX 80 d5` shape the slot-57
evidence already names as console machine code); the fourth is its metadata.
The code prefixes occur in **none** of the 11,298 run-291 stream containers,
the 11,228 gfx-143 containers, or the 7,694 gfx-138 containers, so this native
form is not in those dumps and has no DXBC pack key.

**The actual pack misses are the 18 Cs containers.** Run 357 logs 18
`SHADER-PREPARE native console shader: native container <key> ... pipeline
<key> (Cs) is not in the pack ... magic=[44,58,42,43] ... -> E_FAIL`. All 18
are DXBC containers and all 18 are present in
`%TEMP%\opencode\riptide-cs-dump-31` as `<container blake3>.bin`. The offline
merge (node_mask=1, flags=0, the call's values) translated and verified each:

```text
NATIVE-PACK manifest merged=0 failed=18 mismatch=0 duplicate=0
  pack=661000726
  ... GFX10 code at 0x0: no wave32 lowering for this wave64 program is not supported
```

Every one fails as **wave64-only** (`no wave32 lowering`). The output pack is
byte-identical to the input pack (SHA-256
`5d1e425f3799364ab93408b15c3946adbdbd89ad8e484b97b31ddf2ba2353947` both
sides), so a rerun with it is the same run.

**Run 357 (named slot-67 handler).** `RIPTIDE_ERASE_NOOP` after=100, limit
200000, reset fix, timeout 60 s: **65 presents, 190 draws,
SetPipelineState=190, dispatches=0, translated=2671, native_refused=18**,
pso=53323, `removed=absent`. The present image is still
`nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325`; no colour/menu
frame; no `EXCEPTION` (timeout). The new refusal is named:

```text
MISSING-D3D12 Device.ConsolePipeline console machine code (native translator required)
  from game_scarlett_master.exe+0x24800db -> E_NOTIMPL
```

and no `graphics stream failed ... not in the pack` line remains for slot 67.

**Decision.** The gate is the **wave64 -> wave32 lowering for the 18 Cs**
(and, separately, the console machine-code translator for slot 67); it is not
a loader drop or a misrouted stream. The 18 containers are in the dump and the
offline translator refuses them by name, so there is no key to merge. Stop; do
not start the paired-lane port yet. The erase-begin limitation stays parked,
all probes stay off by default, and the slot-67 mapping is the one
behavior-neutral fix (still `E_NOTIMPL`, now named) with unit tests.

No game data in the repo; dumps and packs are in temp. Class-erase off, slot
85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 358: slot 67 is a split FSPX compute program; the front end translates 8/8, the host PSO is the next wall

**The record, dumped completely.** `RIPTIDE_PSO67_DUMP` (with
`RIPTIDE_ROOT_SIG_DUMP`) wrote the first eight records. Each is 96 bytes: the
root signature and four `{address, length}` pairs, then two addresses and a
64-bit hash (the reference's description, 0x218, says the same 96 bytes).
Call 02:

```text
words: root=0x1f27b8f0100
  pair0 0x0d04d4ab40 len 28
  pair1 0x0d04d4b18c len 20
  pair2 0x0d4940b100 len 832
  pair3 0x0d04d4b1a0 len 472
  then 0x0d074a5e40, 0x0d074c1ae0, 0xe320815a5c0a8b5b
```

The four pairs are the four `FSPX` entries in order, not a pipeline stream:

- pair0 is kind 0, the 28-byte pipeline packet: thread group `(8, 8, 1)`,
  flags `0x0000` (bit 4 clear: **wave64**), COMPUTE_PGM_RSRC1
  `0x402c0343/0x402c0345`, RSRC2 `0xb8a`.
- pair1 is kind 1, the 20-byte pipeline hash.
- pair2 is kind 6, the **GFX10 machine code** (`gfx10::decode`:
  `v_nop`, `s_inst_prefetch`, `s_mov_b32`, `s_load_dwordx4/dwordx16`, ...).
- pair3 is kind 7, the program metadata: `0x403`, `size - 0x14`, code dwords;
  then the 0x41/0x42/0x43 records (resources, view declarations, hash).

The root signature blob is 1304 bytes and is a **PC-serialized D3D12 root
signature** (`DXBC`/`RTS0`), so the host object the HLE already created is
usable; the record is not missing a root-signature translation.

**Parsing and translation already exist.** The four slices were assembled into
an `FSPX` blob and an `ACCC` container in `%TEMP%\opencode\pso67-rebuilt`
(outside the repository):

```text
inspect 02: stage=Cs wave64=true vgprs=24
  layout=[Table base 266 user_data 4 slot 0]
  used: immediate sampler s3, SRV/UAV x4/CBV descriptor tables (offsets 0..40)
  io=Cs(threads [8, 8, 1])
native_pack 01..08: NATIVE-PACK ok stage=Cs dxil=2636, 4608, 4132, 3396,
  3540, 2640, 3780, 4056; keys d4e56afa.., 627fddaf.., 3575d21c..,
  75059c9e.., 08b6a23f.., e7808d12.., a3389136.., dba45a99..
```

So `riptide_shader::native::fspx_program` and `emit::translate` already parse
and translate this code; **8 of 8** records translate. The refusal is not a
missing translator, and it is not the wave64 lowering: these FSPX programs
lower and translate, while the 18 Cs of the merge fail separately with
`no wave32 lowering`.

**The host PSO is the next wall.** The ignored ADR-0026 vertical slice was run
on the synthesized container (a 568-byte Cs container is the control):

```text
control (60105ff94c592b4f.bin):
  NATIVE-PSO ok stage=Cs dxil=1256 user_data_dwords=0 ... pso=0x270c28dfc80
record 02 (FSPX):
  translate ok, verify ok, root signature ok
  CreateComputePipelineState -> E_INVALIDARG (0x80070057)
   with the translated root signature and with the title's dumped
   serialized root signature alike
```

The control proves the slice and device are sound; the record's translated
DXIL (`DXBC`, 4244 bytes; 8 user-data dwords, one static sampler, no root
CBV/SRV/UAV, no indexed views) is rejected at PSO validation. The next
diagnostic is the D3D12 debug layer's `ID3D12InfoQueue` on this one record,
to separate a root-binding mismatch from a DXIL validity limit, before any
runtime handler is written.

**Reference tree.** `%USERPROFILE%\Desktop\VIctory-research\public-v082`
(`victory-gpu`): device slot `0x218` is
`unknown_pipeline::<0x218>` (`device.rs`), diagnostics only; its comment says
the description is 96 bytes and that 2,038 of 2,048 calls are followed on the
same thread by a creation through a written method, so the title makes those
pipelines the other way. There is **no** console-pipeline translator there;
`pipeline/host.rs` is the fuller host pipeline/root-signature builder (with
descriptor-table/root-SRV handling and `host.log_messages()`); `pipeline.rs`
consumes `victory_shader::emit::translate` on a container, exactly as this
tree does. Nothing has to be ported for the translation.

**Scope of the minimal offline path (no implementation yet).**

1. `fspx_from_packets(pair0, pair1, pair2, pair3)`: the `FSPX` header and four
   16-byte entries around the four slices. `fspx_program` already consumes the
   result; a synthetic fixture (four buffers) tests it without a GPU.
2. `riptide_dxbc::repack::build(&[(ACCC, &fspx)])` and the offline
   `native_pack` (already run, 8/8); merge the eight entries as one variable.
3. Runtime: the slot-62 translated compute body
   (`prepare/lookup -> create_root_signature -> ComputePipelineDesc ->
   create_compute_pipeline -> register_pso`) fed from the assembled container;
   the title's root-signature object is already a host object.
4. First concrete step: the debug-layer `InfoQueue` on the ignored
   `native_pso` test for record 02, which names the `E_INVALIDARG` before any
   handler is wired.

Estimate: the assembler and fixture ~0.5 day; the offline pack merge and the
runtime handler ~1 day; the `E_INVALIDARG` diagnosis/fix 0.5-2 days (it may be
a root-binding or DXIL validity limit in the emitter). No wave32 work is
needed for slot 67. The 18 Cs stay separate and their paired-lane port has
not been started. The reference also says slot 67 is a preload the title
falls back from, so a working slot 67 may still not change the frame; the
dump and translation now say exactly what the missing adapter is.

Run 358 (the dump run, 14 s) is a loading slice: `presents=1`, `draws=4`,
`SetPipelineState=4`, `pso=50878`, `translated=357`, image `nonzero=0
equal=true hash=0x7f2c361deb0f2325`, no fault. Run 357 remains the frame
reference (`presents=65`, `draws=190`, `dispatches=0`).

No game data in the repository; the dumps, the assembled FSPX/containers and
the packs are in `%TEMP%\opencode`. All probes are off by default (the new
dump requires `RIPTIDE_PSO67_DUMP`); hooks env-gated/off; class-erase off;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 359: every slot-67 refusal is followed by a slot-62 creation; slot 67 is diagnostic

**The fallback, followed on the thread.** `RIPTIDE_FOLLOW_SLOT67=1` records the
last slot-67 (`0x218`) call on the thread and logs the next written creation
method and its result. Run 359 (60 s, the same settings):

```text
slot-67 calls            2,689
followed                 2,689   (no FOLLOW none)
method                   compute62 (device slot 62, CreateComputePipelineStateX)
  2,671  hr=0x0                 (the PSO is created)
     18  hr=0x80004005 (E_FAIL) (exactly the 18 wave64 Cs)
```

Every slot-67 call is followed on the same thread by slot 62, and the title's
fallback creates the PSO for 2,671 of 2,689. Slot 67 is a preload/diagnostic,
not the gate; the reference's 2,038/2,048 is the same shape. The only
fallback failures are the 18 Cs already named by the pack merge.

**Why Dispatch is still 0.** The title records and submits no compute work:

- 88 compute command lists created and 88 closed (`kind=2`); in total only
  5 `SyncBottomOfPipeX` and 6 `SyncTopOfPipeX` (UAV barriers). No
  `Dispatch`, no `SetPipelineState`, no compute root signature and no copy on
  any compute list.
- Four compute queues were created; **all 129** `Queue.ExecuteCommandListsX`
  submits are `queue_kind=0` (DIRECT). The compute queues never submit.
- The run is still loading: by frame 65 it has created 490 resources (textures
  and placed SRVs, e.g. 128x128 mips=6 format=77 and 64x64 format=98/77); the
  direct queue keeps drawing the 3-vertex mask (`draws=187`,
  `SetPipelineState=187`, `presents=64`) and the image stays zero.

So the gate is the title's **loading/streaming state**, not the compute PSO
set and not the submit path: the compute pass is not recorded while the loader
is still creating resources, and the compute queues are not used at all.

**Consequence for the slot-67 work.** The fallback succeeds, so the offline
`E_INVALIDARG` on the vertical slice is not on the title's path; the FSPX
assembler and the slot-67 runtime handler are **not needed for the first
frame**. Do not implement them speculatively. The 18 Cs stay separate: they
are the only fallback failures and still need the wave64 -> wave32 lowering.

Run 359: `presents=64`, `draws=187`, `SetPipelineState=187`, `dispatches=0`,
`translated=2671`, `native_refused=18`, `pso=53323`, `removed=absent`, image
`nonzero=0 equal=true hash=0x7f2c361deb0f2325`, no `EXCEPTION` (timeout).

No game data in the repository. The follow probe is off by default
(`RIPTIDE_FOLLOW_SLOT67`); the dump probes stay off; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Runs 360-361: the load progresses to the scene; the parked erase fault, not streaming, is the gate

**Run 360 (same settings, 300 s target).** It ran 84.2 s and exited
`0xC0000005`; the crash is the parked erase fault
`EXCEPTION first 0xc0000005 rip=game_scarlett_master.exe+0x538d68e`, with the
same `INSERT-FAULT`/`ERASE-FAULT node=0xdf9ff0fe0 begin=0xdf9ff0c80` family.
The no-op never engaged: `after=100`, `presents=86`, `skips=0`.

The load progressed steadily and reached the scene:

```text
presents 86, draws 256, SetPipelineState 256, pso=60735
resources 6,932, bytes 6,608,564,224 (6.61 GB), hash of the frame 0x7f2c361deb0f2325
frame 10  115 resources   395 MB   draws 25
frame 20  124 resources   395 MB   draws 54
frame 30  135 resources   396 MB   draws 85
frame 40  145 resources   397 MB   draws 115
frame 50  155 resources   397 MB   draws 145
frame 60  453 resources   478 MB   draws 178
frame 70  520 resources   486 MB   draws 205
frame 80  6,918 resources 6.61 GB  draws 235  dispatches 10
frame 87  6,930 resources 6.61 GB  draws 256  dispatches 16
```

The first dispatch is the `dispatches=1` frame at frame 71; the first indexed
draw is `D3D12-LIST DrawIndexedInstanced indices=30 instances=1 first=0 base=0
... from=game_scarlett_master.exe+0x2748db` at frame ~86. **No colour present
appeared**: the erase fault is in the same frame as the first mesh draw, before
the next present. The load is not a per-resource bottleneck: the scene burst
creates ~6.4k resources and ~6.1 GB between frames 60 and 86 (~80
resources/frame, ~78 MB/frame; ~78 MB/s average over the run). A
`CPP-THROW com_error hr=0x80070057` from `D3D12Core.dll` was caught at frame 86
(non-fatal; likely the UAV-barrier path), and the fatal is the erase fault.

**Run 361 (no-op engaged from the start, `after=0`).** It ran 108.45 s and
exited `0x80000003`; `ERASE-NOOP counters ... after=0 limit=200000
skips=200000 presents=192`. The load **stalled**:

```text
presents 192, draws 571, SetPipelineState 571, pso=53323
resources 616, bytes 488,808,448 (489 MB)
dispatches 0, DrawIndexedInstanced 0, nonzero presents 0
frame 20  125 resources 395 MB  frame 80 186 resources 399 MB
frame 40  146 resources 397 MB  frame 100 206 resources 401 MB
frame 60  166 resources 398 MB  frame 140 246 resources 403 MB
                                  frame 180 295 resources 411 MB
tail      616 resources 489 MB (frame 193)
```

At ~2.9 resources/frame (0.76 MB/frame) versus run 360's ~80 resources/frame,
the no-op starves the streaming: the title keeps the mask (192 presents, 571
draws) and never starts the compute/mesh pass. At the 200,000-skip limit the
erases resume and the process faults at `game_scarlett_master.exe+0x258b000`
(Breakpad `+0x55aa5eb`).

**Conclusion (measured, no change made).** The loading/streaming state is not
the gate: with the erase path running, the title loads 6.6 GB, starts compute
at frame 71 and draws its first mesh at frame 86. The colour frame is blocked
by the **parked erase fault** `+0x538d68e`, which fires at the scene start
(~86 presents, 84 s) before the colour present. The `RIPTIDE_ERASE_NOOP`
workaround is not a long-run fix: skipping every erase stalls the load at
~489 MB and then hits its limit. Slot 67 and the FSPX assembler remain
unnecessary for the first frame. The next work is the parked erase fault
(selective, not the blanket no-op), not the loading path or the loader's
per-resource creation.

No game data in the repository. Probes are off; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Runs 362-365: the targeted erase skip moves the fault; no colour present

**Run 362 - the hardcoded table/node skips nothing.** `RIPTIDE_ERASE_SKIP_TABLE=0xdf94730f0`,
`RIPTIDE_ERASE_SKIP_NODE=0xdf9ff0fe0`: `ERASE-SKIP-TARGET ... hits=0`. The
fault node moved: `EXCEPTION first 0xc0000005 rip=+0x538d68e`, then
`ERASE-FAULT node=0xdf9ae9180 begin=0xdf9ae8d30 end=0xdf9ae9d30 n0=0x7
n8=0xffffffffffffff state=0xf7 key=0xa0` - the same table. 86 presents, 256
draws, pso=60735, image zero. The fault node address is not stable between
runs; the table is.

**Run 363 - the table+mismatch skip stalls the load.** Table 0xdf94730f0 with
`RIPTIDE_ERASE_SKIP_MISMATCH=1` skipped the table's early nodes
(`n=0.. node=0xdf947f010 begin=0xa0f0 state=0x45 key=0x60`, ...): the
state/key mismatch is not unique to the fault. The load stopped at 69
presents, 497 resources / 481,009,664 bytes, 0 dispatches, 0 indexed draws;
`BREAKPOINT ... +0x22106e0`; timeout 300 s. Those nodes are needed; skipping
them starves the streaming.

**Run 364 - the table+signature skip reaches the scene, then faults
elsewhere.** Table 0xdf94730f0, `RIPTIDE_ERASE_SKIP_STATE=0xf7`,
`RIPTIDE_ERASE_SKIP_KEY=0xa0`: one hit (`node=0xdfa130040 begin=0
state=0xf7 key=0xa0`). The load reached the scene: 6,935 resources /
6,608,760,832 bytes (6.61 GB), 16 dispatches, first
`DrawIndexedInstanced indices=30 instances=1 from=+0x2748db` at frame ~86,
256 draws, 86 presents, image zero. The process then faulted at
`+0x5389fbe` on a **foreign node**:
`ERASE-FAULT node=0xdf9473350 table=0x7ffeb06f95e0 begin=0xccccccccccccccc3
end=0xec83485357565641 foreign=true`. The first fault (+0x538d68e) is gone;
the next is the class-based foreign erase, outside the hash-erase trampoline.
At the same scene draw: `MISSING-D3D12 List.SetGraphicsRoot32BitConstants
from +0x32472 -> E_NOTIMPL` (slot 40).

**Run 365 - the signature key is racy; the page+0x430 block is not a
descriptor.** Repeating the signature with the block read: the logged
`key=0xfffffffffffffc0` while the condition needed 0xa0, so the trampoline's
`ERASE_TRACE_KEY` global is overwritten by another thread's erase between the
check and the log - the scene's erases are multithreaded. The node/page read
is per call: page `0xdfa130000`, `read(page+0x430) = 0xdfa12dd70` (size 0xd,
low 0xfa12dd70, not the descriptor's own low), so the `0x1000.` SBA
descriptor is not at page+0x430 for this page. The `out[0x18]` begin read
0xb306. (garbage for this call), so its bit/word are not usable.

**The correct index for the run-360 fault node.** node `0xdf9ff0fe0`,
`out[0x18] = 0xdf9ff0c80`: `node - begin = 0x360`, so the correct bitmap
values are bit `0x36`, word `3` - the expected values. A page+0x440 SBA
begin would give `0xba0` / bit `0xba` / word `0xb`, so the SBA descriptor is
not the correct begin for this node. The correct begin is the fault's
`out[0x18]`; because the key/begin/end globals race, a reliable index test
needs those as per-call trampoline arguments. No index fix was made; the
erase limitation stays parked.

**Next walls.** The fatal foreign-node class erase at `+0x5389fbe`, and the
named `List.SetGraphicsRoot32BitConstants` (slot 40) E_NOTIMPL at the scene
draw. No colour present: `nonzero=0 equal=true hash=0x7f2c361deb0f2325`; the
first dispatch and first indexed draw are recorded, but the foreign fault is
in the same frame, before the next present.

The skip modes are `RIPTIDE_ERASE_SKIP_TABLE`/`_NODE`, `_MISMATCH`,
`_STATE`/`_KEY`, all off by default and named. Hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 366: slot 40 `SetGraphicsRoot32BitConstants` works; the next wall is the IA console GPU VA

**Slot 40 implemented.** `list_graphics_constants` now validates the call and
forwards it to the host `SetGraphicsRoot32BitConstants` (PC slot 36), or
records the dwords at the title's root parameter and refills the translated
`b0` through `BindingState::record_constants`/`set_translated_b0`. The range
check is `graphics_constants_range` (root parameter in one byte,
`dest + count <= 64`, no overflow), the data span is checked with
`title_span`, and a bad call fails by name with `E_INVALIDARG`. Three unit
tests cover the range. Run 366 (signature skip table 0xdf94730f0, state 0xf7,
key 0xa0):

```text
D3D12-LIST graphics-constants call=0..3 root=1 count=2 dest=0 data=0xd0422c208 from=+0x32472
```

No `MISSING-D3D12 List.SetGraphicsRoot32BitConstants` and no E_INVALIDARG for
slot 40. The scene draws then record:

```text
D3D12-LIST DrawIndexedInstanced indices=3231/3948/4596/3765/... instances=1 from=+0x2748db
NATIVE-BIND graphics table b0=[... 015bc4e0 ...]
```

**The next wall: the IA console GPU VA.** The scene's index/vertex buffers are
at console GPU virtual addresses, and `host_buffer_address` does not resolve
them:

```text
D3D12-LIST IASetIndexBuffer address=0xd04b22480 is not a registered title range or a host buffer -> E_INVALIDARG
D3D12-LIST IASetVertexBuffers address=0xd04a02580 is not a registered title range or a host buffer -> E_INVALIDARG
```

16 refusals (5 index, 11 vertex). There is no `D3D12-RESOURCE request/backing`
or `DESC-PLACED-RESOURCE` line at 0xd04a./0xd04b.; the loader's resources are
at 0xd494./0xd4c., so this is a GPU-VA-to-host-buffer mapping gap, not a
missing resource. The list then closes with E_INVALIDARG and the open-list
reset fails:

```text
D3D12-LIST close ... kind=0 (DIRECT) hr=0x80070057
D3D12-LIST reset close-open failed hr=0x80004005
BREAKPOINT rip=+0x2474ce1
```

**Result.** 85 presents, 264 draws, pso=60735, image
`nonzero=0 equal=true hash=0x7f2c361deb0f2325` - no colour present. The
erase faults (+0x538d68e, +0x5389fbe) did not occur in this run; the
signature skip avoided them. The erase limitation stays parked. The IA GPU-VA
mapping (and the close failure it produces) is the next blocker; the foreign
class erase is still latent behind the skip.

The slot-40 change is the only production code change; the skip modes remain
off by default and named. Hooks env-gated/off; class-erase off; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 367: the IA console GPU VA resolves; the scene draws and closes, then a new title AV

**The resolution.** `host_buffer_address` now, after the title-range lookup and
the host-GPU registry, reads the page table: `xmem::query_backing` returns the
page's committed backing/offset (or the physical page's backing through
`AddressSpace::physical_backing`), and the resource whose title page has the
same backing owns the host buffer. The byte offset is the page delta plus the
within-page byte; a page that is not committed/mapped, or a backing with no
resource, fails by name. The new `riptide-mem` accessor has a unit test.

**Run 367 (signature skip).** The scene's IA addresses were `0xdc3ef30`,
`0xdc3df10`, . (the heap layout changed from run 366's `0xd04a.`/`0xd04b.`).
They resolved and the IA path logged:

```text
D3D12-IA IASetVertexBuffers address=0xdc3ef30 ... title_va=0xdc3ef30 readable=true ...
IA-UPLOAD IASetVertexBuffers address=0xdc3ef30 location=0x1463ef30 host=... offset=0x3ef30 size=4080 hash=...
```

No IA refusal remained. The mesh draws record (240), the direct lists close
`hr=0x0` repeatedly, 81 presents. The run's addresses were already registered,
so the new page-table fallback was not exercised this time; it is in place for
the unregistered case.

**New wall.** The present image is still `nonzero=0 equal=true
hash=0x7f2c361deb0f2325`. The title then hits an AV at
`game_scarlett_master.exe+0x2215c35` (`EXCEPTION first 0xc0000005`), in the same
function family as the earlier `+0x2215eca` Breakpad frame; the crash state has
a corrupted container/stack (`AV-CONTAINER container=0x7fff7095b208 .
c8=0xcccccccccccccccc`, `rsi` on the stack, `r14` a DLL address). The erase
probes fired only in the crash dump (`INSERT-FAULT node=0x24153ffb58 .
foreign=true`), not as the cause; the signature skip avoided the erase faults.
The colour present did not appear.

**Next single variable.** Diagnose the title AV at `+0x2215c35` (the scene's
post-draw code and the corrupted container/stack), not the erase; do not
widen the skip. The IA binds and list closes are no longer the wall.

No colour; the erase limitation stays parked. Skip modes off by default and
named; hooks env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate stay; #500 is draft.

## Run 368: the single-step log gate; the title's watchdog assert remains

**The log gate.** The per-resume `HOOK single-step resume` line is now capped
(first 32; the full log with `RIPTIDE_HOOK_RESUME_LOG`) and the total is
logged at the end. Run 368 (the signature skip, same settings):

```text
log lines 194,710 (was 299,701)
HOOK-RESUME counters total=105,110
hot targets 0x7ffeb0bbf990 (6) - filter-register
            0x7ffeb05d2a60 (the rest) - filter
113.27 s, exit 0xC0000005
EXCEPTION first 0xc0000005 rip=+0x2215c35
83 presents, 246 draws, pso 60735, image nonzero=0 hash=0x7f2c361deb0f2325
```

The line I/O is gone (105k fewer lines), but the kernel single-step per
filter call remains, and the title still asserts at the same site.

**The assert.** The disassembly at `+0x2215c35` is `mov dword ptr [0], 0` /
`int3` - the title's `__fastfail`, reached from `+0x2215b80`: a loop over 0x40
entries, an active check (`ecx=0x89aee1d6`), and an elapsed-time compare
(`xmm8 >= xmm7`) that jumps to the assert. The crash log (run 367) names the
state: Game Running 1m49s, Frame 850, `Streaming Requests: 0`, `GFX Queue:
fb6d2b63`, TileHeap 271/6236 MB. The emulated frame is ~1.35 s with ~105k
inline-hook single-steps; the title's watchdog (frame/queue time) fires.

**Conclusion/limitation.** The IA binds, uploads and list closes now work;
the colour frame is blocked by the title's watchdog, not by the loader's IA,
root constants or erase. The log gate alone is not enough. The next single
variable is a user-mode trampoline for the hot `filter` hook (remove the
kernel single-step per call) or the GPU queue timestamp path; the erase
limitation stays parked.

No colour; skip modes off by default; hooks env-gated/off; class-erase off;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is draft.

## Run 369: the watchdog-branch patch; the retry-exhaustion assert is the path

**The variable.** `RIPTIDE_WATCHDOG_PASS` NOPs the short `jae` at
`+0x2215bdc` (bytes `73 2e` ? `90 90`), the inner-loop threshold branch to
the assert setup at `+0x2215c0c`. Run 369 installed it
(`WATCHDOG-PASS installed site=0x7ffead145bdc 732e -> 9090`) and kept the
same settings and the signature skip.

**It did not clear the assert.** The run still ends at 112.41 s, exit
`0xC0000005` at `game_scarlett_master.exe+0x2215c35`, 82 presents, 243
draws, `HOOK-RESUME total=105,122`, image `nonzero=0
hash=0x7f2c361deb0f2325`.

**The real path.** The disassembly names it: the inner `jae` is not the
crash path. The retry loop at `+0x2215c5d` decrements `ebp` (0x1e) and, on
exhaustion, `+0x2215c76 xor ebx,ebx; jmp +0x2215c16` - the **same** assert
setup (`+0x2215c16` ? `+0x2215c27 call [assert handler]` ? `+0x2215c35
mov dword ptr [0],0; int3`). The title retries 30× with a 1000 ms `Sleep`
(`call 0x144e4ba80` clock, `call 0x14092eca0` Sleep) while it waits for the
`0x89aee1d6` job check; the crash log (run 367) records `Streaming
Requests: 0`, `GFX Queue: fb6d2b63`, Game Running 1m49s, Frame 850.

**Conclusion/limitation.** The watchdog is the title's job/GPU-queue retry:
the `0x89aee1d6` job (the GFX queue) does not advance in the loader's host
queue, so the retries exhaust and the title `__fastfail`s. Patching the inner
`jae` was the wrong branch. The IA binds, root constants and list closes now
work; the next independent path is the title's GPU queue/job
(`0xdd2b00000` WriteValue/WaitValue memory and the `0x89aee1d6` check), not
the assert branch or the filter-hook log. No colour.

The watchdog-pass diagnostic is off by default and named; the erase
limitation stays parked; skip modes off; hooks env-gated/off; class-erase
off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay; #500 is
draft.

## Runs 370-375: the watchdog is the title's heartbeat, stopped by a frame-sync wait

**The assert path.** `RIPTIDE_STALL_PROBE` (diagnostic, off by default)
installs two software breakpoints: one on the per-entry threshold branch at
`+0x2215bdc` and one on the retry-exhaustion branch at `+0x2215c76`. Run 371
hit the retry branch only:

```text
STALL-RETRY hit=1 last=0x67d2f4d92f tick=0x67d2f4d92f counter=0 tid=14704
```

`r15` equals the global tick at `+0x71b6338` and `ebp` has counted down to 0:
the watchdog's 30 one-second polls saw no new heartbeat. The per-entry branch
(slot `0x2215bdc`) did not fire, so the earlier `RIPTIDE_WATCHDOG_PASS` patch
could not have helped. Likewise `0x71b6334` is not a job id: it is 1 while a
stall-table record is live and 0 when the table is empty.

**The stall table.** The watchdog walks up to 64 per-thread records at RVA
`0x6844a20` (stride `0x48`: `u32 id`, `u32 count`, eight `u64` timestamps).
Runs 370-372 sampled it every 250 ms (`STALL-PROBE`): exactly one record is
live (`rec=1 entry=0/1 active=1`), its timestamp refreshes every ~0.5-0.7 s
during the scene, and `mode=1` (the scan path) is what runs while it is live.

**The beat.** The global tick at `0x71b6338` is written by the beat wrapper at
`+0x22159f0`; its callers are `+0x120799`, `+0xc9e368`, and the task loop at
`+0x1c82b67` / `+0x1c82bc1`. A breakpoint on the beat (`+0x22159f0`, run 373)
names the last caller and thread:

```text
BEAT n=6 caller=+0x1c82b6c tid=4160
BEAT n=7 caller=+0x1c82b6c tid=4160
...
MAIN-EXIT n=1 rip=+0x1c82baf tid=4160
MAIN-EXIT n=2 rip=+0x1c82baf tid=15744
```

The `+0x1c82baf` exits are two worker loops draining, not the app quitting:
beats continue on the main task thread (tid 412) up to `beats=195`, then stop.
The current heartbeat is `0x691743353a` at the moment of the last frame and
never changes again; `tick_age_s` grows 1.96, 2.96, ... 29.99 until the retry
assert fires. The freeze coincides exactly with the last frame's
`D3D12-QUEUE submit` / `D3D12-STREAM after submit` (run 373 lines 194833-194836:
last present, last fence signal, last submit, then the freeze).

**What the frame thread waits on.** Run 374 enabled `RIPTIDE_EVENT_TRACE` and
logged the wait before it blocks. During the scene the frame thread (tid 2476)
waits with `timeout=0xffffffff` on handle `0x8a4` through the game loop's
frame-sync virtual (`+0x23cefe0` -> `call [rsi+0x60]`, return `+0x23cf00a`):

```text
EVENT-WAIT-ENTER n=244 handle=0x8a4 timeout=0xffffffff tid=2476
  stack=+0x56a0d <- +0x4e7f358 <- +0x6259 <- +0x247d413 <- ... <- +0x23cf00a <- +0x2215eca
```

The title's SetEvent IAT never signals `0x8a4` (`EVENT-SET handle=0x8a4`
count=0), so the frame thread blocks there forever. The main thread is the
only thread still inside title code at the assert: the `STALL-THREAD` dump
shows every worker parked and the beat thread waiting in ntdll.

**Run 375.** The stuck-wait probe reported a transient loading wait on
`0x8a8` (2.2 s, stack through `+0xa7c3f3` / `+0x120d76`), then this run ended
early at 62 presents with `STATUS_SINGLE_STEP` (`0x80000004`) and the title's
Breakpad upload. That early exit did not reproduce the retry assert; it is
recorded as a flaky diagnostic run, not as a loader regression (the probes are
off by default).

**Conclusion / limitation.** The watchdog is the title's own hang detector.
It is not the GPU queue value, the IA binds, the root constants, or the erase:
the app's heartbeat stops because its frame thread blocks on a frame-sync
event that is never signalled after the last submit. The presented image stays
black for the same reason the frames stop. This blocker has repeated across
runs 368-375, so it is recorded as the limitation. The next independent path
is the frame-sync signal itself: name handle `0x8a4`'s object type and the
render-side dependency that should signal it, then either make our present or
fence path signal the frame or prove the render thread is the one stuck.

No colour; all skip modes off by default and named; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Runs 377-378: the unwind names a lock/CV deadlock, with the erase thread inside the loader

**The safe unwind mode.** `RIPTIDE_STALL_UNWIND` installs only the one-shot
retry hook (`+0x2215c76`) and the table sampler. Runs 375 and 377 ended early
at 61-62 presents with `STATUS_SINGLE_STEP` (`0x80000004`); the hot beat
(`+0x22159f0`) and per-entry (`+0x2215bdc`) breakpoints share one global
single-step reinsert slot, so two threads can race it. The one-shot mode avoids
that race and run 378 reached the normal retry assert (112.8 s, 83 presents,
246 draws, same `0xC0000005` at `+0x2215c35`).

**Proper unwind.** `log_thread_stacks` now walks each suspended thread's stack
with `RtlLookupFunctionEntry` + `RtlVirtualUnwind` instead of scanning raw
qwords. Run 378 unwound 78 threads (the title image is
`riptide-image-b99f876b74d4a77f.dll` at `0x7ffeaaf30000`; the same 79-thread
dump is in the title's Breakpad minidump under
`cache\temp\<uuid>.dmp`, parsed with the Python `minidump` package).

The two threads that matter:

```text
render (last presenter tid 14260):
  ntdll+0x166464, KERNELBASE+0x1427f, title+0x56a0d (WaitForSingleObject),
  title+0x4e7f358, title+0x6259, title+0x2481f73, title+0x2215eca, ...
resource/erase (tid 14436):
  ntdll+0x16a054, ntdll+0x88fd3, KERNELBASE+0xddce8,
  run.exe+0x1b65e4, run.exe+0xbdc16, run.exe+0x9496d, run.exe+0x84848,
  title+0x328be, title+0x274861, title+0x6fed50, title+0x5391150,
  title+0x538a5ad, title+0x538a46c, title+0x5389f22, title+0x5389e4e, title+0x5389dcc
```

**What the two stacks say.** The render thread is not waiting on a GPU fence:
`title+0x2481e90` is an MSVC SRW-lock/condition-variable acquire (`lock
cmpxchg` on `[r12]`, `pause`, `call 0x140006180`, the same shape as
`+0x9d3e70`), and `+0x2481f73` is the `test al,al` after that wait. So the
render thread waits to take a lock/CV. The resource thread, meanwhile, is
blocked inside our loader (`run.exe+0x84848` . `+0x1b65e4`) under the title's
erase/release path (`+0x328be`, `+0x274861`, and the `+0x5389dcc`-`+0x5391150`
erase cluster). A thread blocked inside an HLE call while holding the lock the
render thread needs is a deadlock, and it stops the heartbeat that the watchdog
then fails.

This connects the parked erase limitation to the frame stall: the erase path
runs, enters the loader, and does not return, while the render thread waits on
the same lock/CV. The earlier "frame-sync event" wait on `0x8a4` was the next
turn of the same stall, not an independent GPU problem.

**Limitation / next.** The colour frame is blocked by this lock/CV deadlock,
repeated since run 368; it is recorded. The next single variable is to name the
lock owner and the HLE call the erase thread is inside: instrument
`title+0x2481e90` (or the `roll-back` at `+0x2481f95`) to log the holder, and
classify the erase thread's `run.exe+0x84848` frame (which HLE entry and wait).
That tells us whether the erased-node skip leaves a lock held and how to
release it without re-enabling the parked fault.

No colour; probe modes off by default and named; skip modes off by default;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 379: the query_backing self-deadlock is fixed; the title reaches the erase wall

**The bug.** The run 378 unwind put the blocked thread at `xmem.rs:171`, the
`space().physical_backing(physical)` arm of `query_backing`:

```rust
pub fn query_backing(address: u64) -> Option<(Backing, u64)> {
    match space().query(address) {                 // guard held for the match
        PageState::Mapped { physical } => space().physical_backing(physical), // re-lock
        ...
    }
}
```

`space()` returns a non-reentrant `MutexGuard`; the scrutinee's temporary lives
for the whole match, so the `Mapped` arm locks the same mutex again and
self-deadlocks. That is why every mapped GPU VA in `host_buffer_address`
(the IA-buffer path) hung the calling thread while it held the title lock the
render thread wanted.

**The fix.** One guard, used for both lookups:

```rust
pub fn query_backing(address: u64) -> Option<(Backing, u64)> {
    let space = space();
    match space.query(address) {
        PageState::Committed { backing, offset } => Some((backing, offset)),
        PageState::Mapped { physical } => space.physical_backing(physical),
        PageState::Free | PageState::Reserved => None,
    }
}
```

**Regression test (TDD).** `query_backing_on_a_mapped_page_returns_without_relocking`
maps a physical page, calls `query_backing` on it in a worker and waits 2 s; a
regression deadlocks the worker and the test fails fast (`exit 101`) instead of
hanging the harness. Red before the fix (`query_backing deadlocked on a mapped
page`); green after. Loader suite: 271/271 serial, `riptide-mem` 1/1.

**Run 379 (the fix as the only variable).** 82.99 s, 86 presents, 256 draws,
pso 60,735, image `nonzero=0 hash=0x7f2c361deb0f2325`. The 30-second watchdog
stall is gone. The run now ends at
`game_scarlett_master.exe+0x5389fbe` with `info0=0 info1=0xffffffffffffffff`,
the foreign-class erase wall that was latent behind the deadlock. Immediately
before it the title's copy path logged a `_com_error` E_INVALIDARG
(`0x80070057`) thrown by D3D12Core from our `transition_resource_to`
(`d3d12_xs.rs:13330`, called at 13411/13412) after a `COPY-TEXTURE-X` whose
source descriptor was garbage (`src_title=0x29f10000 182452224x1`), then
`HEADER-RESTORE dest=0xdfa138720 .`.

**Limitation / next.** The deadlock is fixed; the colour frame is now blocked
by the parked foreign-class erase fault (`+0x5389fbe`) and the invalid
`0xffffffffffffffff` resource in the copy/barrier path. Skip modes stay off by
default and are not widened. The next single variable is the E_INVALIDARG
source in `transition_resource_to` / `CopyTextureRegion` (why the copy's source
descriptor is `182452224x1` and the post-copy barrier carries
`0xffffffffffffffff`), which plausibly poisons the erase header and reaches
`+0x5389fbe`.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Run 380: the copy barrier E_INVALIDARG is fixed; the erase wall and a Map wall remain

**The bug.** `list_copy_texture_region_x` transitioned *both* endpoints to
`D3D12_RESOURCE_STATE_RENDER_TARGET` after the copy. The source in the title's
only copy is a buffer (`src_title=0x82c0000 182452224x1`, a 182 MB buffer), and
D3D12Core rejects a buffer -> RENDER_TARGET barrier with E_INVALIDARG. The
`_com_error` then unwound through our Rust frame (UB). The run-379 CPP-THROW
frames pinned it: `transition_resource_to` (`d3d12_xs.rs:13330`) called at
13412, the *source* restore.

**The fix.** Capture each endpoint's recorded state with the new
`resource_state` helper before the COPY_DEST/COPY_SOURCE transitions and
restore those states afterwards (never a hardcoded RENDER_TARGET). A new test
`resource_state_reads_the_record_and_defaults_to_common` covers the helper;
loader suite 272/272 serial.

**Run 380 (the fix as the only variable).** 82.86 s, 85 presents, 253 draws,
pso 60,735, image `nonzero=0 hash=0x7f2c361deb0f2325`. The
`CPP-THROW com_error hr=0x80070057` is gone: the copy path no longer throws.
The fault moved from the foreign-class `+0x5389fbe` to the base parked erase
`+0x538d68e` (`info0=0 info1=0xffffffffffffffff`), which is a bit clear
`and dword ptr [rax + r9*4], ecx` with `rax = -1`.

**What precedes the erase fault.** The last frames expose two upstream loader
gaps:

```text
D3D12-LIST IASetIndexBuffer address=0xd04b22480 page=Committed { backing: 1202 } ... has no registered resource -> E_INVALIDARG
D3D12-LIST IASetVertexBuffers address=0xd04a02480 page=Committed { backing: 1184 } ... has no registered resource -> E_INVALIDARG
D3D12-RESOURCE map subresource=0 hr=0x80070057 ptr=0x0
COPY-TEXTURE-X #1 dst_title=0xdcb788000 256x1 fmt=2 src_title=0x82c0000 182452224x1 ...
HEADER-RESTORE ...
```

`ID3D12Resource::Map` on the GPU-local 256x1 texture returns E_INVALIDARG
because the host resource is GPU-local; the console is UMA and maps it
directly. The title then proceeds into the erase with a null/`-1` pointer.

**Limitation / next.** The copy path is clean; the colour frame is now blocked
by the parked erase fault `+0x538d68e` plus the console-UMA `Map` on a
GPU-local resource (and two unregistered IA buffers). Skip modes stay off by
default and are not widened. Next single variable: emulate the console `Map`
for a GPU-local resource with a CPU-visible staging copy (map the staging
buffer and copy on Unmap), which is the upstream cause of the `-1` cascade; the
erase fault stays parked.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate stay;
#500 is draft.

## Runs 381-382: the offscreen present is black; the non-zero bytes were alpha

**The variable.** `RIPTIDE_PRESENT_OFFSCREEN=1` makes the present readback read
the title's offscreen RTV target (`LAST_OFFSCREEN_TARGET`) instead of the
swapchain plane. A new `RIPTIDE_PRESENT_DUMP=<path>` (off by default) writes the
readback bytes so the result can be inspected rather than inferred from the
count.

**Run 381.** The image reported `nonzero=4147200` with a new hash
`0xa374632a16076d25`, and `PRESENT-SOURCE source=0x2b026f8a310` (the offscreen
target) while `PLANE-PAIR ... same=true`. That looked like progress, but the
`nonzero` count includes every byte, alpha included.

**Run 382 / decode.** The dump decodes to a single colour: every one of the
8,294,400 pixels is `(0, 0, 0, 255)`.

```text
pixels 8294400  rgb_nonzero_pixels 0  alpha_nonzero_pixels 8294400
distinct 1  [((0,0,0,255), 8294400)]
```

`nonzero=8294400` (one frame) is the alpha byte of every pixel;
`nonzero=4147200` (the rest) is half the alpha bytes. The RGB is uniformly
zero. `equal=true` and `plane_hash == hash` mean the offscreen source and the
plane carry the same black opaque fill.

**Conclusion.** The offscreen/readback path does not hold colour; the earlier
non-zero count was alpha, not RGB. The present is a solid black opaque frame,
so the colour frame is blocked by the scene not rendering (the allocator fault
plus the unregistered IA buffers), not by the capture. `RIPTIDE_PRESENT_DUMP`
is kept, off by default, so a future frame can be decoded instead of inferred.

**Next independent path.** The IA committed-memory bind: `IASetIndexBuffer`
(`0xd04b22480`) and `IASetVertexBuffers` (`0xd04a02480`) are committed title
pages with no registered resource, so the draw gets no geometry. Creating a
host upload buffer for the bound range (the loader already has the staging
copy path) is independent of the parked erase and is the most likely way to get
the UI draws to produce colour before the crash.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate (and the
new dump) stay off by default; #500 is draft.

## Run 386: the committed IA bind works; the frame is still black and the allocator fault remains

**The gap.** `IASetIndexBuffer` (`0xd04b22480`) and `IASetVertexBuffers`
(`0xd04a02400`/`0xd04a02480`) are committed title pages with no registered
D3D12 resource. Their sizes are large (index `393216`, vertex `1179648` /
`1179520` bytes), above the 64 KiB one-time IA-upload gate, and the pages are
model-only: a direct pointer read at the console VA fails, so the first fallback
attempt was refused as ineligible.

**The fix.** `xmem::read(address, out)` copies through the page table's backing
(the same model `query_backing` uses). `upload_committed_ia` keeps a retained
host UPLOAD buffer over the committed range (cap 16 MiB, at most 4096 ranges),
refreshes it from the title bytes on every bind, and returns its GPU VA. It is
the fallback after `host_buffer_address` in `IASetIndexBuffer` /
`IASetVertexBuffers`. Guard assertions cover empty, unmodelled and deviceless
ranges; loader 272/272 serial.

**Run 386.** Three committed buffers were created and bound:

```text
IA-COMMITTED IASetIndexBuffer  address=0xd04b22480 gpu=0x4833a0000 size=393216  total=1
IA-COMMITTED IASetVertexBuffers address=0xd04a02400 gpu=0x487800000 size=1179648 total=2
IA-COMMITTED IASetVertexBuffers address=0xd04a02480 gpu=0x487970000 size=1179520 total=3
```

The `has no registered resource -> E_INVALIDARG` failures for those pages are
gone. The frame is unchanged: 87 presents, 259 draws, image `nonzero=0`, and
the dump reports `rgb_nonzero=false`. The run ends at
`game_scarlett_master.exe+0x5389fbe` (`info1=0xffffffffffffffff`), the
foreign-class erase, with the same `-1` pointer.

**Observation.** Run 385, before the 16 MiB cap (so the committed buffers were
still refused), reached **1822 presents** in 300 s without the allocator fault;
run 386 creates the three large upload buffers and faults at 87 presents. The
erase fault is therefore timing/allocation dependent, not a fixed frame number,
but the colour is still absent either way.

**Limitation / next.** The committed IA binds now succeed, but the presented
frame has no RGB and the allocator fault persists. Skip modes stay off by
default and are not widened. The colour frame is now blocked by (a) the
allocator fault and (b) the draws compositing black; the next independent path
is the draw output (why the UI/scene draws produce a black opaque frame) rather
than more erase work.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 387: the steady-state draws are three black fullscreen triangles

**The trace.** `RIPTIDE_DRAW_TRACE` only printed the first 40 draws, which are
early loading. A new `RIPTIDE_DRAW_TRACE_FROM` skips to a later draw index, so
the steady-state frames' pass order is visible. Draws 150-173 (a three-pass
cycle repeated every frame):

```text
#150 dsv=0  rtv=28 vs=4481 ps=3237 vertices=3 first=0 target=0x23c350fe2c0
     title=0x0 dim=3 3840x2160 fmt=28 layout=[POSITION,COLOR,TEXCOORD]
     blend=true src=ONE dst=INV_SRC_ALPHA depth=false cull=1
#151 dsv=20 rtv=28 vs=3035 ps=1983 vertices=3 target=0x23ec1fa9330
     title=0xd5cd70000 dim=3 3840x2160 fmt=28 layout=[] depth=false cull=1
#152 dsv=20 rtv=28 vs=2619 ps=2873 vertices=3 target=0x23ec1fa9330
     title=0xd5cd70000 dim=3 3840x2160 fmt=28 layout=[POSITION,COLOR,TEXCOORD]
     cull=3
```

Every pass is a three-vertex fullscreen triangle at 3840x2160, RGB format 28.

**The output is black.** `RIPTIDE_READBACK_OFFSCREEN` on `title=0x1062120000`
reports `first_rgba=[0,0,0,255]`, `covered=[0,0,0,0]`,
`uncovered=[0,0,0,255]`, `upper_u_gt_v=4147200`: the fullscreen triangle's
coverage with black RGB and an alpha mask. The earlier `ROOT-SRV-VERT` for the
same geometry showed the positions `[-1,1,0],[-1,-3,0],[3,1,0]` and the second
attribute `[0,0,0,1]` (black opaque).

**Run 387.** 780 presents in the 200 s window, image `nonzero=0`, no crash
before the timeout. The draws are a black fullscreen overlay, not the menu.

**Conclusion / next.** The steady-state passes composite a black opaque
fullscreen triangle; the colour frame needs the title's content (scene/menu) to
be sampled or loaded, which is still gated by the allocator fault and the
black loading phase. The next independent path is the fullscreen triangle's
SRV/vertex colour: confirm whether the sampled texture is the unloaded (black)
scene or whether the IA/vertex colour is being misread, before treating this as
the title's genuine black phase.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 387 follow-up: the IA vertices are correct; the composite samples a black texture

The steady-state `D3D12-IA ... all=` bytes decode cleanly with stride 24
(`POSITION` 3f, `COLOR` R8G8B8A8, `TEXCOORD` 2f):

```text
buffer 0x4dfef30: (-1,1) ffffffff (0,0) | (-1,-1) ffffffff (0,1) | (1,-1) ffffffff (1,1)
buffer 0x4dfdf10: (0,0) ffffffff (0,0) | (0,2160) ffffffff (0,1) | (3840,2160) ffffffff (1,1)
```

Both fullscreen triangles carry **white** vertex colour and UVs that span the
target. The earlier `ROOT-SRV-VERT second=[[0,0,0,1],.]` was a different
buffer/attribute, not the black cause.

So the geometry, colour and UVs are correct; the black output is the
**sampled texture**. `RIPTIDE_READBACK_OFFSCREEN` on `title=0x1062120000` is
black RGB with the fullscreen triangle's alpha coverage, and the present plane
is `(0,0,0,255)`. The title is compositing a black (or unbound) texture in its
loading phase.

**Conclusion.** The black frame is not a vertex-colour or IA misread; it is the
title's own black loading phase, sampled by a correct fullscreen triangle. The
colour/menu frame needs the title's content to be loaded/rendered, which is
still gated by the allocator fault. The composite's SRV texture (is it the
black scene or one of the skipped views) is the next thing to name, but the
menu itself waits on the allocator, the parked limitation.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 389: the console Map shadow unblocks the run (1015 frames, 10,497 draws)

**The bug.** The failing `Map` is on resources created from the console records
(including `XG-TEXTURE`/committed placement): the host `Map` returns
E_INVALIDARG because the host resource is GPU-local, while the console is UMA
and maps it directly.

**The fix.** `xmem::write` writes through the page table's backing (a plain
pointer store cannot reach a model-only page). `map_shadow` runs only when the
host `Map` fails: it sizes a CPU shadow from the host allocation (falling back
to the description: buffer `width`, texture `width*height*4`, capped at
64 MiB), fills it from the page-table backing with `xmem::read`, and returns
it; `resource_unmap` writes the shadow back with `xmem::write`. Tests:
`write_and_read_round_trip_through_the_page_table` and the `desc_shadow_len`
buffer/texture cases; loader 273/273 serial.

**Run 389.** The shadow path fires for three resources and the host
E_INVALIDARG is gone:

```text
D3D12-RESOURCE map UMA shadow subresource=0 title=0xd615a0000  ptr=. (host hr=0x80070057)
D3D12-RESOURCE unmap UMA shadow subresource=0 title=0xd615a0000 bytes=16777216
D3D12-RESOURCE map UMA shadow subresource=0 title=0xd61aab000 ptr=. (host hr=0x80070057)
D3D12-RESOURCE unmap UMA shadow subresource=0 title=0xd61aab000 bytes=4194304
D3D12-RESOURCE map UMA shadow subresource=0 title=0xdcb788000 ptr=. (host hr=0x80070057)
D3D12-RESOURCE unmap UMA shadow subresource=0 title=0xdcb788000 bytes=1024
```

The title then reaches **1015 presents, 10,497 draws, 947 dispatches,
`D3D12-TWIN plane pass close passes=2841`** in the 220 s window, with **no
crash** (the wall runner killed it at the timeout). The present image is still
all-zero RGB and alpha (`nonzero=0`, dump `rgb_nonzero=false`).

**Conclusion / next.** The Map gap was blocking a large part of the pipeline:
the title now renders real content (depth planes, compute dispatches) for 1000+
frames and the allocator fault has not reappeared in 220 s. The composite /
present still outputs black. Next: read the offscreen and plane targets with
the new pipeline (`RIPTIDE_PRESENT_OFFSCREEN` / `RIPTIDE_READBACK_OFFSCREEN`)
to see whether the scene now carries colour; the black is no longer explained
by the title being stuck in the first 85 frames.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Runs 390-392: the Map shadow is retained; ~1000 frames, the present is still black

**Run 390 (offscreen readback with the new pipeline).** With the title now
running 1000+ frames, the offscreen target is still black:

```text
D3D12-PRESENT offscreen resource=0x1d6a92d2900 nonzero=4147200
  first_rgba=Some([0,0,0,255]) covered=[0,0,0,0] uncovered=[0,0,0,255]
  upper_u_gt_v=4147200 lower_u_le_v=0
```

The dump is `(0,0,0,0)` for every pixel. So the composite output is still black
even though the title draws thousands of times.

**Run 391 (400 s, default present).** Ended at 128 presents with
`STATUS_HEAP_CORRUPTION` (`0xC0000374`) at ntdll. The first Map shadow dropped
its `Vec` on Unmap; a pointer the title still held (or a title write past the
shadow) then hit freed heap.

**The fix (retained shadow).** `map_shadow` keeps the same allocation across
Maps (reuses the `Vec`, re-reading it from the page-table backing; capped at 512
distinct resources), so the returned pointer never dangles. `resource_unmap`
writes back with `xmem::write` but keeps the buffer.

**Run 392.** 992 presents, 10,267 draws, **no heap corruption** in the 200 s
window (killed at the timeout), present still all-zero (`nonzero=0`, dump
`rgb_nonzero=false`). So the Map shadow unblocks the pipeline and is stable
when retained; the title renders ~1000 frames and the composite/present is
still black.

**Conclusion / next.** The black is no longer the 85-frame stall or a Map
failure: the title renders a full pipeline (10k draws, 947 dispatches, depth
planes) and still composites black. Next: read the scene's colour target
(2560x1440, separate from the 3840x2160 composite) or name the composite's SRV
to see whether the scene carries colour and the composite drops it.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Runs 393-394: 500 s / 3257 frames / 35,150 draws; the present is still black

**The draw bindings (run 393).**

```text
DRAW-BIND WORLD stage=Ps rtv=28 dsv=20 root=. root_views=[1463ff80, .]
  VS dxil=3035 srvs=[0]  PS dxil=1983  b0=[]
DRAW-BIND UI    stage=Ps rtv=28 dsv=0  root=. root_views=[1465ff80, .]
  VS dxil=4481 (user_data index 8)  PS dxil=3237
  table slot=0 offset=0xb5dea0 stride=32 words=[1fc79000, 0, 0x1f, 0x504f6c02, .]
```

Both steady-state passes are three-vertex fullscreen triangles at 3840x2160
RGBA8; the WORLD pass has a root SRV at parameter 0, the UI pass a root table.
The earlier decode proved the vertex colour is white and the UVs span the
target, so the black is the sampled texture.

**Run 394 (500 s).** 3257 presents, 35,150 draws, translated 2671, **no crash**
(killed at the wall timeout). Every present is the same all-zero image
(`hash=0x7f2c361deb0f2325`), the dump is `rgb_nonzero=false`.

**Conclusion.** With the deadlock, copy-barrier, committed-IA and Map-shadow
fixes, the loader now runs the title **stably for 500 s and 3257 frames** (10+ s
of game time per second of wall time at ~6.5 fps), drawing 35k fullscreen
triangles, and the presented frame is still black. The black is not frame
pacing, memory, a crash, or a capture bug: it is the title's own draw/shader
output - the fullscreen composites sample a black texture. The colour/menu
frame needs the scene/UI content itself to be non-black.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 395: the WORLD (scene) pass output is black

`RIPTIDE_READBACK_PRODUCER=3035` (the WORLD VS length from the run-393
draw-bind dump) reads the WORLD pass's RTV immediately after its draw, before
the composite:

```text
D3D12-POST-DRAW-ARM resource=0x2013ddc4ff0 width=3840 height=2160 format=28
D3D12-POST-DRAW resource=0x20173c55650 bytes=33177600 nonzero=8294400
  first_rgba=Some([0, 0, 0, 255]) hash=0xfe9ce3c77ab8a325
```

Every pixel is `(0,0,0,255)` - black opaque. This is the same image the
offscreen/plane readbacks show, so the black originates in the **scene pass**,
not the composite, the capture, the present source, or the frame pacing. The
WORLD pass is a three-vertex fullscreen triangle (VS 3035 / PS 1983) with a root
SRV at parameter 0; its sampled input is black (or its shader writes black).
947 compute dispatches run in the window; the 18 wave64 compute PSOs are still
refused.

**Conclusion / next.** The loader runs the title stably (3257 frames over 500 s,
35k draws) and the scene pass itself renders black. The next independent path
is the scene pass's sampled input: the compute-produced texture the WORLD
fullscreen triangle reads, and whether the refused wave64 compute passes are
the stage that should have written it. No runtime shader translation and no
game data, per the constraints.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 396: the UI descriptor word is not a title address; the scene output stays black

`RIPTIDE_READBACK_VA=0x1fc79000` (the first word of the UI root-table
descriptor from the run-393 `DRAW-BIND UI` dump) produced **no**
`D3D12-READBACK-VA` line: it is a GPU VA/handle, not a registered title
address, so the sampled input cannot be named from that word alone. Run 396
itself: 649 presents, 6471 draws, present still the all-zero image.

**Where this leaves the goal.** The loader now runs the title stably (3257
frames / 35k draws over 500 s) and the black is localised to the **scene pass
output** (run 395: the WORLD RTV is `(0,0,0,255)`). The remaining work is the
scene pass's shader/compute output:

- the 18 wave64 compute PSOs are refused at the offline translator (`merged=0
  failed=18`, no wave32 lowering), and runtime shader translation is forbidden
  by the task constraints;
- the graphics fullscreen triangles are correct (white vertex colour, full-target
  UVs), so the black is the sampled/compute-produced input or the PS output.

**Limitation recorded.** A first colour/menu frame is blocked at the
shader-translation boundary: the loader-side walls (deadlock, copy-barrier,
committed-IA bind, console Map) are fixed and the title runs, but its scene/UI
shaders or the refused wave64 compute passes produce black. Crossing this needs
the offline shader translator (wave64 lowering), not more loader diagnostics.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Run 397: a flaky early crash, not a draw at index 2000

Run 397 (only `RIPTIDE_DRAW_TRACE` from index 2000, no other probe) ended at
27.84 s after 61 presents / 184 draws, before reaching draw 2000:

```text
EXCEPTION first code=0xc0000005 rip=0x7ff787ec60b3 info0=0x1 (write)
  info1=0x7ffeb091d410
```

The RIP is a module address (not the title image) and the fault address is
inside the title image. So the "trace a later frame" variable did not run; the
title itself took an early write fault, unlike the 500 s / 3257-frame stable
runs 392/394. This is the same class of nondeterminism seen at runs 375/377
(early `STATUS_SINGLE_STEP`), and it is recorded as a flaky diagnostic run, not a
colour result.

**Where the goal stands.** Across the stable runs the loader is unblocked (3257
frames / 35k draws / no crash), the scene pass output is black
(`WORLD` RTV `(0,0,0,255)`), and the graphics fullscreen triangles are correct.
The remaining cause is the scene's shader/compute output, including the 18
wave64 compute PSOs that the offline translator refuses (`merged=0 failed=18`,
no wave32 lowering). Runtime shader translation is forbidden by the task
constraints, so no loader-side change left plausibly produces colour without
the offline wave64 lowering.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 is draft.

## Runs 398-400: the refused 18 are skipped UAV producers; the offline port is warranted

**Mapping the 18.** All 18 refusals are compute PSOs created through one title
wrapper at `game_scarlett_master.exe+0x247fe6d` (it reports the failure and
returns a false success flag). They are created lazily at calls 453, 457, 461,
1310, 1312, 1330, 2406-2423, 2452, 2453, 2545. They are **never bound or
dispatched** in the stable window: 3,189 `NATIVE-BIND ... graphics=false`
(= every dispatch) bind a valid host PSO, there is no
`Dispatch without a bound host pipeline`, and no refused `SetPipelineState`.
So the refused Cs never run; their passes are skipped.

**Their role.** The containers are console compute: `inspect` on
`18d957e62926ed3e` gives `stage=Cs wave64=true vgprs=73 threads=[8,8,1]`
(group 64) with a large SRV/CBV set; `6871d6e4b3ac9a10` additionally binds six
`UsedResource{kind:Uav}` entries. They are the title's compute **producers**
(writing UAVs). Because the pack lacks them, those passes never produce their
output, and the scene texture the fullscreen passes sample stays black.

**The 18 keys.** 16 are the known `#854` set: `18d9 1d43 2889 3b02 6832 6871
6b82 888a 98fe 9fe7 a09f a40a a4cb aeac f38f ffa3`; the other two are `dbdb`
(GFX10) and `2233` (record 46). The 18 source containers are in
`%TEMP%\opencode\cs-400\<blake3:16>.bin` (game data stays outside the repo).

**Offline baseline.** `riptide-shader translate` on `18d957e62926ed3e`
**succeeds**: `TRANSLATE ok stage=Cs dxil=60144`. So the runtime refusal is a
pack miss, not a translation failure. The historic NVIDIA failure for these
keys is host PSO `E_OUTOFMEMORY` (`0x8007000e`) with `WaveSize(64)`; AMD creates
them (evidence: the #854 rows, `@lds [131 x i32]`). The producer is named, so
the offline port is warranted.

### Scope: offline paired-lane port for one shader

- **Target key.** `18d957e62926ed3e` (pack key `cb3aa84d12.`, 15,608 B, wave64
  Cs, group 8x8x1=64, VGPR 73, UAV outputs). Container:
  `%TEMP%\opencode\cs-400\18d957e62926ed3e.bin`.

- **Reference form (#854).** "One host thread carries console lanes n and
  n+32." There is no `#854` branch in the three forks (evidence 1299-1314), so
  this is a fresh implementation. Today `crates/riptide-shader/src/emit/lower.rs`
  splits a console wave64 into two host waves of 32 only when the cross-lane
  code stays inside halves and `group <= 32`; for `group > 32` with LDS it
  "still needs 64-lane waves" (lines 1938-1963), which NVIDIA rejects with
  `WaveSize(64)` `E_OUTOFMEMORY`. The paired-lane form keeps the host group at
  32 host threads and emulates the console 64-lane wave by having each host
  thread execute console lanes n and n+32, with an explicit exchange in LDS
  between the two halves (`exchange_halves`-style, but the group must be halved
  per axis, e.g. 8x8x1 -> 8x4x1 host threads with two lane passes).

- **Synthetic fixture.** A minimal console wave64 compute in a `riptide-shader`
  test: group 8x8x1, one shared-LDS exchange and one UAV store. Assert the
  paired-lane transform halves the host group, keeps `WaveSize=32`, and emits
  the exchange dwords; no game data.

- **Minimal pass for one key.** (1) apply the paired-lane lowering to `18d9`
  offline, (2) host PSO create check on NVIDIA (the `native_pso` slice), (3)
  single-entry `native_pack` merge with `configure_default()` before keying
  (the wave-0 bug), (4) run the title with the temp pack and watch that pass
  write its UAVs and the scene colour. Only then extend to the remaining 15
  `#854` keys.

- **Constraints.** Offline only; no runtime translation; the 18 containers
  stay in temp; probes off; erase limitation parked; #500 draft.

No colour; erase limitation parked; skip modes off by default and named;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default.

## Run 401 (offline): the paired-lane form is not present; the one-key merge refuses at the host wave limit

**The container.** `18d957e62926ed3e.bin` (temp `cs-400`), inspected as
`stage=Cs wave64=true vgprs=73 threads=[8,8,1]` (group 64), UAV outputs. Its
debug `riptide-shader translate` (no host limit, `host_max_wave=0`) succeeds:
`TRANSLATE ok stage=Cs dxil=60144` (the wave64 form).

**The one-key merge on the real host.** The release `native_pack
--merge-manifest` calls `configure_default()` and reports
`WAVE-HOST vendor=0x10de wave_max=32`; it refuses the container:

```text
NATIVE-PACK manifest translate ...\18d957e62926ed3e.bin line 1:
  GFX10 code at 0x0: no wave32 lowering for this wave64 program is not supported
merged=0 failed=1 mismatch=0 duplicate=0
```

The decision points are exact:

- `crates/riptide-shader/src/emit/lower.rs:1940-1963`: a console wave64 keeps
  `wave = 64` when `group > 32` with LDS and the cross-lane / LDS-meeting checks
  fail. Those are exactly the `#854` keys.
- `crates/riptide-shader/src/emit/mod.rs:1042-1046`: `supported` turns that into
  `Unsupported { what: "no wave32 lowering for this wave64 program" }` when
  `host_max_wave() == 32`.

So the wall is the missing lowering, not the pack, the key, or the runtime.

**Why the existing paths do not cross it.**

- `emit/lower.rs` already has a two-host-wave form (`halves`, `exchange`,
  `split_lds`, lines 2006-2015, 2063-2077), but only when the LDS order checks
  pass. Forcing it for `group > 32` without the checks risks a host barrier that
  not every lane reaches (a hang / wrong result).
- The repo's current mechanism for group-64 refusals is the **approximate
  `widen` allowlist** (`emit/mod.rs:853-876`, keyed by container digest, used for
  the particle emitters, "widened they translate (5, 4, 6 and 2 branches taken
  wave-wide)"). It changes semantics (branches taken wave-wide); it is not the
  `#854` form and needs approval before use.
- The `#854` form itself ("one host thread carries console lanes n and n+32",
  host group 32, `WaveSize=32`, exchange of the two halves) is a **new body
  transform**: the program must run twice per host thread (lane n and n+32) with
  the LDS exchange between iterations, and `s_mov_b64 exec` / lane masks must
  reflect the console lane number. The emitter has no `pair` mode today.

**Status.** Per the instruction, the paired-lane form is not present and the
one-key verification fails, so this stops here and records the limitation rather
than shipping an approximate or barrier-unsafe form. The synthetic fixture
(group 8x8x1, one LDS exchange, one UAV store) is the right first artifact of the
port; it pins the same `no wave32 lowering` red before the transform exists.

**Next single variable.** Either (a) implement the `pair` mode in
`emit/lower.rs` (one host group of 32, two lane iterations, exchange in LDS) plus
the synthetic fixture, or (b) with approval, add this digest to the approximate
`widen` allowlist as a one-key semantics experiment. (a) is the `#854` form; (b)
is the repo's existing approximate path.

No colour; erase limitation parked; offline only, no runtime translation; no
game data in the repo; skip modes off by default and named; class-erase off; slot
85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump off by default; #500 is
draft.

## Run 402 (scope): the exact `pair` mode, minimal first step

Decision: implement the exact `pair` mode, not the approximate `widen` allowlist.
This turn scopes it (item 4) because the transform is a new emitter body form,
not a flag on the existing two-host-wave path.

**Why the existing paths cannot be used.** For `group > 32` with LDS,
`emit/lower.rs:1940-1963` keeps `wave = 64` unless the cross-lane and
LDS-meeting checks pass; `emit/mod.rs:1042-1046` then refuses at
`host_max_wave()==32`. The existing two-host-wave form (`halves`, `exchange`,
`split_lds`, lines 2006-2015 and 2063-2077) assumes 64 host threads (two waves)
and exact LDS order; it is not "one host thread carries lanes n and n+32". The
`widen` allowlist (`emit/mod.rs:853-876`) takes branches wave-wide - approximate,
explicitly not chosen.

**The exact form.** A console 64-thread group runs as 32 host threads
(`threads` halved per axis, e.g. 8x8x1 -> 8x4x1), `WaveSize=32`. Each host thread
executes the console body twice:

1. `pair = 0`: console lane `n = tid`; `exec` = the console wave's lane mask
   with lanes 0..31 (the low half active for the group's wave).
2. exchange: the half's cross-lane values are written to the program's LDS at
   the console wave's own slots, an `s_barrier`, and
3. `pair = 1`: console lane `n = tid + 32`; `exec` = the mask's high half; the
   body reads the low half's exchange values exactly where the console program
   reads lanes 32..63.

No branch is widened; `s_cbranch`/`exec` use the console lane masks, so the
control flow per console lane is identical to the console program. The two
iterations are an emitter-level loop around the existing body, with
`wave_base = pair`, so `exchange_halves` returns `(mine, other)` instead of the
`small` `(mine, 0)`.

**Minimal first step (the code).**

- `emit/lower.rs`: add `pair: bool` to `Lower`/`Lowered`; when `pair`, set
  `threads` to the halved host group, `wave = 32`, `halves = Some(lds_dwords)`
  and `exchange = Some((lds, small=false, all))`, and emit the body inside a
  two-iteration `pair` loop (a pair counter in LDS or a spare SGPR) with
  `wave_base = pair`; `exec`/lane index use `tid + pair*32`; no `widen`.
- `emit/mod.rs`: only `supported` changes: a pair-lowered program returns
  `wave = Some(32)`, so the `wave == Some(64) && host_max_wave() == 32` refusal
  no longer applies. The `pair` choice is made in `lower()` before the
  `supported` check, only for `group > 32`, LDS, wave64, and a host wave max 32.
- No digest allowlist; no runtime translation.

**Minimal first step (the fixture).** A `riptide-shader` test builds a console
compute from GFX10 words: `group 8x8x1`, one `ds_write_b32` + `s_barrier` +
`ds_read_b32` exchange and one `buffer_store_dword` to a UAV (using the existing
`0xD834_0000` write encoding and the tests' `s_load_dwordx4`/`buffer_store`
words), `wave64=true`, `host_max_wave=32`. Expected: `Lowered.wave_size ==
Some(32)`, a pair loop, and the exchange dwords; today it returns
`Unsupported("no wave32 lowering for this wave64 program")`. A second test with
`host_max_wave=64` keeps the wave64 body (the control).

**Verification after the transform.** (1) the fixture green; (2) `native_pack
--merge-manifest` for `18d957e62926ed3e` under `WAVE-HOST wave_max=32` emits the
key (no `no wave32 lowering`); (3) the one-key host PSO creates on NVIDIA
(no `E_OUTOFMEMORY`); (4) the title run with the temp pack shows the UAV
producer dispatching; (5) watch the WORLD/scene RGB and the present hash. Then
the other 15 `#854` keys, one at a time.

**Status.** Scoping committed; no transform and no fixture code yet, and the
approximate `widen` allowlist was not used. No colour.

No runtime translation; no game data in the repo; erase limitation parked;
probes off; hooks env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off by default; #500 is draft.

## Run 403: the pair-mode skeleton and a fixture that reproduces the `#854` reason; the two-pass loop is not exact

Implemented:
- `Lowered.pair` and `Lower.pair_mode` record the exact pair-mode candidate.
  It is chosen when the program is `wave64`, the host wave max is 32, the
  group is over 32 threads, and the program has LDS. The choice is set in
  `Lower::new` after the existing wave decision, so it does not change any
  wave size by itself and does not touch `widen`.

Fixture (`crates/riptide-shader/src/emit/lower.rs` tests):
- `GROUP_64_LDS_WORDS` is a group 8x8x1 wave64 compute in the `#854` shape:
  `v_cmp_gt_u32 vcc, v0, s0` + `s_and_saveexec_b64`, an `s_cbranch_execz`
  around `ds_write_b32 v3, v0` and `ds_read_b32 v0, v3` (both in the same
  lane-branch region, no barrier between them), then a UAV
  `buffer_store_dword` and `s_endpgm`.
- `lower_group()` lowers it with an explicit thread-group size.
- `a_group_64_wave64_lds_kernel_keeps_64_lanes_on_a_32_lane_host` asserts the
  lowering keeps `wave_size = Some(64)` and sets the pair candidate. With
  `VICTORY_WAVE_WHY=1` it prints exactly the real reason:

```text
WAVE64-WHY group=64 lds=true [LDS in a group over 32, an LDS read and write in one lane-branch region]
```

That is the same reason the real `#854` keys give, so the fixture pins the
wall rather than an adjacent one. `emit::supported` then refuses
`wave == Some(64)` on a 32-lane host with
`"no wave32 lowering for this wave64 program"`.

Result: `cargo test -p riptide-shader --lib` -> 184 passed, 0 failed,
3 ignored; `cargo fmt --all -- --check` -> 0. The new test is the
characterisation (red on the desired behaviour, green on today's), and the
pair test is `#[ignore]`d as WIP with the remaining assertion noted.

**Key finding: the scoped two-iteration loop is not exact.** The scope said
"each thread runs the console body twice, `wave_base = pair`". That cannot
preserve console semantics. A console wave64 executes instructions in program
order across all 64 lanes. If a lane in 32..63 reads LDS at instruction `i`
and any lane in 0..31 writes LDS at a later instruction `j > i`, the console
read sees only writes before `i`. A two-pass loop (pass 0 runs the whole body
for lanes 0..31, then pass 1 the whole body for lanes 32..63) would let that
read observe the later write: a reverse program-order hazard. There is no
barrier to insert -- the failing case has the LDS read and write in one
lane-branch region precisely because no barrier separates them.

The exact pair form therefore has to interleave the two lane sets **per
instruction**: evaluate each instruction once for console lane `n` and once
for `n + 32` in the same program order, with LDS reads and writes in that
order, `exec`/lane masks per console lane, and the host `numthreads` halved
per axis (8x8x1 -> 8x4x1, flattened host id equals console lane `mod 32` for
a 64-thread group). That is a lane-doubled body transform of the whole
emitter, not a loop around it. It is the exact remaining step, and it is not
sound to skip it with a loop or with the `widen` allowlist.

Per item 4, the skeleton and the faithfully failing fixture are committed and
the one-key verification is not claimed. The one-key release merge is
unchanged by construction (`pair_mode` only records a flag; the lowering still
returns `wave = 64`), so it still refuses at `WAVE-HOST wave_max=32` as
recorded in Run 401.

No colour. Offline only; no runtime translation; no game data in the repo;
`widen` not used; erase limitation parked; probes off; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate and dump
off by default; #500 draft.

## Run 404: the 18 refused Cs are not the colour gate; the indexed scene pass writes nothing

This run answers the two questions before the per-instruction pair transform.

### 1. A failed compute PSO skips the pass; it is not dispatched null and not retried

The wrapper that creates these compute PSOs starts at
`game_scarlett_master.exe+0x247fd30`. Disassembled from the title image:

```text
0x247fe66: call qword ptr [r10 + 0x1f0]   ; CreateComputePipelineStateX
0x247fe6d: mov  dil, 1
0x247fe70: test eax, eax
0x247fe72: jns  0x247fe82                 ; HRESULT >= 0: success
0x247fe74: mov  rcx, [rsi + 0x118]        ; failure report
0x247fe7b: call 0x140108660
0x247fe80: xor  edi, edi                  ; return false
0x247fe82: ...
0x247fec0: mov  eax, edi                  ; the bool result
0x247fed0: ret
```

On success the wrapper also stores the pipeline at `[rsi+0x120]`; on `E_FAIL`
it returns 0 and leaves it null. The observed caller at `+0xf9fb81` returns
that bool (`mov edi,eax` then `mov eax,edi; ret`), so the pass's continuation is
gated on the create result. A second caller at `+0x247fd00` forces `al=1` but
still has a null pipeline pointer.

Runtime evidence (run 399, 150 s):

```text
18  SHADER-PREPARE            (one per refused key; no repeats)
598 NATIVE-BIND pipeline graphics=false   (every compute bind)
597 D3D12-STREAM dispatches
0   Dispatch without a bound host pipeline
0   SetPipelineState ... refused
0   Dispatch with a non-compute host pipeline
```

So the 18 are **skipped**: no bind, no dispatch, no null-pipeline dispatch, and
no retry. With a PSO present the wrapper returns true (or leaves a non-null
pointer), which is the same gate, so the pass would take its normal
bind/dispatch path; today it does not.

### 2. The WORLD pass samples no texture; its input is the title's vertex buffer

Run 393 `DRAW-BIND WORLD`:

```text
DRAW-BIND WORLD stage=Ps rtv=28 dsv=20 root_views=[1463ff80, 0, ...]
  VS dxil=3035 srvs=[0]   PS dxil=1983 srvs=[]
```

`root_views[0] = 0x1463ff80` is a host GPU address. The backing record is

```text
D3D12-RESOURCE backing va=0x32400000 ... gpu=0x14600000 size=0xae00000
```

so the root SRV is the 182,452,224-byte committed buffer at offset
`0x1463ff80 - 0x14600000 = 0x3ff80`. The loader uploaded it from the title's
own memory:

```text
ROOT-SRV-UPLOAD resource=0x22c3a2be4c0 title=0x32400000 offset=0x3ff80 bytes=100 ...
ROOT-SRV-VERT offset=0x3ff80 positions=[[-1,1,0],[-1,-3,0],[3,1,0]]
  second=[[0,0,0,1],[0,0,0,1],[0,0,0,1]]
```

`dxc -dumpbin` of PS 1983 shows **no resource bindings**: it stores the
TEXCOORD input `(0,0,0,1)` to `SV_Target`. The WORLD RTV is therefore a
deliberate opaque-black fullscreen pass, and its input is title vertex data,
not a compute-produced texture. None of the 18 Cs is its producer.

### 3. The steady-state content is an indexed graphics pass, and it writes nothing

`RIPTIDE_DRAW_TRACE_FROM=2000` (run 403) gives a steady frame:

```text
#2000 dsv=20 rtv=28 vs=2619  ps=2873 vertices=3    target=0x1062120000 3840x2160 fmt=28 blend=false cull=3
#2001 dsv=20 rtv=28 vs=5441  ps=3032 vertices=60   target=0x1062120000 blend=true src=5 dst=6
#2002 ... vertices=3231   #2003 3948   #2004 4596   #2005 3765
#2006 ... 2856   #2007 2556   #2008 1797
#2009 dsv=0  rtv=28 vs=4481  ps=3237 vertices=3    target=<present plane>
#2010 dsv=20 rtv=28 vs=3035  ps=1983 vertices=3    target=0x1062120000
#2011 dsv=20 rtv=28 vs=2619  ps=2873 vertices=3    target=0x1062120000
```

The title is past the loading phase: every frame draws indexed geometry with
`vs=5441 ps=3032` into the offscreen that the UI composites. These are the
content/UI draws, not the 18 compute passes.

`RIPTIDE_READBACK_PRODUCER=5441` (run 404) reads the offscreen immediately
after the first `vs=5441` draw:

```text
D3D12-POST-DRAW resource=... bytes=33177600 nonzero=4147200
  first_rgba=Some([0,0,0,255]) hash=0xa374632a16076d25
```

Half the pixels are non-zero and the hash is exactly the half-covered black
image the `2619/2873` mask leaves; the indexed draws add no pixels. `dxc
-dumpbin` of PS 3032 shows **no resource bindings and no sample**: it combines
the vertex COLOR/TEXCOORD values and writes `alpha = clamp(red) * COLOR1.w`.
So the content colour does not come from a compute texture either.

`dxc -dumpbin` of VS 5441 shows the transform reads `CB0` (48 bytes of root
constants), takes a heap index from it (`createHandleFromHeap`), then loads the
actual matrix from a **CBV through the descriptor heap**. If that heap cell is
unbound or zero, the positions collapse and the alpha-blended indexed draws
write nothing. That matches the unchanged readback.

### Verdict

The 18 refused wave64 compute PSOs are **not the colour gate**: they never
dispatch, the WORLD pass samples no texture, and the steady-state content pass
(`vs=5441 ps=3032`) samples no compute output. The real producer of the
missing colour is the indexed content pass, whose VS transform CBV and/or IA
vertex data are the next variable. The pair port stays out of the colour path
and its skeleton is not used.

Next single variable: an env-gated probe that dumps the `vs=5441` draw's
binding (root constants, heap CBV, table descriptors) and IA vertices, then
resolve whether the transform CBV is zero/unbound. No runtime shader
translation; no game data in the repo; `widen` unused; erase limitation parked;
probes off by default; hooks env-gated/off; class-erase off; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 410: the scene VS transform descriptor chain (probe `RIPTIDE_SCENE_RESOLVE`)

The `vs=5441 / ps=3032` steady-state draw is now probed end to end. The
probe is `RIPTIDE_SCENE_RESOLVE=<vs dxil length>`, read-only and off by
default; it dumps the translated root declarations, the title roots, `b0`, the
descriptor table cells, the CBV behind the cell, the heap index and the cell it
selects, the IA vertices/index, and the PSO/blend state.

**Pack fingerprint note.** `translation_fingerprint()` includes
`VICTORY_SHADER_SOURCE_HASH`, so the pair-mode skeleton (`500121c`) changed the
pack key. With HEAD's shader source the existing pack missed every key (runs
405/406: `translated=absent`, `native_refused=2682`, draws=0). For runs 407-410
the shader source was temporarily restored to `3499fd8` (the source the pack
was built from); HEAD was restored afterwards. A run at HEAD needs a rebuilt
pack.

**Run 407** hit the known flaky early AV (56 presents). **Runs 408-410** were
stable to steady state (1052/1189/1200 presents, 10,896/12,400/12,532 draws).

### The draw is not transparent by design

```text
SCENE-RESOLVE indexed=true count=60 first=32 vs=5441 ps=3032 stage=Ps
  rtv=28 dsv=20 blend=true src=5 dst=6 src_a=2 dst_a=6 mask=15
  depth=false cull=1 layout=[("COLOR",0,0,0),("COLOR",1,0,4),("POSITION",0,0,8)]
```

`ps=3032` has no resource bindings and writes
`alpha = clamp(red) * COLOR1.w`. The IA data is packed and **non-zero**:

```text
SCENE-RESOLVE ia view=0 ... stride=16 first8=[
  v0=[ff2c2020, ff00c500, c6ffda00, c6ffc000]
  v1=[ff2c2020, 0000f100, c6fffa00, c6fffa00]
  ...]
SCENE-RESOLVE index ... format=57 first12=[0,2,4,6,4,2,0,2,1,3,1,2]
```

`format=57` is `DXGI_FORMAT_R16_UINT`, so the index data is valid. COLOR0 is
`0xff2c2020` and COLOR1 is `0xff00c500` (alpha `0xff`), so the draw is not a
deliberate transparent mask. The offscreen readback after the first `5441`
draw is still the half-covered black image
(`nonzero=4,147,200`, `first_rgba=[0,0,0,255]`,
`hash=0xa374632a16076d25`): the draw adds no pixels.

### The first offender: the transform constant chain does not resolve

```text
SCENE-RESOLVE vs_decl user_data=[UserData { index: 8, slot: 0, root: Table, dword: 0 }]
  dwords=12 cbvs=[] srvs=[] uavs=[]
SCENE-RESOLVE ps_decl cbvs=[] srvs=[] uavs=[]
SCENE-RESOLVE roots=[Some(Table { offset: 0x15bdbe0 }), Some(Constants([0, 0]))]
  b0=["00000000",...,"015bdbe0",...]
SCENE-RESOLVE table_host offset=0x15bdbe0 words=[
  85936000, 00000004, 00000600, 1bcb6b7d, ...]
SCENE-RESOLVE cbv table_host[0] gpu=0x485936000 size=1536
SCENE-RESOLVE cbv ... bytes=[
  33fe0000, 33fe0000, 33fe0000, 00000000,
  3f800000, 3f800000, 3f800000, 3f800000,
  38000c1b, ab1ffffe, 00000000, b3eae81e,
  00000000, b8001269, 00000000, 34444e45]
SCENE-RESOLVE cbv table_host[0] dword8=0x38000c1b heap_index=29360224
SCENE-RESOLVE index_cell host at=... words=[00000000 x8] gpu=0x0 size=0
SCENE-RESOLVE index_cell title ... unreadable
```

The scene VS reads its transform from a CBV: `cbufferLoadLegacy(CB0, 2)`,
`lshr 5`, `createHandleFromHeap`. The table cell the title binds is a CBV
descriptor (`gpu=0x485936000`, `size=0x600`), and the loader's upload behind it
is non-zero. But the CBV's dword 8 (`0x38000c1b`) shifts to heap index
**29,360,224**, far past the 1,000,000-cell host heap and the 327,680-cell title
shadow; the cell it would select is all zeros (host) / unreadable (title). The
shader therefore reads a zero matrix and `SV_Position` collapses to `(0,0)`.

`root_views[0]=0x150bf270` is also stale: its title bytes are the WORLD pass's
vertex header (`000008e3 ... 00000ee4`) plus `[-1,1,0,0,0,0,1,-1]`, i.e. the
root SRV of an earlier draw, not a CBV. A table-bound draw does not clear it.

**Caveat.** The upload is read at draw time, before `refresh_constant_upload`
runs at submit, so the CBV bytes may be one frame stale. The next variable is to
verify the same dword at submit (or log the exact host root parameter the
translated CBV receives). The pair port stays out of the colour path.

Next single variable: resolve the scene VS transform binding at submit - the
CBV at the table cell and the heap index it carries - then correct the binding
or heap sizing and re-measure the offscreen/present for the first non-black
pixels. No runtime shader translation; no game data in the repo; `widen`
unused; erase limitation parked; probes off by default; hooks env-gated/off;
class-erase off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 415: the scene transform chain is valid; even a large scene draw adds no pixels

Two more probes were added, both off by default:
`RIPTIDE_CBV_SUBMIT=1` dumps the refreshed constant-buffer uploads at submit
(the value the GPU actually reads), and `RIPTIDE_INPUT_FORMATS=1` logs the
input-element formats at PSO creation. `RIPTIDE_READBACK_PRODUCER` now accepts
`<vs dxil length>:<minimum draw count>`.

Runs 411-415 again used the shader source at `3499fd8` (the source the pack was
built from); HEAD was restored afterwards.

### The submit-time value is the same as the draw-time value

```text
CBV-SUBMIT n=0 title=0x39d7dc00 size=1536 gpu=0x4813dc000
  dwords=["33fe0000","33fe0000","33fe0000","00000000",
          "3f800000","3f800000","3f800000","3f800000",
          "38000c1b","ab1ffffe","00000000","b3eae81e", ...]
```

The scene CBV (`size=1536`) is refreshed to the same bytes every submit; the
draw-time read was not stale.

### Correction: the transform index is valid

The VS IR is:

```text
%15 = createHandleFromBinding(ResBind {0,0,0,2})     ; CB0 (root constants)
%17 = cbufferLoadLegacy(%16, 2)                      ; b0 dwords 8..11
%18 = extractvalue %17, 0                            ; b0[8]
%19 = lshr %18, 5                                    ; heap index
%20 = createHandleFromHeap(%19)                      ; the per-vertex data CBV
%13 = fptosi(COLOR1.z * 2047.01 + 2.1)               ; register index in that CBV
%24 = cbufferLoadLegacy(%21, %13)                    ; matrix/vertex data
```

`b0[8]` is `0x15bdbe0` (the table offset the title binds), so the heap index is
`0x15bdbe0 >> 5 = 712,415`, **not** the 29,360,224 reported in Run 410. That
index is below both the title's requested CBV_SRV_UAV heap (`1245184`
descriptors) and the host cap (`1000000`; `DESC-HEAP-CAP`). The descriptor at
712,415 is the CBV (`gpu=0x48592a000`, `size=0x600`), and its bytes are title
data. The earlier "out-of-range index" was the CBV's own matrix dword, which
the shader does **not** shift.

### The input layout is valid

`INPUT-FORMAT` resolves the scene layout as:

```text
COLOR0  fmt=28  off=0   (DXGI_FORMAT_R8G8B8A8_UNORM, 4 B)
COLOR1  fmt=28  off=4   (DXGI_FORMAT_R8G8B8A8_UNORM, 4 B)
POSITION fmt=16 off=8   (DXGI_FORMAT_R32G32_FLOAT, 8 B, stride 16)
```

The raw vertices fit this: `COLOR0=0xff2c2020`, `COLOR1=0xff00c500`, POSITION
dwords `c6ffda00`/`c6ffc000` = `-32749.0`/`-32736.0`. The CBV contains the
matching scale `0x38000c1b` ? 3.05e-5 (? 1/32768), so the large fixed-point
positions are meant to be scaled into clip space. The index buffer is R16_UINT
and the draw is alpha-blended with a non-zero alpha.

### Even a large scene draw writes nothing

`RIPTIDE_READBACK_PRODUCER=5441:3000` arms on the first `vs=5441` draw with at
least 3000 indices, i.e. the 3231-index scene draw:

```text
D3D12-POST-DRAW-ARM resource=... width=3840 height=2160 format=28
D3D12-POST-DRAW resource=... nonzero=4147200
  first_rgba=Some([0,0,0,255]) hash=0xa374632a16076d25
D3D12-PRESENT image ... nonzero=0 hash=0x7f2c361deb0f2325
```

The offscreen is exactly the half-covered black image the `2619/2873` mask
leaves; the large scene draw adds no pixel, and the present stays zero.

**Where this leaves the gate.** The scene draw is issued with a valid PSO
(blend `src=5 dst=6`, mask 15, full offscreen, `dsv=20`), valid packed IA data,
a valid R16 index buffer, and a valid transform descriptor chain. The first
remaining candidates are the VS's output clip positions (the matrix/register
indexed by `int(COLOR1.z*2047+2.1)`; with `COLOR1.z=0` it reads register 2) or
the PS's TEXCOORD/colour inputs. The next single variable is to dump the VS
output `SV_Position` for the first vertices of the large draw (or the PS
inputs at that draw) and name the first zero/out-of-range value.

No colour. Offline only; no runtime translation; no game data in the repo;
`widen` unused; erase limitation parked; probes off by default; hooks
env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 417: the large scene draw's transform collapses it to a subpixel point; alpha is not the gate

The VS 5441 math, extracted from the DXIL:

```text
%13 = fptosi(COLOR1.z * 2047.009 + 2.1)      ; transform-block register
%14 = fptosi(COLOR1.z * 2047.009 + 2.4)      ; next block register
%24 = cbufferLoadLegacy(CBV, %13)            ; block at %13
%39, %54 = block at %13 + {4,12} bytes       ; components c1, c3
%69, %84, %99 = block at %14 + {0,4,12}      ; components c0, c1, c3

SV_Position.x = POSITION.x * reg[%13].c0
              + POSITION.y * reg[%13].c1
              + reg[%13].c3
SV_Position.y = POSITION.x * reg[%14].c0
              + POSITION.y * reg[%14].c1
              + reg[%14].c3
```

`COLOR1.z` is the B byte of the UNORM8 COLOR1. For the steady-state scene
vertices `COLOR1 = 0xff00c500`, so `z = 0` and `%13 = %14 = 2`.

### The large (3231-index) draw

`RIPTIDE_SCENE_RESOLVE=5441:3000` now selects the large draw. Its table cell is
a CBV (`gpu=0x4813f9000`, `size=0x600`) whose first registers are

```text
reg0 = 343e8000 343e8000 343e8000 3f800000
reg1 = 00000000 00000000 00000000 00000000
reg2 = 348140c8 a806f8d5 00000000 3f3f7dbb
```

So `%13 = %14 = 2` gives `c0 = 0x348140c8 ? 2.95e-7`,
`c1 = 0xa806f8d5 ? -1.1e-16`, `c3 = 0x3f3f7dbb ? 0.746`. With the vertex
`POSITION = (-32749, -32736)`:

```text
x' = -32749 * 2.95e-7 + -32736 * -1.1e-16 + 0.746 ? 0.794
y' = -32749 * 2.95e-7 + -32736 * -1.1e-16 + 0.746 ? 0.794
```

Every vertex of the draw collapses to roughly `(0.79, 0.79)` - a subpixel
point. The transform block selected by `COLOR1.z = 0` has a scale ~1e4 too
small, so the large scene draw cannot cover any pixel. (For comparison, the
small 60-index draw's block had `c0 = 0x38000c1b ? 3.05e-5`, which does span
clip space; the per-draw blocks differ.)

### One-variable test 1: blend off

`RIPTIDE_SCENE_OPAQUE=5441` forces `blend_enable = 0` for the scene VS. The
readback after the large draw is still

```text
nonzero=4147200 first_rgba=[0,0,0,255] hash=0xa374632a16076d25
```

unchanged, so the PS alpha (and the blend) is **not** the gate.

### One-variable test 2: transform scale

`RIPTIDE_SCENE_SCALE=1` overwrites the size-1536 CBV at submit with
`c0 = 0x38000000` (1/32768), `c1 = 0`, `c3 = 0`. The readback after the large
draw is still unchanged. The draw-time probe still shows the pre-submit block
(`0x348140c8`), so the override may not reach the draw before execution; the
next step is to verify the override at execution (or compute the VS output on
the CPU for the index-referenced vertices).

Both runs hit the known flaky early crash after reaching the large draw
(416: `0xC0000005` at 157 presents; 417: `0xC0000374` at 128 presents).

**Where this leaves the gate.** The large scene draw is not transparent by
design and its blend is not hiding it. The first concrete wrong value is the
transform block selected by `COLOR1.z = 0`: its scale is ~2.95e-7, collapsing
the geometry to a subpixel point. The next variable is the per-vertex block
selection - verify `COLOR1.z`, the CBV block and the resulting `SV_Position` at
execution, then correct the vertex attribute/CBV selection and re-measure the
offscreen and present.

No colour. Offline only; no runtime translation; no game data in the repo;
`widen` unused; erase limitation parked; probes off by default; hooks
env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 418: the index-referenced scene vertices confirm the block-pair degeneracy

The probe now resolves the indices at the draw's `first` and the actual vertex
data (not the buffer's first vertices), then computes `SV_Position` from the
CBV block exactly as the DXIL does.

At the 3231-index large draw (`first=96`):

```text
SCENE-VERT n=0 idx=0 color0=ffffffff color1=ff000000 z=0 r13=2 r14=2
  pos=[-5157,-31992] blk13=[2.4075257e-7, -7.492451e-15, 0.74801224]
  blk14=[2.4075257e-7, -7.492451e-15, 0.74801224]
  clip=[0.7467707,0.7467707] inside=true
SCENE-VERT n=1 idx=2 ... pos=[4951,-31985] ... clip=[0.7492042,0.7492042]
SCENE-VERT n=2 idx=4 ... pos=[-6177,-31793] ... clip=[0.7465251,0.7465251]
...
```

At the 3948-index draw the first vertices are `color1=ff000000`, `z=0`,
`r13=r14=2`, block `c0=2.31e-7`, `c3=0.7756`, clip ? `(0.77,0.77)`.

### The degeneracy

With `COLOR1 = 0xff000000` the B byte is 0, so `COLOR1.z = 0`, and

```text
r13 = int(0 * 2047.009 + 2.1) = 2
r14 = int(0 * 2047.009 + 2.4) = 2
```

The VS uses the same register for both axes:

```text
x' = px*reg[2].c0 + py*reg[2].c1 + reg[2].c3
y' = px*reg[2].c0 + py*reg[2].c1 + reg[2].c3
```

so `x' == y'` identically - the geometry is a line, not a 2D transform. For a
proper 2D transform the two indices must differ (e.g. `z ? 0.0003` gives
`r13=2, r14=3`). The block's scale `c0 ? 2.4e-7` additionally collapses that
line to a subpixel cluster near `(0.747, 0.747)`.

The small 60-index draw's block had `c0 ? 3.05e-5` (which would span clip
space), but its vertices also have `z=0` and the same `x'=y'` degeneracy.

### One-variable tests already run

- `RIPTIDE_SCENE_OPAQUE=5441` (blend off): readback unchanged
  (`nonzero=4147200`, `hash=0xa374632a16076d25`).
- `RIPTIDE_SCENE_SCALE=1` (CBV block `c0=1/32768`, `c1=c3=0` at submit):
  readback unchanged; the probe reads the pre-submit block.

### First offender

The per-vertex block index is not reaching the shader: the bound vertex data
has `COLOR1 = 0xff000000`, so `COLOR1.z = 0` and the VS selects the same
constant-buffer register for both axes (`(2,2)`), producing `x' == y'`; the
register's scale is also ~2.4e-7, collapsing it to a subpixel point. This is a
vertex-declaration / attribute-mapping problem (the console shader's block
index attribute versus the title's actual vertex layout), not the wave64 pair
port, not the PS alpha, and not the heap-index chain.

**Next single variable:** determine which vertex attribute/byte carries the
per-vertex block index in the title's vertex declaration (the console VS
container's input declaration versus the translated COLOR1 offset/format), then
correct that mapping and re-measure the large draw's clip coverage and the
offscreen/present. Run 418 ran 220 s / 1181 presents without the early crash.

No colour. Offline only; no runtime translation; no game data in the repo;
`widen` unused; erase limitation parked; probes off by default; hooks
env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 419: the scene transform blocks are stable, not a fade

`RIPTIDE_CBV_SUBMIT=1` logs every size-1536 constant upload after the submit
refresh. The per-draw CBVs repeat their exact bytes every frame:

```text
n=5  title=0x1535d5e0 reg2=348140c8 a806f8d5 00000000 3f3f7dbb
n=14 title=0x1535d5e0 reg2=348140c8 a806f8d5 00000000 3f3f7dbb
n=6  title=0x1535cfc0 reg2=34783424 28290e9b 00000000 3f468c1d
n=15 title=0x1535cfc0 reg2=34783424 28290e9b 00000000 3f468c1d
```

The large draw's block (`c0?2.4e-7`, `c1?-7.5e-15`, `c3?0.748`) is constant;
it is not an intro/loading fade that grows. The title intentionally binds
these per-draw blocks, and the VS selects the same register for both axes
(`r13=r14=2` because `COLOR1.z=0`), so `x' == y'` and the scale collapses the
geometry to a subpixel point.

**Limitation recorded.** The scene pass is issued with valid IA/indices/PSO and
stable per-draw transform blocks, but those blocks are ~2e-7 scale (and the
block pair is degenerate), so the draw never covers a pixel. This has not
changed across several turns; the loader is not re-timing or dropping the
upload. Switching to the next independent path.

**Next independent path.** Why the title never draws its mesh-shader content
(2,930 `stage=Ms` PSOs are created but `DrawMeshTasks`/`DispatchMesh` is 0 in
every stable run), and whether the `vs=5441/ps=3032` indexed draws are a
loading/UI overlay rather than the scene. The 18 skipped wave64 compute
producers remain a possible gate for Game Init, but the pair port stays out of
the colour path per the standing instruction.

No colour. Offline only; no runtime translation; no game data in the repo;
`widen` unused; erase limitation parked; probes off by default; hooks
env-gated/off; class-erase off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 420: the mesh draws are gated by console-pipeline creation, not by a missing dispatch HLE

Counts from the stable 200 s log and the 40 s `RIPTIDE_PSO67_DUMP` run:

```text
stage=Ms PSOs created                 2930
DrawMeshTasks / DispatchMesh          0
ExecuteIndirect / DISPATCH_MESH       0
D3D12-LIST unknown (unmapped slot)    0
D3D12-PSO slot67 calls                8       (native console pipelines, +0x24800db)
Device.ConsolePipeline E_NOTIMPL      2       (one logged per method)
slot57 "no match"                     5       (vs/ps fragments vs the translated cache)
Device.CreateGraphicsPipelineStateX   2       (E_NOTIMPL, +0x247757e)
D3D12-PSO graphics failed             0
```

So the title **does not call a mesh dispatch at all**; there is no missing
dispatch slot to exercise. The mesh path is gated earlier, at pipeline
creation:

- The 8 `slot67` calls carry raw console GFX10 program words (pair sizes
  `[28, 20, 704, 408]`, `[28, 20, 384, 280]`, ...; pair2 magic `d5800c92`,
  `d58033ca`, ...). The loader refuses them as "console machine code (native
  translator required)".
- The `slot57` `CreateGraphicsPipelineStateX` calls carry 384-768-byte
  written-stream fragments (`vs_code`/`ps_code`) that do not match the cached
  translated PSO, so they return `E_NOTIMPL`.

The dumped `pair2` blobs are not DXBC containers: the offline
`riptide-shader translate` tool (built in the same session) reports

```text
TRANSLATE-ERROR not a DXBC container
```

pair2 head `92 0c 80 d5 ...`; pair0 is 28 bytes of pipeline state
(`00 cf 05 40 ...`), pair1 20 bytes, pair3 344 bytes of metadata. A runtime
translation is forbidden by the standing constraint, so the loader correctly
refuses.

**Verdict.** The 2,930 `stage=Ms` PSOs are created but never drawn because the
title's console native/written-stream pipelines (slot67 `Device.ConsolePipeline`
and slot57 `CreateGraphicsPipelineStateX`) are refused; the title does not reach
the mesh dispatch. This is the condition that gates the mesh draws.

**Next independent path.** Extend the *offline* translation/pack to the slot67
raw GFX10 program + metadata (a native-program front end and a pack key the
loader's slot67 path can look up), then re-run and count the mesh dispatch.
No runtime translation, no game data in the repository.

No colour. Offline only; no runtime translation; `widen` unused; erase
limitation parked; probes off by default; hooks env-gated/off; class-erase off;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 421: the slot-67 FSPX assembler and offline translation (first step)

The four slot-67 packets are now assembled offline into the `FSPX` form the
front end reads, and real records translate.

- `native::fspx_from_packets(packet, hash, code, metadata)` writes the FSPX
  header (`FSPX`, version 1, count 4, size) and the four 16-byte entries:
  kind 0 pipeline registers, kind 1 hash, kind 6 GFX10 code, kind 7 metadata,
  with the slices after the entry table. A synthetic fixture parses it back
  (`stage=Cs`, wave64, threads `[8,8,1]`, the exact code bytes).
- `riptide-shader-fspx <pair0> <pair1> <pair2> <pair3> <out.accc>` assembles the
  four dumped packets, wraps the FSPX in an `ACCC` part, writes the container,
  prints the parsed program, and runs the offline translator to write
  `<out>.dxil`.

On the dumped records (`RIPTIDE_PSO67_DUMP`, run 420, temp only):

```text
record 01: stage=Cs wave64=true vgprs=16 threads=[8,8,1] code=512
           FSPX ok stage=Cs dxil=3328 user_data_dwords=8 samplers=1
record 02: stage=Cs wave64=true vgprs=24 threads=[8,8,1] code=704
           FSPX ok stage=Cs dxil=3984 user_data_dwords=8 samplers=1
```

The release one-entry pack proves the key path for the rebuilt container:

```text
NATIVE-PACK key stage=Cs
  key=87e4f4c3f6eef4b22b00ed1145bc2ab342c76d48520b4c4e3e65a0d5f5e99bf4
  debug_assertions=false
NATIVE-PACK ok stage=Cs entries=1
  key=87e4f4c3f6eef4b22b00ed1145bc2ab342c76d48520b4c4e3e65a0d5f5e99bf4
  dxil=3396 pack=3631
```

So the offline translation and pack key for a slot-67 record exist; the record
is a wave64 `Cs` program that translates (unlike the 18 Cs, which the merge
still refuses).

**Next exact step (not done).** Wire `create_console_pipeline` to assemble the
same FSPX/ACCC from the runtime pairs, compute `native_pack_key(Cs, container,
node_mask=1, flags=0)`, look the entry up (merge the 8 records into the runtime
pack), and create the host compute PSO from the decoded `HostShader` through
the existing compute-PSO path - no runtime translation. Then re-run and count
the slot-67 creations that succeed and the mesh dispatch.

**Caveat from run 359.** `RIPTIDE_FOLLOW_SLOT67=1` showed every slot-67 call is
followed on the same thread by slot-62 `CreateComputePipelineStateX`, and the
fallback creates the PSO for 2,671/2,689 (only the 18 Cs fail). Slot 67 is a
preload/diagnostic, and Dispatch stayed 0 in that run; so the slot-67 handler
may not change the frame. It is the requested offline path, not a proven colour
gate.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation, pairs and class-erase stay parked; probes off by
default; hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 426: the slot-67 runtime lookup works, but slot 67 is a preload

**The handler.** `create_console_pipeline` now rebuilds the same `FSPX`/`ACCC`
container the offline tool writes from the four runtime packets (the FSPX
header, four 16-byte entries and the slices; one `ACCC` part with a zero
digest), calls `native_pack::translated(&container, 1, 0)`, creates the root
signature and the host compute PSO through the existing
`HostPipelineDevice::create_compute_pipeline`, and registers it. No runtime
translation. A miss falls through to the old named refusal.

**Fingerprint note.** The new `src/bin/fspx.rs` is part of the translator's
source hash (`build.rs` hashes every `.rs` under `src`). With it present, a
binary built on the 3499fd8 shader source still mismatched the pack
(`translated=absent`, `native_refused=2682`). Moving the tool aside for the
pack-matching build and rebuilding the shader restored `translated=2666` and the
pack keys. So any shader-crate source addition invalidates the whole pack; the
runtime pack must be rebuilt at the binary's source hash (or the tool kept out
of `src`).

**Result with the merged pack** (`wave32-143-slot67-v2.hsh`, 5 of the first 8
records merged):

```text
NATIVE-PSO registered slot67=1 ... dxil=2640
NATIVE-PSO registered slot67=5 ... dxil=2636
NATIVE-PSO registered slot67=6 ... dxil=3396
NATIVE-PSO registered slot67=8 ... dxil=4056
NATIVE-PSO registered slot67=7 ... dxil=4608
slot67 is not in the pack                 2684
dispatches                                 978
draws                                    10835
presents                                  1045
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
```

The five dumped records are created from the pack (no runtime translation), but
the title calls slot-67 ~2,689 times with per-instance/per-material program
sets; only the first eight are dumped, so 2,684 miss and fall back to slot-62
`CreateComputePipelineStateX` (which succeeds except the 18 Cs). The frame is
unchanged. This matches run 359: slot 67 is a preload/diagnostic, not the colour
gate.

**Pivot.** The runtime slot-67 handler is kept (it is exact and the offline key
works), but the next independent path is the slot-57 graphics-X path and the
2,930 `stage=Ms` PSOs: which creation call gates the mesh draw, and whether the
slot-57 written-stream fragments need the same offline assembly/pack key.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 427: the slot-57 pairs are raw graphics code, not in the dumped containers; the Ms PSOs are not gated by slot 57

`RIPTIDE_PSO57_DUMP` wrote 48 `CreateGraphicsPipelineStateX` records. Each is
the root word plus six `{address, length}` pairs. Record 01:

```text
pair0  388  pipeline state     08 d8 05 40 04 00 00 00 60 00 10 00 ...
pair1  188  hash / metadata    07 bc e7 76 00 10 00 00 ...
pair2  512  VS code            2e 8d 80 d5 ... (GFX10)
pair3  208  VS metadata        02 00 00 00 c4 00 00 00 76 00 00 00 ...
pair4  512  PS code            df a4 80 d5 ... (GFX10)
pair5  176  PS metadata        02 00 00 00 a4 00 00 00 76 00 00 00 ...
```

The lengths vary per record (VS 160-1600 B, PS 320-576 B); every code pair is
console GFX10 machine code (first word `...80d5`), not DXBC. The log prints
`slot57 no match vs=false ps=false` for the first calls; the rest fail silently.

**Why the cache match cannot work.** `CachedGraphics` stores the *console
containers* (`vs_container`/`ps_container`) and
`create_graphics_pipeline_state_x_inner` searches them with `windows()` for the
raw `pair(2)`/`pair(4)` fragments. The container holds the machine code
zlib-packed inside `XBCH`, so a raw fragment is never a byte substring. A direct
check decompressed the `XDAT`/`XBCH`/`FSSM` native code of the three dumps
(`stream-vs-dump-291`, `riptide-gfx-dump-143s`, `riptide-gfx-dump-138`: 24,891
containers, 11,989 parsed) and searched record 01's 512-byte VS/PS fragments:
**0 hits**. So the slot-57 fragments are not subranges of the stored containers,
compressed or decompressed; they are code the title compiles/patches for these
written-stream pipelines.

**Slot 57 is not the Ms gate.** The 2,930 `stage=Ms` PSOs are created through
the pack/graphics path (`D3D12-PSO graphics object=... stage=Ms`), and
`D3D12-PSO graphics failed` is 0. The slot-57 calls are separate graphics
VS/PS PSOs; their `E_NOTIMPL` does not stop the Ms PSOs. `DrawMeshTasks`/
`DispatchMesh` remains 0, and the present stays all-zero
(`hash=0x7f2c361deb0f2325`). The mesh draw is gated by the title's content/
streaming state, not by slot-57 PSO creation.

**Next exact step.** The six-packet graphics-native format needs an `FSSM`
multi-stage assembler (pair0 state, pair1 hash, pair2/pair3 VS code/meta,
pair4/pair5 PS code/meta) analogous to `fspx_from_packets`, plus a runtime
capture of the code (the fragments are not in the existing dumps), then the
offline pack and a slot-57 lookup. That is a multi-step feature; this turn
records the packet map, the failed cache-match reason and the decompressed
search. In parallel, the actual colour gate is the title's content state that
would issue the Ms draw; no PSO creation failure blocks it.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 429: the scene transform is stable late in the run; no new gate in input/streaming

The scene probe now accepts `<vs>[:<minimum count>[:<matching draws to skip>]]`
so a later frame can be sampled. `RIPTIDE_SCENE_RESOLVE=5441:3000:1500` (about
frame 375 of 1,036) gives the same vertices and block as the early sample:

```text
SCENE-VERT n=0 idx=0 color0=ffffffff color1=ff004400 z=0 r13=2 r14=2
  pos=[-5157,-31992] blk13=[2.4075257e-7, -7.492451e-15, 0.74801224]
  clip=[0.7467707,0.7467707]
SCENE-VERT n=2 idx=4 color1=ff00f000 ... clip=[0.7465251,0.7465251]
```

`COLOR1` varies only in the G byte (`0x44`, `0x29`, `0xf0`, `0x9f`, ...);
`COLOR1.z` (the register selector) is always 0, `r13=r14=2`, the block is the
same ~2.4e-7 scale, and `x' == y'` at ~0.747. The per-draw CBV bytes at the
late sample are the same regimes as the early one. So the transform is **stable
across the run**, not a fade/animation.

**Other gates checked, no new one.**

- GameInput: only `RegisterDeviceCallback` is called (once) and never polled;
  no `GetCurrentReading`/`GetNextReading` calls. Input is not a per-frame gate.
- DStorage: the eleven RPFs open (`appdata0`, `common`, `movies`, `shaders`,
  `anim`, `data`, `levels`, `navmeshes`, `packs`, `textures`, `audio`,
  `script`), the request/status/complete path runs, and the UI ttdb files open;
  the load is not I/O-stalled.
- The boot error surface is six distinct `MISSING-QAPI` providers (once each)
  plus the GameInput callback; none repeats.

**Limitation.** The scene/UI draws are issued with a valid PSO, packed IA data,
valid R16 indices and a valid transform chain, but the per-draw blocks are
~2e-7 scale and the block pair is degenerate (`r13=r14`), so they collapse to a
subpixel point. This is stable for the whole run; the title is in the same
loading/UI state. The remaining independent paths are large: the graphics-native
`FSSM` assembler for the slot-57 six packets (code not in the existing dumps),
or the title's content-state logic that would issue the Ms draw. No PSO creation
failure blocks the Ms path.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 430: none of the 2,930 `stage=Ms` PSOs is ever bound

Parsing the stable log: `D3D12-PSO graphics object=... stage=Ms` names 2,930
objects; the `NATIVE-BIND pipeline pso=...` set for the run has 6 distinct
PSOs, and **none of the Ms objects is in it**. `DrawMeshTasks`/`DispatchMesh`
is 0. The title creates the mesh bank and never binds or draws it.

So the scene is not gated by an Ms PSO failure: no Ms creation fails, and no Ms
PSO is used. The only graphics-bank creation failures are the 48 slot-57
`CreateGraphicsPipelineStateX` records (raw VS/PS machine code, Run 427) and the
slot-67 preloads (Run 426). The title stays in the loading/UI state: the
vs=5441 content draws are issued with a stable, collapsed transform (Run 429),
the Ms bank is never bound, and the present is all-zero.

**Limitation recorded.** The remaining gate is the title's content/loading
state, not a shader or PSO creation. The two independent paths left are both
large:

1. The graphics-native `FSSM` assembler for one slot-57 record (pair0 pipeline
   state, pair1 hash, pair2/pair3 VS code/meta, pair4/pair5 PS code/meta; the
   code is not in the existing dumps, so it must be captured at runtime), then
   the offline pack and a slot-57 lookup. This is the VS/PS graphics bank the
   title fails to create.
2. The title's content-state logic that would bind the Ms bank and issue
   `DrawMeshTasks`; no shader/PSO failure blocks it, and input/streaming/QAPI
   checks found no smaller gate.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 431: the slot-57 graphics metadata is a version-2 form, not the FSSM record layout

The six slot-57 packets are not an `FSSM` container: pair2/pair4 are the VS/PS
GFX10 code, but pair3/pair5 use a metadata header that differs from the FSPX
(slot-67) header. Record 01:

```text
pair3 (VS meta, 208 B):
  +0x00  u32 2            (version, where FSPX uses 0x403)
  +0x04  u32 0xc4         (size - 0x14 shape)
  +0x08  u32 0x76
  +0x0c  u8 0x40, u8 0x04, u8 0x03, u8 0x00
  +0x10  u32 0x41 ...     (records; three of them per the 0x03 count)
pair5 (PS meta, 176 B):
  +0x00  u32 2, u32 0xa4, u32 0x76
  +0x0c  u8 0x40, u8 0x84, u8 0x02, u8 0x00
  +0x10  u32 0x41 ...     (two records per the 0x02 count)
```

So the graphics metadata is a **version 2** form: the `0x40` marker plus two
bytes (first user-data dword / `0x41` record count), then `0x41` records from
`+0x10`, not the FSPX `0x403` header with 32-byte records from `+0x18`. The
FSSM record layout (u64 code offset, u64 code size at `+0x00`) is not present
either, so a graphics-native assembler has to map this v2 metadata to the FSSM
stage data (VS inputs/outputs, PS inputs) before the front end can translate it.

**Scoped step / next exact step.** Write the v2 metadata decoder for
pair3/pair5 (the `0x41` record fields and the VS/PS signature tables), then an
`fssm_from_graphics_packets(pair0..pair5)` that builds the FSSM payload and
wraps it in `ACCC`; a synthetic fixture proves the round trip, then one captured
slot-57 record is translated offline and the offline pack key is added. This is
the same shape as the slot-67 work (assembler, fixture, pack key) but with the
multi-stage FSSM layout, so it is a multi-step feature.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 432: window visibility/focus is not the gate

The title process has one top-level window, the loader's swapchain window:

```text
focus pid=19164 hwnd=10028672 class=Static title=Riptide present visible=False
```

While the title ran, a second process called `ShowWindow(SW_SHOW)`,
`SetWindowPos` and `SetForegroundWindow` on it. The run is unchanged:

```text
presents=1047 draws=10825 dispatches=976
stage=Ms PSOs=2930  bound=6  Ms bound=0
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
```

So window visibility/focus is **not** the gate. The title is a console-style
application with only the loader's hidden swapchain window; it does not show,
bind or draw the mesh bank when that window is made visible/foreground.

**Cumulative state of the colour gate.** The scene/UI draws are issued with
valid PSO/IA/indices/transform but the per-draw block is ~2e-7 and the block
pair is degenerate (Runs 418/429); the Ms bank is created but never bound (Run
430); the slot-57 graphics bank is the only creation failure but its code is
raw GFX10 in a version-2 metadata form not present in the dumps (Runs 427/431).
Input, streaming, QAPI and window focus found no smaller gate.

**Remaining paths (both large).** The graphics-native `FSSM` assembler for one
slot-57 record (v2 metadata decoder, stage data, synthetic fixture, offline pack
and lookup), or the title content-state logic that would bind the Ms bank and
issue `DrawMeshTasks`.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 434: a longer run (900 s) does not advance the title to colour

The 900 s wall was stopped at 708 s after it overran (the child was killed; the
draw/present record is complete for the period):

```text
presents=5167  draws=56152  dispatches=5098  SetPipelineState=25685
translated=2671  native_refused=18  pso=60735
stage=Ms PSOs=2930  bound=6  Ms bound=0
DrawMeshTasks/DispatchMesh=0
D3D12-PRESENT image (every frame) nonzero=0 hash=0x7f2c361deb0f2325
```

Against the 500 s baseline (3,257 presents / 35,150 draws / 3,189 dispatches /
same all-zero present), the longer run is ~59% ahead in presents and ~60% ahead
in draws, with exactly the same shape: the overlay/content draws repeat, the Ms
bank is created and never bound, `DrawMeshTasks` is 0, and every present is the
all-zero image.

**Conclusion.** More wall time does not advance the title to the scene/Ms bind
or colour. The gate is the title's content/loading state, not the run length.
The remaining independent paths are the two large ones: the graphics-native
`FSSM` assembler for the slot-57 six packets (v2 metadata decoder, stage data,
synthetic fixture, offline pack/lookup; the code is not in the existing dumps),
or the title content-state logic that would bind the Ms bank and issue
`DrawMeshTasks`.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 435: the slot-57 v2 metadata is a 16-byte header plus 32-byte FSPX-style records

Dumping the nonzero dwords of the captured pair3/pair5 resolves the layout:

```text
pair3 (VS, 208 B):
  +0x00 u32 2, +0x04 u32 0xc4 (= len-0x0c), +0x08 u32 0x76
  +0x0c u8 0x40, u8 0x04, u8 0x03, u8 0x00     (marker, first user, count)
  +0x10 records, 32 B each: 0x41, 0x41, 0x41, 0x42, 0x42, 0x43
  0x10 + 6*32 = 208
pair5 (PS, 176 B):
  +0x0c u8 0x40, u8 0x84, u8 0x02, u8 0x00
  +0x10 records, 32 B each: 0x41, 0x41, 0x42, 0x42, 0x43
  0x10 + 5*32 = 176
```

So the v2 metadata is the **same 32-byte `0x41` (resource), `0x42` (view
declaration), `0x43` (16-byte hash)** record set the FSPX metadata uses, with a
16-byte header (version 2, `size = len - 0x0c`, `0x76`, then
`0x40 | first_user | count | 0`) instead of the FSPX 24-byte header. Pair3 is
the VS record set and pair5 the PS record set; the code is pair2/pair4.

The first `0x41` record decodes in the FSPX field order (resource_type 1,
root_type 4, table offset 0, register 14, descriptor dwords 4, root slot 2), so
the resource/view records are directly reusable. What is still missing for the
graphics-native assembler is the **stage signature data** (VS inputs/outputs,
PS inputs) and the FSSM payload/record; pair0 (380-396 B, `08 d8 05 40 .`) is
the candidate pipeline-state/signature packet to decode next.

**Next exact step.** Decode pair0 into the FSSM stage record + signature tables
(the VS inputs/outputs and PS inputs), splice pair3/pair5 as the resource/view
records, assemble `fssm_from_graphics_packets(pair0..pair5)` ? FSSM payload ?
`ACCC`, add a synthetic fixture, then translate one captured slot-57 record
offline and add the pack key. No runtime translation and no game data in the
repo.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 436: slot-57 pair1 is the stage-signature blob; pair0 is the pipeline/stage state

Dumping pair0/pair1 resolves the two remaining packets:

```text
pair1 (188 B) contains the signature blob:
  +0x50: 0x00000009
  +0x54: "POSI"  +0x58: "TION"   -> POSITION
  +0x78: "COL"   +0x7c: "OR"     -> COLOR
  +0x98: "TEXC"  +0x9c: "OORD"   -> TEXCOORD
  with size/index fields around each record (0x1c, 0xc, 0x9, 0x54, 0x70...).
pair0 (388 B) is pipeline/stage state, not the FSSM payload:
  +0x00 0x4005d808, +0x04 4, +0x08 0x00100060, +0x0c 0x00020042,
  +0x28 0x004c011c, +0x30 0x07ff0000, +0x38 0x082c0345, +0x3c 0x14,
  +0x4c 0x022cc343, +0x50 0x14, +0x74 0x000201bc, +0xa0 0x00201a42,
  +0xd0..0xec the repeated 0xe5040504, +0x100..0x11c the repeated 0x01540154.
```

So the six packets map as: **pair0** pipeline/stage register state, **pair1**
the stage-signature blob (the semantic names and per-element masks/registers),
**pair2/pair3** VS code + v2 resource/view/hash metadata, **pair4/pair5** PS code
+ v2 metadata. The signature strings make the FSSM VS inputs/outputs and PS
inputs recoverable: pair1 must be decoded into the FSSM stage tables
(usage/row/mask/VGPR for VS inputs, usage/row/parameter/slot for VS outputs,
and the PS input rows), and pair0 into the FSSM record's code offset/size, flags,
root layout, used table, VGPRs and stage specifics.

**Next exact step.** Decode pair1's signature records (semantic string, index,
mask, register, format) and pair0's stage fields, then write
`fssm_from_graphics_packets(pair0..pair5)` building the FSSM payload (record +
signature tables) and the `ACCC` wrapper, with a synthetic fixture. Translate
one captured slot-57 record offline and add the pack key. This is the same
assembler/fixture/pack shape as the slot-67 work but with the two-stage FSSM
layout.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 437: the version-2 graphics metadata decoder (code + fixture)

Implemented `native::graphics_metadata_v2`: the 16-byte header (version 2,
`len - 0x0c`, `0x76`, `0x40 | first_user | count | 0`) and the 32-byte records
from `+0x10` - `0x41` resources (kind/root/table/register/dwords/user/slot),
`0x42` view declarations (class/kind/register) and the `0x43` 16-byte hash.
It validates the header, the record count and the size, and returns the typed
records; a synthetic six-record fixture (3 resources, 2 views, hash) parses back
and a misframed size is rejected.

The captured pair3/pair5 match the decoder's framing exactly: pair3 (208 B) is
`0x10 + 6*32` with tags `41,41,41,42,42,43`; pair5 (176 B) is `0x10 + 5*32`
with `41,41,42,42,43`. The first real resource decodes as resource_type 1,
root_type 4, table 0, register 14, descriptor dwords 4, root slot 2, and the
first view as class 0, kind 0x0c, register 13.

`riptide-shader` 186 tests pass (3 ignored), fmt 0, clippy 0.

**Next exact step.** Decode pair1 (the stage-signature blob: `POSITION`,
`COLOR`, `TEXCOORD` with masks/registers) and pair0 (pipeline/stage state) into
the FSSM stage tables and record, then `fssm_from_graphics_packets(pair0..pair5)`
builds the FSSM payload + `ACCC`, with a synthetic fixture; translate one
captured slot-57 record offline and add the pack key. The translator source
hash changed again, so a runtime pack must be rebuilt at this source before any
in-game run.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 439: the scene draw's viewport and scissor are full; the collapse is not clipping

The scene probe now prints the viewport, scissor and topology. At the first
3231-index, 3948, 4596 and 3765-index `vs=5441` draws:

```text
SCENE-RESOLVE indexed=true count=3231 first=96 vs=5441 ps=3032 stage=Ps
  rtv=28 dsv=20 blend=true src=5 dst=6 mask=15 depth=false cull=1
SCENE-RESOLVE viewport=[0.0, 0.0, 3840.0, 2160.0, 0.0, 1.0]
  scissor=[0, 0, 3840, 2160] topology=4
```

The viewport and scissor are the full 3840×2160 target and the topology is a
triangle list, so the draw is **not** clipped by the viewport. The subpixel
collapse comes from the transform block/positions (Runs 418/429/434), not from
the fixed-function viewport.

**State.** The scene/UI draws are issued with a full viewport; their stable
per-draw block is ~2e-7 scale with the degenerate block pair (`r13=r14`), so
they collapse to a subpixel point. The Ms bank is never bound (Run 430), and a
900 s run does not change it (Run 434). The remaining path is the slot-57
graphics-native assembler (v2 metadata decoder now implemented, Run 437;
signature/stage decode pair0/pair1 next) or the title content-state logic.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 440: the slot-57 code is not any dumped container's native code

A prefix search of record 01's VS/PS code (`pair2` 512 B, `pair4` 512 B) over
the three console-container dumps (`stream-vs-dump-291`,
`riptide-gfx-dump-143s`, `riptide-gfx-dump-138`: 24,891 containers, 11,989
parsed native programs) found **0 matches at 4, 8, 12 or 16 bytes**. So the
slot-57 code is not the native code of any dumped container, not even a
relocated variant with the same first instruction. It is a different or
runtime-compiled shader.

Consequences:

- The offline slot-57 path cannot reuse a pack container/translation by code
  match. It must translate the raw GFX10 code with the pair0/pair1 stage state
  and signatures (the FSSM assembler), which is a multi-step reverse-engineering
  feature: pair1's 36-byte `POSITION`/`COLOR`/`TEXCOORD` records must be decoded
  into the FSSM VS inputs/outputs and PS inputs, and pair0 into the FSSM record's
  code offset/size, flags, root layout, used table, VGPRs and stage specifics.
- The Ms bank is still created and never bound (Run 430), and a 900 s run does
  not change the frame (Run 434). The title's content state, not a shader-pack
  miss, remains the gate for the scene.

**Limitation.** No one-variable loader fix remains in the current evidence. The
two large paths are the slot-57 graphics-native assembler (v2 metadata decoder
done, Run 437; pair0/pair1 stage/signature decode + FSSM payload + fixture +
offline pack next) and the title content-state logic that would bind the Ms bank
and issue `DrawMeshTasks`.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 441: the async/task-queue subsystem is implemented; no gate there

`hle::xasync` implements `XTaskQueueCreate`, `GetPort`,
`CreateComposite`, `DuplicateHandle`, `CloseHandle`, `Dispatch`,
`SubmitDelayedCallback`, `Terminate`, `Register/UnregisterMonitor`,
`Get/SetCurrentProcessTaskQueue` and the `XAsyncBegin/Schedule/Complete`
blocks with a real work/completion dispatch. The stable log contains **no**
`XTaskQueue`/`XAsync`/`SubmitCallback` lines (the title does not exercise them
in the run window), and the 3,262 `callback` lines are D3D12 allocator callbacks
(`D3D12-ALLOCATOR ... -> S_OK (recorded; host allocator allocates internally)`).
So the async subsystem is not a stall gate.

**Cumulative.** The loader/subsystem family is exhausted: copy barrier, Map
shadow, committed IA, deadlock, DStorage, GameInput, QAPI, window focus, async -
all either fixed or not the gate. The scene/UI draws are issued with a full
viewport and a valid PSO/IA/index/transform chain, but the stable per-draw block
is ~2e-7 with the degenerate pair (`r13=r14`), the Ms bank is created and never
bound, and a 900 s run does not change the frame. The two remaining paths are
both large:

1. the slot-57 graphics-native assembler (v2 metadata decoder done; pair0/pair1
   stage/signature decode + FSSM payload + fixture + offline pack), whose code
   is not any dumped container's native code (Run 440);
2. the title content-state logic that would bind the Ms bank and issue
   `DrawMeshTasks`, which needs dynamic tracing of the title's own state machine.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 442: the slot-57 signature blob is a length-prefixed element list

Across the 48 dumped slot-57 records the pair1 blob has a fixed header and
variable-length elements. Header: `+0x00` a per-pipeline hash, `+0x04` `0x1000`,
`+0x4c` the element count; lengths 80/120/152/188 correspond to 0/1/2/3
elements, and the semantic names are identical wherever they appear.

Element framing (record 01, 3 elements):

```text
+0x50: u32 9   "POSITION\0"   (9 = name length incl. null)
+0x5d: 23 bytes of fields, first nonzero 0x0600
+0x74: u32 6   "COLOR\0"      (6 = 5 + null)
+0x97: u32 9   "TEXCOORD\0"   (9 = 8 + null)
+0xbc: end (188)
```

So each element is `u32 name-length (incl. null) | name | fields` with the
fields ~23-25 bytes and no 4-byte alignment between elements; the names are
`POSITION` (8), `COLOR` (5), `TEXCOORD` (8). The per-element count in the header
matches the number of records (1/2/3). The field bytes are the compiled
signature data (the `0x0600` for POSITION and `0x1c.` for COLOR are visible);
their exact mapping to the FSSM `usage/row/mask/VGPR` (VS inputs) and
`usage/row/parameter/slot` (VS outputs / PS inputs) is the next decode.

**Next exact step.** Write the length-prefixed signature reader and map the
field bytes to the FSSM stage tables (VS inputs/outputs, PS inputs) using the
pair0 stage state; then `fssm_from_graphics_packets(pair0..pair5)` ? FSSM ?
`ACCC`, a synthetic fixture, and one captured slot-57 record translated offline
with a pack key.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 443-445: slot-57 `CreateGraphicsPipelineStateX` is the dominant pipeline path, and its code corpus is large and non-converging

Three diagnostics on one variable (slot-57 creation), all env-gated and off by
default. This reframes the gate: the earlier "48 slot-57 records" were only the
first 48 of a much larger, continuous pipeline-creation stream.

### Run 443 (`RIPTIDE_PSO57_REUSE_ANY=1`): creation is called ~13k times

With the cached host PSO reused whenever the slot-57 code does not match:

- `slot57 reuse-any` fired **13,364 times in ~2 s** (the log prints vs/ps
  lengths; the first were 448/384, 512/512, 448/384).
- The title advanced only to `accepted presents=2` / `frame=3`, then the process
  ended at `0x80000003` with a C++ EH exception `0xe06d7363` and a Breakpad
  minidump.
- `SetPipelineState ... not a registered host pipeline` = **0**: the reused
  object is a real registered graphics PSO, so the crash is the title using a
  mismatched pipeline, not an unregistered object.

Before this change every one of those ~13k calls returned `E_NOTIMPL` (writes a
null PSO). The title tolerates that: a stable run presents hundreds of frames
with the all-zero hash while all slot-57 creation fails, so slot-57 failure
alone does not stop presents - the visible black is the slot-86 pack-pipeline
scene draws collapsing (Runs 418/429/434/439).

### Run 444 (`RIPTIDE_PSO57_DISTINCT=1`): the code corpus is large and still novel

Over a 90 s stable run, the same counter recorded **13,340 slot-57 calls and
3,100 distinct (VS, PS) code pairs** (blake3 of the two code blobs), with the
unique/total ratio rising to ~1:1 late:

```text
unique  total   window
   100   1125   ~6% of calls new
  1000  10301   ~10%
  2000  12169   ~16%
  2900  13138   ~22% cumulative, and ~100 new / 100 calls in the last windows
  3100  13340
```

VS blobs reach 31,424 B and the pairs span 256 B to 35,392 B, so this is not a
small fixed UI set: it is the title's runtime-compiled shader corpus, still
producing new code late in the window. Offline pre-assembly of "the" slot-57
set is therefore not bounded by one run.

### Run 445 (`RIPTIDE_PSO57_DUMP_FROM=12000`, `MAX=12003`): late calls are real, distinct pipelines

Dumping a few high-call descriptors shows they are genuine and different, with
5-6 pair blobs and distinct SHA-256:

```text
call   pair2 sha/len       pair6 sha/len       pairs
12000  abf683359835dac5/1088 0517dacb768c8719/1408  5
12001  5eff7e5aa89a4072/320  ec1a72747c3ab090/1536  5
12002  865b972ade53ce33/896  -----/0              6
12003  26d873a51d8861d8/1088 71f9137da24d8b3f/1472  5
```

Call 12000: `pair0` 464 B state (`00 d8 05 40`), `pair1` 80 B **empty**
signature (no POSITION/COLOR), `pair2` 1088 B GFX10 code (`d5` encoding),
`pair3` 560 B v2 metadata, `pair4`/`pair5` empty, `pair6` 1408 B GFX10 code.
So slot-57 covers many pipeline kinds, not only the textured UI kind, and its
pairs are not a fixed (VS code, VS meta, PS code, PS meta) tuple.

### Conclusion and limitation

`CreateGraphicsPipelineStateX` is the continuous, generic graphics-pipeline
creation path (13k+ calls, every one previously refused) and a real gate, but
it is not a one-record fix: correct creation needs the full graphics pipeline
semantics over a large, non-converging, runtime-compiled corpus, and the
standing constraints forbid runtime shader translation. Blind reuse is fatal
(C++ EH after 2 presents), so the cached host PSO cannot stand in. The two
remaining independent paths are unchanged in kind: a full offline graphics
pipeline assembler over a dumped corpus (large), or the slot-86 scene draws'
stable ~2e-7 transform collapse that keeps the present black.

Diagnostics added, all off by default: `RIPTIDE_PSO57_REUSE_ANY`,
`RIPTIDE_PSO57_DISTINCT`, and `RIPTIDE_PSO57_DUMP_FROM`/`_MAX` (default 1/48,
unchanged when unset). `riptide-shader` restored to HEAD; loader tests 273
pass (the earlier one-run failure was the known flaky clear-rect test); fmt 0;
clippy only the four pre-existing lints.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 446-447: the scene draw's block selector is COLOR1.z, constant 0 across all 512 vertices; the varying byte is in the adjacent channel

Two probes on the same variable (the scene draw's per-vertex transform-block
selector), both env-gated and read-only.

### Run 446 (`RIPTIDE_SCENE_SPREAD=1`): 512-vertex spread

At the `vs=5441` large draw (`RIPTIDE_SCENE_RESOLVE=5441:3000`):

```text
SCENE-SPREAD indices=512 read=512 z_unique=1 z=[0,0] r13r14_unique=1
  pos_x=[-30720,32533] pos_y=[-32765,31989] clip_x=[0.7406163,0.75584465]
```

- `COLOR1.z` is **0 for every one of the 512 vertices** (`z_unique=1`), so the
  block pair is always `(r13,r14)=(2,2)` (`r13r14_unique=1`).
- The positions are a **full 2D quad**: x spans 63,253 and y spans 64,754 world
  units. This draw is not a thin element; it is a full-screen-sized quad.
- Under block 2 the x clip coordinate spans only `0.015` (about 29 px of
  3840), i.e. the whole quad maps into a small region.
- The run ended at `0xC0000374` (heap corruption) after 92 presents, the known
  flaky early crash.

### Run 447 (`RIPTIDE_INPUT_FORMATS=1`): the selector channel

The scene pipeline (console VS `3795`, host DXIL `5441`) declares:

```text
COLOR idx=1 fmt=28 off=4    ; 28 = R8G8B8A8_UNORM
POSITION idx=0 fmt=16 off=8 ; 16 = R32G32_FLOAT
```

The 512 vertex `COLOR1` words are `ff004400`, `ff002900`, `ff00f000`,
`ff009f00`, `ff00c500` ... i.e. little-endian bytes `[00, 44, 00, ff]`:
R=`00`, **G varies** (`44/29/f0/9f/c5`), B=`00`, A=`ff`.

So the shader selects the transform block from `.z` (the blue byte), which is
**0 for every vertex**, while the only per-vertex-varying byte is in the
adjacent channel (green). With `.z=0` the two index expressions
`fptosi(z*2047.009+2.1)` and `fptosi(z*2047.009+2.4)` both evaluate to 2, so the
pair is degenerate for every vertex. Had `z` varied, the +0.3 offset difference
would make `r14 != r13` for roughly a third of the values and the transform
would become 2D.

### What is and is not established

Established: the block selector is a constant-zero channel, the varying byte is
adjacent, the geometry is a real 2D quad, and block 2 (`c0?2.4e-7`) maps it into
a ~0.015 clip region. Not established: whether x and y read the *same* CBV
block. The probe reads one resolved CBV for both axes; if the shader loads the
x and y coefficients from two different root parameters, `x'==y'` is a probe
artifact and the only defect is the block-2 scale. That distinction must be
resolved before changing anything.

**Next exact step.** Resolve the x vs y transform source: disassemble the
exported `vs=3795` host DXIL and its console container and read the two block
loads (same CBV descriptor/root parameter or two), and the exact channel each
index reads. If both axes share the CBV, the defect is the constant `.z` / the
index translation; if they differ, the probe was wrong and the single defect is
the block-2 scale. Only then correct the mapping and re-measure the large draw's
clip coverage.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 448: the scene transform is NOT degenerate - x uses reg[2], y uses reg[3]; the probe's `+2.4` was the wrong constant

The exported `vs=5441` DXIL disassembly (`C:\...\Temp\opencode\vs5441-ir.txt`)
settles the transform, and it corrects Runs 417/418/419/446.

### The shader math (from the IR)

```text
%7  = loadInput(row 1, col 2)                 ; COLOR1.z
%11 = fma(%7, 2047.009, +2.1)                 ; 0x4000CCCCC0000000
%12 = fma(%7, 2047.009, +3.1)                 ; 0x4008CCCCC0000000  <-- 3.1, not 2.4
%13 = (i32)%11 = 2      %14 = (i32)%12 = 3    ; for COLOR1.z = 0
...
SV_Position.x = POSITION.x*reg[2].c0 + POSITION.y*reg[2].c1 + reg[2].c3
SV_Position.y = POSITION.x*reg[3].c0 + POSITION.y*reg[3].c1 + reg[3].c3
```

Two CBVs: a root-bound `b0` (`createHandleFromBinding`, reg index 2) only
fetches the descriptor-heap index (`%18 >> 5`); the transform itself is a
**descriptor-heap CBV** (`createHandleFromHeap`). `x` reads `reg[2]`, `y` reads
`reg[3]` - different registers, so `x'` and `y'` are independent.

### The CBV bytes (from the Run 446 log)

```text
reg0 = 343e8000 343e8000 343e8000 3f800000
reg1 = 00000000 00000000 00000000 00000000
reg2 = 348140c8 a806f8d5 00000000 3f3f7dbb   x: c0=2.4075e-7 c1=-7.49e-15 c3=0.7480
reg3 = 00000000 b52597f3 00000000 bf6bb6d4   y: c0=0.0      c1=-6.1688e-7 c3=-0.9208
```

Corrected `SV_Position` span over the 512 vertices:

```text
clip_x = [0.7406163, 0.75584465]   span 0.0152
clip_y = [-0.940492, -0.90054625]  span 0.0399
screen_x = [3342, 3371]  (29 px)
screen_y = [2053, 2096]  (43 px)      bottom-right corner
```

This is a small ~29x43 px quad in the bottom-right, not a point and not a line.

### Correction of the record

Runs 417/418/419 (and my Run 446) computed the second index with `+2.4`
instead of the real `+3.1`, which forced `(r13,r14)=(2,2)` and produced the
false "x'==y', degenerate block pair, collapse to a subpixel point"
conclusion. With the correct constant the pair is `(2,3)` and the transform is
a proper 2D affine. The probe is now fixed (constants `2.4 -> 3.1`, and it
prints `clip_y`).

### Consequence for the frame

The `vs=5441` content draws are small bottom-right UI quads, not the
full-screen scene. The transform is therefore not why the present is black:
these draws legitimately cover ~29x43 px. The world/menu content path remains
the slot-57 runtime-compiled pipelines (never created in stable runs) and the
never-dispatched mesh path.

Run 448 (corrected probe): `SCENE-VERT` shows `r13=2 r14=3
blk14=[0.0,-6.1688e-7,-0.9208] clip=[0.7468,-0.9010]`; `SCENE-SPREAD clip_x=
[0.7406,0.7558] clip_y=[-0.9405,-0.9005]`, matching the offline computation;
236 presents, no crash. `riptide-shader` restored to HEAD; loader tests 273
pass except the known flaky `a_clear_maps_the_rtv_and_transitions_once`
(3/4 runs); fmt 0; clippy the same four pre-existing lints.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 449-450: slot-57 corpus does not plateau; the scene renders black to an offscreen and a fullscreen composite targets the clear-to-black present

### Run 449: the slot-57 corpus keeps growing

Extending the distinct-code window (`RIPTIDE_PSO57_DISTINCT`) again showed
~1:1 new code late and no plateau before the recurring crash:

```text
unique  total   dU/dT
  200    2944   0.07
  800    9259   0.16
 1700   11827   0.93
 2600   12807   0.96
 3100   13340   0.99
```

The run ended at `0xC0000374` (heap corruption) after 128 presents, at the same
~13.3k calls the 90 s run reached. So within the reachable window the corpus is
still producing new shader code for nearly every call; it is not a small fixed
set, and an offline pack of "the" slot-57 set is not viable under the standing
no-runtime-translation rule.

### Run 450: the present target is cleared to transparent black; the scene draws to a different offscreen

One run with `RIPTIDE_READBACK_PRODUCER=5441:3000` gives, in the same run:

```text
D3D12-LIST ClearRenderTargetView resource=0x1eeb828e2d0 color=[0.000,0.000,0.000,0.000]
D3D12-PRESENT plane host=0x1eeb828e2d0            ; the present target == the cleared resource
D3D12-POST-DRAW resource=0x1f3318cbd00 nonzero=4147200 first_rgba=[0,0,0,255]
                                   hash=0xa374632a16076d25
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
```

So:

- The present swapchain resource (`0x1eeb828e2d0`) is **cleared to
  `(0,0,0,0)`** every frame (`ClearRenderTargetView color=[0.000,0.000,0.000,0.000]`).
- The `vs=5441` scene draws target a **different** resource
  (`0x1f3318cbd00`), an offscreen; its readback is `first_rgba=[0,0,0,255]`
  (opaque **black**, not colour).
- The `DRAW-STATE` fullscreen 3-vertex UI draw (`POSITION/COLOR/TEXCOORD`,
  `indexed=false vertices=3`) targets the present resource
  (`resource=0x2fd314de2b0` in Run 448 == the present host), i.e. it is the
  offscreen->present composite. Its `rtv_title=0` is diagnostic only
  (`resource_by_host` does not map the swapchain resource; the host RTV is
  valid).

So the black frame decomposes cleanly: the present target is cleared to
transparent black, the fullscreen composite samples an offscreen that is opaque
black, and the offscreen is opaque black because the scene content draws there
produce no colour (RGB=0). The colour gate is therefore scene content, i.e. the
runtime-compiled pipeline path (slot-57 / mesh), not the composite or the
transform.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 451: the frame contains zero non-black pixels; the content draws produce pure black

Two checks: rank the recurring refusals, then measure the RGB content of the
draw target.

### The frequent refusals are per-frame profiling/probe slots, not a gate

Ranking every refused/missing line in the long logs:

```text
1278  D3D12-LIST probe slot=70   (a=obj b=1 c=1, then a=0 b=0 c=resource; d=stack)
 426  D3D12-LIST probe slot=126  (a=0 b=stack c=ptr d=0x60000020 e=stack)
 426  D3D12-LIST probe slot=75   (a=0 b=stack c=0   d=0x60000020)
   2  MISSING-D3D12 Device.CreateGraphicsPipelineStateX
```

Slots 70/126/75 fire once or three times per frame with a stack pointer and the
constant `0x60000020`, i.e. profiling/query calls the title tolerates; the
loaders return `E_NOTIMPL` and the title keeps running. There are no
allocation/section failures (only three `hr=0x8007...`), so no small
unhandled-API gate surfaced here.

### The draw target has no colour at all

`D3D12-POST-DRAW` now also counts non-black RGB pixels and the maximum channel:

```text
D3D12-POST-DRAW bytes=33177600 nonzero=4147200 rgb_nonzero=0 max_rgb=[0,0,0]
                 first_rgba=[0,0,0,255] hash=0xa374632a16076d25
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
```

So the half-screen that is non-zero is **alpha only** (`[0,0,0,255]`); every RGB
channel is 0 across the whole 3840x2160 target (`max_rgb=[0,0,0]`). No draw in
the frame writes a non-black colour. The `vs=5441` quads carry green vertex
colours (`COLOR1` G varies) but none reach the target, so either those draws do
not rasterise on the host or their PS outputs black.

### Conclusion

The frame is black for exactly one reason: the content pipeline path produces no
coloured pixels. The transform, the composite and the present are not the
colour source. That leaves the runtime-compiled content pipelines (slot-57,
corpus non-converging; or the never-dispatched mesh path) as the only gate, as
recorded in Runs 449-450.

The RGB counters are inside the existing env-gated `RIPTIDE_READBACK_PRODUCER`
probe and change no default behaviour. `riptide-shader` restored to HEAD; loader
tests 273 pass; fmt 0.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 452-455: the title never binds the Ms bank or dispatches mesh - the content path is title-state-gated

Directed at the mesh/content-state path, per the standing instruction.

### Run 452: the app-state dispatcher only runs during boot

With `RIPTIDE_APP_STATE` and `RIPTIDE_PHASE_DISPATCH`:

```text
APP-STATE n=0..3   state=0x1  cur 0->1  want 0->1->2   (tid 23440)
PHASE-DISPATCH n=0..7  state 0->1->2  mode 0,1,2       (tid 23440)
```

Both hooks fire only a handful of times (4 and 8), all in early boot on one
thread, and then never again over the run. The dispatcher reaches `state=2`
early and stops being called, so it is a boot-time state machine, not a
per-frame stall the loader can nudge.

### Run 453-455: 2,930 Ms PSOs created, zero bound

A capped diagnostic in `SetPipelineState` logs any bind whose pipeline stage is
`Ms` (`RIPTIDE_MESH_BIND`, off by default):

```text
Run 453  120 s /  403 presents : stage=Ms creates=2930  MESH-BIND=0
Run 454  360 s / 2284 presents : stage=Ms creates=2930  MESH-BIND=0  DrawMeshTasks/DispatchMesh=0
Run 455   50 s /   69 presents : (gated probe, RIPTIDE_MESH_BIND=1)      MESH-BIND=0
```

So across 2,284 presents and 360 s the title creates all 2,930 mesh pipelines but
**never selects one**: `SetPipelineState` is called ~2,000 times but never with a
`Ms` pipeline, and `DrawMeshTasks`/`DispatchMesh`/`ExecuteIndirect` are never
called (0). The title also never prints its own `Game State` marker and draws
only ~9 UI draws per frame.

### Conclusion and limitation

The Ms bank is not gated by a loader refusal: the loader would resolve a
registered Ms pipeline if the title bound one, but the title never does. The
content/mesh path is therefore gated by the title's own load/state machine,
which never advances to scene/mesh rendering in any window we can reach. The
only constraint-compatible lever would be completing that load, and it depends
on the runtime-compiled pipeline corpus (Runs 449-450, non-converging), which is
out of scope for an offline pack. This is a genuine limitation, not a missing
one-line fix.

The `RIPTIDE_MESH_BIND` probe is env-gated and off by default; it only prints on
an `Ms` bind (none occur). `riptide-shader` restored to HEAD; loader tests 273
pass (the flaky clear-rect test failed one run, passed on re-run); fmt 0.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 456: the vs=5441 draws output opaque near-black because their TEXCOORD blocks are selected by the constant-zero COLOR1.z

Directed at the content path, the black UI draws are now explained at the shader
level.

### VS 5441 -> PS 3032 linkage is correct

```text
VS out: COLOR0 r0, COLOR1 r1, TEXCOORD0 r2, TEXCOORD1 r3, SV_Position r4
PS in : COLOR0 r0, COLOR1 r1, TEXCOORD0 r2, TEXCOORD1 r3
```

Semantics and registers match, so this is not a linkage error.

### The PS is near-black by construction with these CBV blocks

The PS (3032) computes:

```text
out.rgb = saturate(COLOR0.rgb * TEXCOORD1.rgb + TEXCOORD0.rgb)
out.a   = saturate(COLOR0.w * TEXCOORD1.w + TEXCOORD0.w) * COLOR1.w
```

The VS builds `TEXCOORD0` from CBV register **0** and `TEXCOORD1` from register
**1**, selected by `COLOR1.z` (`%114=(i32)(z*2047.009+0.1)`, `%115=+1.1`). With
`COLOR1.z = 0`:

```text
reg0 = 343e8000 343e8000 343e8000 3f800000 = [0.0002, 0.0002, 0.0002, 1.0]
reg1 = 00000000 00000000 00000000 00000000 = [0, 0, 0, 0]
```

So `out.rgb = 1*0 + 0.0002 = 0.0002` (quantises to 0) and `out.a = 1*0+1.0` x
`COLOR1.w(1) = 1`. The draws are **opaque near-black overlays**, which is exactly
the black frame where they cover.

### The recurring root suspect: the `COLOR1.z` selector

`COLOR1` is R8G8B8A8_UNORM at offset 4, and its bytes are `[00,44,00,ff]`,
`[00,29,00,ff]`, ... - the per-vertex-varying byte is **green**, while the shader
selects the transform/TEXCOORD block with `.z` (blue), which is **0 for every
vertex** (Run 446). A format swap cannot move `.z` onto the green byte (`.z` is
byte 0 or 2, green is byte 1 in either RGBA or BGRA), so either the vertex data
is genuinely constant-0 in blue (and these draws are intentionally near-black),
or the **translator emitted `.z` where the console code read `.y`** (a swizzle
translation defect).

### Next exact step

Decode the console VS container's GFX10 load of `COLOR1` (its component
swizzle/`.y` vs `.z`) and compare with the translated `loadInput(..., row 1,
col 2)` in vs-5441. If the console reads `.y`, fix the translator's input
swizzle offline and rebuild the pack; that is a translation-correctness fix, not
runtime translation.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 457: the COLOR1 swizzle cannot be confirmed offline; the scene VS container is not in the dumps

Directed offline at the last concrete correctness lead: does the console VS read
`COLOR1.y` where the translated DXIL reads `.z`?

### The translated signature and code

`scene-pso-268/vs-5441.dxil` ISG1 (registers/masks):

```text
COLOR0  r0  mask 15  COLOR1  r1  mask 15  POSITION r2  mask 3
SV_VertexID r3 mask 1  SV_InstanceID r4 mask 1
```

So the input signature declares `COLOR1` used `xyzw` (mask 15). The DXIL body
reads `loadInput(row 1, col 2)` = `.z` only.

### The console container is not available offline

The gfx/stream dumps (`stream-vs-dump-291`, `riptide-gfx-dump-143s`) are **host
DXBC** containers - parts `SFI0, ISG1, OSG1, PSV0, HASH, DXIL, PRIV` - i.e. the
translated output, not the console source. There is no 3795-byte console
container anywhere in temp, and a scan of the stream dump for a 5-input
scene-like VS (`COLOR/POSITION/SV_VertexID/SV_InstanceID`) found none.

### Consequence

Whether the console shader reads `.y` or `.z` cannot be confirmed or ruled out
from offline artifacts; the swizzle lead is **not a confirmed fix**. The
translated signature's mask-15 does not decide it, and without the console
container the question needs a bounded runtime dump (which the current
constraint set excludes) or the ADR 0027 rule change.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 458: the console scene VS container is not available offline (pack, dumps, minidumps all lack it); offline correctness hunt exhausted

Followed every offline source that could hold the console scene VS container to
decode its `COLOR1` component, so the swizzle lead could be confirmed or ruled
out.

### Results

- **Pack** (`crates/riptide-pack/src/lib.rs`): an entry is `key hash + stage +
  translated blob`; "the source bytes and flags of an entry are not kept in a
  pack". The console container is not stored.
- **Gfx/stream dumps** (`stream-vs-dump-291`, `riptide-gfx-dump-143s`,
  `riptide-gfx-dump-138`): the 5-input `COLOR/POSITION/SV_VertexID` containers
  there are `POSITION/COLOR/TEXCOORD/NORMAL/SV_VertexID` - a different VS, not
  the scene one (`COLOR0/COLOR1/POSITION/SV_VertexID/SV_InstanceID`).
- **Crash minidumps** (`riptide-wall-404-cache/temp/*.dmp`): they do contain
  console DXBC containers (DXIL + `ISG1`), but every scene-like one is 4-input
  (`COLOR/POSITION/SV_VertexID/SV_InstanceID`, one `COLOR`), and **none** is the
  two-`COLOR` 5-input scene VS shape.
- The run cache holds only the title DLL images and the minidumps; no shader
  containers.

### Consequence

The `COLOR1` swizzle (`.z` vs `.y`) cannot be confirmed or ruled out from any
offline artifact; obtaining the console scene VS container requires a bounded
runtime dump. The offline translation-correctness hunt is exhausted, so the
fallback is the ADR 0027 decision proposal (opt-in cached runtime translation,
or a bounded console-container dump first).

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 459-460: the console scene VS reads COLOR1.z - the swizzle hypothesis is disproven (short bounded capture)

The authorized short capture (75 s, `RIPTIDE_SCENE_VS_CONTAINER`) wrote the scene
VS console container and its translated host:
`scene-vs-container.bin` = 1460 B, `scene-vs.dxil` = 5441 B.

### Console GFX10 (`riptide-shader inspect`)

```text
stage=Vs wave64=true vgprs=26
inputs: row0 COLOR0 -> vgpr 4 | row1 COLOR1 -> vgpr 8 | row2 POSITION -> vgpr 12
code=384
005c: buffer_load_dwordx4 v[0:3],  v0,  s[0:3], ...   ; block at 2.1
0064: buffer_load_dwordx4 v[14:17], v14, s[0:3], ...  ; block at 3.1
0094: buffer_load_dwordx4 v[18:21], v2,  s[0:3], ...  ; block at 0.1
009c: buffer_load_dwordx4 v[22:25], v16, s[0:3], ...  ; block at 1.1
```

and the index math is on **v10 = COLOR1.z** (vgpr 8 + 2):

```text
v_fma_f32 v0,  v10, s4(0x447f028f = 2047.01), 0x40066666 (2.1)
v_fma_f32 v1,  v10, s4,                       0x40466666 (3.1)
v_fma_f32 v2,  v10, s4,                       0x3dcccccd (0.1)
v_fma_f32 v16, v10, s4,                       0x3f8ccccd (1.1)
```

Position uses `v12` (POSITION.x) and `v13` (POSITION.y). The four block indices
(2.1/3.1/0.1/1.1) and `COLOR1.z` match the translated host IR exactly.

### Conclusion

The console scene VS reads **COLOR1.z**, the same component the translated host
reads; the swizzle translation is correct and the `.z` vs `.y` hypothesis is
**disproven**. The near-black output (blocks 0/1) and the degenerate transform
(`COLOR1.z = 0`) are intrinsic to the vertex data as read - not a translator
defect. The last offline correctness lead is closed.

`RIPTIDE_SCENE_VS_CONTAINER` is env-gated and off by default; it writes the
already-in-memory console container and host DXIL once. No behaviour change
otherwise. `riptide-shader` restored to HEAD; loader tests unchanged.

No colour. Offline only; no runtime translation; game data only in temp; the
paste/erase limitation and class-erase stay parked; probes off by default;
hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off;
#500 draft.

## Run 461: the PSO creation is a finite, deterministic load burst (60,735 objects in the first ~100 presents), not an endless stream - correctness correction

This corrects the "~26 PSOs/frame / non-converging / endless compile" reading that
ADR 0027 was built on.

### Measurement

`D3D12-PSO graphics object=` (successful `CreateGraphicsPipelineState`, the
written-stream path):

```text
Run 450  426 presents (120 s) : graphics-object = 58011
Run 454 2284 presents (360 s) : graphics-object = 58011   (identical)
first at line 4398, last at line 189676 of 470536
at line 200000: accepted presents = 103
```

The wall report's `pso=60735` is graphics 58,011 + compute PSO objects (~2,724);
it is identical across both runs. So the **entire** PSO creation is a finite,
deterministic burst that completes within roughly the first 100 presents; after
that, no new graphics PSOs are created for the remaining ~2,184 presents.

### Why the earlier reading was wrong

The `RIPTIDE_PSO57_DISTINCT` runs that looked "non-converging" (Runs 444/449)
crashed at ~128 presents - i.e. **during** this load burst - so the ~1:1 novel
signature was sampled mid-burst, not in steady state. It does not show the
corpus keeps growing forever.

### Consequence

The title reaches a steady state after ~100 presents and then renders ~10 UI
draws/frame near-black (`rgb_nonzero=0`), never printing `Game State`, never
binding an Ms PSO, never dispatching mesh. The gate is the **steady-state
content/state**, not a missing pipeline: the 60,735 PSOs (including the scene
path) already exist. This weakens ADR 0027's premise (a non-converging corpus
that must be translated at runtime) and means runtime translation would not by
itself change the steady-state black.

No colour. Offline/state analysis only; no runtime translation; game data only
in temp; probes off by default; hooks env-gated/off; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 462: the steady-state gate is XUser - the player-select prompt needs a signed-in user and gamertag

Directed at the steady-state content/state (offline analysis; no GPU run).

### The six missing providers, identified

All queried from one site (`game_scarlett_master.exe+0x55de08c`), all
`NOT_SUPPORTED`:

| GUID | provider |
|---|---|
| 37e56907-2f10-41e8-b72f-36edb185331a | XNetworking |
| **01acd177-91f9-4763-a38e-ccbb55ce32e0** | **XUser** |
| af406016-e850-4aa8-a88d-2f3dcb9dac7e | XPackage |
| f4faf4d4-2d04-4fce-b3e0-474a713a3e84 | XPersistentStorage |
| 03f0fe74-fdd9-4e5c-b630-f9339c47acc5 | XDisplay |
| 3e241977-6237-41e9-8559-102c2d9983f1 | XAccessibility |

Names from the team reference `repos/mandy/runtime/shims/xgameruntime.cpp`.

### Why XUser is the gate

The reference `repos/mandy/docs/runtime_imports.md` states the title's
**player-select prompt needs a signed-in `XUser` and reads its gamertag**; the
reference serves one offline local user for exactly this. Without a user, the
prompt cannot advance, so the title stays where we see it (near-black steady
state, no `Game State`, no Ms bind, no mesh).

### Plan

Serving XUser offline is a normal HLE addition, not a rule change:
`docs/plans/xuser-provider.md` specifies the 50-slot `IXUserImpl` vtable and the
4-slot `IXUserGamertagImpl`, one signed-in local user (fixed non-zero ids, adult,
all privileges, gamertag `Player`/`RIPTIDE_GAMERTAG`), `XUserAddAsync` completing
through XAsync, and env-gating with `RIPTIDE_XUSER=1` so the stable baseline is
unchanged. Verification: offline unit tests plus one short (?90 s) capture
looking for the player-select prompt / `Game State`.

No colour. Offline only; no runtime translation; game data only in temp; probes
off by default; hooks env-gated/off; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 463: XUser is implemented and exercised - the title adds the user and reads the id, but it is not the gate

Implemented `crates/riptide-loader/src/hle/xuser.rs`, served only when
`RIPTIDE_XUSER` is set (off by default, so the baseline is unchanged): the XUser
class and gamertag interface, one offline signed-in user (fixed XUID and local
id, `SignedIn`=0, `Adult`=3, not guest, every privilege, `IsStoreUser`=true,
gamertag `Player`/`RIPTIDE_GAMERTAG`), `XUserAddAsync` completing through XAsync
with a handle, and offline failures for token/picture/resolve. A unit test
covers add/id/local-id/state/guest/age/privilege/gamertag/duplicate/close; the
loader suite is 274 pass, fmt 0, and clippy reports only the four pre-existing
lints.

### Short capture (90 s, `RIPTIDE_XUSER=1`)

```text
XUSER add-async first call -> offline user
XUSER get-id first call          ; GetId succeeded -> the async add produced a valid handle
```

The title **does** call `XUserAddAsync` then `XUserGetId`, and `GetId` ran past
its handle validity check, so the user add completed end-to-end. But:

```text
Game State: absent
presents=154  draws=1058
D3D12-PRESENT image nonzero=0 equal=true hash=0x7f2c361deb0f2325
```

`XUserGetGamertag` was **not** called, no `Game State` appears, and the present
is still all-zero. So XUser is now a satisfied prerequisite (the player-select
user can be added and its id read), but it is **not the gate**: the title
consumes the user and still renders black without reaching the prompt/menu.

### Conclusion

The user-add path no longer fails, but the steady-state black persists. The gate
is elsewhere - either the gamertag/prompt path is not reached, or the
content/state past it. The XUser provider is a correct, tested, env-gated
addition (default off), not a regression.

No colour. Offline unit tests + one short capture; no long GPU run; no runtime
translation; game data only in temp; probes off by default; hooks env-gated/off;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 464: the title never asks for the gamertag - after the user check the next missing call is XGameSave

One variable: why `XUserGetGamertag` is never reached after a successful
`XUserAddAsync`/`GetId`. Short capture (90 s, `RIPTIDE_XUSER=1`), with the XUser
query and slot calls logged.

### The requested interface and the slot trace

```text
XUSER query iid=01acd177-91f9-4763-a38e-ccbb55ce32e0     ; the XUser class id, not a versioned/async IID
XUSER register-for-change first call -> token 1           ; slot 0x108 = 33, now S_OK (was E_NOTIMPL)
XUSER add-async first call -> offline user
XUSER get-id first call
```

- The title asks for **(XUserClass, XUserClass)** only. It never asks for the
  gamertag IID (`cef4fac0-.`) - only one `XUSER query` line appears - so it
  never receives the gamertag face.
- Slot 33 (`XUserRegisterForChangeEvent`) was my earlier `missing`
  (`E_NOTIMPL`, logged `slot=0x108` in Run 463). It is now implemented
  (`S_OK` + token) and is called; **no** further XUser slot is missing after it.
- `XUserGetGamertag` (gamertag slot 3) and any async gamertag export are **never
  called**: there is no `get-gamertag` line and no gamertag-face query. The
  title image has no `XUser*` ASCII import names (the runtime is statically
  linked), so strings cannot separate the async vs sync export; but no gamertag
  call of either form occurs.

### What it does instead, past the user check

Run 463 already showed the next missing call about 65 s after boot:
`MISSING-QAPI provider=704c3f58-e629-4cc2-b197-30511b996fe2
iid=1bfff3af-f14a-40a3-8e35-9ada906593f9` - identified from the reference as
**XGameSave** (`kGameSaveClassId`). So after `AddAsync` ? `GetId` ?
`RegisterForChangeEvent`, the title moves on to game-save init, not to the
gamertag; the first missing call past the user check is XGameSave.

### Measurements (Run 464)

`Game State: absent`; `presents=161`, `draws=1044`; the present readback map
failed with `hr=0x887a0005` (device removed; "present continues"), so the
present hash/pixels are unavailable for this run.

### Conclusion (acceptance)

`XUserGetGamertag`/`Async` is **not called**: the title never requests the
gamertag face at all. The earlier gate past the user check is named - the first
missing call is **XGameSave** (`704c3f58.`) after the user add/id/change-event
sequence. So the XUser provider path is complete enough for this flow (user
added, id read, change registered); the gamertag is not on it, and the next
lever is XGameSave, not XUser.

Slot 33/34 are implemented and unit-tested (`change_registration_succeeds`); the
query-iid log is added. `RIPTIDE_XUSER` stays env-gated/off by default.

No colour. Offline/short capture only; no long GPU run; no runtime translation;
game data only in temp; probes off by default; hooks env-gated/off; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 465: XGameSave provider served; the title calls the async init (slot 4) but does not advance past it in 90 s

One variable: implement the offline XGameSave provider the title asks for next.

### The query and the first call

The title asks `provider=704c3f58-e629-4cc2-b197-30511b996fe2,
iid=1bfff3af-f14a-40a3-8e35-9ada906593f9` (XGameSave; `kGameSaveClassId`). With
`RIPTIDE_XGAMESAVE=1` the provider is served, and the first call is:

```text
XGAMESAVE init (async)
```

i.e. **slot 4 `XGameSaveInitializeProviderAsync`** - the title uses the async
init, not the sync slot 3. No further XGameSave slot is called in the 90 s
(no enumerate/read/write), and no `runtime method not implemented` for this
object, so the first *missing* slot is not reached; the title stops at (or
after) the async init without collecting further results we can see.

### Provider shape (implemented, env-gated `RIPTIDE_XGAMESAVE`, off by default)

`crates/riptide-loader/src/hle/xgamesave.rs`, 33-slot `kSaveVtable` order:
functional init (sync 3 + async 4/5), close provider (6), quota (7), delete
container (10), container info (13), enumerate containers (14), create/close
container (16/17), enumerate blobs (18), create update / close / submit-blob
write / submit-blob delete / submit update (23-27). Saves are files under
`RIPTIDE_XGAMESAVE_DIR` or `%TEMP%\riptide-xgamesave\local-user\<container>\`,
names %-encoded; no network, nothing in the repo. The read (20) and async
read/submit/delete/folder slots (8,9,11,12,19,21,22,28-32) write caller buffers
or schedule work and are mapped to `missing` (log + `E_NOTIMPL`) so a capture
names the first one the title needs. TDD: `encode_round_trips_and_protects_the_dot`
and `init_write_submit_read_back_through_the_files`.

### Capture (90 s, `RIPTIDE_XUSER=1` + `RIPTIDE_XGAMESAVE=1`)

```text
XUSER query iid=01acd177-., register-for-change, add-async, get-id
XGAMESAVE init (async)
Game State: absent
presents=169  draws=1124
D3D12-PRESENT image nonzero=0 equal=true hash=0x7f2c361deb0f2325
```

The title reached and was served game-save async init, but did **not** advance
past it: no `Game State`, no non-black pixels, no additional provider request.
So the next lever is either completing/observing the async init
(`XGameSaveInitializeProviderResult`, slot 5) or whatever gates the title before
it uses a save at all.

### Run-464 device removal (hr=0x887a0005)

It appears **only** in Run 464, at ~present 160 (the run's end), as a
`com_error hr=0x887a0005` raised from `D3D12Core.dll` (`CPP-THROW`). It did not
reproduce in:
- Run 450 and Run 454 (baselines, no XUser/XGameSave): 0 lines, 426 / 2284 presents;
- Run 463 (`RIPTIDE_XUSER` only): 0 lines, 154 presents;
- Run 465 (`RIPTIDE_XUSER`+`RIPTIDE_XGAMESAVE`): 0 lines, 169 presents.

So it is an intermittent D3D12 device removal, not driven by the XUser or
XGameSave providers. Existing captures only; no second GPU run.

No colour. Offline unit tests + one short capture; no long GPU run; no runtime
translation; game data only in temp; both providers env-gated/off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 466: XGameSaveInitializeProviderAsync completes end-to-end; the title then makes no further save call and does not advance

One variable: whether the XGameSave async init actually completes, and what the
title waits on after it. Instrumented slot 4, the provider's XAsync
BEGIN/DO-WORK/GET-RESULT/CLEANUP, the block's queue and callback, and slot 5.

### The async path completes

Short capture (90 s, `RIPTIDE_XUSER=1` + `RIPTIDE_XGAMESAVE=1`):

```text
XGAMESAVE init (async)
XGAMESAVE init-provider BEGIN queue=0x1f1528549c0 callback=true schedule_hr=0x0
XGAMESAVE init-async queue=0x1f1528549c0 callback=true begin_hr=0x0
XGAMESAVE init-provider DO-WORK complete
XGAMESAVE init-provider GET-RESULT handle=0x1000
XGAMESAVE init-provider CLEANUP
XGAMESAVE init-result hr=0x0 handle=0x1000
```

So:

- slot 4 `XGameSaveInitializeProviderAsync` is called; the block has a callback
  and a valid queue; `XAsyncSchedule` returns `0x0` (the queue accepts the work);
- the provider's DO-WORK runs and completes; GET-RESULT writes a provider handle
  (`0x1000`);
- **slot 5 `XGameSaveInitializeProviderResult` is called and returns `S_OK` with
  handle `0x1000`**; cleanup runs.

The XAsync completion dispatch reaches the title's callback/queue - the same
XTaskQueue/XAsync path that `XUserAddAsync` uses - so that mechanism needs no
fix. The async init is **not** a wait.

### After the init completes: no advance

After `init-result hr=0`:

- **no further XGameSave slot** (no enumerate/read/write; the only XGAMESAVE
  lines are the init path above);
- **no new provider request** (the `MISSING-QAPI` list is still the boot set:
  Networking, Package, PersistentStorage, Display, Accessibility);
- `Game State: absent`; `presents=170`, `draws=1183`; present
  `nonzero=0 hash=0x7f2c361deb0f2325` (still black);
- device removal: **0 lines** (Run-464's intermittent `0x887a0005` did not recur).

### Conclusion (acceptance)

The async init **completes** (slot 5 called, `S_OK`, valid handle), so it is not
the wait and the dispatch mechanism is fine. The title then does not use the
save provider and does not advance: it returns to the black render loop without
requesting another save slot or provider. The gate is therefore past the save
provider, not in the XGameSave async path - the next thing to instrument is the
title's state after init (or one of the still-`NOT_SUPPORTED` boot providers,
XPackage/XPersistentStorage), not the save slot.

No colour. Offline instrumentation + one short capture; no long GPU run; no
runtime translation; game data only in temp; both providers env-gated/off by
default; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 467: after XGameSave init the title queries the gamertag face, then polls XNetworking ~4,979 times - that is the post-init wait

One variable: name the wait after XGameSave init. Added an uncached QueryApiImpl
trace (`RIPTIDE_QAPI_TRACE`, every query with sequence, provider, IID) for the
whole window; one short capture (90 s).

### Order after `XGameSaveInitializeProviderResult`

`XGAMESAVE init-result hr=0x0` is at log line 134813. The next queries are all
**served** providers:

```text
n=3429..3431  073b7dcb (XThreading = xasync::PROVIDER, served)
n=3432..3438  01acd177 (XUser class, served)
n=3435,3439   01acd177 / cef4fac0 (the IXUserGamertag face - served)
n=3443,3447 . 01acd177 / cef4fac0 (repeated)
```

So the title **does** request the gamertag face after game-save init (my earlier
"never in the window" was only because Runs 463/464 stopped before this point).
`XUserGetGamertag` slot 3 did not log a first call, so it returned before our log
(the `used`/handle checks) - a separate follow-up.

### The first still-NOT_SUPPORTED provider after init, and the poll

```text
n=3513 provider=37e56907-2f10-41e8-b72f-36edb185331a iid=bf2346b2-.   ; XNetworking
```

That is the first unserved provider after init (~394 log lines after it), and
`37e56907` (XNetworking) is then queried **4,979 times** in 90 s - the dominant
post-init activity. XPackage (`af406016`, 3 queries) and XPersistentStorage
(`f4faf4d4`, 1 query) are **boot-only**, not re-requested after init. So the
post-init wait is the **XNetworking connectivity poll**, not Package/Storage.

### Implemented (offline; env-gated `RIPTIDE_XNETWORKING`, off by default)

`crates/riptide-loader/src/hle/xnetwork.rs`: the 21-slot `kNetworkingVtable`
(served for `37e56907` / `bf2346b2`), connectivity hint (slot 15) returns level
**None** and `network_initialized=true`; the port, security and verify-certificate
slots return `ERROR_NETWORK_UNREACHABLE` (0x800704D0); unknown slots log by slot
and return `E_NOTIMPL`. TDD test
`the_offline_hint_says_no_connectivity_and_is_initialized` passes. In-game
verification needs the next single capture (a second GPU run was not started
this turn).

### Measurements (Run 467, XNetworking not yet served)

`Game State: absent`; `presents=177`, `draws=1223`; present `nonzero=0
hash=0x7f2c361deb0f2325`; `stage=Ms` created 2930, `MESH-BIND=0`; device removal
0 lines (the intermittent `0x887a0005` did not return).

No colour. Offline/one short capture; no second GPU run; no runtime translation;
game data only in temp; providers env-gated/off by default; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 468: serving XNetworking does not stop the poll - it is a by-design periodic poll, not a stall; our hint matches the reference

One variable: serve XNetworking and see whether the connectivity poll stops and
the title advances. One short capture (90 s) with `RIPTIDE_XUSER=1`,
`RIPTIDE_XGAMESAVE=1`, `RIPTIDE_XNETWORKING=1`, `RIPTIDE_QAPI_TRACE=1`.

### The poll does not stop or change shape

```text
XNETWORK connectivity-hint n=1,1000,2000,3000,4000 -> level None, initialized
37e56907 queries = 4985   (Run 467 without XNetworking: 4979)
```

The connectivity hint (slot 15) is now served, returning level **None** and
`network_initialized = true`, yet the title still queries `37e56907` **4,985
times** in 90 s (~55/s) and calls the hint 4,000+ times - essentially unchanged
from the unserved baseline. So the poll is the title's **periodic network-manager
behavior**, not a retry that the hint value can end.

### Semantics vs the reference: no mismatch

Our hint is exactly the reference shim's `net_connectivity_hint`:
`*hint = {}`, `connectivity_level = 1` (None), `network_initialized = true`,
everything else zero. The title does **not** use an event/callback path:
`runtime method not implemented area="XNetworking"` count = **0**, so it never
calls the register-changed (slot 16) or port slots - it polls slot 15 directly.
There is therefore **no connectivity-level, callback, or initialized-state
mismatch** to fix.

### No advance

There is **no new provider after `XGameSave` init** (only `01acd177` XUser,
`073b7dcb` XThreading, `37e56907` XNetworking), and:

```text
Game State: absent
presents=171  draws=1242
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
stage=Ms 2930  MESH-BIND=0  deviceRemoval=0
```

So XNetworking is **not the gate**: serving a correct offline hint leaves the
title in the same black steady-state loop. The next exact wait is not a provider
(none is requested after init); it is the title's steady-state content/state,
which the QAPI surface no longer names.

No colour. Offline/one short capture; no second GPU run; no runtime translation;
game data only in temp; all providers env-gated/off by default; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 469: the player-select prompt is input-gated via GameInput; the first virtual-pad attempt crashes in the device callback (ABI not yet correct)

One variable: a virtual controller press at the player-select prompt. One short
capture (90 s) with `RIPTIDE_XUSER=1`, `RIPTIDE_XGAMESAVE=1`,
`RIPTIDE_XNETWORKING=1`, `RIPTIDE_VINPUT=1`.

### The input path

The title's only input path is **GameInput**: `GameInputCreate`, then
`RegisterDeviceCallback` (the same caller `game_scarlett_master.exe+0x592586e`
that previously logged `MISSING-GAMEINPUT RegisterDeviceCallback`). Once a device
exists it would call `GetCurrentReading`/`GetNextReading` and the reading's
`GetGamepadState`. No XInput / RawInput / keyboard path appears. The reference
records the prompt is input-gated (its "120 presses 0.5 s apart" got through), so
a held Start+A pad is the right lever.

### What happened

Implemented an env-gated virtual pad (`RIPTIDE_VINPUT`, off by default) in
`hle/gameinput.rs`: a connected device reported through
`RegisterDeviceCallback`, and `GetCurrentReading`/`GetNextReading` returning an
`IGameInputReading` whose `GetGamepadState` reports **Start+A held from 2 s**
(TDD: `the_scripted_pad_presses_start_and_a_after_two_seconds`).

The capture **crashed immediately** (`0xC0000005`, duration 1.80 s,
`presents=0`, no `VINPUT` line):

```text
EXCEPTION first code=0xc0000005
EXCEPTION fault r10=0x17faccf0000 (private/heap)
EXCEPTION frame 5 0x7ffeb0eb586e game_scarlett_master.exe+0x592586e   ; RegisterDeviceCallback caller
```

So the crash is **inside our synchronous device-callback delivery** (the title's
callback ran and dereferenced a pointer we supplied). The `IGameInputDevice` /
`IGameInputReading` ABI is not correct yet - likely the device-info string
pointers (e.g. `displayName` at offset 296 is a null pointer) or a reading vtable
slot. The EXCEPTION frames put the fault under the title's `RegisterDeviceCallback`
call site, exactly the input wait.

Device removal: the intermittent `0x887a0005` did **not** occur (0 lines); this
is an access violation in the new path, not a device removal.

### Acceptance

The title **does** poll input (it calls `RegisterDeviceCallback`), so the exact
input wait is named: the **gamepad device/reading ABI**. The first virtual-pad
attempt is not yet usable - it crashes in the callback before any frame - so the
"does a press advance it?" question is not answered. `RIPTIDE_VINPUT` stays
env-gated/off (baseline unchanged). Next: fix the device-info string pointers and
the reading/device vtable slots against the reference `gameinput_abi.h`, then one
short capture.

No colour. Offline/one short capture; no second GPU run; no runtime translation;
game data only in temp; all providers off by default; slot 85,
`0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 470: the virtual-pad crash is the `RegisterDeviceCallback` argument shift - `token` was `callbackFunc` and got written

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking):
it crashed `0xC0000005`, `presents=0`, no `VINPUT` line, identical crash frames
to Run 469 (fault in the loader called from `game_scarlett_master.exe+0x592586e`,
the `RegisterDeviceCallback` site).

### Exact cause (diff against the reference ABI)

`gameinput_abi.h` declares:

```text
IGameInput::RegisterDeviceCallback(device, inputKind, statusFilter,
                                   enumerationKind, context, callbackFunc, callbackToken)
GameInputDeviceCallback = void(CALLBACK*)(token, context, device, timestamp,
                                          currentStatus, previousStatus)
```

Our binding had **omitted `enumerationKind`** and used a 5-argument callback, so
every argument from the fourth on shifted:

```text
our param   actual argument
callback    enumerationKind (an int)
context     context
token       callbackFunc  ? we wrote `*token = 1` into the callback's code address
```

Writing to the code address is the `0xC0000005` (faults before the `VINPUT`
`eprintln`, which is why no line appeared). The device-info/vtable fixes from
the same build did not change the crash point because the crash precedes them.

### Fixes applied

- `virt_register_device` now takes `(device, inputKind, statusFilter,
  enumerationKind, context, callback, callbackToken)`; the token written is the
  real `callbackToken`.
- `GameInputDeviceCallback` is 6 arguments; `deliver_device` passes
  `previousStatus = 0`.
- Device/reading ABI completed: `IGameInputDevice` vtable 22 slots (was 8), and
  `GameInputDeviceInfo` is a real 320-byte struct with `gamepadInfo` (256),
  `uiNavigationInfo` (272) and `displayName` (296, a `GameInputString` with a
  valid UTF-8 `data` pointer) - previously NULL.
- TDD: `GamepadState` is 28 bytes; the info's `infoSize == 320` and
  `supportedInput == Gamepad`; the three info pointers and `displayName->data`
  are non-null; device vtable length 22 with `GetDeviceInfo` at slot 3; reading
  vtable length 25 with `GetInputKind` 3, `GetGamepadState` 22, `GetUiNavigationState`
  24; and a callback-delivery test that runs `deliver_device` and reads the info
  without invalid memory.

### Status

This turn's one capture already crashed; **no second GPU run was started**, so
the corrected ABI is unit-tested but not yet exercised in-game. Device removal
`0x887a0005` did not occur. `RIPTIDE_VINPUT` stays off by default. Next: one
short capture with `RIPTIDE_VINPUT=1` to see whether the callback survives, the
title calls `GetCurrentReading`/`GetGamepadState`, and Start+A does anything.

No colour. Offline/one short capture; no runtime translation; game data only in
temp; all providers off by default; slot 85, `0x89`/`0x20`/`0x87`,
present-offscreen gate off; #500 draft.

## Run 471: the corrected GameInput ABI survives; the title polls the **keyboard** (kind 0x10), not the gamepad

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking),
instrumented for callback delivery, `GetCurrentReading`/`GetNextReading`, and the
scripted buttons.

### The callback survives

```text
VINPUT register-device -> connected pad (Start+A from 2 s)   (x2)
VINPUT get-current-reading first call kind=0x10
VINPUT get-next-reading first call
```

No crash (the `enumerationKind`/6-arg callback fix from Run 470 works), and the
title **does** poll input. But:

- `kind=0x10` is **`GameInputKindKeyboard`** (the reference enum: Keyboard
  `0x10`, Gamepad `0x40000`), so the title asks for a **keyboard reading**, not a
  gamepad.
- `GetGamepadState` is **never called**: our reading reports
  `GetInputKind = Gamepad (0x40000)` with no keys, so the title's keyboard query
  gets a non-keyboard reading and never sees a key. Start+A (a gamepad button)
  is therefore never consulted - the virtual **pad** is the wrong device for
  this prompt.

### The next exact wait

Serve a **keyboard** reading (`GameInputKindKeyboard = 0x10`) with
`GetKeyCount`/`GetKeyState` and a key press (the title's prompts read the
keyboard pad via GameInput), not a gamepad. Timing must respect the slow poller
(the reference needed many presses / a long hold on the "Couldn't autosave"
prompt). The press sequence was **not** changed in this build, per instruction.

### Observations

```text
Game State: absent
presents=711  draws=2131
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
```

Notably `presents=711` (vs ~171 before) and `stage=Ms 0` (vs 2930): the frame
loop ran much faster and no mesh PSOs were created this run, so the input device
changed the title's flow - but it did not reach `Game State`, bind Ms, or draw a
non-black pixel. Device removal `0x887a0005` did not occur.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 472: the title reads keyboard keys (GetKeyState, 2 keys) but does not advance - scan codes are likely the mismatch (PS/2 vs USB HID)

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking),
serving the reading's *requested* kind (`GetInputKind` = the queried `0x10`) plus
a keyboard key face (`GetKeyCount`/`GetKeyState`, Enter+Space from 2 s) and the
gamepad state.

### What the title did

```text
VINPUT register-device -> connected pad (Start+A from 2 s)   (x2)
VINPUT get-current-reading first call kind=0x10
VINPUT get-next-reading first call
VINPUT get-key-state first call count=2 keys=2
```

So the title **does** call `GetKeyCount`/`GetKeyState`: it sized a 2-entry array
and we returned 2 keys (Enter+Space). The callback survived (no crash), and
`0x10` is the keyboard kind this title reads.

### It still does not advance

```text
Game State: absent
presents=698  draws=2095
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
```

The Run-471 flow change **persists**: with a virtual input device the title runs
~700 presents (vs ~171 without) and creates **no** mesh PSOs (`stage=Ms 0` vs
2930). So the input device moves the title into a different, interactive-looking
state (faster frame loop, no PSO precompile), but it does not reach `Game State`,
bind Ms, or draw a non-black pixel.

### The next exact mismatch

Our `GameInputKeyState.scanCode` values are **PS/2 set-1** (`Enter 0x1C`,
`Space 0x39`). GameInput's `scanCode` is the **USB HID usage** (Enter `0x28`,
Space `0x2C`, W `0x1A`, A `0x04`). The title read 2 keys but likely did not
recognise them, so no confirm happened. Next fix: emit HID usage scan codes
(and, if still no advance, a press/release transition rather than a hold). The
press sequence was **not** changed this build, per instruction.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 473: HID scan codes read the same as PS/2 - the title reads the keys but a permanent hold is not treated as a press

One short capture (90 s) with `RIPTIDE_VINPUT=1`. The scripted key scan codes are
now **USB HID usages** (Enter `0x28`, Space `0x2C`; W `0x1A`, A `0x04` kept for
the keyboard pad later). TDD pins the code values.

### Result

```text
VINPUT get-current-reading first call kind=0x10
VINPUT get-next-reading first call
VINPUT get-key-state first call count=2 keys=2
Game State: absent
presents=693  draws=2080
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
```

The title calls `GetKeyState` and receives 2 keys again, exactly as with the
PS/2 codes - so the **scan-code encoding is not the differentiator**. The title
reads the keys but a **permanent hold** (down from 2 s onward) does not advance
it. Per instruction, the sequence was **not** changed this build.

### The reference's timing (next, but not changed here)

The reference presses for 300 ms (or a `hold` seconds) and then **releases**; a
slow-polling title can miss a short press entirely ("three 300 ms `b` presses did
nothing, while 120 presses 0.5 s apart got through; one `b@1100:3` replaces
them"). So the next lever is a **press/release transition or repeated presses**,
not a permanent down. That is the exact observed requirement: a held key is not
a press event.

### The flow change persists

`presents=693` (~7.7/s) and `stage=Ms 0` (vs 2930 without VINPUT): the title
runs a different, **interactive-looking loop** that reads the keyboard and does
not create the mesh-PSO precompile. It is not reloading the PSO library. Whether
it is precisely the player-select prompt is unconfirmed, but it is a UI/input
loop, not the pre-game load loop.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 474: the title samples the key-down window 14,281 times and never samples the release - a held key, not a transition

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking).
The scripted keys are Enter (`0x28`) and Space (`0x2C`, USB HID), down only in
`[2.0 s, 2.3 s)` - a 300 ms press, then released. Key count/face/vtable and the
HID usages are unchanged from Run 473.

### What the title did

```text
VINPUT register-device -> connected pad (Start+A from 2 s)   (x2)
VINPUT get-current-reading first call kind=0x10
VINPUT get-next-reading first call
VINPUT get-key-state n=1   elapsed_ms=2000 keys=2 count=2
...
VINPUT get-key-state n=14281 elapsed_ms=2299 keys=2 count=2
```

All 14,281 `GetKeyState` calls happen in one burst and every one returns the
two keys (`keys=2`). The sample range is exactly the down window:
`elapsed_ms` min `2000`, max `2299`. There are **zero** `keys=0` samples, and
**zero** calls in `[2300, 4000)` - the last poll is 1 ms before the release, so
the title never sampled the up edge in the logged interval. `GetGamepadState`
and `GetUiNavigationState` are **never** called (`get-gamepad-state=0`,
`get-ui-nav=0`).

The burst sits deep in the log (line ~113,114) between the PSO-creation /
shader-translation lines, not at the start of the run: the keyboard poll is one
late burst, not a steady per-frame poll.

### The measured cadence is logging-bound

14,281 calls over 300 ms is ~47.6k/s (~21 us), but every call wrote a
synchronous `eprintln!`, so that figure is dominated by stderr I/O. The
reference shim throttles its own trace (first 128 calls, then every pressed
button and every 1000th), so the logger now does the same: first 128, on a
key-count edge, and every 1000th. The cadence from Run 474 is therefore
**unreliable**; the reliable fact is *which window was sampled*.

### It does not advance

```text
Game State: absent
presents=711  draws=2134
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
```

`Game State` absent, no Ms bind, no non-black pixel; present hash is unchanged
from Runs 471-473. The title **does** read the key (14,281 calls returned two
keys), so the keyboard path is real and exercised; it just did not observe a
down-to-up transition in the sampled window, and it did not advance.

### The flow change persists

`presents=711` (vs ~171 without VINPUT) and `stage=Ms 0` (vs 2930 without
VINPUT): the same faster, interactive-looking keyboard loop, not a PSO reload.
The title is not stuck in the pre-game load loop; it reads input and runs ~7.9
presents/s, but it still does not reach `Game State`, bind Ms, or draw colour.

### The exact reference fallback (not applied this build)

The reference presses for 300 ms (or its own `:hold`) and then releases; a
title running at a few seconds per frame can miss such a press between two
reads. On the retail "Couldn't autosave" prompt, **three 300 ms `b` presses did
nothing, while 120 presses 0.5 s apart got through; one `b@1100:3` replaces
them.** Script syntax is comma-separated `button@seconds[:hold]` (hold in
seconds, at most 600). The reference also keeps a **64-reading history** so a
press that starts and ends between two title reads is still found through
`GetNextReading`; our `GetNextReading` returns the same reading object and keeps
no history.

Per instruction the press sequence was **not** changed in this build. The
levers this run names, for a later build: put the up edge inside the title's
~300 ms poll burst (e.g. down 2.00 s, up 2.05 s), or use the reference's
repeated-press sequence, or serve keyboard reading history through
`GetNextReading` so a transition survives between polls.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 475: the 50 ms press moves the burst end to 2049 - the title's key loop follows the release, so both edges are observed (the up via GetKeyCount, not GetKeyState)

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking).
The only change is the scripted window: Enter (`0x28`) + Space (`0x2C`) are down
in `[2.00 s, 2.05 s)` (50 ms), then released. HID usages, key count/face/vtable
and the gamepad sequence are unchanged; TDD pins `keys=2` at 2000 and 2049 and
`keys=0` at 2050 and later.

### What the title did

```text
VINPUT register-device -> connected pad (Start+A from 2 s)   (x2)
VINPUT get-current-reading first call kind=0x10
VINPUT get-next-reading first call
VINPUT get-key-state n=1     elapsed_ms=2000 keys=2 count=2
...
VINPUT get-key-state n=149000 elapsed_ms=2049 keys=2 count=2
```

- `GetKeyState` is called **149,000+** times in `elapsed_ms` `[2000, 2049]`
  (~3.0M/s, ~0.33 us/call with the throttled trace - this confirms Run 474's
  ~47.6k/s was logging-bound, not the title's rate).
- **Every one returns `keys=2`; there are zero `keys=0` samples and no call at
  `elapsed_ms >= 2050`.**
- `GetGamepadState`/`GetUiNavigationState` are never called.
- The title does not advance: `Game State` absent, `presents=703`, `draws=2110`,
  present `nonzero=0 hash=0x7f2c361deb0f2325`, `stage=Ms 0`, `MESH-BIND=0`,
  device removal `0`.

### The burst end follows the release - both edges are observed at the loop level

Run 474 (release 2300) ended at `2299`; Run 475 (release 2050) ended at `2049`.
Both bursts stop **exactly 1 ms before the release**, so the stop is not a fixed
time or iteration budget - the loop is reacting to our key state.

A `GetKeyState` call at `elapsed_ms >= 2050` would return `keys=0` and log an
edge (the logger logs every key-count change). None exists, so the loop exits
**before** the next `GetKeyState`: it must consult `GetKeyCount` each iteration
and stop when it returns 0. `elapsed_ms` START corroborates that
`GetKeyCount` is used: the first `GetKeyState` is at `elapsed_ms=2000`, i.e. 2 s
after the clock started, and the only other `elapsed_ms` caller is
`reading_key_count` (`reading_gamepad` is never invoked).

So the title observes the press as: `GetKeyCount` 0 before 2000, nonzero in
`[2000, 2050)`, 0 at 2050; its `GetKeyState` loop therefore reads only the down
state and exits on the up. **Both edges are observed by the title** - the up
through `GetKeyCount`, not through a `GetKeyState` sample - and it still does
not advance.

### The flow change persists

`presents=703` (~7.8/s) and `stage=Ms 0` (vs ~171/2930 without VINPUT): the same
faster interactive keyboard loop that reads the key and skips the mesh-PSO
precompile, not a PSO reload and not stuck in the load loop. It still does not
reach `Game State`, bind Ms, or draw colour.

### Next exact requirement (reported, not applied)

The title now sees a complete key down-then-up and does not act on it. The
remaining question is what it matches: `scanCode`, `codePoint`, or whether this
keyboard path is not the confirm at all (the title only ever asks for kind
`0x10`; no gamepad/ui-navigation reading is requested). The exact next
diagnostic is to log `GetKeyCount` (slot 14) and confirm it returns 2 then 0 at
the release. Per instruction no repeated presses or reading history were added
in this build.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 476: GameInputKeyState is 12 bytes (virtualKey@8), not the 8-byte stride - fixed; the up is confirmed through GetKeyCount, but the title reads Enter/Space and still does not act

One short capture (90 s) with `RIPTIDE_VINPUT=1` (+XUser/XGameSave/XNetworking).
The one behavioural change is the key-state layout: the reference
`GameInputKeyState` is **12 bytes** (`scanCode@0`, `codePoint@4`,
`virtualKey@8`, `isDeadKey@9`, two bytes of tail padding), so each entry is now
written at a 12-byte stride with the one-byte `virtualKey` (`VK_RETURN = 0x0D`,
`VK_SPACE = 0x20`) and `isDeadKey = 0`; the previous writer used an 8-byte
stride. TDD pins `size_of::<KeyState>() == 12` and the offsets 0/4/8/9. Slots 14
(`GetKeyCount`) and 15 (`GetKeyState`) now log the count and the full struct.

### The up is visible through GetKeyCount

```text
VINPUT get-key-count n=5691824 elapsed_ms=2000 count=2
VINPUT get-key-count n=5799824 elapsed_ms=2050 count=0
```

The title polls `GetKeyCount` **428,135,000 times over ~77 s** (~5.6M/s; the
last logged call is `n=428135000 elapsed_ms=76800`), a tight wait loop that
spins before, through, and after the press. The count goes 0 ? **2 at 2000 ms**
? **0 at 2050 ms**, so the release edge is observed through `GetKeyCount`.

### The key struct is now the reference layout

```text
VINPUT key[0] scan=0x28 code=0xd vk=0xd dead=0 size=12
VINPUT key[1] scan=0x2c code=0x20 vk=0x20 dead=0 size=12
```

`GetKeyState` is called only in the down window (`e_max=2049`, 116 logged calls,
all `keys=2`; it never sees `keys=0` because the loop exits when
`GetKeyCount` returns 0). The struct dump matches the v0/v1 header exactly.

**Field/offset mismatch named and fixed:** with the old 8-byte stride,
`virtualKey` read the next key's `scanCode` (key 0 ? `0x2C`) and the second key
was corrupt. The reference v0 header
(`microsoftconnect/GameInput` `include/v0/GameInput.h`) and the Windows SDK both
declare `{ uint32_t scanCode; uint32_t codePoint; uint8_t virtualKey; bool
isDeadKey; }` - 12 bytes with alignment, **no `modifiers` field**.

### It still does not advance

```text
Game State: absent
presents=693  draws=2080
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
```

So with `scanCode=0x28` (HID Enter), `codePoint=0x0D`, and `virtualKey=0x0D` all
correct in the 12-byte entry, the title reads the keys and does not act: it keeps
spinning `GetKeyCount` after the press. The failure is therefore not a missing
`scanCode`/`codePoint`; it is either a different key mapping or a different
input kind.

### The kind question

In this run the title requested `GetCurrentReading` with kind `0x10` (keyboard)
and never called `GetGamepadState` or `GetUiNavigationState` (`0` calls each);
it consumes only the keyboard reading's `GetKeyCount`/`GetKeyState`. If the
confirm were a gamepad or UI-navigation one, the title would request
`GameInputKindGamepad = 0x40000` or `GameInputKindUiNavigation = 0x01000000` before
reading that state. Because only the *first* read kind was logged before, the
exact kind it would request is still open; the next capture logs the kind of
every `GetCurrentReading`/`GetNextReading` call and the
`RegisterDeviceCallback` inputKind/status filter. No new device was implemented
this build.

### The flow change persists

`presents=693` (~7.8/s) and `stage=Ms 0` (vs ~171/2930 without VINPUT): the same
faster interactive keyboard loop, not a PSO reload; no `Game State`, Ms bind, or
non-black pixel. Device removal `0`.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 477: the title reads only keyboard kind 0x10 (gamepad 0x40000 is registered but never read); the key is correct and ignored

One short capture (90 s) with `RIPTIDE_VINPUT=1`. No device, key or sequence
change; only the kind/register logging committed in `39ab52f`.

### The complete kind set and order

```text
VINPUT register-device ... input_kind=0x40000 status=0x1 enumeration=2   (gamepad)
VINPUT register-device ... input_kind=0x10    status=0x1 enumeration=2   (keyboard)
VINPUT get-current-reading n=1 kind=0x10
VINPUT get-next-reading  n=1..392787000 kind=0x10
```

- Distinct read kinds = **{0x10}**. The title never requests
  `GameInputKindGamepad = 0x40000` or `GameInputKindUiNavigation = 0x01000000`
  for a reading, and never calls `GetGamepadState`/`GetUiNavigationState`
  (0 each).
- **The callback filter does not exclude the keyboard device:** it registers a
  keyboard callback (`input_kind=0x10`, `status=0x1` connected, `enumeration=2`
  blocking), our device (which advertises `Gamepad | Keyboard`) is delivered for
  it, and the title then reads the keyboard reading. The gamepad callback
  (`0x40000`) is registered and the device delivered, but the title never reads
  gamepad state.

### The key is correct but ignored

`GetKeyCount` returns 0 ? **2 at 2000 ms** ? **0 at 2050 ms**; `GetKeyState`
returns the 12-byte entries (`key[0] scan=0x28 code=0xd vk=0xd dead=0`,
`key[1] scan=0x2c code=0x20 vk=0x20 dead=0`). Enter/Space are correct for the
ABI and the title reads them (it calls `GetKeyState` only in the down window),
but it does not act.

### The title drains the reading stream forever

```text
get-next-reading = 392,792 lines (all kind=0x10)
get-key-count    = 392,797 lines  (1:1 with GetNextReading)
over ~76.7 s, with 702 presents (~9/s)
```

That is ~5.1M stream calls/s, ~**559k `GetNextReading` calls per present**. The
loop starts after the first 2 frames and runs to the end of the run. But
`virt_next_reading` ignores its `_reference`, always returns `S_OK` and the
**same** reading object, and `GetSequenceNumber` (slot 4) returns **0** for
every reading (`GetTimestamp` is live). The title therefore consumes an
infinite, non-advancing stream and never sees the press delivered as a **new**
reading event. This is the immediate input-side reason the correct key is
ignored; the reference keeps a 64-reading history and advances through it.

### The non-input state/wait

All presents are black and no game state is reached:

```text
Game State: absent
presents=702  draws=2107
D3D12-PRESENT image nonzero=0 hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325
stage=Ms 0   MESH-BIND=0   deviceRemoval=0
verdict: E_NOTIMPL wall
```

The title is still at the known graphics wall
(`Device.CreateGraphicsPipelineStateX` and `Device.ConsolePipeline` console
machine code -> `E_NOTIMPL`); `stage=Ms 0` means no mesh PSO was ever created and
every present is black. The `MISSING-QAPI` providers are the known boot-only
classes (XPackage `af406016`, XPersistentStorage `f4faf4d4`, XDisplay
`03f0fe74`, XAccessibility `3e241977`), not a user/network gate, and no
MISSING/ERROR line appears after the input loop starts.

So: the confirm kind is **not** a different kind (only `0x10` is read); the
keyboard key is correct but ignored, and the next things to pursue are (1) the
reading-stream new-event state (`GetNextReading` reference/history and a
monotonic `GetSequenceNumber`) so the press arrives as a new reading, and (2)
the downstream non-input wait, the game/PSO state (`Game State` absent,
`stage=Ms 0`, black) behind the `ConsolePipeline`/`CreateGraphicsPipelineStateX`
`E_NOTIMPL`.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Run 478: the GameInput reading stream now advances (seq 1?2?3, bounded 64-reading history); the title stopped the 392M-call drain but its frame-cadence read skipped the 50 ms down reading

One short capture (90 s) with `RIPTIDE_VINPUT=1`. The key values/ABI, device and
rendering are unchanged; this is the reading-stream variable only.

### What changed

- Each reading is now its own immutable object (`ReadingObject`): vtable first,
  then `seq`, `timestamp_us`, `kind`, the key snapshot and the gamepad buttons.
  `GetSequenceNumber` returns the advancing `seq`; `GetTimestamp`, `GetKeyCount`,
  `GetKeyState`, `GetGamepadState` read the snapshot (no more live-clock reads).
- `GetCurrentReading` returns the newest reading; `GetNextReading(reference, ...)`
  returns the reading after the reference, or
  `GAMEINPUT_E_READING_NOT_FOUND (0x838A0003)` when the reference is the newest.
  `GetPreviousReading` is the mirror. It no longer returns the same object forever.
- `Stream` keeps a bounded **64-reading** ring and pumps the scripted timeline
  (initial 0 keys, down 2 keys at 2.00 s, release 0 keys at 2.05 s) once the
  clock passes each event, so a late reader finds the whole press. Evicted slots
  are leaked, not freed, because the title may still hold the pointer.
- TDD: sequence strictly advances `[1, 2, 3]` across the press; the history is
  `[0 keys, 2 keys, 0 keys]`; a reader that first polls at 3 s still finds all
  three; walking forward reaches the newest then `None`; the ring stays at 64.

### In the title

```text
VINPUT get-current-reading n=1 kind=0x10 seq=1
VINPUT get-next-reading   n=1 kind=0x10 next=None
VINPUT get-current-reading n=2 kind=0x10 seq=1
VINPUT get-next-reading   n=2 kind=0x10 next=None
VINPUT get-current-reading n=3 kind=0x10 seq=3
VINPUT get-next-reading   n=3 kind=0x10 next=None
VINPUT get-current-reading n=4 kind=0x10 seq=3
VINPUT get-next-reading   n=4..16 kind=0x10 next=None
VINPUT get-key-count n=1..2 seq=1 count=0
VINPUT get-key-count n=3..8 seq=3 count=0
```

- Distinct `seq` read: **{1, 3}**. `seq=2` (the down reading) appears **0**
  times; `keys=2` and `GetKeyState` appear **0** times. The title jumped from
  `seq=1` to `seq=3` between two `GetCurrentReading` calls, so it never saw the
  50 ms press; `GetNextReading` was then handed the newest reading (`seq=3`) and
  correctly returned `None`.
- The 392M-call drain is **gone**: only 4 `GetCurrentReading`, 16
  `GetNextReading` and 8 `GetKeyCount` calls, all in the first ~70 presents; the
  title then stops polling input and continues rendering.
- The title no longer stays in the old keyboard spin. It proceeds to the
  pre-game path:
  `presents=162`, `draws=1191`, `stage=Ms 2930` (mesh PSOs are created again,
  vs `stage=Ms 0` in the old VINPUT runs), `MESH-BIND=0`, `Game State: absent`,
  present `nonzero=0 hash=0x7f2c361deb0f2325`, device removal `0`. This matches
  the no-VINPUT baseline (~171 presents, `stage=Ms 2930`).

### The next exact state

The title is now at the **pre-game mesh/PSO path** (`stage=Ms 2930`, black
presents, `Game State` absent), and the reading stream no longer blocks it. The
one input-side gap observed is the **missed press**: a down that starts and ends
between two frame-cadence `GetCurrentReading` calls is only in the history, and
this title does not walk the history from an old reference, so it is skipped.
The reference solves exactly this by returning a press that came and went
between two `GetCurrentReading` calls once (its `missed` snapshot). If the key is
meant to gate this screen, the next input requirement is that missed-press
delivery; otherwise the next non-input state is the mesh/graphics PSO path
behind the `E_NOTIMPL` wall.

No colour. Offline/one short capture; no second GPU run; no rendering change; no
runtime translation; game data only in temp; all providers off by default;
slot 85, `0x89`/`0x20`/`0x87`, present-offscreen gate off; #500 draft.

## Correction (2026-12-05): the runs 471-477 "interactive player-select loop" was our own non-advancing reading stream

Runs 471-477 are kept, but their conclusion is **withdrawn**. The "interactive
player-select loop" (presents ~700, `stage=Ms 0`) and the 392M-call
`GetNextReading`/`GetKeyCount` drain were caused by this HLE, not by the title:
`GetNextReading` always returned `S_OK` with the **same** reading object and
`GetSequenceNumber` always returned **0**, so the title's reading-stream drain
never terminated. Run 478 implemented the reference stream (distinct readings,
advancing sequence, 64-reading bounded history, `GAMEINPUT_E_READING_NOT_FOUND`
at the newest); the drain disappeared (28 input calls total) and the title
matched the **no-input baseline** (`presents=162`, `stage=Ms 2930`). The
player-select-loop conclusion is therefore withdrawn: runs 471-477 did not show
a player-select state; they showed our infinite stream. The runs and their raw
counters stay as recorded.

## Run 479: the scripted press has no observable effect - keys disabled matches Run 478, so input is ruled out as the gate

One short capture (90 s) with `RIPTIDE_VINPUT=1` **and**
`RIPTIDE_VINPUT_NOKEYS=1`: the device is present and enumerated, the fixed
stream/sequence/64-reading history are unchanged, but the scripted key timeline
is empty, so no key is ever down. Everything else is identical to Run 478.
TDD: `pump_with(3000, &[])` yields only the initial reading (`seq=1`, 0 keys);
`pump_with` is the same pump the game path uses with `script_events()`.

### Comparison with Run 478 (keys enabled)

| counter | Run 478 (keys) | Run 479 (no keys) |
|---|---|---|
| presents | `162` | `173` |
| draws | `1191` | `1280` |
| `stage=Ms` | `2930` | `2930` |
| `MESH-BIND` | `0` | `0` |
| `Game State` | absent | absent |
| `GetCurrentReading` / `GetNextReading` / `GetKeyCount` / `GetKeyState` | `4 / 16 / 8 / 0` | `4 / 16 / 8 / 0` |
| distinct `seq` read | `{1, 3}` | `{1}` |
| present | `nonzero=0`, `hash=0x7f2c361deb0f2325` | `nonzero=0`, `hash=0x7f2c361deb0f2325` |
| device removal `0x887a0005` | `0` | `0` |

The two runs are the same pre-game state: the input call counts are
**identical**, `GetKeyState` is never called, `stage=Ms 2930` mesh PSOs are
created in both, `MESH-BIND=0`, `Game State` is absent, and the present is the
same black image with the same hash. `presents`/`draws` differ by ~7 %
(162/1191 vs 173/1280), inside the no-input baseline range (~171 presents); the
disabled run is, if anything, closer to the baseline.

**Conclusion: the scripted press has no observable effect.** Input is ruled out
as the gate. The title is at the **pre-game mesh/PSO path** (2,930 `Ms` PSOs
created, `MESH-BIND=0`), not at a player-select prompt. This confirms the
2026-12-05 correction: runs 471-477's "interactive player-select loop" was our
own non-advancing reading stream, and the input thread never gated the frame.

No missed-press snapshot was implemented; key values, device enumeration, the
stream semantics and rendering are unchanged. One capture, no second GPU run.
No colour. Offline/one short capture; no runtime translation; game data only in
temp; all providers off by default; slot 85, `0x89`/`0x20`/`0x87`, present-offscreen
gate off; #500 draft.

## Run 480: 300 s default environment - the mesh-PSO precompile is finite (done by ~90 s); after it the title runs a steady draw/dispatch loop, but every present stays black

One 300 s capture with the **default** environment: no `RIPTIDE_VINPUT`, no
`RIPTIDE_XUSER`/`RIPTIDE_XGAMESAVE`/`RIPTIDE_XNETWORKING`; the pack and the
current D3D12 flags are unchanged. No code change for behaviour; the counters
were sampled every 30 s from the live `combined.log` (no second GPU run).

### Per-30 s buckets

| t (s) | presents | draws | dispatches | `Ms` PSOs | graphics PSOs | compute PSOs | present |
|---|---|---|---|---|---|---|---|
| 0 | 0 | 0 | 0 | 0 | 0 | 0 | - |
| 30 | 69 | 202 | 0 | 18 | 50,608 | 2,788 | black |
| 60 | 72 | 211 | 0 | 18 | 50,608 | 2,788 | black |
| 90 | 177 | 1,239 | 104 | **2,930** | **58,020** | 2,788 | black |
| 120 | 419 | 3,901 | 346 | 2,930 | 58,020 | 2,788 | black |
| 150 | 657 | 6,508 | 583 | 2,930 | 58,020 | 2,788 | black |
| 180 | 899 | 9,170 | 825 | 2,930 | 58,020 | 2,788 | black |
| 210 | 1,139 | 11,810 | 1,065 | 2,930 | 58,020 | 2,788 | black |
| 240 | 1,374 | 14,406 | 1,301 | 2,930 | 58,020 | 2,788 | black |
| 270 | 1,613 | 17,024 | 1,539 | 2,930 | 58,020 | 2,788 | black |
| 300 | **1,837** | **19,499** | **1,764** | 2,930 | 58,020 | 2,788 | black |

Every bucket: `nonzero=0`, `hash=0x7f2c361deb0f2325`, `MESH-BIND=0`,
`Game State` absent, device removal `0x887a0005` = **0**. The last PSO in each
bucket is a graphics `stage=Vs` PSO: `first=4259 ps=1972 rtv=87 dsv=0 targets=1`
at t=30/60, then `first=13207 ps=20335 rtv=29 dsv=20 targets=6` from t=90 on.

### Where the PSO stage ends

- The precompile is **finite**: `Ms` PSOs go `18 ? 2,930` and graphics PSOs
  `50,608 ? 58,020` between t=60 and t=90; `compute` stays 2,788. After t=90 the
  counters are **flat for the remaining 210 s** (0 new PSOs).
- The title had a brief stall at t=30-60 (`+3` presents, `+9` draws, no PSOs),
  then the 60-90 burst, then a **steady** loop: ~235-242 presents, ~2,475-2,662
  draws and ~225-242 dispatches per 30 s.

### Verdict: (a), with no non-black frame

The title **leaves the Ms/PSO-precompile stage inside 300 s** (by ~90 s) and
moves to a new, steady draw/dispatch stage - it is **not** stuck in the mesh-PSO
stage and **not** loading slowly (the rate is flat, not rising/falling). But the
new stage does **not bind Ms** (`MESH-BIND=0`) and **never produces a non-black
present**: all **1,837** presents have `nonzero=0`, `equal=true`, hash
`0x7f2c361deb0f2325`. There is therefore **no first non-black present** to
report.

Final counters: `presents=1837`, `draws=19499`, `dispatches=1764`, `pso=60735`
(Ms 2,930 / graphics 58,020 / compute 2,788), `SetPipelineState=9027`,
`translated=2671`, `native_refused=18`; `Game State` absent; device removal
`0x887a0005` = 0 (no removal at any point in the 300 s).

No code change for behaviour; no runtime translation; game data only in temp;
all providers off by default; #500 draft.

## Run 481: the 90 s frame probe missed (present 154 < 160); the Run 480 300 s log supplies the frame-180 chain, which rules out several causes but not the exact black input

### Run 480 recorded first

The 300 s default run's per-bucket table and verdict (a) are in the Run 480
section above: the mesh-PSO precompile is finite (`Ms` 18 -> 2,930, graphics
50,608 -> 58,020 by ~90 s), then a flat steady loop (`presents=1837`,
`draws=19499`, `dispatches=1764`), with **1,837/1,837 presents black**, no
`MESH-BIND`, no `Game State`, no device removal.

### The frame probe

`RIPTIDE_FRAME_PROBE=<present index>` is now implemented (off by default): it
logs one frame's draw chain (pipe pointer, container, VS/PS hash, vertices/first,
RTV, viewport, scissor, blend, indexed), each clear with `draws_in_frame` (so a
clear after the draws is visible), the present plane's 8x8 RGBA grid, and the
armed post-draw RTV's 8x8 grid.

One 90 s capture with `RIPTIDE_FRAME_PROBE=160`, default environment (no
`RIPTIDE_VINPUT`, no XUser/XGameSave/XNetworking). The 90 s wall reached
**present 154**, so the target was not reached: **0 `FRAME-PROBE` / 0
`DRAW-TRACE` lines**. Per the one-capture rule no second run was started. The
run otherwise matches: `presents=154`, `draws=991`, `stage=Ms 2930`,
`MESH-BIND=0`, `Game State` absent, present black
(`nonzero=0`, `hash=0x7f2c361deb0f2325`), device removal `0x887a0005` = 0.

### Frame 180 from the Run 480 300 s log

The 300 s log already contains the requested post-precompile frame, present 180
(the log has no probe, but the unconditional `NATIVE-BIND`/clear/stream lines do):

```text
210510 D3D12-LIST ClearRenderTargetView resource=0x25d35d0d0b0 color=[0,0,0,0]   (before the binds/draws)
210512 NATIVE-BIND pipeline pso=0x25d5c77c640 translated graphics=true  (Vs first=3035 ps=1983 rtv=28 dsv=20)
210522 NATIVE-BIND pipeline pso=0x25ff630a9d0 translated graphics=true  (Vs first=2619 ps=2873 rtv=28 dsv=20)
210530 NATIVE-BIND pipeline pso=0x25fdb287fc0 translated graphics=true  (Vs first=5441 ps=3032 rtv=28 dsv=20)
210560 NATIVE-BIND pipeline pso=0x25ff62dd8a0 translated graphics=true  (Vs first=4481 ps=3237 rtv=28 dsv=0)
210599 D3D12-STREAM after submit: frames=180 draws=1261 dispatches=106
210611 PLANE-PAIR frame=180 last_ui=0x25d35d0d0b0 plane=0x25d35d0d9f0 same=false
210612 D3D12-PRESENT image nonzero=0 equal=true hash=0x7f2c361deb0f2325 plane_hash=0x7f2c361deb0f2325
```

So the frame is: clear black to the UI target, four **translated** graphics PSOs
(the three `dsv=20` scene passes first=3035/2619/5441, then the `dsv=0` UI
composite first=4481), 1,261 cumulative draws, then the present. Frame 180 is one
of the **35/1,838** frames where the present plane differs from the last UI
target (`same=false`); **1,803/1,838** are `same=true`.

### Acceptance

- **No first non-black present exists**: every present in both runs is
  `nonzero=0`, hash `0x7f2c361deb0f2325`.
- The first draw that should produce visible content is the first graphics PSO
  bound after the clear, `0x25d5c77c640` (`Vs first=3035 ps=1983`, `dsv=20`),
  followed by first=2619 and the known `vs=5441` scene pass.
- Ruled out before it: **refused PSO** (all bound PSOs are
  `NATIVE-BIND ... translated graphics=true`), **zero/degenerate vertex count**
  (real fullscreen/scene draws; the `vs=5441` draw is the known quad), **clear
  after the draws** (the clear is at 210510, before the binds), and
  **present-source mismatch as the general cause** (only 35/1,838 frames;
  1,803 present the UI target).
- Earliest remaining candidates, not measured by this capture: the
  **viewport/scissor excluding the target** (`LAST_VIEWPORT`/`LAST_SCISSOR` exist
  but only the missed probe would print them) and **a black sampled
  texture/vertex colour** (the earlier `vs=5441` finding is `COLOR1.z=0`).

### Next exact measurement

Re-run with a reachable probe - `RIPTIDE_FRAME_PROBE=140` for a 90 s wall, or a
120 s wall for present 177-200 - and add `RIPTIDE_UI_STATE=1` /
`RIPTIDE_DRAW_BIND_DUMP=1` so the per-draw viewport/scissor, blend and SRV/PS
bindings are printed. That distinguishes "viewport/scissor excludes the target"
from "the sampled texture/vertex colour is black"; the present-source and
clear-order candidates are already ruled out.

No fix, no rendering/clear/blend/present change, no second GPU run; game data
only in temp; env gates off by default; #500 draft.

## Run 482: the frame probe fires at present 180 - full viewport/scissor, no PS texture sample, zero constants and zero vertex colour

One 120 s capture with the default environment (no `RIPTIDE_VINPUT`, no
XUser/XGameSave/XNetworking), `RIPTIDE_FRAME_PROBE=180`, `RIPTIDE_UI_STATE=1`;
the draw-bind dump is scoped to the probe frame (cap 8 per kind, logged as
`FRAME-PROBE draw-bind cap=8`). 413 presents / 3,859 draws; `stage=Ms 2930`,
`MESH-BIND=0`, `Game State` absent, no device removal (`0x887a0005` = 0).

### Frame 180 draw table (11 draws, in order)

| # | indexed | VS/PS dxil | vertices | dsv | target | viewport / scissor | blend | b0 (slot 8 = table ptr) | PS root SRVs |
|---|---|---|---|---|---|---|---|---|---|
| 0 | no | 3035 / 1983 | 3 | 20 | `0x21d2ba506a0` | `[0,0,3840,2160]` | off | `[]` | `[]` |
| 1 | no | 2619 / 2873 | 3 | 20 | `0x21d2ba506a0` | full | off | `0x0219e200` | `[]` |
| 2 | yes | 5441 / 3032 | 60 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219dbe0` | `[]` |
| 3 | yes | 5441 / 3032 | 3231 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219d5c0` | `[]` |
| 4 | yes | 5441 / 3032 | 3948 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219cfa0` | `[]` |
| 5 | yes | 5441 / 3032 | 4596 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219c980` | `[]` |
| 6 | yes | 5441 / 3032 | 3765 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219c360` | `[]` |
| 7 | yes | 5441 / 3032 | 2856 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219bd40` | `[]` |
| 8 | yes | 5441 / 3032 | 2556 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219b720` | `[]` |
| 9 | yes | 5441 / 3032 | 1797 | 20 | `0x21d2ba506a0` | full | `src=5 dst=6` | `0x0219b100` | `[]` |
| 10 | no | 4481 / 3237 | 3 | **0** | `0x218dd41e4e0` | full | `src=2 dst=6` | `0x0219a0a0` | `[]` |

Every draw's `b0` is `0x00000000` in slots 0-7 and 9-11; slot 8 is the
descriptor-table pointer shown. The scene draws (#2-#9, the known `vs=5441`
pass) have vertex layout `COLOR0@0, COLOR1@4, POSITION@8`; the earlier finding
is `COLOR1.z = 0`. The UI composite (#10, `texloads=0`, `descriptors=0`) has
layout `POSITION, COLOR, TEXCOORD` and writes the present-plane target.

### Clears, RTV and present in frame 180

- `FRAME-PROBE clear frame=180 resource=0x218dd41e4e0 color=[0,0,0,0]
  draws_in_frame=0` - the clear is **before** the draws (draws_in_frame 0).
- `D3D12-POST-DRAW probe=true resource=<readback> nonzero=0 rgb_nonzero=0
  grid=<64 x [0,0,0,0]>` - the UI target readback right after the last draw is
  black.
- `FRAME-PROBE present frame=180 presents=180 nonzero=0 plane_nonzero=0
  grid=<64 x [0,0,0,0]> plane_grid=<64 x [0,0,0,0]>`.
- `PLANE-PAIR frame=180 last_ui=0x218dd41e4e0 plane=0x218b0c9e2c0 same=false`
  (one of the 35/1,838 swap frames).
- `OFFSCREEN-PRODUCER frame=180 title=0x0 rtv_draws=0 clears=0` (title 0 is the
  known false negative; the `dsv=20` scene draws above are the world pass).

### Acceptance: (c) the vertex colour/constant feeding the PS is zero

- **(a) viewport/scissor** - ruled out: every draw has viewport
  `[0,0,3840,2160,0,1]` and scissor `[0,0,3840,2160]`, matching the 3840x2160
  target.
- **(b) PS samples a black texture** - ruled out for the PS: every draw's
  `ps_srvs=[]`, and the UI composite PS has `texloads=0`, `descriptors=0`. The
  descriptor-table texture (`shadow_words` resource `0x4_8942c000` /
  `0x4_89454000`, format word `0x0000001f`) is read by the **VS** (user_data
  index 8), not the PS.
- **(c) the vertex colour/constant is zero** - the earliest visible-content draw
  is **#2** (`vs=5441`, `ps=3032`, indexed, vertices=60, first=32, target
  `0x21d2ba506a0`). Its vertex input `COLOR1` (offset 4) is zero (the earlier
  `COLOR1.z = 0`), and its constant buffer is `b0 = [0x00000000 x8,
  0x0219dbe0, 0x00000000, 0x00000000, 0x00000000]`: slots 0-7 and 9-11 are
  **0x00000000**, slot 8 is the table pointer. With blend `SRC_ALPHA /
  INV_SRC_ALPHA` a zero source leaves the zero destination, so the draw writes
  black. The final UI composite (#10) has the same zero `b0` (slots 0-7, 9-11)
  and no texture load, so it also writes the zero colour.
- **(d)** not needed; the present-plane swap (`same=false`, 35/1,838 frames) is
  a later, separate cause and does not apply to the 1,803 `same=true` frames.

No fix; no rendering, blend, viewport, clear or present change. One capture, no
second GPU run; no runtime translation; game data only in temp; gates off by
default; #500 draft.

## Run 483: draw #2's zero is the title's own root-constant blob; the vertex buffer is nonzero and our upload hash matches

Mined from the existing Run 482 frame-180 log; **no new GPU run**.

Draw #2 of frame 180: `vs=5441 / ps=3032`, indexed, 60 indices, `first=32`,
target `0x21d2ba506a0`, viewport `[0,0,3840,2160]`, scissor `[0,0,3840,2160]`.

### The title's CPU-side root-constant blob is zero

The draw-bind dump records the `TitleRoot::Constants` values the title passed to
`SetGraphicsRoot32BitConstants` (not our translated copy):

```text
DRAW-BIND WORLD constants slot=1 values=["00000000", "00000000"]
```

Our translated root constants for the same draw (the `b0` the host receives):

```text
DRAW-BIND WORLD b0=["00000000","00000000","00000000","00000000",
                    "00000000","00000000","00000000","00000000",
                    "0219dbe0","00000000","00000000","00000000"]
```

Slots 0-7 and 9-11 are **`0x00000000`**, matching the title's zero blob; slot 8
is the descriptor-table pointer (`0x0219dbe0`), which the VS declares as its
user data (`UserData { index: 8, slot: 0, root: Table }`). The zero is therefore
the title's own value, not a dropped copy.

### The console vertex buffer is nonzero and our upload matches

Draw #2's vertex buffer (`IASetVertexBuffers address=0x3d0ce220`) is uploaded as:

```text
IA-UPLOAD IASetVertexBuffers address=0x3d0ce220 location=0x15c7e220
          host=0x218b4bde1d0 offset=0x167e220 size=4080 hash=0xa9994e0771d49cc
```

The same hash's console bytes (the `D3D12-IA` line for the identical buffer) are
nonzero - `bytes=256 nonzero=30`:

```text
D3D12-IA IASetVertexBuffers address=0x3ba8ef30 ... stride=24 ... bytes=256 nonzero=30
all=000080bf0000803f00000000ffffffff0000000000000000000080bf000080bf00000000ffffffff...
```

First vertices at stride 24 (6 dwords; the `vs=5441` layout is COLOR0@0,
COLOR1@4, POSITION@8):

```text
v0 = 000080bf 0000803f 00000000 ffffffff 00000000 00000000
v1 = 00000000 000080bf 000080bf 00000000 ffffffff 00000000
v2 = 0000803f 0000803f 000080bf 00000000 ffffffff 0000803f
v3 = 0000803f 00000000 00000000 00000000 00000000 00000000
```

The upload hash `0xa9994e0771d49cc` equals the console buffer's hash, so the
vertex bytes are served, not dropped. The index buffer is bound:
`IASetIndexBuffer address=0xd04b22480` -> `IA-COMMITTED ... gpu=0x487800000
size=393216`; the draw uses 60 indices from `first=32`. There is no CBV for this
draw (`cbvs=[]` in both the VS and PS dumps), so the CBV-upload question does
not apply.

### Verdict: (a) the title's own data is zero (the constants)

- The **root constants** are `0x00000000, 0x00000000` in the title's own
  CPU-side blob, and our translated `b0` is zero in the same slots - the shim
  is not dropping them.
- The **vertex buffer** is nonzero and our upload hash matches the console
  hash - the shim is not dropping it either.
- There is no CBV, and the index buffer is committed/bound.

So this is **not a shim bug**: the title submits a nonzero vertex buffer with a
**zero root-constant blob** (slot 1) for draw #2. The next question is what game
state makes the title pass zero constants (and a near-black content draw) on
this frame.

No fix; no rendering/blend/viewport/clear/present change; no new GPU run; device
removal from Run 482 was `0x887a0005` = 0; game data only in temp; gates off by
default; #500 draft.

## Run 484: whole-run mining - the title never enters a content state; only 6 PSOs are ever bound, none Ms, and the prepass is byte-identical every frame

Mined from the existing Run 480 (300 s) and Run 482 (120 s) logs; **no GPU run**.

### 1. `DRAW-BIND . constants` distribution

| log | `DRAW-BIND` lines | `constants` lines | distinct blobs | all-zero | nonzero |
|---|---|---|---|---|---|
| Run 480 (300 s) | **0** (dump off) | 0 | - | - | - |
| Run 482 (120 s) | 52 (frame 180 only) | **6** | **1** (`slot=1 ["00000000","00000000"]`) | **6/6** | **0** |

The 300 s run did not enable the draw-bind dump, so the whole-run constants
count is **not measured**; the only measured sample is 6/6 all-zero, one distinct
blob. There is **no nonzero constant blob anywhere in the logs**.

### 2. Nonzero alpha/colour in root constants or vertex colour

- Root constants: **zero** (all 6 measured blobs `0x00000000, 0x00000000`).
- Vertex buffers: **nonzero**. The two distinct `all=` blobs are
  `000000000000000000000000ffffffff.` and `000080bf0000803f00000000ffffffff.`
  (0xffffffff is a valid packed colour; the others are the quad positions).
- So: root constants **no**; vertex bytes **yes** (the first nonzero blob is the
  `IASetVertexBuffers` at `0x3ba8ef30`, preceded by its `IA-UPLOAD`).

### 3. Ms PSO bind / mesh dispatch (whole run)

| counter | Run 480 (300 s) | Run 482 (120 s) |
|---|---|---|
| `D3D12-PSO graphics . stage=Ms` created | **2,930** | 2,930 |
| `NATIVE-BIND pipeline` lines | 9,027 | 1,915 |
| distinct bound PSOs | **6** | 6 |
| of those, Ms PSOs | **0** | 0 |
| `graphics=false` (compute) binds | 1,764 | - |
| `MESH-BIND` | **0** | 0 |
| `DrawMeshTasks` | **0** | 0 |
| `DispatchMesh` | **0** | 0 |

**No Ms PSO is ever bound and no mesh draw/dispatch is ever issued.** The title
creates 2,930 Ms PSOs and then binds only 6 non-Ms PSOs (4 graphics + 2 compute)
for the whole run.

### 4. The two prepass draws frame to frame

| observation | value |
|---|---|
| `D3D12-IA` lines | 16 |
| distinct `all=` blobs | **2** (8 occurrences each) |
| dominant upload hashes | `0xef5b738bf3e56b67` × 306, `0xa9994e0771d49cc` × 216 |
| other upload hashes | 74 one-offs (startup) |

The two prepass buffers are **byte-identical every frame** (the same two blobs,
8× each; the two hashes dominate all 596 uploads).

### Acceptance

**Persistent pre-content state.** Every measured draw has zero root constants;
the 2,930 Ms PSOs are created but never bound, and no `DrawMeshTasks`/`DispatchMesh`
is ever issued. The world-render entry is never reached; the run is a stable
prepass loop.

The whole-run constants count is the only unmeasured item (Run 480 had the dump
off); the measured 6/6 zero plus the stable 6-PSO bound set and identical prepass
make the conclusion "no content-on state observed." A future per-frame constants
log would give the exact whole-run count, but the logs already show no nonzero
blob.

### Next question: which title state gates the world render

The most likely signal from the logs is the **XUser/XNetworking provider state**:
the title queries XNetworking (`37e56907-.` / `bf2346b2-.`) and XUser
(`01acd177-.`) and both return `NOT_SUPPORTED` in the default run (the offline
providers are behind `RIPTIDE_XUSER`/`RIPTIDE_XNETWORKING`). The world render may
wait for a signed-in user / session state before it reaches the Ms bind.

**One bounded probe:** one default run with `RIPTIDE_XUSER=1` and
`RIPTIDE_XNETWORKING=1`, logging whether the bound-PSO set expands to an Ms PSO
or `DrawMeshTasks` appears (and the XUser/XNetworking status the title reads).
That is the next measurement, not a fix.

No behaviour change, no rendering/blend/present change, no GPU run; game data
only in temp; gates off by default; #500 draft. Device removal in Run 482 was
`0x887a0005` = 0.

## Run 485: the three offline providers on - still 6 bound PSOs, 0 Ms, 0 mesh dispatch, 1 all-zero root blob, black present

One 180 s capture with `RIPTIDE_XUSER=1`, `RIPTIDE_XGAMESAVE=1`,
`RIPTIDE_XNETWORKING=1`; everything else default (no VINPUT, no probe frame, no
rendering change). Diagnostic change-detected logs were enabled for this run only
(`RIPTIDE_STATE_TRACE`, `RIPTIDE_MESH_BIND`, `RIPTIDE_QAPI_TRACE`; off by default
in code). 884 presents / 9,037 draws / 814 dispatches; device removal
`0x887a0005` = 0.

### Per-30 s buckets

| t (s) | presents | draws | dispatches | bound PSOs | root-const blobs | MESH-BIND | XUSER | XNET | present |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | - |
| 30 | 65 | 190 | 0 | 3 | 0 | 0 | 4 | 2 | black |
| 60 | 68 | 199 | 0 | 3 | 0 | 0 | 4 | 4 | black |
| 90 | 177 | 1,271 | 108 | **6** | **1** | 0 | 4 | 5 | black |
| 120 | 420 | 3,944 | 351 | 6 | 1 | 0 | 4 | 7 | black |
| 150 | 659 | 6,562 | 589 | 6 | 1 | 0 | 4 | 9 | black |
| 180 | 884 | 9,037 | 814 | 6 | 1 | 0 | 4 | 11 | black |

All presents `nonzero=0`, hash `0x7f2c361deb0f2325`.

### (a) Bound PSO set / Ms

```text
BOUND-PSO new pso=0x147dc0dbc00 stage=Vs vs=3035 ps=1983 distinct=1
BOUND-PSO new pso=0x14a769a5e30 stage=Vs vs=2619 ps=2873 distinct=2
BOUND-PSO new pso=0x14a769a9790 stage=Vs vs=4481 ps=3237 distinct=3
BOUND-PSO new pso=0x14ae1db9ac0 stage=Cs vs=0    ps=0    distinct=4
BOUND-PSO new pso=0x14a5a7b7b20 stage=Vs vs=4305 ps=3032 distinct=5
BOUND-PSO new pso=0x14a5bdcde60 stage=Vs vs=5441 ps=3032 distinct=6
```

**6 distinct bound PSOs, 5 Vs + 1 Cs, 0 Ms.** No growth beyond the default run's
6, and no Ms PSO is ever bound.

### (b) Mesh dispatch

`MESH-BIND=0`, `DrawMeshTasks=0`, `DispatchMesh=0` over the whole run. **No.**

### (c) Root constants

```text
ROOT-CONST new slot=1 dest=0 values=["00000000", "00000000"] all_zero=true distinct=1
```

**One distinct blob, all-zero.** No nonzero root constants appear.

### (d) Game State / present

`Game State: absent`; the present stays black (`nonzero=0`,
`hash=0x7f2c361deb0f2325`). **No.**

### XUser / XNetworking status the title reads

```text
XUSER query iid=01acd177-91f9-4763-a38e-ccbb55ce32e0
XUSER register-for-change first call -> token 1 (never fires: the user never changes)
XUSER add-async first call -> offline user
XUSER get-id first call
XNETWORK connectivity-hint n=1..10000 -> level None, initialized
```

The title adds the offline user and reads its id, but never calls
`XUserGetState` or `XUserCheckPrivilege`. It polls the XNetworking connectivity
hint ~10,000 times in 180 s (~55/s), always `level None, initialized`.

### Verdict: the three providers are NOT the gate

(a), (b), (c) and (d) are all **no**: the same 6 bound PSOs (0 Ms), no mesh
dispatch, one all-zero root blob, no `Game State`, black present. Serving
XUser/XGameSave/XNetworking changes nothing in the render state.

### Next candidate: the world/content stream

The title opens its RPFs and issues one DStorage request/status/submit
(`EnqueueRequest`, `EnqueueStatus`, `Submit`, `StatusArray.IsComplete`), but the
world render never binds an Ms PSO. The next candidate is the **content/world
streaming load** - the asset read that must complete before the Ms bind.

**The one probe:** a change-detected DStorage/asset-load trace for a bounded run
- every `EnqueueRequest`/`Submit`/`StatusArray.IsComplete` with its offset/bytes
and completion, plus the RPF/mount and stream counters. If no world-content
request is ever issued or it never completes, the next measurement is the
title's load-progress/state read.

Secondary walls observed in the same run: `MISSING-GAMEINPUT RegisterDeviceCallback`
(the input registration fails without VINPUT) and `MISSING-D3D12
CreateGraphicsPipelineStateX` / `ConsolePipeline` E_NOTIMPL (a console world-pipeline
path). They are alternatives to the content-stream candidate, not the provider.

No behaviour change beyond the three env gates; the change-detected logs are off
by default; no rendering/blend/present change; no runtime translation; game data
only in temp; one capture, no second GPU run; #500 draft. Device removal
`0x887a0005` = 0.

## Run 486: the content chain - archives open and shader reads complete, but no world/content read is issued

One 120 s default capture (no XUSER/XGAMESAVE/XNETWORKING, no VINPUT) with
`RIPTIDE_CONTENT_TRACE=1` only. 359 presents / 3,273 draws / 291 dispatches;
`Game State` absent; present black (`nonzero=0`, hash `0x7f2c361deb0f2325`);
device removal `0x887a0005` = 0.

### Chain table

| stage | observation |
|---|---|
| archives / mounts | **60 open lines**: 12 core RPFs (`appdata0`, `common`, `movies`, `shaders`, `anim`, `data`, `levels`, `navmeshes`, `packs`, `textures`, `audio`, `script`) + 48 `G:\.\data\ttdb\*.ttpf` world packs (ui, graphics, weapons, vehicles, peds, terrain, maps, interiors, props, lighting, platform, vfx, octa_imposters) and `pack\core_bvh4/core_licenses` |
| file reads / DStorage | **256+ `EnqueueRequest`** (cap 256): source_size 1,813-28,997 B, dest 65,536 B, compression `zlib`; offsets **274,192,320-276,177,728** (a ~2 MB range in one file); first-256 source total **1,868,568 B (1.87 MB)**, dest total **16,777,216 B**; largest request **28,997 B** |
| Submit | 256+ (cap 256); largest batch **3,677** commands |
| completion | 256+ `StatusArray.IsComplete`, **all `hr=0x00000000`** |
| resource creation | **5 `CreateCommittedResource`**: 4 × `dim=1 19680x1 fmt=0`, 1 × `dim=1 352x1 fmt=0`, all `at_present=0`; **no committed texture (dim=2/3)**; `CreatePlacedResourceX=30` (startup placed path), `CreateResource=0` |
| bind | `MESH-BIND=0`; no Ms PSO bound (the prior runs' 6 non-Ms PSOs) |

### Acceptance: (b) the world/content read is never issued

The archive/mount stage is present (60 opens, all at boot), the reads are issued
and the completions succeed (`hr=0x0`), so (a) and (c) do not hold. But the
DStorage reads are **shader-sized**: source 1.8-29 KB, dest 64 KB, offsets
274.2-276.2 MB (one shader range), first-256 total 1.87 MB, largest 29 KB. That
is a boot-size shader precompile, not a world stream. The 48 `ttdb_*` world packs
and the texture packs are **opened but never read**: every logged request's
offset is in the 274-276 MB range, not in the packs' small-offset ranges. The
committed resources are 5 buffers (`dim=1`), no texture; the placed textures are
the startup path.

So the first absent stage is the **world/content DStorage read** (b at the
content stage); if it were issued, the next missing stage would be (d) a world
texture created from it. The completions are healthy (not c), and the Ms bind is
later (e).

No behaviour change; `RIPTIDE_CONTENT_TRACE` is off by default; no
rendering/blend/present change; no runtime translation; game data only in temp;
one capture, no second GPU run; #500 draft. Device removal `0x887a0005` = 0.

## Run 487: uncapped aggregates - the title DOES read world content; the "world read never issued" conclusion is withdrawn

One 120 s default capture with `RIPTIDE_CONTENT_TRACE=1` (no providers, no
VINPUT); the aggregates are uncapped. 424 presents / 3,985 draws / 356
dispatches; `Game State` absent; present black (`0x7f2c361deb0f2325`); device
removal `0x887a0005` = 0.

### DStorage (uncapped, final tick)

```text
CONTENT-AGG enqueues=9767 source_bytes=407595832 dest_bytes=682015691 largest=18412913
off=[shader=434/2686968B small=989/27994315B mid=1163/54628316B other=7181/322286233B]
submits=344 max_batch=3677 complete=[ok=344 pending=9880793 err=0]
```

The 256-cap was hiding the run: the title issues **9,767 requests, 407.6 MB**
source, largest **18,412,913 B (18.4 MB)**. Only **434 requests / 2.7 MB** are in
the shader range (274.2-276.2 MB); **7,181 requests / 322.3 MB** are in the
"other" (?277 MB) range, plus **989 / 28.0 MB** small and **1,163 / 54.6 MB** mid.
All 344 status completions are `hr=0x0`; no errors.

### Plain file reads (`ReadFile`, bypassing DStorage)

**24,267 plain reads**, by path:

| path | reads | bytes |
|---|---|---|
| `G:\shaders.rpf` | 22,955 | 381,546,496 |
| `G:\movies.rpf` | 7 | 84,865,024 |
| `G:\data.rpf` | 388 | 12,574,720 |
| `G:\audio.rpf` | 552 | 4,538,368 |
| `G:\anim.rpf` | 49 | 2,088,960 |
| `G:\packs.rpf` | 41 | 1,818,624 |
| `G:\common.rpf` | 152 | 819,200 |
| `G:\.\data\ttdb\maps\ttdb_maps_0_7.ttpf` . `_5_7` | 2 each | ~0.39 MB each |

The world packs are read here too (the `ttdb_maps` range and the other `ttdb_*`
packs), so a world load is not invisible.

### Resource creation (every create path)

| path | count | detail |
|---|---|---|
| `CreateCommittedResource` | **30** | 2 × `dim=3 3840x2160 fmt=28` (textures); buffers `19680x1`×4, `768x1`×4, `98304`, `245760`, `352`, `115200` (541,408 B of buffer widths) |
| `D3D12-RESOURCE request` (on-demand placed) | **7,275** | 1,682 textures: 110× `dim=4 17x17x17 fmt=10`, 77× `512x512 fmt=53`, 76× `128x128x6 fmt=53`, 76× `256x256x3 fmt=53`, 32× `64x64 fmt=50`, 26× `1024x1024 fmt=53`, . ; dim=1 buffer widths sum **1,117,911,030 B** |
| `CreatePlacedResourceX` literal call log | 30 | only the view-triggered path; the on-demand path above is the bulk |

So the earlier "35 resources" was **wrong**: the count came from the capped
`CONTENT resource` (5) plus the literal `CreatePlacedResourceX` lines (30). The
real total is **7,305 resources** (7,275 on-demand placed + 30 committed),
including **1,684 textures**. The 60,735 number is **PSOs (shader pipelines)**,
not resources; the placed path (`D3D12-RESOURCE request`) is the one logged
separately. The ratio is not a contradiction.

### Acceptance

**Yes - the title ever issues reads in world-pack offset ranges.** The previous
"world read never issued" conclusion is **withdrawn**: DStorage alone reads
407.6 MB (322.3 MB in the ?277 MB range, largest 18.4 MB), and the plain
`ReadFile` path reads the world packs (`ttdb_*`, `data.rpf` 12.6 MB, `movies.rpf`
84.9 MB, `audio.rpf` 4.5 MB). The content chain is active from archives through
reads, completions and 7,305 resources (1,684 textures). The remaining gate is
later in the chain: the content reaches resources but **no Ms PSO is bound and no
mesh dispatch is issued** - the world/scene bind is the stage that never starts.

No behaviour change; `RIPTIDE_CONTENT_TRACE` is off by default; no
rendering/blend/present change; no runtime translation; game data only in temp;
one capture, no second GPU run; #500 draft. Device removal `0x887a0005` = 0.

## Run 488: late-window census - content is active; the title hammers `QAPI.Query`, never binds Ms, and the post-read call is a clean fence poll

The withdrawn conclusion is recorded first (Run 487, commit `083bf99`): the
uncapped aggregates show **9,767 DStorage enqueues / 407.6 MB, 24,267 plain
`ReadFile` reads, 7,305 resources (including 1,684 textures), largest request
18.4 MB**. Content streaming is active; only the world bind never starts.

One 120 s default capture with `RIPTIDE_CENSUS=1` (off by default). 408 presents
/ 3,763 draws; `Game State` absent; device removal `0x887a0005` = 0. The census
thread snapshots at t=60/70/110/120; the **t=120 snapshot raced the 120 s kill**
(not emitted), so window B is shown as the 110 s cumulative plus the 70?110
delta and the final report.

### Window A (60..70 s) - top 15 delta

```text
QAPI.Query +702
ProbeSlot +15  BarrierGroup +15  WriteValue64 +10
Bind.Vs +9  OMSetRenderTargets +9  SetPipelineState +9  SetGraphicsRootSignature +9  DrawInstanced +9
SetDescriptorHeaps +7  SetGraphicsRootDescriptorTable +6  IASetPrimitiveTopology +6  Close +6  IASetVertexBuffers +6  Reset +5
```

Distinct slots in A (delta>0): `BarrierGroup, Bind.Vs, ClearRenderTargetView,
Close, DrawInstanced, IASetIndexBuffer, IASetPrimitiveTopology,
IASetVertexBuffers, IgnoredState, OMSetBlendFactor, OMSetRenderTargets,
OMSetStencilRef, Present, ProbeSlot, QAPI.Query, Reset, RSSetScissorRects,
RSSetViewports, SetDescriptorHeaps, SetGraphicsRootDescriptorTable,
SetGraphicsRootShaderResourceView, SetGraphicsRootSignature, SetPipelineState,
WaitValue64, WriteValue32, WriteValue64`.

### Late window (70..110 s, B proxy) - top 20 delta

```text
QAPI.Query +2773
SetGraphicsRootDescriptorTable +2529  IASetVertexBuffers +2529
DrawIndexedInstanced +1996
BarrierGroup +1601  ProbeSlot +1334  SetDescriptorHeaps +1334  SetPipelineState +1320
Reset +1067  WriteValue64 +1066  Close +1066  Bind.Vs +1053  SetGraphicsRootSignature +1053
IASetPrimitiveTopology +1039  WriteValue32 +801  DrawInstanced +800  OMSetRenderTargets +800
IASetIndexBuffer +772  SetComputeRootDescriptorTable +534  ClearRenderTargetView +267
```

Distinct slots in 70..110 (delta>0): the A set plus `Bind.Cs, Dispatch,
DrawIndexedInstanced, Fence.GetCompletedValue, SetComputeRootDescriptorTable,
SetComputeRootSignature, SetGraphicsRoot32BitConstants, SyncTopOfPipeX`.
`Present` at t=110 = 340, final 408 -> **68 presents in 110..120**; the list draws
at t=110 = 3,016, final stream draws 3,763 -> **~747 in 110..120**.

### Window-B specific counts (t=110 cumulative)

| counter | value |
|---|---|
| `Bind.Ms` | **0** |
| `Bind.Ps` | **0** |
| `Bind.Vs` | 1,273 |
| `Bind.Cs` | 267 |
| `DrawMeshTasks` | **0** |
| `DispatchMesh` | **0** |
| `Queue.Wait` | **0** |
| `Fence.GetCompletedValue` | **1** |
| `Fence.SetEventOnCompletion` | 0 |
| `Sleep` / `WaitForSingleObject` | 0 / 0 (host-forwarded, not intercepted) |
| `SetPipelineState` | 1,540 |
| `DrawIndexedInstanced` | 1,996 |
| `DrawInstanced` | 1,020 |
| `ClearRenderTargetView` | 342 |
| `Present` | 340 |

### Acceptance

- **(a) The hammered call in the late window is `QAPI.Query` (+2,773 in 70..110;
  6,936 at t=110)**, followed by the per-draw descriptor/vertex sets and
  `DrawIndexedInstanced` (+1,996). The **wait is not hammered**: the only D3D
  fence call is **one** `Fence.GetCompletedValue` (value 426); `Queue.Wait` is
  **never called** (0). A host `Sleep`/`WaitForSingleObject` would be invisible
  (not intercepted).
- **(b) The world-path calls that never appear: `Bind.Ms` = 0,
  `DrawMeshTasks` = 0, `DispatchMesh` = 0.** The 2,930 Ms PSOs are never bound and
  no mesh dispatch is issued; the scene is drawn only with `Bind.Vs` /
  `DrawIndexedInstanced`.
- **(c) The first call after the last content read is `Fence.GetCompletedValue`,
  args=fence, ret=`value=426`**, 18,765 ms after the last read
  (`last_read_ms=74964`, first at 93.7 s). **No error**: it returns a completed
  fence value, not E_NOTIMPL/NOT_SUPPORTED. `Queue.Wait` (which returns
  E_NOTIMPL) is never called, so that shim gap is not exercised here.

No fix; `RIPTIDE_CENSUS` is off by default; no rendering/blend/present change; no
runtime translation; game data only in temp; one capture, no second GPU run;
#500 draft. Device removal `0x887a0005` = 0.

## Run 489: XNetworking level=internet - 98.02% of the QAPI poll, the poll rate is unchanged, and the world pass still does not start

Added one off-by-default knob, TDD'd: `RIPTIDE_XNETWORK_LEVEL=internet|local`
makes the XNetworking connectivity hint report that level (`internet=3`,
`local=2`) with `initialized=1`; absent keeps the default `None=1`. The mapping
test `the_connectivity_level_maps_the_knob` pins `None=1`, `internet=3`,
`local=2`, `INTERNET=3`, `bogus=1`.

One 120 s capture with `RIPTIDE_XUSER=1`, `RIPTIDE_XNETWORKING=1`,
`RIPTIDE_XNETWORK_LEVEL=internet`, `RIPTIDE_CENSUS=1`,
`RIPTIDE_STATE_TRACE=1`; no VINPUT, no CONTENT_TRACE, XGAMESAVE off. 412
presents / 3,784 draws; device removal `0x887a0005` = 0. The hint log confirms
`XNETWORK connectivity-hint n=... -> level 3, initialized`.

### Per-provider QAPI at t=118 (late window sample)

| provider | GUID | count | share |
|---|---|---|---|
| `QAPI.XNetworking` | `37e56907-.` / `bf2346b2-.` | **7,520** | **98.02%** |
| `QAPI.XUser` | `01acd177-.` | 82 | 1.07% |
| `QAPI.Other` | various | 67 | 0.87% |
| `QAPI.XSystem` | - | 2 | 0.03% |
| `QAPI.XGameSave` | `704c3f58-.` | 1 | 0.01% |
| total `QAPI.Query` | - | **7,672** | 100% |

### Before / after the level change (70..110 s QAPI delta)

| run | hint | 70..110 QAPI delta | 70..118 |
|---|---|---|---|
| Run 488 (default, None) | level 1 | **+2,773** | - |
| Run 489 (internet) | level 3 | **+2,820** | +3,378 |

The rate is unchanged within ~2 %; the hint value does not change how often the
title polls the provider (the hint count also crosses 7,000).

### The same render counters

- distinct bound PSOs: **6** (Vs 3035/2619/4481/4305/5441 + 1 Cs) - identical set.
- `Bind.Ms` = **0**; `Bind.Vs` = 1,534; `Bind.Cs` = 329.
- `DrawMeshTasks` / `DispatchMesh` = **absent** (`Dispatch` = 329 is the compute
  dispatch, not mesh).
- root constants: **1** distinct blob `slot=1 [00000000,00000000] all_zero=true`.
- `Game State` absent; `presents=412`, `draws=3784`; present `nonzero=0`,
  `hash=0x7f2c361deb0f2325`; device removal 0.
- first call after the last content read: `Fence.GetCompletedValue`, `value=426`
  (no error), 17.6 s after the last read.

### Acceptance

- **(a) The QAPI poll is the XNetworking provider query - 98.02% share** (7,520
  of 7,672 at t=118); the hint itself is called 7,000+ times.
- **(b) Changing the level to internet does *not* change the poll rate:**
  +2,820 vs +2,773 over 70..110 s (~2 %).
- **(c) The world pass does not start and the present stays black:** `Bind.Ms=0`,
  no `DrawMeshTasks`/`DispatchMesh`, 6 bound PSOs, zero root constants,
  `Game State` absent, same black hash.

**The poll is not the gate.** The level answer (None vs internet) changes
nothing. The next candidate is the **XNetworking vtable slot `0x20` (32)**: the
log shows `runtime method not implemented area="XNetworking" slot=0x20`, while
our vtable is **21 slots (0-20)** - the console interface is longer, so that call
is unimplemented/out of range. The one bounded probe is a **per-slot XNetworking
vtable census** (slot + HRESULT, change-detected) over one 60-120 s run, to
confirm which slots beyond 20 the title calls and how often.

(The late `MISSING-QAPI provider=704c3f58. iid=1bfff3af.` is XGameSave, which
was deliberately off in this run; Run 485 with XGAMESAVE on had the same
pre-content state, so it is not the gate.)

No fix; the knob and diagnostics are off by default; no rendering/blend/present
change; no runtime translation; game data only in temp; one capture, no second
GPU run; #500 draft. Device removal `0x887a0005` = 0.

## Run 490: XNetworking slot 4 (byte offset 0x20) is `QueryPreferredLocalUdpMultiplayerPortAsync` - now S_OK; the poll and the world are unchanged

### The slot is 4, not 32

The loader's `missing` helper logs `slot = SLOT * 8`, so `slot=0x20` (32) is
the **byte offset** of vtable **index 4**. The reference `kNetworkingVtable`
(the mandy shim, 21 slots) is:

```text
3  XNetworkingQueryPreferredLocalUdpMultiplayerPort
4  XNetworkingQueryPreferredLocalUdpMultiplayerPortAsync      <- 0x20
5  XNetworkingQueryPreferredLocalUdpMultiplayerPortAsyncResult
...
15 XNetworkingGetConnectivityHint
16 XNetworkingRegisterConnectivityHintChanged
...
20 XNetworkingQueryStatistics
```

The console interface really has **21 slots (0-20)**; the title calls **index 4
(byte offset 0x20)** and **index 15** (the hint), and no slots 21+.

### What was implemented (slot 4 + its result complement, slot 5)

The reference answers the port query offline with a failed async: slot 4
schedules `XAsyncRun(work -> ERROR_NETWORK_UNREACHABLE)`; slot 5 writes port 0
and returns `XAsyncGetStatus`. Our HLE now does the same
(`XAsyncRun` with a work returning `E_NETWORK_UNREACHABLE`, slot 5 `port=0` +
`XAsyncGetStatus`), TDD'd by
`the_port_async_fails_offline_and_the_result_is_zero`; still behind
`RIPTIDE_XNETWORKING`; slot 15 and the level knob untouched.

### Per-slot census: before / after

| slot | method | before (Run 489) | after (Run 490) |
|---|---|---|---|
| 4 (0x20) | `QueryPreferredLocalUdpMultiplayerPortAsync` | **E_NOTIMPL** (1 `missing` line) | **S_OK**, `XNET.PortAsync=1`, `port-async hr=0x0` |
| 5 | `...AsyncResult` | not called | **not called** (no `XNET.PortResult`) |
| 15 | `GetConnectivityHint` | called ~7,000× | **`XNET.Hint=7,469`** |
| 3 | `QueryPreferredLocalUdpMultiplayerPort` | not called | **not called** (no `XNET.Port`) |
| 8-14 | security/certificate | not called | **not called** (no `XNET.Fail`) |

`runtime method not implemented` count in Run 490: **0** (was 1 in Run 489).

### One 120 s capture (XUSER=1, XNETWORKING=1, `RIPTIDE_XNETWORK_LEVEL=internet`, census + state trace)

419 presents / 3,885 draws; `Game State` absent; device removal `0x887a0005` = 0.

- QAPI at t=118: `QAPI.Query=7,623`, `QAPI.XNetworking=7,470` (98.0%) - the
  previous run was 7,520, i.e. the **poll rate is unchanged**.
- Render counters unchanged: **6** bound PSOs (Vs 3035/2619/4481/4305/5441 + 1
  Cs); **`Bind.Ms=0`** (`Bind.Vs=1,557`, `Bind.Cs=338`); **no
  `DrawMeshTasks`/`DispatchMesh`** (`Dispatch=338` compute); root constants
  **1** all-zero blob; present `nonzero=0`, `hash=0x7f2c361deb0f2325`.

### Acceptance

- **Slot/method:** slot 4 (byte offset 0x20),
  `XNetworkingQueryPreferredLocalUdpMultiplayerPortAsync`; **call count 1,
  HRESULT E_NOTIMPL ? S_OK** (the failed async is scheduled). Its result slot 5
  was never called.
- **The poll rate does not change:** `QAPI.XNetworking` 7,470 vs 7,520 (98.0%
  both); the title keeps fetching the provider + hint each frame.
- **The world pass does not start:** `Bind.Ms=0`, no mesh dispatch, zero root
  constants, `Game State` absent, same black present.

**The provider surface is not the gate.** The next candidate is the world
pipeline, not the network: the startup log still shows
`MISSING-D3D12 Device.CreateGraphicsPipelineStateX` and
`Device.ConsolePipeline console machine code` returning E_NOTIMPL. The one
bounded probe is a one-shot trace of `CreateGraphicsPipelineStateX` /
`ConsolePipeline` (descriptor, subobjects, caller, return) to see what world
pipeline the title asks for and whether that E_NOTIMPL is the gate.

No rendering change; the new slot is behind `RIPTIDE_XNETWORKING`; diagnostics
off by default; no runtime translation; game data only in temp; one capture, no
second GPU run; #500 draft. Device removal `0x887a0005` = 0.

## Run 491: the pipeline-creation E_NOTIMPL classes - 25,450 slot-57 graphics + 2,689 slot-67 console calls; the 2,930 Ms scene PSOs are created and none fails

Instrument added, off by default (`RIPTIDE_PIPE_CENSUS=1`): every call that
returns `E_NOTIMPL` from `Device.CreateGraphicsPipelineStateX` and
`Device.ConsolePipeline` is counted under a key
`method|stage|shader-hash|pairs=<n>`; the ticks at t=60/70/110/118 print the
totals per method and stage plus the top 12 variants with their caller.
Measurement only: no return, descriptor or code path changed. TDD
`the_pipe_census_names_method_stage_shader_and_pairs` pins the key and the
stage labels.

One 120 s default capture (no providers, no VINPUT;
`RIPTIDE_CENSUS=1 RIPTIDE_PIPE_CENSUS=1`): 404 presents / 3,424 draws; device
removal `0x887a0005` = **0**; present `nonzero=0`, `hash=0x7f2c361deb0f2325`;
`Game State` absent. `QAPI.Query=7,396`, `QAPI.XNetworking=7,345` - the title
still polls its network provider with our shims off (it gets `NOT_SUPPORTED`),
so the poll is independent of the provider knobs.

### (1) Calls that return E_NOTIMPL

| method (slot) | calls | distinct variants | stage breakdown | subobjects | caller |
|---|---|---|---|---|---|
| `Device.CreateGraphicsPipelineStateX` (57, `0x1c8`) | **25,450** | 10,277 | **Vs+Ps 13,364**, **Vs 10,726**, Ps 24, unknown 1,336 | 7 pairs | `game_scarlett_master.exe+0x247757e` |
| `Device.ConsolePipeline` (67, `0x218`) | **2,689** | 2,680 | **Cs 1,214**, unclassified 1,475 | 4 pairs | `game_scarlett_master.exe+0x24800db` |

Slot 57 shader hashes (blake3 of the pair code), top variants (18 calls each):
`vs=0048f0978d2d55d2,ps=3a34d8275ed46fc0`,
`vs=0107fab0d483fa04,ps=04a53537702c1924`, . (10,277 distinct pairs). Slot 67:
1,211 distinct Cs pack keys, each requested 1-3 times; the other 1,475 calls
fail with `FSSM/XBCH native program has no vertex, pixel, compute or mesh
stage` (a native stage outside Vs/Ps/Cs/Ms; no container key is printed).

Both classes are frozen by t=60 (the t=60 and t=118 ticks are identical): this
is a **startup preload**, not a per-frame retry. The `D3D12-PSO graphics slot57
no match` sample (5 lines, `call<=8`) is `vs=false ps=false` - the slot-57 code
is not a window of the last created stream container.

The census's own `caller=` field read `0x0`: `thunks::caller()` captured only
4 frames and the census adds two. The per-method callers above come from the
same capture's `MISSING-D3D12` lines and the eight sampled slot-67 lines (all
identical per method). The helper now captures 8 frames; no behaviour change
for existing callers.

### (2) Correlation

| class | count | created? |
|---|---|---|
| `stage=Ms` graphics PSOs (slot 86 stream) | **2,930** | **created**, 0 failures |
| `stage=Vs` graphics PSOs (slot 86 stream) | **55,081** | **created**, 0 failures |
| `D3D12-PSO graphics failed` | **0** | - |
| 18 `native_refused` (`SHADER-PREPARE native console`, slot 62 `CreateComputePipelineStateX`, all **Cs**) | **18** | refused |
| slot-57 graphics refusals | 25,450 | never created |
| slot-67 console refusals (Cs 1,214 + unclassified-stage 1,475) | 2,689 | never created |

- The 18 `CreateComputePipelineStateX` refusals and the 1,211 slot-67 Cs
  containers are **disjoint**: intersection of the pack keys = **0**.
- None of the 28,139 refused calls is one of the 2,930 Ms or 55,081 Vs created
  pipelines: those go through the slot-86 stream path and never fail.
- Answer: the failures are a **class of pipeline never created at all** - the
  slot-57 preload matrix and the slot-67 console pipelines - not the 18
  `native_refused` (disjoint) and not the created Ms/Vs set.

### (3) Acceptance

Failing classes and counts: **25,450** slot-57 graphics calls (Vs+Ps 13,364,
Vs 10,726, Ps 24, unknown 1,336) and **2,689** slot-67 console calls (Cs 1,214,
unclassified native stage 1,475), plus the separate 18 Cs
`CreateComputePipelineStateX` refusals.

**The world/scene mesh pipeline is not among the failures.** The Ms class is
created: 2,930 Ms PSOs, 0 `D3D12-PSO graphics failed`. Creation therefore does
not explain `Bind.Ms=0`; the title can create the pipeline it would bind and
still never binds it. The refused slot-57 class is distinct from the last
created stream container in every sampled call (5/5 `vs=false ps=false`), and
its 10,277 pairs are not the Ms set; the only unclassified refusals (1,475
console programs with a native stage outside Vs/Ps/Cs/Ms) were not dumped, so
they cannot be attributed to the scene from this run.

Next candidate: **the bind/submission itself** - why 2,930 created Ms PSOs
never reach `SetPipelineState`. One bounded probe: a state-trace run for the
first 30 s that records every `SetPipelineState` with the PSO stage and the
caller, and the first `Draw*` on the scene list, to see whether the scene
command list is submitted at all.

No rendering change; no console pipeline path; no runtime translation; game
data only in temp; one capture, no second GPU run; diagnostics off by default;
#500 draft. Device removal `0x887a0005` = 0.

## Run 492: the slot-57 corpus is finite (11,331 unique shaders / 10,277 pipelines) and the existing translator cannot consume any of it

### Capture

One 120 s default capture (no providers, no VINPUT) with a new bounded gate,
`RIPTIDE_PSO57_UNIQUE_DUMP=<dir>`: the first sight of a six-packet record is
written once as `<hash>.rec` (u32 pair count, six u64 lengths, then the pairs),
never one per pipeline. `RIPTIDE_PIPE_CENSUS_OUT` wrote the per-variant call
table at each tick, and the census ticks moved to 30/60/90/118 s.

Corpus growth (slot-57 variant = `vs hash, ps hash, pairs=7`):

| tick | calls | variants | Vs+Ps | Vs | Ps | unknown |
|---|---|---|---|---|---|---|
| 30 s | 23,384 | 8,889 | 12,699 | 9,489 | 14 | 1,182 |
| 60 s | 25,450 | **10,277** | 13,364 | 10,726 | 24 | 1,336 |
| 90 s | 25,450 | 10,277 | 13,364 | 10,726 | 24 | 1,336 |
| 118 s | 25,450 | 10,277 | 13,364 | 10,726 | 24 | 1,336 |

The corpus **plateaus by 60 s** and stops there; the earlier "does not plateau"
(Run 449) was measured at 13,340 calls, before this plateau. The call/variant
numbers are identical to the pack-valid Run 491, so the pack mismatch below did
not change the slot-57 corpus.

Caveat, stated plainly: this build could not be linked against the pack's
translator fingerprint. The pack (`riptide-native-wave32-gfx143-stream-psms2.hsh`,
12/04 21:48) was built from an uncommitted translator tree; the surviving
pinned rlib is not reproducible from the commits, so the capture ran with
`translated=absent` / 0 graphics PSOs (`presents=429`, `draws=0`,
`native_refused=2682`, present `nonzero=0`, device removal 0). The slot-57
records are unaffected: the same 25,450 calls / 10,277 variants appear in Run
491, and every call is before t=60.

### (2) Offline corpus and coverage

| number | value |
|---|---|
| unique six-packet records | **25,208** |
| unique shaders (by code hash) | **11,331** - **Vs 9,991**, **Ps 1,340**, Ms 0, Cs 0, unknown 0 |
| unique pipeline variants (`vs,ps` pair) | **10,277** (25,208 by full six-packet state/metadata) |
| records without a VS program | 1,317 |
| records without a PS program (depth-only/shadow) | 11,833 |
| unique code bytes | **100,332,416** (VS 96,631,616 / PS 3,700,800) |
| VS code size | median 4,928 B, max 51,328 B |
| PS code size | median 1,600 B, max 26,432 B |
| **translated** | **0** |
| **refused** | **11,331 unique shaders (28,072 unique state+code attempts)**, one reason: *not the FSPX kind-7 form* (100 %) |
| existing stream programs | 8,600 distinct code hashes from 24,891 containers (0 parse failures) |
| already covered | **0** (VS 0/9,991, PS 0/1,340) - all 11,331 are **new** |

The refusal is upstream of the GFX10 translator: the existing assembler
`native::fspx_from_packets` is the slot-67 **four-packet v1** form (kind 0/1/6/7),
while the slot-57 record's metadata is the **version-2** 16-byte-header form
(Run 435/437). Every assembled FSPX fails `FSPX code size disagrees` before
translation, so the code-level classes (wave64, group>32, unsupported opcode)
cannot be measured yet. The 0-coverage result matches Run 427's decompressed
search of the 24,891 containers (record 01 = 0 hits) and extends it to the whole
unique set.

### (3) Acceptance

- **Unique shaders: 11,331** (Vs 9,991 + Ps 1,340). **Unique pipelines:
  10,277.** **Translated: 0.** **Refused: 11,331 (28,072 attempts), grouped:
  `not the FSPX kind-7 form` = 11,331.**
- **An AOT pack over the full observed corpus is not feasible under the
  no-runtime-translation rule with the existing tooling**, because the blocker
  is not a translator refusal: none of the 11,331 shaders has a container the
  offline translator accepts. The corpus itself is finite and size-feasible
  (~100 MB of unique console code; the current pack is 661 MB), and none of it
  is already covered by the stream pack.
- **Remaining work:** (1) the graphics-native FSSM assembler for the six-packet
  form - pair0 state + pair1 signature + v2 metadata (pair3/pair5) + code
  (pair2/pair4) to FSSM/ACCC; the v2 metadata decoder already exists (Run 437),
  the packet map is measured (Runs 435/436); (2) then translate the **11,331**
  unique shaders (9,991 Vs, 1,340 Ps) and group the translator's own refusals.
  Until (1) exists, no code-level refusal class can be quantified.

No rendering change; no runtime translation; no new runtime path; game data
only in temp; one capture window; diagnostics off by default; #500 draft.
Device removal `0x887a0005` = 0.

## Run 493: one slot-57 pair assembles to FSSM offline, translates, and validates; the rest refuse on signatures, not framing

**Corpus verdict first (Run 492, restated).** 11,331 unique shaders (Vs 9,991,
Ps 1,340) and 10,277 distinct `(vs,ps)` pipeline variants from 25,208 unique
six-packet records, flat after 60 s, 100,332,416 bytes of unique code. The
four-packet FSPX assembler translated 0 - every record refused with `FSPX code
size disagrees` (not the FSPX kind-7 form). 0 of 11,331 were in the 8,600
programs of the 24,891 existing stream containers.

**This run (offline only, no capture).** `native::assemble_slot57` builds the
container from the six packets: FSSM (code at its measured record, empty root
layout/used tables, empty stage data, wave/VGPR options) -> XBCH ->
DXIL/XDAT -> a DXBC with `DXIL`, `HASH` and the version-2 metadata verbatim in
`SP57`. Two records from the Run 492 temp dump, one stage each:

| stage | record | code hash | assembled | translator | validator |
|---|---|---|---|---|---|
| Vs | `0009cb617bc76511` | `2f316e1c2772b7d7` | **851 B** | **Ok**, stage **Vs**, DXIL 1,456 B | DXC v1.10.2611 **succeeded** |
| Ps | `004192231dd73fd8` | `97b27b841290a0d5` | **876 B** | **Ok**, stage **Ps**, DXIL 1,352 B | DXC v1.10.2611 **succeeded** |

- **Code-hash equality:** the parsed FSSM program's code hashes equal the input
  pair2 (VS) and pair4 (PS) bytes; asserted with `blake3` in the round-trip test.
- **Metadata:** `HASH` equals the stage blob's `0x43` digest; `SP57` decodes
  back byte-for-byte to the same resources/views/hash (asserted).
- **Stage:** `translate` returns `Vs` for pair2 and `Ps` for pair4.
- **Host validation:** the existing `tools/dxil-validate.ps1` (pinned DXC
  v1.10.2611, `dxv.exe`) ran on both translated DXIL blobs with no GPU and
  reported `Validation succeeded` (exit 0). This is stronger than translator
  acceptance.

**Two corrections found and fixed under test.**

1. `graphics_metadata_v2` required the header word at `+0x08` to be `0x76`.
   The corpus carries `0x36, 0x46, 0x66, 0x76, 0x86, ...` (every observed value
   has low nibble 6). The word's meaning is unknown and nothing reads it; it is
   now read and ignored (`graphics_metadata_v2_accepts_a_header_word_other_than_0x76`).
2. A guessed FSSM root layout/used table (v2 `register` -> base register,
   `dwords` -> user SGPRs, resources -> used entries) **changed the
   translation**: 0 of 4,000 records translated with it, against 3 of 220 VS
   and 3 of 70 PS with empty tables. The tables are now written with count 0 and
   the raw metadata is carried in `SP57`; the wrong mapping is not kept.

**What still refuses, and why.** With empty tables, a program that addresses a
root parameter or reads an undeclared signature refuses with the translator's
own named error, e.g. `GFX10 code at 0x40: an address in an SGPR that is no
root parameter is not supported`. The rate is 3/220 VS and 3/70 PS on records
whose metadata decodes; the remaining work is the signature mapping (pair1
input layout + pair0 state), not container framing. The plan doc
`docs/plans/slot57-fssm-assembly.md` lists every field as known, guessed,
unknown, and its failure mode.

Tests: the two `#[ignore]` record tests plus the round-trip test (read
`RIPTIDE_SLOT57_VS_RECORD` / `RIPTIDE_SLOT57_PS_RECORD`, dumps in temp), and two
hermetic tests (undecodable metadata names its offset/size/record hash; the
metadata header word relaxation). `riptide-shader` 188 tests pass, the record
tests pass with the env, fmt clean, clippy clean.

No runtime translation, no runtime path, no pack change; dumps stay in temp; one
shader pair only; diagnostics off by default; #500 draft. No GPU run this turn.

## Run 494: the root layout from the v2 records lifts Ps 6/100 -> 14/100; the omitted root descriptor is the exact unknown

**Pair result first (Run 493, restated).** Vs `0009cb617bc76511` -> 851 B
container -> translator `Ok` stage Vs (DXIL 1,456 B) -> DXC validator
succeeded; Ps `004192231dd73fd8` -> 876 B -> `Ok` stage Ps (DXIL 1,352 B) ->
validator succeeded. Two corrections from that run stand: the metadata header
word at `+0x08` is not the constant `0x76` (the corpus has `0x36, 0x46, 0x66,
0x76, 0x86, ...`; read and ignored), and a guessed FSSM root/used mapping
broke translation (0/4,000).

**This run: the root layout, derived, not guessed.** The translator's
`Tracer::param_of` maps an SGPR input to a root parameter by
`user_data..user_data + sgprs`, so the layout must state, per `0x41` record,
the root type and the width of its user-SGPR range. The width follows the root
type's own definition (`RootType` in `native.rs`): a table or heap is the
32-bit heap address (1), a descriptor the 64-bit address (2), root constants
one per dword (`dwords`), an immediate sampler none (it lives in the root
signature). The whole corpus' `0x41` records use only root types `3` (290,249),
`4` (40,370), `0` (15,638) and `1` (549) - no unknown type. The layout entry
also carries `user_data`, `slot`, `table_offset` and `base_register` from the
record.

`slot57_sgprs` implements the width; an unknown root type returns
`Slot57Unknown` naming `root parameter SGPR count (0x41 root type N)`, the
packet offset (`+0x38`/`+0x58`), the in-packet record offset
(`0x10 + 32*index + 5`) and the record hash. Tests:
`the_root_layout_sgpr_count_follows_the_root_type` and
`an_unknown_root_type_names_the_packet_offset`. The used table stays empty: the
v2 fields after the table offset are the register and view dimension, not the
FSSM lower bound/stride, and writing them changed the translation.

**Bounded sample (first 250 unique Vs, 100 unique Ps; sorted by record name;
a program and decodable metadata).**

| stage | empty tables | root layout from 0x41 | change |
|---|---|---|---|
| Vs | 3/250 (1.2 %) | **3/250 (1.2 %)** | none; the formerly "no root parameter" shaders now hit `two computed terms` |
| Ps | 6/100 (6.0 %) | **14/100 (14.0 %)** | **2.3x**, 8 more translate, all reading root parameters |

Top refusals after (exact messages, counts):

| stage | message | count |
|---|---|---|
| Vs | `GFX10 code at 0x3c: an address with two computed terms is not supported` | 36 |
| Vs | `GFX10 code at 0x58: an address with two computed terms is not supported` | 10 |
| Vs | `GFX10 code at 0x60: an address with two computed terms is not supported` | 10 |
| Ps | `GFX10 code at 0x48: an address in an SGPR that is no root parameter is not supported` | 70 |
| Ps | `GFX10 code at 0x1c8: a hardware SGPR input is not supported` | 4 |
| Ps | `GFX10 code at 0xa8: an address with two computed terms is not supported` | 3 |

**The exact field still unknown.** The Ps top refusal is a 64-bit root
descriptor in user SGPRs 0:1 that no `0x41` record names. Record
`008016ddcc47b045`: the Ps code loads from `s[0:1]`
(`0x30 s_mov_b64 s[12:13], s[0:1]`, `0x48 s_load_dwordx4 s[12:15], s[12:13],
null`) while its `pair5` has one `0x41` record naming user 8 only (`kind=2`,
root=3, table=8, reg=1, dwords=4, user=8, slot=0). The root descriptor's
user-SGPR assignment is not in the six packets; it is not filled with a
plausible value. This is the next slice (state blob or root signature decode),
not a register guess.

**Acceptance shader that addresses a root parameter.** Ps record
`001ec4d603bcb2f8`, code `ff84fb3bcfe7aea9`: with empty tables refused at
`GFX10 code at 0x34: an address in an SGPR that is no root parameter`; with
the layout it translates (`Ok`, stage Ps, `user_data` 12 dwords, DXIL 1,636 B),
and `tools/dxil-validate.ps1` reports `Validation succeeded` (DXC v1.10.2611,
exit 0).

No runtime translation; no runtime path; no pack change; dumps in temp; one
sampled 250/100, not the full 11,331; diagnostics off by default; #500 draft.

## Counters

- pso=60676
- removed=absent
- presents=123
- draws=370
- SetPipelineState=437
- translated=2671
- native_refused=18
- plane_passes=48
- depth_twins=315
- depth_twin_syncs=312
- av=+0x13360a3