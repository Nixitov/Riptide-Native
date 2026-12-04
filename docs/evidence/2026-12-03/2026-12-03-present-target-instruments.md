`	ext
command: target\release\examples\run.exe --exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe --cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-wall-142\cache --runner-hash A71CB6FDC6EE073448EB0202675E6459C599B8D6E939624AAF8119DCE1FCD7C4
date: 2026-12-03
host: Windows, NVIDIA RTX 5070, real D3D12 device (RIPTIDE_D3D12_REAL=1)
result: exit 3221225477 (0xC0000005); presents=74 draws=223 pso=60145; terminal is the #88 memset(NULL,0,0x3ffc0).
```n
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

## Run 143h/i: the #88 record expects a console GPU VA

**Who writes the slot.** `0x2913480 mov [rsi+0x10], rax` writes `0x76b4260`
from `0x4fd2940`. The getter calls `0x4fd2980`, which calls the
`ResourceObject` vtable slot 11 (`0x58` = `resource_gpu_address`) on the mapped
value `[[record]+8]+0x20`, then translates the result through the GPU/CPU base
pair (`0x9e3dad0`, `0x9e3dac8`, `0x9e3dac0`).

**The object (run 143h).** SLOT-WRITE #7: `rdx=0x20bcba322a0`, object
`vtable=0x7ff7b9cb19d8` (the loader's `ResourceObject`). Fields:
`title_address=0xd1ee10000`, `gpu_address=0`, desc `dimension=3 width=256
height=256 format=41 layout=0x100 flags=0x300005`, `host=0x20ce76ddd10`,
`device=0x208ce9581b0`. It is the 256x256 texture from the last
`D3D12-RESOURCE` lines, so `GetGPUVirtualAddress` is 0 (a texture has no host
GPU VA). The getter returns 0, the store writes 0, and `0x5ebea10` calls
`memset(NULL, 0, 0x3ffc0)`.

**What the getter expects.** `0x4fd2940` translates a console GPU VA to a CPU
pointer: `rax = GetGPUVirtualAddress(object)`; if `[0x9e3dad0] <= rax <
[0x9e3dad0]+[0x9e3dac8]`, it returns `rax - base + [0x9e3dac0]`. A console VA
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

## Counters

- presents=74
- draws=223
- SetPipelineState=249
- translated=2671
- native_refused=18
- pso=60145