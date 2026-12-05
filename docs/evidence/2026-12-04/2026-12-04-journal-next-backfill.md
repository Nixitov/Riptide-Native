command: python tools/status-check.py; C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
date: 2026-12-04
host: Windows 11 Pro 10.0.26200; Python 3.14.5; PowerShell 7.6.2; docs only; no GPU; no title
result: Journal gained one linked entry for each of the 27 2026-12-04 evidence files (the 26 pre-existing sources plus this record) and for runs 139, 142, 143 and 144, with runs 140-141 named as unmeasured; NEXT's one next action is the run-144 dimension>1 allocation; status-check and the strict evidence index pass.
title: Journal and NEXT backfill for runs 139-144 and the 2026-12-04 evidence (#751, claim #788)

# Journal and NEXT backfill for runs 139-144 and the 2026-12-04 evidence

This file records the backfill requested by #751 and claimed in #788. The branch is
`docs/751-journal-next-backfill`, based on `upstream/master` at
`f41e1b7` (`docs: refresh README dashboard and progress`).

The journal is append-only. A new `2026-12-04` section adds one linked entry for
each evidence file under `docs/evidence/2026-12-04/` and for the live-run records
139-144. `NEXT.md` keeps its process and milestone sections, drops the stale #77
writer-plan text, and replaces the single next action with the run-144 state.

## Source list

### 2026-12-04 evidence files (26)

- [CBV upload lifetime and submit refresh (#563)](2026-12-04-cbv-upload-lifetime.md)
- [Offline CI gates batch (#564, #565, #567, #568, #569, #574)](2026-12-04-ci-offline-gates-batch.md)
- [Console slot call-site scan (#750, claim #784)](2026-12-04-console-slot-scan.md)
- [Full console view-descriptor width and field table (#558)](2026-12-04-console-view-descriptors.md)
- [CPP-THROW and terminate triage (#749, claim #778)](2026-12-04-cpp-throw-triage.md)
- [Fake-host call-order baseline for the d3d12_xs split (Slice 0, #453, claim #713)](2026-12-04-d3d12-xs-call-order-slice0.md)
- [d3d12_xs.rs mechanical split plan (#453, claim #713)](2026-12-04-d3d12-xs-split-plan.md)
- [Dashboard push retry after concurrent merges](2026-12-04-dashboard-push-retry.md)
- [Nightly dashboard refreshes STATUS counters (#648)](2026-12-04-dashboard-status-refresh.md)
- [Remove the dead loader record/submit slice (#463)](2026-12-04-dead-recorder-removal.md)
- [Fresh-device bisect of the run-224 depth-UAV rejection (#448, claim #732)](2026-12-04-depth-uav-probe.md)
- [DXBC version/size/PSV0 mutations on native Windows D3D12 (#583, claim #730)](2026-12-04-dxbc-psv0-host-mutations.md)
- [Network-free DXIL validator gate (#671)](2026-12-04-dxil-validate-synthetic.md)
- [Offline DXIL validator gate tests (#570, claim #615)](2026-12-04-dxil-validator-offline-gates.md)
- [Changed-only evidence contract (#566)](2026-12-04-evidence-check-changed.md)
- [GPU draw through a shader-visible descriptor table (#757, claim #776)](2026-12-04-gpu-descriptor-table-draw.md)
- [Graphics-stage PSV0 resource checks (#748, claim #780)](2026-12-04-graphics-psv0-resources.md)
- [Bound HLE wide and narrow string walks (#591)](2026-12-04-hle-string-bounds.md)
- [Checked title array spans before HLE slicing (#589)](2026-12-04-hle-title-spans.md)
- [Direct hostile-pointer coverage for the loader probes (#521, claim #709)](2026-12-04-hostile-probe-coverage.md)
- [Root-signature version and parameter-kind census (#562)](2026-12-04-root-signature-census.md)
- [Workspace rustdoc gate (#575)](2026-12-04-rustdoc-gate.md)
- [Texture layout validation errors (#595, claim #616)](2026-12-04-texture-layout-errors.md)
- [Synthetic PE fixtures for the tool tests (#573)](2026-12-04-tool-synthetic-fixtures.md)
- [Atomic XMem model free and backing removal (#520)](2026-12-04-xmem-free-lock.md)
- [XMem LowMemory profile and statistics (#578)](2026-12-04-xmem-low-memory-profile.md)

### Live runs 139-144

- [Run 139](../2026-12-03/2026-12-03-present-target-instruments.md#live-run-139-the-real-irreducible-set-is-19-and-526-is-reached)
- Runs 140 and 141: no evidence section exists in the repository; they are named
  as unmeasured in the journal and are not summarized.
- [Run 142](../2026-12-03/2026-12-03-present-target-instruments.md#live-run-142-526-clears-and-the-mesh-psos-are-created)
- [Run 143](https://github.com/Nixitov/Riptide-Native/blob/9a105d41dd637975a3cc39da51bdc3df36fc5e57/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#run-143g-the-user-data-5-deferral-clears-the-e_notimpl)
- [Run 144a-c](https://github.com/Nixitov/Riptide-Native/blob/9a105d41dd637975a3cc39da51bdc3df36fc5e57/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#run-144a-c-the-dim1-heap-is-the-0xd49400000-pool-and-it-is-full)

Runs 139 and 142 are in the `2026-12-03` file on this branch. Runs 143 and 144 are
in that file on `upstream/research/483-pso-gap` at commit
`9a105d41dd637975a3cc39da51bdc3df36fc5e57`; the journal links are pinned to that
commit because the sections are not on `master` yet.

No counter was added by this backfill. The new evidence file deliberately has no
`## Counters` section, so `status-check` continues to read the run-142 report
already in the tree.

## Commands

```text
$ python tools/status-check.py
status-check: counters agree with docs\evidence\2026-12-03\2026-12-03-present-target-instruments.md
exit=0

$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
exit=0
```

The evidence index is regenerated with the same script, without `-Check`:

```text
$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1
wrote docs/evidence/INDEX.md (274 entries; 0 missing dates)
exit=0
```

The changed-evidence contract is checked against the branch base:

```text
$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
exit=0
```
