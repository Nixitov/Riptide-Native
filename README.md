# Riptide Native

A native PC renderer for **an Xbox Series title (build 1.0.2.1)**, built by executing the
title's GPU command stream through a renderer we control, with shaders and pipeline state
compiled ahead of time, instead of translating every D3D12 call per frame.

[![CI](https://github.com/Nixitov/Riptide-Native/actions/workflows/ci.yml/badge.svg)](https://github.com/Nixitov/Riptide-Native/actions/workflows/ci.yml)
[![Issues](https://img.shields.io/github/issues/Nixitov/Riptide-Native)](https://github.com/Nixitov/Riptide-Native/issues)
[![Pull requests](https://img.shields.io/github/issues-pr/Nixitov/Riptide-Native)](https://github.com/Nixitov/Riptide-Native/pulls)
[![Contributors](https://img.shields.io/github/contributors/Nixitov/Riptide-Native)](https://github.com/Nixitov/Riptide-Native/graphs/contributors)
[![Last commit](https://img.shields.io/github/last-commit/Nixitov/Riptide-Native)](https://github.com/Nixitov/Riptide-Native/commits/master)
[![License](https://img.shields.io/github/license/Nixitov/Riptide-Native)](LICENSE)

> **Status: N0 complete; nothing renders yet.** The title boots with our loader and
> creates its own host `ID3D12Device`, real queues, fences, allocators, command lists,
> descriptor heaps and resources. It creates **53 real host compute PSOs on the default
> path** — no probe environment, three containers rebuilt in the loader — and has
> **0 draws, 0 binds, 0 presents**. The next wall is the first failure after the 53rd
> PSO (crash under triage), not a shader.

This is **not** a fork of the Riptide translator. It is the successor project the
translator's measurements argue for. The translator stays where it is; this repository
starts from zero at N0.

**Live:** [issues](https://github.com/Nixitov/Riptide-Native/issues) ·
[pull requests](https://github.com/Nixitov/Riptide-Native/pulls) ·
[work board #12](https://github.com/Nixitov/Riptide-Native/issues/12) ·
[good first issues](https://github.com/Nixitov/Riptide-Native/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)

<!-- dashboard:start -->
### Last 7 days (2026-11-25..2026-12-02)

**Merged PRs: 38** · **Closed issues: 64**

**Merged PRs**
- [#108 feat(dxil): port the LLVM 3.7 bitcode writer](https://github.com/Nixitov/Riptide-Native/pull/108)
- [#110 test(dxil): random bitcode never panics](https://github.com/Nixitov/Riptide-Native/pull/110)
- [#107 feat(render): add strict indirect CPU-contents path](https://github.com/Nixitov/Riptide-Native/pull/107)
- [#105 feat(mem): replay XMem traces through the address space](https://github.com/Nixitov/Riptide-Native/pull/105)
- [#104 test(dxbc): random input never panics](https://github.com/Nixitov/Riptide-Native/pull/104)
- [#100 feat(loader): record console draw, dispatch and copy calls](https://github.com/Nixitov/Riptide-Native/pull/100)
- [#99 feat(dxbc): add a bounded shader-census command](https://github.com/Nixitov/Riptide-Native/pull/99)
- [#97 feat(render): execute ExecuteIndirect through a host trait](https://github.com/Nixitov/Riptide-Native/pull/97)
- [#92 feat(mem): build the shader-visible directory from a snapshot](https://github.com/Nixitov/Riptide-Native/pull/92)
- [#86 feat(pack): add pack-build with per-stage coverage report](https://github.com/Nixitov/Riptide-Native/pull/86)
- _... and 28 more._

**Closed issues**
- [#117 \[claim\] riptide-dxil: decode InsertValue (27)](https://github.com/Nixitov/Riptide-Native/issues/117)
- [#103 Offline: strict CPU-contents path for indirect execution (follow-up to #97)](https://github.com/Nixitov/Riptide-Native/issues/103)
- [#89 Offline: execute ExecuteIndirect through the host list](https://github.com/Nixitov/Riptide-Native/issues/89)
- [#91 \[claim\] Port the generic DXIL 3.7 bitcode writer (bitcode.rs)](https://github.com/Nixitov/Riptide-Native/issues/91)
- [#109 \[claim\] riptide-dxil: random-input no-panic test](https://github.com/Nixitov/Riptide-Native/issues/109)
- [#106 \[claim\] strict CPU-contents path for indirect execution (#103)](https://github.com/Nixitov/Riptide-Native/issues/106)
- [#101 \[claim\] N2 prep: XMem trace replay harness (synthetic in CI, real trace local only)](https://github.com/Nixitov/Riptide-Native/issues/101)
- [#102 \[claim\] riptide-dxbc: random-input no-panic test](https://github.com/Nixitov/Riptide-Native/issues/102)
- [#88 Offline: record console draw/dispatch/copy calls into a host list](https://github.com/Nixitov/Riptide-Native/issues/88)
- [#94 \[claim\] Record console draw/dispatch/copy calls into a host list (#88)](https://github.com/Nixitov/Riptide-Native/issues/94)
- _... and 54 more._
<!-- dashboard:end -->

## The pipeline

```mermaid
flowchart LR
  A[Boot / loader] --> B[Device, queues, fences]
  B --> C[Descriptors & resources]
  C --> D[Shaders & PSOs]
  D --> E[Command lists & submit]
  E --> F[First draw]
  F --> G[Swapchain & present]

  classDef done fill:#1f883d,color:#fff,stroke:#1f883d;
  classDef active fill:#9a6700,color:#fff,stroke:#9a6700;
  classDef todo fill:#57606a,color:#fff,stroke:#57606a;
  class A,B done;
  class C,D,E active;
  class F,G todo;
```

## Shader chain (current frontier)

```mermaid
flowchart LR
  S[Console DXBC / XDAT] --> R[LLVM 3.7 reader]
  R --> T[Typed module]
  T --> W[DXIL 3.7 writer #91]
  W --> P[Host-valid 49th PSO]

  classDef done fill:#1f883d,color:#fff,stroke:#1f883d;
  classDef active fill:#9a6700,color:#fff,stroke:#9a6700;
  classDef blocked fill:#cf222e,color:#fff,stroke:#cf222e;
  class S,R done;
  class T active;
  class W,P blocked;
```

| wall | issue | state |
|---|---|---|
| LLVM 3.7 bitstream reader | #77 | **done** — the real 24,804-byte module parses end to end |
| typed module (types, constants, functions, `!dx.*`) | #77 | **active** |
| generic DXIL 3.7 writer | #91 | **open for a contributor** |
| record / indirect / census modules | #100, #97, #99 | **merged**, ready to wire |
| first `ExecuteCommandLists` | #56 | **blocked** on the writer |
| first draw | — | after the submit |

## Progress by milestone

| phase | state | proof |
|---|---|---|
| **N0** boot with our loader | **done** | real host `ID3D12Device` + direct queue; 581 command lists created/closed |
| **N1** native page allocator / XMem | **active** | 36,025/36,025 page-directory entries; 13 XMem exports; pool cursor + trace replay |
| **N2** ring heap placement | **un-parked** | 0x283 pool sub-block cursor, 1,024 callbacks; replay harness; ring placement not complete |
| **N3** renderer entry + AOT pack | **active** | 53 real host PSOs on the default path (3 containers rebuilt in the loader); 10 MiB descriptor shadow; byte-equal descriptors; pack + cache + PSO builder |
| **N4** offline zero-error replay | **prep** | detiling, indirect decode/execute, barrier tracker modules with tests |
| **N5** live swapchain | **prep** | `riptide-render` host swapchain; ignored GPU test is leak-free; not wired |
| **N6** polish | **not started** | 1440p internal, RT on, 30-40 fps, 8 GB target |

## Proof, not promises

Snapshot **2026-12-03**:

| number | value |
|---|---|
| real host compute PSOs created | **53** (default path, no probe; 3 rebuilt) |
| draws / binds / presents | **0 / 0 / 0** |
| tests | **135 loader + 6 reader** |
| PRs merged since 2026-12-02 | **82** |
| open PRs | **0** |
| crash dumps retained | **0** |

The live scoreboard is [`docs/STATUS.md`](docs/STATUS.md); the badges above are the
current issue/PR counts.

## How to help

- Read the pinned **[work board #12](https://github.com/Nixitov/Riptide-Native/issues/12)**.
- Every slice is **claimed first**: a `[claim]` issue with the `claim` label, owner, scope,
  files, acceptance and a stop condition. Check the claims before starting.
- Good offline first tasks: the parser, cache and barrier modules; the writer port (#91)
  is the big one.
- No game files, no derived binaries, no assets; no DRM circumvention.

Contributors so far: [@Quat3rnion](https://github.com/Quat3rnion),
[@AltewamaPrime](https://github.com/AltewamaPrime).

## What this is not

- Not a game distribution. The user supplies their own copy of the title. No game
  files, game-derived binaries or assets are in this tree, ever.
- Not a DRM circumvention tool. Nothing here breaks copy protection.
- Not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.

## The thesis

At the translator layer we measured a hard wall: 12.0 fps median at 1440p internal
with ray tracing on, ~5,800-6,800 draws, an 83-110 ms frame, ~80-100 ms of it our CPU
work, and ~81% of that CPU work in descriptor-table construction (13.9 us per draw,
8.2 us of it view resolution). Deferred list translation, caching, detiling, wave64
folding and fault-cap tuning are already in and measured. The translator cannot join
what the title did not issue next to each other, and cannot stop rebuilding tables
whose format it does not own.

The native path removes that work by construction: decode the console command stream,
own the page and ring heap layout, compile the shaders and pipeline state offline into
a content-addressed pack, and replay the frame through our own D3D12 renderer.

## Repository map

| path | what it is |
|---|---|
| `NEXT.md` | the current milestone, the one next action, its acceptance, last three results |
| `docs/STATUS.md` | the scoreboard: done / in progress / blocked, each with evidence |
| `docs/PLAN.md` | milestones N0-N6: question, acceptance, evidence, dependencies |
| `docs/ARCHITECTURE.md` | components, ownership, data flow from title call to GPU |
| `docs/journal.md` | append-only record of what was tried, measured, rejected |
| `docs/decisions/` | architecture decision records (ADRs) |
| `docs/evidence/` | logs and screenshots by date, each with the command that made it |
| `docs/plans/` | slice plans, including the shader writer/converter split |
| `CONTRIBUTING.md` | how to build, how to pick a task, the evidence rule |
| `PROCESS.md` | the claim protocol, the run rule, the no-blocking-dialog rule |

## Reading order

1. `NEXT.md` - resume here after a context reset.
2. `docs/STATUS.md` - what is actually done.
3. `docs/PLAN.md` - where the project is going.
4. `docs/ARCHITECTURE.md` - how the parts fit.
5. `docs/journal.md` - why the current design exists.

## Mirrors

GitHub is the primary copy. Every push to `master` is mirrored to
[Codeberg](https://codeberg.org/nixito/Riptide-Native) by
`.github/workflows/mirror-codeberg.yml`, so there is a second copy in a different
jurisdiction that is current to the last push. Issues are not mirrored by git;
file them on GitHub.

## Licence

GPL-3.0-or-later. We reuse GPL-3.0 code from the Riptide/foxhound lineage (loader,
memory model, detiling, capture/replay); see `docs/decisions/0001-reuse-or-rewrite.md`.
Ported files and their upstream commits are listed in `NOTICE`.
