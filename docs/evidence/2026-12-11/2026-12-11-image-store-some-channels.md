# A store of some image channels reads the texel back

## Where the failing containers are

One pass over `pack-new-16-merge.log` (the NVIDIA merge, `VICTORY_VIEW_HEAP_LIMIT=999999`)
gives the reasons below, by distinct container (each failing container is logged twice,
once per code line, so the message count is twice the container count):

| Distinct containers | Reason |
|---:|---|
| 1012 | a descriptor changed after loading |
| 249 | an image store of some channels |
| 241 | a descriptor outside the heaps |
| 135 | a structured buffer of unknown stride |
| 61 | a lane mask exchanged where not every lane runs |
| 58 | a typed buffer store of some channels or at an offset |
| 57 | a lane mask whose lanes depend on its own value |
| 49 | the thread-group info SGPR |
| 48 | a descriptor's address or format read as data |
| 35 | a first-lane read where not every lane runs |
| 25 | a lane mask holding lanes elsewhere read as data |
| 20 | an LDS address |

Command (one process, no per-file spawns): `tools/analyze-merge.ps1`-style flatten
of the log, `NATIVE-PACK manifest translate (\S+\.bin) line \d+: GFX10 code at .*: (reason)`.
The counts reproduce exactly with `survey` below (2102 of 10704 containers of
`capture-parity-1300-shaders` fail, per reason as in the table).

## LARP

LARP refuses "a descriptor changed after loading" (`crates/larp-shader/src/resource.rs`),
"an image store of some channels", "a typed buffer store of some channels or at an
offset", "a structured buffer of unknown stride" (all indexed structured operations) and
"a descriptor outside the heaps" (its `heap_index`/`fetched_index` take only
`Table`/`ResourceHeap`/`SamplerHeap`). Its wave32-another-wave lowering differs enough
that the lane-mask reasons are not comparable line for line.

## Change

`lower::image` refused `image_store` with a `dmask` other than `0xF` (unless the view is
the program's counter). The console writes the channels the mask names and leaves the
others as the texel has them; DXIL's `textureStore` writes all four. The lowering now:

- reads the named channels from the data registers in mask order (the channel's place
  among the named ones, not its number: `dmask 0x8` has its value in the first data
  register), widening d16 halves as before;
- where the mask names a channel, reads the texel with `textureLoad` through the same
  view (`flags::TYPED_UAV_LOADS`, our declarations' four channels) inside the same
  guard, and stores all four;
- keeps `dmask == 0` refused, and the counter view's one-channel store unchanged.

## Red-green

`an_image_store_of_some_channels_keeps_the_channels_it_leaves` (dmask 1) and
`a_store_of_one_late_channel_takes_the_first_data_register` (dmask 8) in
`crates/riptide-shader/src/emit/lower.rs`. Before the change the first failed with
`Unsupported { offset: 16, what: "an image store of some channels" }`. With the store
implemented but the data register indexed by channel number, the second failed with
"image store data"; indexing by place among the named channels passed it.

## Counts

```text
survey reasons-nv16/02-249-... --list            before   translated=0   failed=249
survey reasons-nv16/02-249-... --list            after    translated=200 failed=49
survey capture-parity-1300-shaders               before   translated=8602 failed=2102
survey capture-parity-1300-shaders               after    translated=8808 failed=1896
```

The 49 still failing were blocked behind the image store and now name their own next
reason (11 "a whole-wave section step", 8 `v_ldexp_f32`, 6 "a descriptor's address or
format read as data", ...).

## What the next reasons need (measured)

`riptide-shader-why` with a temporary trace at each site:

- **"a descriptor changed after loading" (1012).** 990 containers fail on one idiom. The
  descriptor's four dwords are assembled in SGPRs from a V#/CBV already in SGPRs:
  `s_and_b32 s65, s57, 0xc000ffff`, `s_mul_i32 s66, s58, s30`, `s_or_b32 s67, s31,
  0x30000000`, `s_mov_b32 s64, s60`, then `tbuffer_load_format_xy v[24:25], v48,
  s[64:67], offen`. The remaining ~22 mix `s_xor_b32`/`s_xor_b64` with
  `s_load_dwordx4`/`x8` dwords. Both are a **descriptor built in registers from values
  read out of title memory**, not a descriptor loaded from a table or heap: there is no
  heap index to hand the host. LARP refuses the same case. A sound way needs a view over
  the memory model's pages at a runtime address (the `MEMORY`/`SLOT_MEMORY` path that
  addresses already use), which is design work, not a patch.
- **"a descriptor outside the heaps" (241).** Backtrace: `smem` → `handle` →
  `heap_index`, with the descriptor load's `Address.param` equal to `resource::MEMORY`
  (the sentinel for "title memory at an address no root parameter gives"). The same
  memory-backed view would take both of these reasons.
- **"a structured buffer of unknown stride" (138).** Every instance has a used-resource
  entry whose **stride is 0** (`Srv, Table, stride 0` for the loads, `Uav` for the
  atomics): the metadata records no stride, which is what a *typed* view looks like
  (raw records 1, structured records N). Lowering those as typed `bufferLoad` at the
  element index would be exact only when the V# format is known to the translator, and
  atomics need a raw byte offset, so the stride would have to come from the host's
  `SLOT_TABLE_STRIDES` at run time — a view kind cannot be chosen from a runtime stride.

- **"a typed buffer store of some channels or at an offset" (58).** All 58 in the sample
  are `buffer_store_format_d16_x` (50), `_xy` (4), `_xyz` (3) or `_x` (1) with
  `idxen`, `offen` false, offset 0, on a used entry of `Uav, stride 0`: a *typed* view
  whose element size comes from the instruction's format, writing 1-3 channels of a
  possibly wider host view. Exactness needs the element size from the format code and a
  16-bit raw store (`rawBufferStore.i16`) where the console writes a half; not a
  one-line change.

Both big reasons and the stride reason therefore wait on the host-side descriptor
memory path; none of them is a translator-local change.

## Gates

`cargo fmt`, `cargo clippy -p riptide-shader --all-targets -- -D warnings`,
`cargo test -p riptide-shader` (232 passed, 11 ignored).

## Pack rebuild

The translator's source hash changes, so `pack-new-17` (and the WARP pack) must be
rebuilt with `native_pack --merge-manifest` before anything measures this; no pack was
rebuilt here. The WARP pack additionally needs its pack built for WARP's caps, as before.

## Tools added

`riptide-shader-survey` (directory or list of containers in, reason table out,
`--detail` per container) and `riptide-shader-why` (one container: the error, the
program, and the IR and console instruction at the failing offset).
