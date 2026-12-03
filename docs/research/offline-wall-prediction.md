# Offline wall prediction

Status: research branch, 2026-12-03. No title launch, no GPU test, no game data.

The question: can the next wall be named before a live run? The short answer is
partly. Import coverage is exhausted, so it no longer predicts. The useful static
signals are the PSO pack census, a console-slot call-site scan, and a small lookup
of wall signatures already in `docs/evidence`.

## What the static surface says

`tools/wall-probe.py` reads the user-supplied PE and the HLE sources.

- 587 imports over 68 DLLs; 9 console DLLs served by our HLE.
- 60 HLE exports; 0 uncovered console imports.
- 1 uncovered dynamic export name: `xgameruntime.dll!XGameRuntimeInitialize`.
- 35,060 import call sites; the largest console import is `XMemVirtualAlloc` at 23.
- 299,257 `.pdata` functions; 22.4M decoded instructions; 70,826 indirect call sites.

The 21 missing imports recorded on 2026-12-02 are now declared by the HLE modules.
The import table is no longer a wall source. It is a regression gate.

## Methods

| Method | Predicts | Effort | False positives |
|---|---|---|---|
| Import and HLE coverage | Boot-phase import and dynamic-export walls. Named the first loader walls through run 13; names none of the renderer walls. Estimate: about a quarter of historical walls, near zero now. | 35 s | Low. Names and counts are exact. |
| Static call graph | Slot and caller walls when targeted at one wrapper. Full graph is not usable: direct-call reachability from entry and TLS reaches 4 of 299,257 functions. | Ghidra import 26 s; full auto-analysis is an hours-scale batch; the capstone scan is 26 to 35 s per pass. | High for a whole-binary graph. Low after a caller RVA is confirmed against the evidence. |
| Wall signature library | Exact repeats and the next gate. 10 signatures recognize 13 evidence files; 4 matches are ambiguous. Estimate: all exact repeats, little that is new. | 10 to 15 minutes to curate; near zero per lookup. | Low on an exact tuple; stale when a title rebuild moves an RVA. |
| Reference differential | Missing families: net (40 imports), media (6), registry (3), lifecycle (8 wildcard), rpcrt4 (dynamic `UuidCreate`), plus `XGameRuntimeInitialize`. Estimate: a fifth of historical walls, not the current draw cluster. | 5 s | Medium. A host path can satisfy the same import, so a missing module is a candidate, not a wall. |
| AOT pack coverage | Graphics and PSO walls. The pack held 3 entries while the run created 102 PSOs in 24 layouts and failed 209 in the 190-PSO family. High confidence for the PSO/draw cluster. | Minutes to read a pack; the pack itself is built offline. | Medium on the exact variant; the UI pair changed hash between capture and run. |

## Best combination

1. **Pack coverage first.** If a run needs a PSO that is not in the pack, the
   graphics wall is predictable without the title. The 190-PSO family and the
   10,241 slot-57 calls make this the largest known uncovered surface.
2. **Slot scan second.** `tools/slot-scan.py` recovers console vtable slots from
   `call qword ptr [reg + disp]`. It found 186 static sites at `0x1c8` (slot 57),
   442 at `0x470` (slot 142), and 1,038 at `0x160` (slot 44). The caller RVAs
   match the evidence (`+0x329e3` for slot 142, `+0x32321` for slot 44).
3. **Signature lookup third.** `tools/wall-lookup.py` names a wall from a loader
   log or wall report. It matches the run-214 report as the format-86 SRV
   detector and the run-160 table as the slot-57 graphics PSO.
4. **Import coverage as a gate.** Assert 0 uncovered console imports before a
   live run. Do not spend planning time ranking imports.

## Proof commands

```text
python tools/wall-probe.py --exe <title.exe> \
    --ref <reference>/victory-hle/src/modules --boot

python tools/hle-module-diff.py --exe <title.exe> \
    --ref <reference>/victory-hle/src/modules

python tools/slot-scan.py --exe <title.exe> --top 6

python tools/wall-lookup.py --self-test
python tools/wall-lookup.py --scan docs/evidence
python tools/wall-lookup.py docs/evidence/2026-12-03/2026-12-03-native-wall-harness-removal-bracket.md
```

Observed on 2026-12-03 with the user-supplied build: 0 uncovered console imports,
1 dynamic gap, 4 reachable functions from entry, 13 signature hits, 4 ambiguous.

## Limits

- Static counts are not runtime counts. Slot 57 has 186 static sites and 10,241
  runtime calls.
- An indirect displacement does not identify the object. Confirm the caller RVA
  before naming a wall.
- A whole-binary call graph does not reach the boot path. Entry and both TLS
  callbacks dispatch through tables and function pointers.
- The signature library is hand-curated because most evidence files name walls
  in prose. Only a minority carry machine-extractable `label=`, `slot`, or
  `MISSING-*` fields.
- A title rebuild moves RVAs and container hashes; the lookup must be refreshed
  with the evidence for the same build.

No title bytes, dumps, textures or captures are in this branch.
