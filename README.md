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

> **Status: N3 in progress; native pack live.** The title creates its own host
> `ID3D12Device` and real queues, fences, allocators, command lists, descriptor heaps
> and resources, and its submitted work reaches real draws and presents. The generated
> [STATUS scoreboard](docs/STATUS.md) records
> **60145 PSO objects, 223 draws, 74 presents**; the progress panel below is rendered from it.

<!-- progress:start -->
![Riptide Native progress](docs/status.svg)

**1/7 milestones done** — 3 partial, 3 not started. PSOs: 60676; draws: 370; presents: 123; tests: not measured. Snapshot: 2026-12-05.
Details: N0: boot · real device and queues; N1: page model · budget conformance; N2: page-pool registration · overlap contract; N3: 53 PSOs · 3 containers rebuilt · storage read.
<!-- progress:end -->

This is **not** a fork of the Riptide translator. It is the successor project the
translator's measurements argue for. The translator stays where it is; this repository
starts from zero at N0.

**Live:** [issues](https://github.com/Nixitov/Riptide-Native/issues) ·
[pull requests](https://github.com/Nixitov/Riptide-Native/pulls) ·
[work board #12](https://github.com/Nixitov/Riptide-Native/issues/12) ·
[good first issues](https://github.com/Nixitov/Riptide-Native/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)

<!-- dashboard:start -->
### Last 7 days (2026-11-28..2026-12-05)

**Merged PRs: 314** · **Closed issues: 543**

**Merged PRs**
- [#947 test(loader): cover hle::files console-path forwarding and error paths (#943)](https://github.com/Nixitov/Riptide-Native/pull/947)
- [#941 test(loader): cover XAsync double-complete and cancel ordering](https://github.com/Nixitov/Riptide-Native/pull/941)
- [#939 docs(plans): merge throughput plans and mark one superseded (#906)](https://github.com/Nixitov/Riptide-Native/pull/939)
- [#935 test(loader): cover acphal shape-context error paths (#914)](https://github.com/Nixitov/Riptide-Native/pull/935)
- [#928 test(render): cover the oversized root table offset error (#913)](https://github.com/Nixitov/Riptide-Native/pull/928)
- [#926 fix(tools): include delay imports in pe_census detail sections (#911)](https://github.com/Nixitov/Riptide-Native/pull/926)
- [#925 test(loader): cover the native pack decoder's named failures (#912)](https://github.com/Nixitov/Riptide-Native/pull/925)
- [#924 docs(plans): mark N3-entry historical and link current STATUS frontier](https://github.com/Nixitov/Riptide-Native/pull/924)
- [#920 docs(n2): mark RegisterPagePool contract implemented](https://github.com/Nixitov/Riptide-Native/pull/920)
- [#917 fix(tools): count direct IAT calls in wall-probe (#910)](https://github.com/Nixitov/Riptide-Native/pull/917)
- _... and 304 more._

**Closed issues**
- [#943 test(loader): cover hle::files console-path mapping and refusals](https://github.com/Nixitov/Riptide-Native/issues/943)
- [#940 \[claim\] cover XAsync double-complete and cancel ordering (#931)](https://github.com/Nixitov/Riptide-Native/issues/940)
- [#931 test(loader): cover XAsync double-complete and cancel ordering](https://github.com/Nixitov/Riptide-Native/issues/931)
- [#938 \[claim\] merge the two throughput plans and mark one superseded (#906)](https://github.com/Nixitov/Riptide-Native/issues/938)
- [#906 docs(plans): merge the two throughput plans and mark one superseded](https://github.com/Nixitov/Riptide-Native/issues/906)
- [#934 \[claim\] mark N3-typed-load-writer historical (#909)](https://github.com/Nixitov/Riptide-Native/issues/934)
- [#933 \[claim\] cover acphal shape-context error paths (#914)](https://github.com/Nixitov/Riptide-Native/issues/933)
- [#914 test(loader): cover acphal shape-context error paths](https://github.com/Nixitov/Riptide-Native/issues/914)
- [#927 \[claim\] cover the oversized root table offset error (#913)](https://github.com/Nixitov/Riptide-Native/issues/927)
- [#913 test(render): cover the oversized root table offset error](https://github.com/Nixitov/Riptide-Native/issues/913)
- _... and 533 more._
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
The [STATUS scoreboard](docs/STATUS.md) records the same snapshot:
**60145 PSO objects, 223 draws, 74 presents**, with evidence for each line linked there.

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
