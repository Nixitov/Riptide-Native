# 0007: Whiplash comparison: Vulkan, low memory, wave modes

- Status: accepted as direction; no course change
- Date: 2026-12-02
- Deciders: maintainer, lead engineer
- Supersedes: -

## Context

The Whiplash devs posted a native-port milestone table (2026-12-02, **self-reported
and UNVERIFIED**): M0 pure-Rust Vulkan 1.3/1.4 backend 100%, M1 dual-mode Wave64/Wave32
shader compiler 100% (25,222/25,222, bit-exact GPU wave/ray tests), M2 compatibility +
contiguous page pool + 867/867 imports + 534 fast-path/387 8 GB frames 100%, M3 3D world
75%, M4 command decoding 10%, M5 upscalers 5%, M6 hardware RT/Control Center 10%.

Two facts about that table matter as much as the percentages: 3D world rendering is
75% (no complete frame yet), and **command decoding is 10%** - the performance-critical
half is barely started. "100% boot" and "fast 3D" are far apart on their own table.
Their numbers are useful as a comparison, not as a schedule.

Our position: a D3D12 native renderer, built on the translator's DXIL/shaders and
memory work, with descriptors owned by our renderer instead of rebuilt per draw. The
translator's measured wall is 13.9 µs/draw of descriptor work
(`public-v082/docs/riptide-hard-roads.md:10-25`); the native path exists to stop
rebuilding tables whose format we do not own. We target a 12 GB card at 1440p
(`docs/PLAN.md` N6).

## 1. Vulkan or D3D12

**Recommendation: stay on D3D12 for N0-N6.**

What Vulkan buys that D3D12 does not:

- `VK_EXT_descriptor_buffer`: descriptors in memory the application controls, no
  per-draw table mirror. This is the real prize, and it is exactly the translator's
  8.2 µs/draw view-resolution cost (`riptide-hard-roads.md:15-16`, `:57-71`).
- A universal backend: Vulkan runs on AMD, NVIDIA and Intel from one API; D3D12 is
  Windows-only, which is our only target.
- Explicit queues/memory/barriers and a portable shader IR (SPIR-V).

What it costs:

- A second shader path. Our front end emits DXIL and our tests are DXIL-on-GPU; Vulkan
  needs SPIR-V emission or a DXIL→SPIR-V translator, plus a SPIR-V validation/test
  harness. That is a second compiler to keep bit-exact.
- A second renderer: PSO/pipeline-library, root signature/descriptor model, command
  list/queue model, tiled-resource path, swapchain. Our `riptide-render`, `riptide-cmd`
  and `riptide-pack` are D3D12-shaped; the table's "universal backend" is a rewrite of
  the part we have not written yet.
- Windows Vulkan still sits on WDDM. The memory model does not improve by choosing
  Vulkan; `VK_EXT_descriptor_buffer` is a descriptor win, not a page/placement win
  (`riptide-hard-roads.md:107-123`, `:144-145`).

Why D3D12 now:

- The descriptor prize is already addressable: SM 6.6 dynamic resources index a heap
  of 1M descriptors, and our shader lowering already emits heap-indexed fetches for
  one path (`riptide-hard-roads.md:34-37`, `:62-68`). The native renderer owns
  descriptors, so the per-draw mirror should disappear by construction; Vulkan's
  descriptor buffer would only matter if we still rebuilt tables.
- D3D12 gives us mesh shaders, `ExecuteIndirect`, UAVs, tiled resources Tier 4 and
  `D3D12PipelineLibrary` - the features N4/N5 need - with the DXIL stack we already
  have.
- The translator and all our evidence are D3D12; a Vulkan switch invalidates the
  renderer, pack, command IR and shader tests, not just a backend flag.

**Evidence that would make switching correct:** a Vulkan prototype on the same frame,
GPU and driver that beats our D3D12 path by a pre-registered margin in CPU frame time
(at least 5 ms at 1440p, with descriptor work and draw count reported), or a required
feature D3D12 cannot provide for the 8 GB/non-ReBAR profile, or a measured
cross-vendor requirement that D3D12 cannot meet. Until one of those exists, no switch.

## 2. Universal 8 GB / non-ReBAR from M0

**Recommendation: make the low-memory profile first-class in N1/N2, not N6.**

What "universal" costs if added late:

