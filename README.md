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

> **Status: the account signs in and the front end runs at 30 fps.** The title
> publishes its own account and presents the front end at 30 fps, the same median
> 33.3 ms the oracle presents at, and its submitted work still reaches real draws and
> presents. The generated [STATUS scoreboard](docs/STATUS.md) records
> **60735 PSO objects, 19499 draws and 1837 presents in the steady-state capture**;
> the progress panel below is rendered from it.

<!-- progress:start -->
![Riptide Native progress](docs/status.svg)

**1/7 milestones done** — 3 partial, 3 not started. PSOs: 60735; draws: 19499; presents: 1837; tests: 930. Snapshot: 2026-12-08.
Details: N0: boot · real device and queues; N1: page model · budget conformance; N2: page-pool registration · overlap contract; N3: 53 PSOs · 3 containers rebuilt · storage read.
<!-- progress:end -->

This is **not** a fork of the Riptide translator. It is the successor project the
translator's measurements argue for. The translator stays where it is; this repository
starts from zero at N0.

## Milestone: the account signs in and the front end runs at 30 fps (2026-12-08)

The title signs in on its own and the front end holds 30 fps, the same 33.3 ms
median the oracle presents at.

| What | Measured |
|---|---|
| Sign-in | `mode` -1 -> 0 and word bit 1 at frame 96; `XUserGetGamertag` no longer rejects a null `gamertagUsed` |
| Front-end frame | median frame ~114 ms -> **33.3 ms** (30 fps); the oracle's own median is 33.3 ms |
| Boot to frame 300 | ~46 s -> **18.2 s** |
| Cost of the fix | stderr off the title's render thread (49 of 99 stack samples sat inside `NtWriteFile`) |
| Next blocker | after a press starts the game, two crashes are fixed (placed SRVs asking for more mips/slices than the texture has; a texture bound before its pages are mapped); the load now reaches frame ~400 and stops on a GPU hang (submit timeout, then device removal) |

The full measurements are in
[the 2026-12-08 evidence](docs/evidence/2026-12-08/2026-12-08-signin-and-30fps-front-end.md).

## Milestone: the front end renders and accepts a controller press (2026-12-07)

For the first time the title reaches its account-picker screen with real pixels and reacts
to input.

| What | Measured |
|---|---|
| Frame | 3840x2160, **244 colours**; background `(32,32,44)`, UI text white, one `(255,255,255)` highlight |
| Text | the picker label renders at x 3348..3756, y 2050..2097 of the 4K frame |
| Input | the scripted pad is polled (`GetGamepadState`), and the picker highlights on the button its own label names (Y) |
| Presentation | the swapchain receives the frame's **last drawn target**; presenting the resource named by PresentX showed one triangle of one colour |
| Stability | 1,871 presents in a 400 s run, no fault |

Reproduce with `RIPTIDE_VINPUT=1 RIPTIDE_VINPUT_DEVICE=gamepad RIPTIDE_PRESENT_WINDOW=1`,
`RIPTIDE_NO_PRESERVE_HEADER=1` (works around a loader hook race) and a pack built by
`native_pack`.

