# screen-long-b mesh misses: capture gap, not a translator failure

command: `native_pack --keys <manifest>`; the stage/reason tables come from `screen-long-b/stderr.log`, `pack-new-13-merge.log`, `all2-keys.tsv`
date: 2026-12-10
host: Windows 11 Pro 10.0.26200 (DESKTOP-6E325B7); AMD Ryzen 7 7800X3D; NVIDIA GeForce RTX 5080; Rust 1.98.1
result: 8,555 distinct missing keys; the 5,385 captured mesh containers translate with 0 failures, 5,116 mesh keys were never captured; pack-new-14 built

## Counts (screen-long-b, frames 1080-1200)

25,399 `not in the pack` lines, 8,555 distinct containers:

| stage | lines | distinct |
|---|---:|---:|
| Ms | 20,756 | 5,595 |
| Vs | 1,412 | 679 |
| Ps | 1,139 | 195 |
| Cs | 2,092 | 2,086 |
| As | 0 | 0 |

Window 1080-1200: 14,561 lines (Ms 12,806 / 3,872 distinct).

## Captured?

`native_pack --keys` over every `<16hex>.bin` in `%TEMP%\opencode` (103,077
files) derives the runtime key for each container:

| stage | captured, not in the pack manifest | never captured |
|---|---:|---:|
| Ms | 479 (`cs-400`) | 5,116 |
| Vs | 552 (`cs-400`) | 127 |
| Ps | 0 | 195 |
| Cs | 2,086 (in the manifest) | 0 |

## Failure table (captured set)

Merging every captured Ms/Vs container (`mesh-captures-manifest.tsv`, 5,385
rows; `cs400-ms-vs-manifest.tsv`, 2,603 rows) into the seed:

```text
mesh:  merged=1564 failed=0 mismatch=0 duplicate=3821
cs400: merged=2603 failed=0 mismatch=0 duplicate=0
```

Every captured mesh container translates. The 4,208 merge failures in
pack-new-13 are **Cs** containers, top reason `GFX10 code at 0x2204: a
descriptor changed after loading is not supported` (`. 0x1b44` 279, `. 0x1e94`
225). LARP's translator has the same refusal at
`crates/larp-shader/src/resource.rs:1211`, so this is not a port divergence
and there is no mesh translation failure to fix.

`RIPTIDE_SHADER_DUMP` to frame 1300 (`screen-capture-1300`, stopped at frame
158) wrote 3,384 containers, all Cs/Ps/Vs, no Ms: the stream/slot-86 path does
not call `dump_slot67_container`. That is the capture gap.

## pack-new-14

`VICTORY_VIEW_HEAP_LIMIT=999999` only; start line verified:

```text
NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999
NATIVE-PACK manifest merged=9993 failed=4210 mismatch=0 duplicate=23073 pack=414009929
```

The union manifest (old rows + every captured Ms/Vs) makes the 479 captured
Ms keys packable; 5,116 Ms keys still need a capture run that reaches 1080-1200
and dumps mesh containers.
