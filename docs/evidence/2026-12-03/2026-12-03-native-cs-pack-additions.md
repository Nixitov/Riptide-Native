`	ext
command: target\release\examples\run.exe --exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe --cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-wall-33\cache --runner-hash A71CB6FDC6EE073448EB0202675E6459C599B8D6E939624AAF8119DCE1FCD7C4
date: 2026-12-03
host: Windows, NVIDIA RTX 5070, real D3D12 device (RIPTIDE_D3D12_REAL=1)
result: 2679 of 2682 unique missing (Cs) containers translated and merged offline; 3 remain (2 bad record code 46, 1 GFX10 lane mask); console slot 57 still pending.
```n
# #499: the missing (Cs) containers and the AOT pack additions

**Status:** the compute bind now works. 2679 of the 2682 unique missing
`(Cs)` containers are translated and merged offline; 3 remain (2 verifier
`bad record` at code 46, 1 GFX10 lane-mask translator gap); console slot 57
`CreateGraphicsPipelineStateX` is still pending.

- Issue: #499. Parent: #483 / #490 (the bind is a PSO-creation gap).
- Run 30: `%TEMP%\opencode\riptide-wall-30\stderr.log`, `wall-report.md`.
- Run 31 (enumeration/dump): `%TEMP%\opencode\riptide-wall-31\stderr.log`,
  `wall-report.md`; dump `%TEMP%\opencode\riptide-cs-dump-31`.
- Merge logs: `%TEMP%\opencode\native-pack-run.log`,
  `%TEMP%\opencode\native-pack-run3.log`.
- Run 32 (first 2441-entry pack): `%TEMP%\opencode\riptide-wall-32`.
- Run 33 (2679-entry pack): `%TEMP%\opencode\riptide-wall-33\stderr.log`,
  `wall-report.md`.
- Pack: `%TEMP%\opencode\riptide-native-pso-release.hsh` (278,121,532 bytes).

## Enumeration

`tools/missing-cs.py` parses the loader log:

```text
SHADER-PREPARE native console shader: native container <key> is not in the
  translation pack: pipeline <key> (Cs) is not in the pack ... bytes=...
  blake3=... -> E_FAIL
D3D12-PSO compute call #<n> ... blake3=... node_mask=<n> flags=0x<n>
```

Run 31 used `RIPTIDE_PSO_LOG_ALL=1` (all compute calls, not only the first 64)
and `RIPTIDE_SHADER_DUMP`:

```text
missing-cs: lines=2689 unique=2682 dumps=2682/0 inferred=0
  stages={'Cs': 2682} node_masks={'1/0x0': 2682}
```

Every miss is a compute shader with `node_mask=1` / `flags=0`, and every one has
a dumped container. The manifest is `%TEMP%\opencode\missing-cs-run31.tsv`.

## Offline merge

`tools/missing-cs.py` writes the manifest; the offline builder consumes it:

```text
native_pack --merge-manifest <out.hsh> <existing.hsh> <manifest.tsv>
```

The new mode is needed because the existing `--merge` hardcodes
`native_pack_flags(0, 0)`; these keys use `node_mask=1`. The mode translates and
verifies each container, checks the computed key against the manifest's
expected key, and continues on per-container failure.

The first merge (2441 entries) exposed the verifier gap
`ModuleParse: Cannot parse the DXIL module: unknown instruction record code 38`.
Code 38 is the new-style `SIToFP` cast; `crates/riptide-dxil` now decodes codes
30-33 and 35-38 as casts (34 collides with the existing `FUNC_CALL` and is not
handled). The re-merge:

```text
NATIVE-PACK manifest merged=2679 failed=3 mismatch=0 duplicate=0
  pack=278121532 path=%TEMP%\opencode\riptide-native-pso-release.hsh
```

The 3 residuals are named:

- `22338086ea4c5364` and `02384a60fda6f2d0`: verifier `bad record` at the
  8-operand record code 46 (`[21, 19, 2, 0, 6, 1, 6, 0]`). Code 46 is not the
  old call shape; a call mapping was tried and rejected by the verifier, so it
  was not kept.
- `dbdbf36298727135` (29852 bytes): the native front end refuses it with
  `GFX10 code at 0xae80: a lane mask holding lanes elsewhere read as data is
  not supported`.

No key mismatches and no duplicate keys: the 2679 added entries match the
runtime keys exactly.

## Run 33: the compute bind now works

`RIPTIDE_NATIVE_PACK=riptide-native-pso-release.hsh`, no dump, no all-call log:

```text
presents=655
translated=2448
native_refused=241
SetPipelineState=30
draws=0
first DEVICE-REMOVED: absent
```

- `SHADER-PREPARE ... (Cs) is not in the pack` drops to **3**.
- `Dispatch without a bound host pipeline` drops to **0**.
- The title now calls slot 25 and binds a compute pipeline:
  `NATIVE-BIND pipeline pso=... host=... translated graphics=false root=...`.
- The run still ends at the same `0x40` VCRUNTIME access violation
  (`SLOT-AV at=0x40 ... value=0x0`), with the crash log still
  `Game State: Game Init`, `Frame: 0`, `Streaming Requests: 5`.
- `draws=0`: the console graphics PSO path (slot 57) is still the draw gate.

So the bind gap is a PSO-creation gap, confirmed: with the Cs pack the title
binds the compute PSO and the 25 dispatch refusals disappear. The remaining
`0x40` AV is the per-frame texture-pointer path from #483, not the dispatch.

## What is next

1. Decode the 8-operand record code 46 record (2 containers) and the GFX10
   lane-mask shape (1 container), then re-merge to 2682.
2. Implement console slot 57 `CreateGraphicsPipelineStateX` from the console
   pipeline state to a real host PSO (no stub bind, no fabricated PSO); this is
   still why `draws=0`.
3. #490 stays draft: the `0x40`/Game Init return branch is still the crash, and
   the item remains unproven.

The depth-53 UAV skip, slot 25, identity, pack/profile and phase guard are
unchanged. No runtime translation was added.
