# N4/N5 ahead-of-time plan: submit, draw, present

This is the research plan for [#362](https://github.com/Nixitov/Riptide-Native/issues/362).
It separates host D3D12 and DXGI work from title integration. The two harnesses
below are not evidence of N4 frame replay or N5 live gameplay. See the separate
acceptance criteria in [`docs/PLAN.md:159-209`](../PLAN.md#L159-L209).

## Component inventory

“Buildable now” means the host behavior can be implemented or tested without the
title. It does not mean the loader calls that code or that a real-device test has
run. State describes this baseline (`626fbd7`), updated for the #463 removal of
the unreachable recorder slice.

| Component | State and repository evidence | Buildable now without the title? | Blocker or remaining proof |
| --- | --- | --- | --- |
| Command-list recording and lifecycle | **Exists:** the live list registry and lifecycle in `crates/riptide-loader/src/hle/d3d12_xs.rs:7572` (host list, `closed`, per-list allocator). The separate unreachable recorder slice was removed in #463 (`docs/evidence/2026-12-04/2026-12-04-dead-recorder-removal.md`). **Stub:** there is no separate console-slot recording layer; the live vtable forwards commands directly. | Yes, with known commands and controlled list lifetimes. | Confirm which real lists the title records, closes, resets, and reuses. Add recording to the live `ListObject` path only if a later slice needs it. |
| Submit ordering | **Exists:** the live `execute_lists` path in `crates/riptide-loader/src/hle/d3d12_xs.rs:5144` validates every console list (one of ours, host list present, closed, no duplicate) and forwards host lists in input order through queue slot 10; test `a_submit_runs_only_closed_known_lists` at `:13199`. The unreachable submit registry was removed in #463 (`docs/evidence/2026-12-04/2026-12-04-dead-recorder-removal.md`). | Yes, for the supplied order and rejection rules. | The first title batch, producer/consumer order, and use of submit tokens and flags are not proven; recording them would need a hook on the live path. |
| Fences and waits | **Exists:** the loader forwards queue signal, fence completion, and event registration (`crates/riptide-loader/src/hle/d3d12_xs.rs:3543-3579` and `:3859-3893`). A direct host submit and CPU fence wait exist in `crates/riptide-render/tests/gpu_barrier_readback.rs:846-879`. **Stub:** console `Queue.Wait` (`crates/riptide-loader/src/hle/d3d12_xs.rs:3581-3590`). | Yes, for host queue signal and CPU completion waits. | A stand-alone fence does not establish which title queues, values, and event waits order the first frame. A CPU completion wait is not a queue wait. |
| Barrier planning at submit | **Exists:** `StateTracker` processes resource events (`crates/riptide-render/src/barrier.rs:254-295`); the copy/readback test applies tracked barriers before use (`docs/evidence/2026-12-02/2026-12-02-gpu-readback.md:9-20`). **Missing:** live submit-time integration; the live barrier slot is a **stub** (`crates/riptide-loader/src/hle/d3d12_xs.rs:5239-5240`). | Yes, for known resources and ordered transitions. | Live planning needs resource IDs, initial states, subresource use, and actual queue order. A strict-mode fixture does not establish the title's state transitions. |
| PSO building from a pack | **Exists:** pack lookup (`crates/riptide-pack/src/lib.rs:414-459`), `build_and_create` (`crates/riptide-render/src/pso.rs:122`), and graphics PSO creation from fixture pack entries (`docs/evidence/2026-12-02/2026-12-02-gpu-graphics-pso.md:3-14`). | Yes, with known shader stages, keys, root signature, and pipeline state. | A synthetic pack hit does not establish coverage for the title's first draw; the run must identify its keys and pipeline state. |
| Descriptor binding | **Exists:** the shadow copy/cache helper (`crates/riptide-loader/src/hle/bind_cache.rs:36-97`). **Stub:** live heap, root signature, and table setters (`crates/riptide-loader/src/hle/d3d12_xs.rs:5244-5248`). | Yes, with explicit host bindings and test resources. | Live binding needs the title's root parameters, heap ranges, resource identities, and lifetimes. A root constant does not test a shader-visible descriptor table. |
| Draw arguments | **Stub:** the live draw slots in `crates/riptide-loader/src/hle/d3d12_xs.rs:8011` return `E_NOTIMPL` and count the calls. The unreachable decoder was removed in #463 (`docs/evidence/2026-12-04/2026-12-04-dead-recorder-removal.md`). | Yes, for a direct host draw with known arguments; the console thunk is still missing. | Direct D3D12 does not test the console thunk, identify the first live draw, or supply its IA, PSO, and render target state. Implement the live draw slots before recording arguments. |
| Swapchain creation | **Exists:** `Swapchain::new` creates an HWND swapchain from a direct queue (`crates/riptide-render/src/swapchain.rs:177-259`). The ignored smoke test has a recorded real-device run (`docs/evidence/2026-12-02/2026-12-02-gpu-pso.md:99-117`). | Yes, with a host window, device, and direct queue. | #363 must prove a clear-and-present loop with the target buffer shape; the title's swapchain creation point is not established. |
| Back buffers | **Exists:** the wrapper owns DXGI buffer references and reads the current index (`crates/riptide-render/src/swapchain.rs:262-284`). The title creates resources at slot 127 (`docs/plans/N5-present-contract.md:41-46`). **Missing:** the live association between those resources and DXGI buffers. | Yes, for DXGI indices, ownership, and clear/readback. | Readback of a harness-owned buffer does not show whether title planes refer to the slot-127 resources, DXGI buffers, or copies. |
| PresentX packet mapping | **Stub:** the live slot returns `E_NOTIMPL` (`crates/riptide-loader/src/hle/d3d12_xs.rs:3674-3689`). **Missing:** verified title plane-to-buffer mapping (`docs/evidence/2026-12-03/2026-12-03-presentx-note.md:19-28`). | No for the title mapping; only the independent host `Present` path. | Verify the layout and resource binding before reading plane entries or making a host call for a title packet. |
| Present statistics | **Exists:** `PresentStats` records timestamps and summarizes intervals (`crates/riptide-render/src/present_stats.rs:67-96`). **Stub:** live `GetFrameStatisticsX` reports zero results (`crates/riptide-loader/src/hle/d3d12_xs.rs:7435-7457`). | Yes, for accepted DXGI presents. | The title needs real present events before it can report console statistics. Follow `docs/plans/N5-measurement-log.md:69-88` for live interval evidence. |
| Device-removal handling | **Exists:** host `Present` preserves failure HRESULTs and queries the device once on removal or reset (`crates/riptide-render/src/swapchain.rs:289-317`). Fake COM tests cover the error paths (`docs/evidence/2026-12-02/2026-12-02-present-removal.md:19-33`). | Yes, for host error handling and deterministic failure tests. | A healthy device run cannot prove the actual removal branch ran. The title's failure path and behavior still need live evidence if removal occurs. |
| Frame timing | **Exists:** host pacing emits a token and timestamp only for accepted non-test presents (`crates/riptide-render/src/pacing.rs:5-39`). Title frame events use a host timer for now (`docs/decisions/0014-frame-pacing-host-clock.md:22-37`). **Missing:** present-linked title events. | Yes, for host submission intervals and token accounting. | A host timestamp after `Present` is not a scanout timestamp. Correlate accepted presents with the title's origin/flip events, waits, and tokens. |

## Stand-alone real-device harnesses

[#363](https://github.com/Nixitov/Riptide-Native/issues/363) and
[#366](https://github.com/Nixitov/Riptide-Native/issues/366) already specify the
Windows-only, ignored, device-gated tests. Project agents are building them
under claims [#369](https://github.com/Nixitov/Riptide-Native/issues/369) and
[#371](https://github.com/Nixitov/Riptide-Native/issues/371), respectively. Use
their issue scopes; this plan does not change them.

- **Window, swapchain, clear, present (#363).** The existing smoke test creates
  a hidden-window swapchain, presents, waits on a fence, and checks resize
  and release, but it does not clear or read back pixels
  (`crates/riptide-render/src/swapchain/tests.rs:378-455`). #363 adds clear
  submission at the target shape (two 3840 x 2160 buffers, format 28), fence
  completion, back-buffer index tracking, a pixel check, and intervals from
  accepted presents. If the host
  returns occluded, check that it does not add a pacing sample. Readback proves
  the clear reached the swapchain buffer, not that the display scanned it out.
  Report whether occlusion or device removal was observed. Do not count an
  unobserved status as real-device coverage; the fake COM tests already provide
  deterministic status and removal-query coverage.
- **Offscreen triangle draw and readback (#366).** The issue's triangle is the
  draw fixture; no swapchain is needed. It combines known pack shaders, a
  graphics PSO, a root signature and constant, an RTV, strict tracker checks,
  direct submission, a fence wait, and readback against expected pixels. This
  joins the separate graphics PSO and copy/readback proofs in
  `docs/evidence/2026-12-02/2026-12-02-gpu-graphics-pso.md:3-14` and
  `docs/evidence/2026-12-02/2026-12-02-gpu-readback.md:9-20`. It does not
  test indexed draw or shader-visible descriptor tables, the loader's console
  draw translation, or the title's resources and shaders.

For each run, record the adapter, driver, and runtime. A real GPU result on
Wine/vkd3d-proton does not imply native Windows D3D12 debug-layer success:
vkd3d can accept input that the Windows runtime rejects, and drivers and
window systems can differ. Neither harness runs the title's producer and
consumer threads or proves their ordering or pacing.

## PresentX mapping: source-only evidence

[#356](https://github.com/Nixitov/Riptide-Native/issues/356) records the behavior
of the pinned `c795faecc` snapshot in
[`docs/evidence/2026-12-03/2026-12-03-presentx-note.md:3-28`](../evidence/2026-12-03/2026-12-03-presentx-note.md#L3-L28).
The call-level names and types below are also recorded in
`docs/evidence/2026-12-02/2026-12-02-host-submit.md:20-26`. The queue is the
receiver, not a plane entry.

| Call field | What the repository evidence establishes |
| --- | --- |
| `plane_count` (`u32`) | Plane count passed by the caller. Valid title counts and how the pinned revision handles each count are **UNVERIFIED**. |
| `planes` (plane-array pointer) | The note gives a 72-byte retail plane-entry layout (the reference translator, `queue.rs:718-762`). It does not publish individual member names, offsets, or ignored members. Those details are **UNVERIFIED**. |
| `parameters` (pointer) | The third argument is unused in the pinned snapshot (the reference translator, `queue.rs:1014-1019,1191-1239`). This does not establish the title's parameter fields or whether native code may ignore them. |

The same note records an `S_OK` return (the reference translator,
`queue.rs:1014-1019,1191-1239`) and lazy creation of a separate DXGI swapchain
whose back buffer the runtime fetches (the reference translator,
`host.rs:12436-12445,12513-12519,12822-12895`). Neither observation is a
native return policy. For a valid packet, the native contract requires an
actual present and its host result, not unconditional `S_OK`
(`docs/plans/N5-present-contract.md:53-72`).

**Open:** Do the plane entries name the title's slot-127 back buffers, the DXGI
back buffers, copies, or another binding? What does the title do on occlusion,
and what result does it expect? Which packet fields or behaviors differ between
`c795faecc` and `70fb13b` or the title build? The note does not answer these
questions. Do not infer field offsets or copy behavior from the plane size or
the existence of a separate swapchain.

## Blocked by the title

- Capture which producer records the first live lists and which packets the
  consumer actually processes, in order. Correlate list lifetimes, queue
  identities, submit tokens and flags, fence values, and waits. The static
  consumer edges do not establish this order
  (`docs/evidence/2026-12-02/2026-12-02-distance-map.md:30-51` and `:157-170`).
- Capture the first draw's pipeline key and state, draw arguments, root and
  descriptor bindings, resource identities, and initial states. This is the
  input needed to prove a title capture can replay from native IR under N4,
  not from the reference translator's post-translation stream
  (`docs/PLAN.md:159-190`).
- Identify a real `PresentX` packet and correlate its plane resources with
  slot-127 creations and the host swapchain. Observe the title's synchronization
  and handling of present status, occlusion, and any resize it requests
  (`docs/plans/N5-present-contract.md:85-100`). Do not replace missing title
  resources with harness textures or return success without presenting.
- Correlate accepted presents with title origin/flip tokens and frame statistics.
  Only live gameplay can supply the N5 route and timing record, device-removal
  watch, and proof that no calls went through the translator's host D3D12 path
  (`docs/PLAN.md:192-207` and `docs/plans/N5-measurement-log.md:63-88`).

## Order and owner

1. **N4 draw and readback: #366 / claim #371.** Verify this first. It isolates
   host list recording, barriers, submission, and output without a window or DXGI.
2. **N5 clear and present: #363 / claim #369.** Verify this next. This adds
   window, back-buffer, DXGI status, and accepted-present timing coverage. The
   agents can build both tests in parallel; neither test depends on the other.
3. Use the harness results to isolate host failures from live wiring failures.
   Keep `PresentX` title integration gated on the packet, resource, and timing
   evidence above. The harness results alone do not complete either milestone.
