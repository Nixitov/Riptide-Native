# 0027: Runtime translation of the runtime-compiled scene pipelines

- Status: proposed (premise corrected by Run 461; re-evaluate before accepting)
- Date: 2026-12-05
- Deciders: maintainer, lead engineer
- Supersedes: -

## Context

The title does not render its scene/menu content. The evidence localizes the
gate to console slot-57 `CreateGraphicsPipelineStateX`, the title's continuous,
runtime-compiled graphics-pipeline path:

- The PSO creation is a **finite, deterministic load burst**: `pso=60735`
  (graphics 58,011 + compute) is identical in a 426-present (120 s) and a
  2,284-present (360 s) run, all inside the first ~100 presents (Run 461); after
  it the title runs steady and creates no new graphics PSOs.
- Every slot-57 call returns `E_NOTIMPL` (no host PSO). ~13,340 were counted in
  90 s, but that window is **inside** the load burst (the distinct runs crashed
  ~128 presents), so it does not show an endless stream.
- The earlier "corpus non-converging (~1:1 late)" reading is **corrected** (Run
  461): it was sampled mid-burst. The finite burst already produces the scene
  path (host DXIL 5441 is created 408x), so runtime translation is not required
  to finish the load.
- The title creates 2,930 `stage=Ms` PSOs but never binds one and never
  dispatches mesh (`MESH-BIND=0`, 0 `DrawMeshTasks` over 2,284 presents), and
  never prints its own `Game State` marker. The frame is ~10 UI draws plus an
  opaque near-black overlay (Runs 451/456).

With the burst finite and the scene path already built, the title reaches steady
state and still renders near-black, never printing `Game State`, never binding
an Ms PSO, never dispatching mesh (Runs 451/461). So the gate is the
**steady-state content/state**, not a missing pipeline, and runtime translation
would not by itself change the black. The swizzle correctness lead is resolved
(**disproven**, Runs 459-460). This ADR is therefore **not ready to accept**: a
runtime-translation rule change would not address the observed steady-state
black, and its original "non-converging corpus" premise is corrected.

## Decision (proposed)

Relax "no runtime shader translation" to permit an opt-in, cached runtime
translation path for slot-57 console pipelines: translate each `(VS,PS)` pair on
first use, create the host PSO, and memoize by the code hash (persisted to a
temp cache, never the repo). Default stays off; the existing offline pack path
is unchanged.

## Alternatives considered

| alternative | why not |
|---|---|
| Offline pack of the full slot-57 corpus | corpus non-converging (~1:1 new code late); no finite set; also the standing rule excludes it |
| Blind reuse of the cached host PSO | crashes: C++ EH `0xe06d7363` after 2 presents (Run 443); wrong pipelines are used |
| **Fix the translator input swizzle (`.z` vs `.y`) and rebuild the pack** | **disproven (Runs 459-460).** The captured console scene VS GFX10 reads `v10 = COLOR1.z` for all four block indices (`2.1/3.1/0.1/1.1`), the same component the translated host reads; no swizzle defect. The `.z = 0` near-black is intrinsic to the vertex data. |
| Fabricate/stub a PSO per call | violates "nothing fabricates a PSO"; wrong pipeline use is fatal |
| Hybrid translate-on-first-use + temp cache | still runtime translation, but bounded and cacheable; a narrower form of the proposed change |

## Evidence

| claim | source |
|---|---|
| PSO creation is a finite burst (graphics 58,011 + compute = 60,735), identical at 426 and 2,284 presents, inside the first ~100 presents | Run 461: `D3D12-PSO graphics object=` count + `pso=60735` |
| "non-converging corpus" reading | corrected: sampled mid-burst (Runs 444/449 crashed ~128 presents) — Run 461 |
| all slot-57 calls return E_NOTIMPL | `crates/riptide-loader/src/hle/d3d12_xs.rs` `create_graphics_pipeline_state_x_inner` |
| 2,930 Ms PSOs, 0 binds, 0 mesh dispatch | Runs 453-455, `RIPTIDE_MESH_BIND` |
| frame is opaque near-black | Runs 451/456 (`rgb_nonzero=0`; PS `saturate(COLOR0*TEXCOORD1+TEXCOORD0)` with blocks 0/1) |
| existing translator already translates console shaders | `crates/riptide-shader` |

## Risks

- Performance: translating during the load-burst phase adds CPU cost up front
  (the title creates ~60,735 PSOs in the first ~100 presents, not per frame).
- Correctness/crash: runtime translation must be deterministic and cache-hit
  stable; a wrong pipeline is fatal (Run 443), so per-shader validation matters.
- Executing generated code at runtime (same translator as offline, but a live
  attack surface).
- Scope: this is a large change for a draft PR (#500); it should be a separate,
  opt-in decision with its own gates.
- Still complies with "no game data in the repo": translation reads title
  memory; caches live in temp.

## Follow-up

1. The swizzle lead is resolved (**disproven**, Runs 459-460): the console scene
   VS GFX10 reads `v10 = COLOR1.z`, matching the translated host; the `.z=0`
   near-black is intrinsic to the vertex data, not a translation defect.
2. With the last offline correctness lead closed, the remaining path is to
   understand the title's steady-state content/state (it renders near-black and
   never reaches `Game State`/mesh after the finite load burst).
3. **Correction (Run 461):** the PSO creation is a finite deterministic burst
   (60,735 objects in the first ~100 presents); the title then runs steady and
   still renders near-black without `Game State`/mesh. The runtime-translation
   premise is weakened; do not accept this ADR until the steady-state
   content/state gate is understood.