- The page table, physical-page pool, ring heap and texture mip policy all choose
  budgets. Retrofitting an 8 GB cap after N4/N5 means changing allocation policy under
  a working renderer, which is where black textures and device removals live.
- No-ReBAR changes how much memory can be resident and how staging/upload behaves;
  that is a resource/heap policy, not a settings toggle.
- The title's copy model already costs 4-5 GB before a texture
  (`public-v082/docs/memory-plan.md:10-17`); our placement model should make the
  budget explicit from the start, not discover it at N6.

Decision:

- N1 gets a `LowMemory` budget profile: hard caps for physical pages, virtual aliases,
  staging and the shader directory. The default 12 GB profile and the 8 GB profile are
  the same code with different caps.
- N2's ring physical pool (6,345 pages / 396.6 MiB in the trace, ADR 0003) is part of
  that budget, not an exception.
- N4/N5 report the memory profile and cap; N6 is tuning and UI, not the first time the
  cap exists.
- We do not have an 8 GB/non-ReBAR card. A 12 GB card with a hard cap is a proxy;
  **8 GB hardware is UNVERIFIED** until a real card runs it. The report says which.

**Evidence that would change this:** an 8 GB/non-ReBAR run at N4/N5 that fails
allocation or misses the target under the cap, proving the profile must reach deeper
into N1/N2 or change the architecture. Until then, the cap is a design input, not a
promise of 8 GB performance.

**Named evidence requirement.** Before any 8 GB/non-ReBAR performance claim, a
contributor with a real 8 GB card runs one N4/N5 session with the `LowMemory` profile
on the same route/build and posts the memory report and frame times. This is a tracked
issue with a `hardware/8gb` label; the maintainer's 12 GB card is not a substitute and
a capped 12 GB card is only a proxy. Until that session exists, 8 GB performance is
**UNVERIFIED** and no release note claims it.

## 3. Dual-mode Wave64 and split Wave32

**Recommendation: adopt the bit-exact standard now; dual-mode only if measured need.**

- The standard is right: bit-exact GPU wave and ray tests against a reference. We
  already have the shape: `victory-shader/src/fold.rs:1-5` folds console Wave64 compute
  into Wave32 with the same effects, and the ray test harness runs emitted DXIL on
  hardware and WARP bit-for-bit against `bvh.rs` (`public-v082/docs/riptide-rt-programme.md:11-15`,
  `:142-143`). N3 should gate on bit-exact per shader class, not "it compiled". Folding is compute-only and opt-in via `VICTORY_WAVE_FOLDED=1` (see `docs/wave64-folded.md`).
- Dual-mode is not automatically required. The title is Xbox Series X; the translator
  folds Wave64 to Wave32 piecemeal and has known gaps (`docs/riptide-journal.md:29-32`,
  `docs/underwater-wave32.md`). The native path can fold or emit both; compiling both
  modes doubles the pack and the validation surface.
- Compile both modes when a measured need exists: a target driver/vendor requires a
  mode, a shader class cannot be made bit-exact in one mode, or a measured performance
  gap exceeds the pack/validation cost. The Whiplash 25,222/25,222 is strong evidence
  that both modes are possible; it is self-reported and not our corpus.

**Evidence that would make dual-mode mandatory:** a shader in the title's corpus that
cannot be made bit-exact in one mode on the target GPU, a driver that refuses the
chosen mode, or a pre-registered performance gap on a measured frame. Until then, N3
compiles the mode the title uses and proves it bit-exact.

## What we are not doing

- Not switching to Vulkan on the strength of a self-reported table.
- Not treating "100% boot" as a frame; their own command decoding is 10%.
- Not adding an 8 GB promise without 8 GB hardware; we add the cap and label the
  hardware gap.
- Not compiling two wave modes without a measured reason; we adopt the bit-exact test
  standard.

## Evidence to revisit

| question | signal | where it would show |
|---|---|---|
| Vulkan | ≥5 ms CPU win at parity, or a D3D12 feature gap | N4 frame time + descriptor counters; a Vulkan prototype |
| low memory | 8 GB/non-ReBAR fails or misses target under the cap | N4/N5 memory report; a real 8 GB card |
| 8 GB claim | one contributor session on a real 8 GB/non-ReBAR card, same route/build, `LowMemory` profile | tracked issue with `hardware/8gb`; memory report + frame times |
| wave modes | a shader cannot be bit-exact in one mode, or a driver refuses it | N3 pack build + bit-exact harness |
