command: git grep -n -P 'RIPTIDE_PRESENT_OFFSCREEN|RIPTIDE_PRESENT_PLANE(?!S)' -- crates; git show -s --format='%h %ad %s' --date=short b893bf18 66c0bd02 1bcf7594 615b5751 40ad7460
date: 2026-12-09
host: Windows 11 Pro 10.0.26200; AMD Ryzen 7 7800X3D 8-Core Processor; Rust 1.98.1 (x86_64-pc-windows-msvc)
result: ADR 0028 and the architecture note are re-anchored to master 40ad7460; b893bf1 is not current, 66c0bd02 restored the plane present default before #1430 merged.
title: ADR 0028 present-source recheck

# ADR 0028 present-source recheck

The recheck was run on 2026-12-09 against master
`40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07`. It stays under the 2026-12-07
evidence directory because issue #1333 names that path.

## The issue premise is no longer on master

`b893bf18` made the frame's last drawn target the default present source and
inverted the switch to `RIPTIDE_PRESENT_PLANE=1`. `66c0bd02`, authored six hours
later in the same branch, restored the title's plane as the default and made the
last drawn target opt-in through `RIPTIDE_PRESENT_OFFSCREEN=1`. The #1430 merge
(`615b5751`) brought both commits to master, so current master has the second
behavior:

```text
$ git grep -n -P 'RIPTIDE_PRESENT_OFFSCREEN|RIPTIDE_PRESENT_PLANE(?!S)' -- crates
crates/riptide-loader/src/hle/d3d12_xs.rs:12386:                    // again. `RIPTIDE_PRESENT_OFFSCREEN=1` restores the
crates/riptide-loader/src/hle/d3d12_xs.rs:12389:                    let source = if std::env::var_os("RIPTIDE_PRESENT_OFFSCREEN").is_some()

$ git show -s --format='%h %ad %s' --date=short b893bf18 66c0bd02 1bcf7594 615b5751 40ad7460
b893bf18 2026-12-07 fix(d3d12): present the frame's last drawn target, not the present plane
66c0bd02 2026-12-07 fix(loader): present the title's plane by default
1bcf7594 2026-12-06 Merge pull request #500 from Nixitov/research/483-pso-gap
615b5751 2026-12-08 Merge pull request #1430 from Nixitov/research/483-pso-gap
40ad7460 2026-12-09 docs: refresh README dashboard and progress
```

`RIPTIDE_PRESENT_PLANE` has no match on master; the only nearby variable is
`RIPTIDE_PRESENT_PLANES` (plural) at `d3d12_xs.rs:12200`. The
`PRESENT-SOURCE` log remains, now enabled by `RIPTIDE_PRESENT_SOURCE_LOG=1`
(`d3d12_xs.rs:12396-12399`).

## Checked table

The old lines are the citations in the ADR as written at #500 head `98b8287`
(handler), the slots-85 vtable install at that head, and the ADR's present gate.
The new lines are at master `40ad7460`.

| ADR row | symbol or statement | old line | new line |
|---|---|---|---|
| slot 85 | `/// Console list slot 85 ... CopyTextureRegionX` and eight-argument signature | `crates/riptide-loader/src/hle/d3d12_xs.rs:13050-13063` | `crates/riptide-loader/src/hle/d3d12_xs.rs:18600-18602`, `:18605-18613` |
| slot 85 table | `table[85] = list_copy_texture_region_x` | `crates/riptide-loader/src/hle/d3d12_xs.rs:14784-14785` | `crates/riptide-loader/src/hle/d3d12_xs.rs:20717-20718` |
| slot 85 call shape | `the_unknown_list_slot_is_decoded_from_the_call_site` | `crates/riptide-loader/src/hle/d3d12_xs.rs:20613` | `crates/riptide-loader/src/hle/d3d12_xs.rs:30216-30222` |
| copy size | `TABLE_RESERVE` and `SENTINEL_HEADER` | `crates/riptide-loader/src/hle/copy_size.rs:20-26` | `crates/riptide-loader/src/hle/copy_size.rs:20-26` |
| copy size tests | page remainder `0x89`, payload `0x87` | `crates/riptide-loader/src/hle/copy_size.rs:79-93` | `crates/riptide-loader/src/hle/copy_size.rs:79-93` |
| fixed patch | `av-copy-size-89` deviation and env | `crates/riptide-loader/src/hle/image_patch.rs:32-42` | `crates/riptide-loader/src/hle/image_patch.rs:30-43` |
| fixed patch test | byte-check and default-off test | `crates/riptide-loader/src/hle/image_patch.rs:137-159` | `crates/riptide-loader/src/hle/image_patch.rs:154-175` |
| present gate | plane default; `RIPTIDE_PRESENT_OFFSCREEN=1` opt-in | `crates/riptide-loader/src/hle/d3d12_xs.rs:8967-8977` | `crates/riptide-loader/src/hle/d3d12_xs.rs:12379-12399` |
| present log | `PRESENT-SOURCE frame=... plane=... offscreen=... source=...` | `crates/riptide-loader/src/hle/d3d12_xs.rs:8975-8979` | `crates/riptide-loader/src/hle/d3d12_xs.rs:12396-12399` |
| last-drawn target | `LAST_OFFSCREEN_TARGET.store` in the draw path | not cited | `crates/riptide-loader/src/hle/d3d12_xs.rs:17878-17886` |
| rectangle expansion | `draw_rectangles` restored the plane | not cited | `crates/riptide-loader/src/hle/d3d12_xs.rs:17613` |

## Alpha coverage mask reconciliation

The run-257 result is kept. At that time the offscreen target
`0x1e52bf6b790` read back as `nonzero=4,147,200`, `RGB=0`, `A=255`: an alpha
coverage mask, not colour (`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:3112-3141`).
The later dump decoded every pixel as `(0, 0, 0, 255)`; the non-zero count was
alpha (`:6350-6380`). That is why selecting the early target through
`RIPTIDE_PRESENT_OFFSCREEN` produced a non-zero but colourless present; it
remains the explanation for the early black frames.

`b893bf1` measured a different state: the last drawn target carried the full
frame, 215 colours, with `33,162,435` and `4,147,200` non-zero bytes. The two
measurements are not in conflict: they are different runs and states. After
`66c0bd02` fixed the one-triangle plane through
`draw_rectangles`, the plane became the correct default again; the target stayed
as the `RIPTIDE_PRESENT_OFFSCREEN` comparison. The ADR now states the current
default and keeps the alpha-mask result as dated evidence for the old target.

## Gates

```text
$ python tools/citation-check.py --path docs/decisions/0028-slot-85-copy-size-present-offscreen.md --path docs/ARCHITECTURE.md
citation-check: checked 8 citation(s) in 2 file(s); 0 problem(s); allowlist 0 entries, 0 stale

$ python tools/citation-check.py --path docs/evidence/2026-12-07/2026-12-07-adr-0028-present-recheck.md
citation-check: checked 21 citation(s) in 1 file(s); 0 problem(s); allowlist 0 entries, 0 stale

$ python tools/anchor-check.py
anchor-check: checked 50 anchor link(s) in 480 file(s); 0 problem(s); skipped 34 out-of-scope link(s)

$ python tools/payload-guard.py --diff-from upstream/master
payload-guard: checked 4 path(s); 0 problem(s)

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Check -Strict
checked 412 evidence files in strict mode; 0 missing; allowlist 143 entries, 0 stale

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing; allowlist 143 entries, 0 stale

$ git diff --check
(no output)

$ git diff --check upstream/master...HEAD
(no output)
```
