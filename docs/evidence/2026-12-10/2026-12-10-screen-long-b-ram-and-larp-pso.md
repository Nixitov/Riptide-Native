# screen-long-b: where the ~19 GB of RAM goes during the black boot, and what LARP's PSO fix is

Date: 2026-12-10. Run: `screen-long-b`, pack-new-13, `riptide-native` `587db268`.
Log: `C:\Users\Nix\AppData\Local\Temp\opencode\screen-long-b\stderr.log`
(204 MB; profiles at lines 322251/466070/950412/1492725; guard at the tail).
Started with 20.8 GB free, ended at frame 1438 with
`MEMORY-GUARD available=1747 MB floor=2048 MB load=94 %`.

Status: **confirmed** for the counters quoted; **probable** for the PSO/driver
share (not individually instrumented); **hypothesis** for the saving estimate.

## 1. Measured breakdown (CPU-PROFILE, GiB)

| frame | private | working set | live_bytes | xmem | of which mapped | L0 (sys RAM) | PSO lines in band |
|---|---|---|---|---|---|---|---|
| 60   | 12.17 | 12.09 | 0.36 | 7.61  | 7.4  | 0.00 | 1258 |
| 300  | 18.55 | 12.39 | 5.61 | 10.85 | 10.6 | 0.00 | 0 |
| 840  | 19.21 | 12.81 | 5.70 | 11.08 | 10.9 | 0.00 | 2 |
| 1080 | 20.52 | 13.22 | 6.49 | 11.35 | 11.2 | 0.00 | 2495 |
| 1140 | 20.82 | 13.26 | 6.68 | 11.36 | 11.2 | 0.00 | 11880 |
| 1320 | 21.63 | 13.82 | 7.20 | 11.95 | 11.7 | 0.00 | 0 |
| 1380 | 24.22 | 16.45 | 9.76 | 13.00 | 11.66 | 2.51 | 0 |

Growth frame 60 -> 1380: private +12.05 GiB, of which title `xmem` pages
**+5.39**, L0 system-memory host resources **+2.51**, everything else **+4.15**.

At frame 1380 the 24.22 GiB private is: title xmem 13.00 (11.66 mapped,
1.33 anonymous), L0 host copies 2.51, native pack 0.42 (`NATIVE-PACK loaded
441548905 bytes`), present readback surfaces 0.13 (4 x 33 177 600), shadows
0.01, descriptor heap 0.03, and **~8.7 GiB of process/driver allocations**
that no counter names (probable: D3D12 runtime + NVIDIA UMD, PSO code caches,
Rust heaps; hypothesis until instrumented).

Host PSO creation is front-loaded: 2,671 `NATIVE-PSO registered` lines, the
last at log line 21,440 (well before frame 1200). The 23,341 `D3D12-PSO
graphics` stage lines (20,756 mesh, "is not in the translation pack") cluster
in frames 1080-1200 and are pack misses, not host creations. `RIPTIDE_LAZY_PSO`
is on: 21 `DEFERRED` objects, host PSOs made at first bind. The private-bytes
growth after frame 1200 therefore cannot be host PSO creation; it is the L0
fallback (+2.51) and xmem (+1.05) plus ~0.6 of the unnamed pool.

## 2. LARP's #249/#452

`crates/larp-gpu/src/shader_replace.rs:936-973` (`nvidia_shadow_policy`):
one compute shader, `191ecaed66eea3b1` (`CS_ShadowRenderTiledCascades`),
makes `ptxas` allocate 40-139 GB when compiled `-O3` on Blackwell with driver
`616.00..621.00` (line 965). LARP ships an `-Od` sidecar (`nvidia-od/`) and
selects it there; Ada/Ampere/Turing keep `-O3` (#1201). The guard for
retention is separate: `crates/larp-gpu/src/pipeline/make.rs:16-25` releases
every pipeline made before a draw asked for it, keeping only its blob on disk
("Kept alive, each of the 95,000 held its own cache of the driver's code and
its SPIR-V in the host's memory for the whole run (11.7 GB resident)").

## 3. Does it apply?

- **#249/#452: no** (confirmed). Our driver is 621.40, outside
  `61600..62100`, and we never run `ptxas`: shaders come pre-translated from
  the offline pack (`NATIVE-PACK loaded ... pack-new-13.hsh`).
- **Residency: partly yes** (probable). We already defer host creation
  (`lazy_pso_enabled`, d3d12_xs.rs:22182), but nothing ever releases a host
  PSO: `lazy_pso_release` (d3d12_xs.rs:22492-22506) only decrements `refs`,
  and `new_lazy_pso` (:22601) keeps every object and its `LazyPipeline` in
  `LAZY_PSOS` forever. `LazyPipeline::materialise` (:22382) takes the input,
  so a released-but-materialised PSO cannot be made again from its own state.

## 4. Proposed changes (ranked by RAM at the peak)

1. **Release host PSOs that no draw has asked for, re-creating from the pack
   on the next bind** (LARP `release_if_unasked`). Keep `LazyInput` after
   materialise (:22390) and release `created` at a submit boundary when the
   pipeline has not been bound for N frames. Estimated 2-4 GiB of driver code
   (hypothesis; needs a counter for bytes per host PSO to confirm). No runtime
   translation: the input is already host DXIL.
2. **Gate the L0 fallback on RAM headroom.** L0 added 2.51 GiB of system RAM
   in the exact phase where RAM is the binding constraint, while VRAM still
   had 3.18 GB of its 11.72 GB budget free (`vram_usage=8534376448`,
   `vram_budget=11717836800`). Require >6 GiB free physical memory before
   choosing L0, else keep the resource in VRAM. Saves up to 2.51 GiB
   (confirmed counter).
3. **Free a deferred PSO object at `refs == 0`** (`lazy_pso_release`) and drop
   its `LAZY_PSOS` entry. Small (tens of MB) but removes an unbounded leak.

## 5. What would settle the ~8.7 GiB

Add to CPU-PROFILE: `pso_host_live` (count), `pso_driver_bytes` if the UMD can
be asked, and a per-category commit split (xmem / L0 / pack / heaps). Until
then the PSO/driver share is probable, not measured.
