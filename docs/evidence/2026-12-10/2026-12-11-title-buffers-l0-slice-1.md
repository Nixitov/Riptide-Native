# Title buffers in L0: slice 1 (placement switch), WARP pair

Date: 2026-12-11. Commit `98029034`. Design: `docs/design/title-buffers-l0.md`.
Switch `RIPTIDE_BUFFERS_L0=1`, default off.

## Change

`buffer_l0_placement(enabled, dimension, host_flags, free_ram, ram_floor)` moves
a read-only buffer (`dimension == 1`, no RT/DS/UAV flag) to `SystemL0` when the
switch is on and free RAM is above the floor. `placement_decide` applies it
before the overflow-margin rule, so the budget is not the reason; `placement_for`
injects the environment and `GlobalMemoryStatusEx`. Writable buffers and
textures are unchanged. The existing `system_l0_heap()`
(`CUSTOM`/`NOT_AVAILABLE`/`L0`) and its local-heap retry serve the create
unchanged, so the off path is byte-identical.

## Tests and gates

Red-green: `the_switch_wires_through_the_placement_decision` fails with the
forced-placement branch disabled (`left: Default, right: SystemL0`), passes
restored. 936 tests debug + release; `cargo fmt -p riptide-loader --check` and
`cargo clippy -p riptide-loader --lib --release --no-deps -D warnings` clean.
The workspace-wide fmt/clippy still trip on another helper's `riptide-shader`
work, left untouched.

## WARP pair, STOP 3

Bench tree: `8e10c73e` (the last pre-`fbb21947` shader source, which is the
source `pack-warp-3.hsh` was built from) plus this commit's loader diff. The
shader translator is not touched by this work; `98029034` itself refuses that
pack because `fbb21947` changed the translator's source hash.

| switch | end | draws_frame | l0_attempts | l0_resources | l0_bytes | ids |
|---|---|---|---|---|---|---|
| off | STOP 3 | 4 | 0 | 0 | 0 | 0 |
| on | STOP 3 | 4 | 7 | 7 | 1,245,184 | 0 |

The seven are 2,048, 320, 540 and 540 bytes plus three 307,200-byte buffers, all
with `flags=0x0`; each is heap-rounded to 64 KiB (the 307,200-byte ones take
327,680 = 5 cells). `l0_fallbacks=0`: WARP accepts the custom L0 heap for every
one. `live_resources=104`, `calls_frame=87`, `draws_frame=4` and `ids=0` are
identical in both halves, and `vram_usage=783,712,256` reads the same at frame 3
(the moved bytes are 1.2 MB against a 784 MB total).

The 182 MB UAV buffer at boot stays local (`flags=0x4`), as designed.

## Not measured here

Frame time and steady-state VRAM, because the pair moves 1.2 MB of a boot-time
class whose measured size at frame 859 is ~1.1 GB. Slice 2 (WRITE_BACK + `Map`
+ CPU fill) is where the upload/diff CPU work can disappear; the real-GPU plan
(`descriptor-records.md` §10) gains a step for it.