Known gaps: the `PLAYER (A)` entry is missing from the picker row, so the game cannot be
started from it yet ([#1291](https://github.com/Nixitov/Riptide-Native/issues/1291)), and
roughly half of the bounded runs end in an intermittent early fault before the menu
([#1290](https://github.com/Nixitov/Riptide-Native/issues/1290)).

**Live:** [issues](https://github.com/Nixitov/Riptide-Native/issues) ·
[pull requests](https://github.com/Nixitov/Riptide-Native/pulls) ·
[work board #12](https://github.com/Nixitov/Riptide-Native/issues/12) ·
[good first issues](https://github.com/Nixitov/Riptide-Native/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)

<!-- dashboard:start -->
### Last 7 days (2026-12-04..2026-12-11)

**Merged PRs: 290** · **Closed issues: 521**

**Merged PRs**
- [#1429 docs(live-runs): record the D3D12-STREAM counters](https://github.com/Nixitov/Riptide-Native/pull/1429)
- [#1430 Sign-in works, front end at 30 fps, the game starts after a press](https://github.com/Nixitov/Riptide-Native/pull/1430)
- [#1300 fix(loader): user-handle lifetime, diagnostic-only readback, console rectangles, movie loop](https://github.com/Nixitov/Riptide-Native/pull/1300)
- [#1426 docs(specs): re-anchor the instruction INDEX lowering links (#1413)](https://github.com/Nixitov/Riptide-Native/pull/1426)
- [#1424 docs(hle): name all 11 XGameSave stubs in the slot note (#1414)](https://github.com/Nixitov/Riptide-Native/pull/1424)
- [#1303 docs(live-runs): keep the gate table in one block](https://github.com/Nixitov/Riptide-Native/pull/1303)
- [#1419 fix(shader): accept v_mul_lo_i32 in the wave-local idiom](https://github.com/Nixitov/Riptide-Native/pull/1419)
- [#1422 feat(bind): add the XTaskQueue waiter signature claims](https://github.com/Nixitov/Riptide-Native/pull/1422)
- [#1415 feat(loader): add allocator bucket-node predicates](https://github.com/Nixitov/Riptide-Native/pull/1415)
- [#1410 docs(hle): update the XGameSave row after submit-async (#1408)](https://github.com/Nixitov/Riptide-Native/pull/1410)
- _... and 280 more._

**Closed issues**
- [#1428 \[claim\] document the D3D12-STREAM counters (#1254)](https://github.com/Nixitov/Riptide-Native/issues/1428)
- [#1254 docs(live-runs): record skipped_views, skipped_draws and copies with the stream counters](https://github.com/Nixitov/Riptide-Native/issues/1254)
- [#1262 research(live): deliver one XUser SignedIn change event](https://github.com/Nixitov/Riptide-Native/issues/1262)
- [#1421 fix(loader): guard the allocator unlink at 0x538d433 with the arena-span rule](https://github.com/Nixitov/Riptide-Native/issues/1421)
- [#1290 bug(loader): intermittent early fault - callback cause fixed; the allocator-erase shape remains](https://github.com/Nixitov/Riptide-Native/issues/1290)
- [#1372 research(loader): advance the account screen - feed the row's action id, or emulate the platform account UI](https://github.com/Nixitov/Riptide-Native/issues/1372)
- [#1425 \[claim\] re-anchor the instruction INDEX lowering links (#1413)](https://github.com/Nixitov/Riptide-Native/issues/1425)
- [#1413 docs(specs): re-anchor the instruction INDEX lowering links (27 of 29 rows are stale)](https://github.com/Nixitov/Riptide-Native/issues/1413)
- [#1423 \[claim\] fix the XGameSave stub note (#1414)](https://github.com/Nixitov/Riptide-Native/issues/1423)
- [#1414 docs(hle): fix the XGameSave stub note, which claims only async read slots are missing](https://github.com/Nixitov/Riptide-Native/issues/1414)
- _... and 511 more._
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
  class C,D,E,F,G active;
```

## Current state

N3 is the active milestone. The native pack is live: the loader looks up each
translated pipeline by key, decodes and verifies it, and does not translate at runtime
([evidence](docs/evidence/2026-12-03/2026-12-03-native-pack-live.md)). Queue submit and
present are real
([evidence](docs/evidence/2026-12-03/2026-12-03-native-queue-submit-and-present.md)).
The account signs in and the front end holds 30 fps
([evidence](docs/evidence/2026-12-08/2026-12-08-signin-and-30fps-front-end.md)); the next
blocker is the device removal after a press starts the game. The
[STATUS scoreboard](docs/STATUS.md) records the same snapshot:
**60735 PSO objects, 19499 draws and 1837 presents in the steady-state capture**, with
evidence for each line linked there.

## Progress

The progress panel above is generated from [`docs/STATUS.md`](docs/STATUS.md). The
detailed milestone acceptance criteria and evidence remain in [`docs/PLAN.md`](docs/PLAN.md)
and [`docs/STATUS.md`](docs/STATUS.md); the 7-day activity block above is generated from
GitHub. The counters in the headline are quoted from the same STATUS snapshot.

## How to help

- Read the pinned **[work board #12](https://github.com/Nixitov/Riptide-Native/issues/12)**.
- Every slice is **claimed first**: a `[claim]` issue with the `claim` label, owner, scope,
  files, acceptance and a stop condition. Check the claims before starting.
- Good offline first tasks: the parser, cache and barrier modules; the open
  [good first issues](https://github.com/Nixitov/Riptide-Native/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
  name the current slices.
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
| `docs/glossary.md` | plain-language definitions of the HLE, PSO, shader, run and milestone terms |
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
