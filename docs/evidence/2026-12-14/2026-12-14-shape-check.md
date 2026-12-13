# The shape check lands: a stored view must fit the resource current at its address

- date: 2026-12-14
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- change: `cbeea38d` on top of `f3cadc10`
- analysis this implements: `docs/evidence/2026-12-14/2026-12-14-gpu-records-1400-shape-analysis.md` §2-3
- design: `docs/design/descriptor-records.md` §3 (resolution), §3.1 (consumers), §4 (caching)
- **No real-GPU run was made.** Only the WARP crash-safety pair below. The 2026-12-10 /
  2026-12-13 GPU-hang rules stay in force; the first real-GPU read is
  `DESC-RECORD shape_refused=` at frame 900-933 (§4).

---

## 1. What changed

A record names a console address and a *stored* view description. The resolver asks
"which resource lives at this address **now**" and rebuilds the old description over it.
The old description may demand more than the new resource holds, and the GPU then reads
outside it. The default path never does this: it keeps the old, still-valid host.

`hle/view_fits.rs` (new, pure) holds the check:

```text
view_fits(view: ViewShape, resource: ResourceShape) -> Result<(), Mismatch>
```

Seven rules, one per test in the module: format family (a texture view castable within
the resource's family, or the resource typeless of it; a depth resource accepts its plane
of the same bits), dimension, `MostDetailedMip + MipLevels <= resource mips` with
`UINT_MAX` = all remaining (and the most detailed mip must exist), `FirstArraySlice +
ArraySize <= max(1, DepthOrArraySize)`, `FirstElement + NumElements * element <= resource
bytes`, CBV `offset + size <= resource bytes`, and a multisample view only on a
multisample resource (and vice versa).

`view_shape(role, words)` decodes the description the record keeps: the SRV union starts at
word 4 (`Shader4ComponentMapping` + padding), the UAV/RTV/DSV union at word 2, cube arrays
count cubes times six, and the DSV dimension enum has no buffer entry (TEXTURE1D is 1 where
SRV/RTV has BUFFER). A buffer view chooses its own format (a buffer resource carries
none), so rule 1 is a texture rule; the byte range is what bounds a buffer.

Wiring (`crates/riptide-loader/src/hle/d3d12_xs.rs`):

| site | what is checked | answer when it does not fit |
|---|---|---|
| `entry_plan`, `ViewDesc::View` (EntrySrv, EntryUav) | texture shape against the resource at `base` | `NullIncompatible` |
| `entry_plan`, `ViewDesc::Buffer` (buffer view rebuild) | stored byte range against the resource at `base` | `NullIncompatible` |
| `record_plan`, `RecordKind::Constant` (CBV) | `offset + size` against the resource at the address | `NullIncompatible` |
| `resolve_target_view` (RTV/DSV) | texture/buffer shape against the resource at the title VA | no rebuild; keep the last valid host (§3.1) |

`HostCellPlan::NullIncompatible` writes the **null view of the declared kind** through the
cell gate (`apply_console_plan` → `write_null_cbv`/`write_null_srv`/`write_null_uav`, under
`DESC_WRITE_LOCK`, only with a writable permit), so an incompatible cell never keeps the
bytes of a view over a resource it does not cover. The same plan on the mirror/tail path
goes through `null_plan_requested`, as an undecodable cell already did.

Counters: `DESC-RECORD` gains `shape_refused=`; the first 8 refusals print
`DESC-RECORD-SHAPE n=… role=… class=… view=[…] resource_dimension=… resource_format=…
resource_mips=… resource_slices=… resource_samples=… resource_bytes=…` with the mismatch
class (`format`, `dimension`, `mips`, `array`, `buffer-range`, `cbv-range`,
`sample-count`).

```text
command: cargo fmt --all -- --check
result: exit 0
command: cargo clippy -p riptide-loader --lib --release -- -D warnings
result: exit 0
command: cargo test -p riptide-loader --lib
result: 988 passed, 0 failed
command: cargo test -p riptide-loader --lib --release
result: 988 passed, 0 failed
```

## 2. Tests, each watched red first

- `view_fits::tests::rule_one_refuses_a_view_of_another_format_family` … `rule_seven_…`
  (seven tests, one per rule). Red: the stub `view_fits` returned `Ok(())`, all seven
  failed on the expected `Mismatch`; green after the rules were written. The typeless
  resource, the sRGB/unorm pair and the depth plane (`40` over `39`, `45` over `44`) are
  asserted positive so the rule is not a blanket refusal.
- `view_fits::tests::a_buffer_view_decodes_its_byte_range` and
  `a_texture_view_decodes_its_mips_and_slices_per_role` — the decoder. Red: the first
  run read the array slice from `base + 1` (the mip word) and mapped the DSV
  `TEXTURE2DARRAY` as dimension 5; both assertions failed until the per-role offsets were
  written.
- `d3d12_xs::descriptor_record_tests::a_texture_record_over_a_smaller_resource_is_refused_and_counted`
  and `…::a_constant_record_past_the_current_resource_is_refused` — the wiring. Red proof:
  with the two `return HostCellPlan::NullIncompatible` sites replaced by
  `return HostCellPlan::Null`, both tests failed on the plan (and no counter moved);
  restored, both pass. Each also asserts the fitting case is still rebuilt
  (`EntrySrv`/`Constant`), so the test is not vacuous.

## 3. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`)

Both halves: `commit=cbeea38d`, runner `7CFC122E…98FC1`, `warp=True (flag file)`, the
2026-12-13 env list (`RIPTIDE_CPU_PROFILE=1`, `RIPTIDE_DESC_LOCK_CHECK=1`,
`RIPTIDE_BIND_TRACE=1`, …, `run-env.txt` in each cache), lock `tools/game.lock`.
Caches `shape-warp-off-3`, `shape-warp-on-3`.

```text
command: tools\run-bounded.ps1 -Exe …\game_scarlett_master.exe -Cache … -Warp (twice, records off then on)
result: timeout=False driver-kill=False both halves; STOP-AT-FRAME n=3, presents=2, no minidump
```

| run | env | presents | dump | `DESC-RECORD` |
|---|---|---|---|---|
| off | records switches unset | 2 | none | absent |
| on | `RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0` | 2 | none | `writes=37 inline=0 no_shadow=0 refused=1 refuse_encode=1 resolves=9 cache_hits=0 rebuilds=3 stale=3 shape_refused=0 window=0 deferred=0 deferred_stale_host=0 inplace_inflight=0 ns=2868200 rebuild_ns=2822600` |
| on | — | — | — | `DESC-RECORD-ENTRY writes=30 resolves=0 stale=0 entries=30`, `DESC-RECORD-TARGET resolves=8 rebuilds=0 stale=4` |
| on | — | — | — | `DESC-CELL-GATE named=6 written=48 inplace_inflight=0 blocked_*=0` |

Boot parity: same STOP, same present count, no device loss, no dump, `inplace_inflight=0`.
The OFF half shows the same `ERASE-FAULT`/`ERASE-NOOP presents=2` diagnostics as the
2026-12-13 `fixes-warp-off-3` run, so those lines are pre-existing and not this change.
`shape_refused=0` on WARP is expected: WARP faults before a table bind (AGENTS.md), so the
resolver never rebuilds against a re-placed resource beyond the 3 constant/entry rebuilds,
which fit. **This pair proves the switch is still crash-safe, not that the check fires.**

### 3.1 Deviation: RTV/DSV keep the last valid host instead of a null

`resolve_target_view` counts a shape refusal (`shape_refused=`, `TARGET-STALE`) but does not
write a null view. An all-zero RTV/DSV cell is an invalid argument to
`ClearRenderTargetView`/`ClearDepthStencilView` (the existing code says so at
`write_null_uav`'s neighbours and refuses to null a DSV), and the target bind copies the
descriptor at the `OMSetRenderTargets` call. Keeping the last valid host is exactly what
the default path does, and the counter names it. The stale `view_descs` mapping is
unchanged, so the next bind tries the check again.

## 4. What a real-GPU run reads first

1. **`shape_refused` before frame 900.** `> 0` with `DESC-RECORD-SHAPE` lines naming a
   `class` proves the mechanism of the 1400 analysis; `= 0` through frame 1400 with no hang
   **refutes** it, and the next suspect is the buffer/image decode path itself (§2 of the
   analysis note).
2. **No new refusals where the old path worked.** `shape_refused` should be small; every
   line names the view and resource descriptions, so a false refusal is identifiable from
   the log. A false refusal costs a null view (missing draw) but cannot read out of
   bounds.
3. **Boot parity with records OFF** at 600, then 1000/1400, per
   `docs/design/descriptor-records.md` §10.

## 5. Limits

1. The check is pure and offline-tested; the *mapping* it sees (stored host words → shape)
   is the decoder above, not a driver-mediated description. A record whose stored words
   were already wrong at creation is checked against the same decoding, not against what
   the driver would have done.
2. `format_family` covers the DXGI formats this title uses and their families; formats it
   does not know (video, BC beyond the table) make a texture view fail rule 1 (safe:
   refused, counted). Typeless *views* are refused (D3D12 refuses them too, except the raw
   buffer form, which is a buffer and skips rule 1).
3. The shape check runs only on a rebuild (a cache miss), so the steady-state `ns/resolves`
   path is unchanged; `rebuild_ns` now includes the resource lookup.
4. WARP cannot bind a table, so the entry-SRV/UAV path is validated by unit tests and the
   constant/buffer rebuilds at STOP 3, not by a real bind.
