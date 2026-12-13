# The six shape-check defects from the review are closed

- date: 2026-12-14
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- review: `docs/evidence/2026-12-14/records-shape-review.md` (`24be3f43`)
- change: `c2d3cc8b` on top of `24be3f43`
- supersedes the fail-open note in `2026-12-14-shape-check.md` §5 item 2 (rule 5 now
  refuses an unsized element)
- **No real-GPU run was made.** Only the WARP crash-safety pair in §3.

---

## 1. What was wrong, and what changed

| # | review | fix |
|---|---|---|
| 1 | rule 5 **failed open** when `element_bytes == 0` (unknown typed buffer format), the one unchecked OOB case (`view_fits.rs:154-157`) | `view_fits` returns `Mismatch::BufferElement { format }` (class `buffer-element`). The size is still derived where the format table knows it (`typed_format_bytes`), so only a genuinely unsizable view is refused: BC, video and the typeless buffer-only formats cannot be typed buffer views, so no legal view is lost |
| 2 | an **MSAA RTV was always refused**: `view_shape` set `multisample` only for SRV 6/7 and DSV 5/6, and an RTV's MS dimensions are 6/7 (`D3D12_RTV_DIMENSION`) | `(Rtv, 6 \| 7)` marks the view multisampled; the array fields stay at words 3/4, and a single-sample RTV on an MS resource still fails rule 7 |
| 3 | the **kept target host could be freed**: a refusal left `rtv_resources`/`depth_resources` naming it but nothing named it for the list | `resolve_target_view(handle, list)` now takes the recording list and, on *either* refusal (format flags, shape), calls `keep_target_host(list, recorded)` -> `stamp_list_host` -> `scheduler::note_reference`. The Clear paths previously named nothing here (the barrier's `stamp_host` uses `CURRENT_LIST`, which is 0 during a clear) |
| 4 | **liveness**: `entry_plan` accepted `gpu_address != 0`; retirement nulls `host` and leaves the address | `record_resource_live(pointer)` requires a non-null host, not retired, not deferred, and still in the registry. `entry_plan` (buffer and texture arms) and the constant/CBV arm resolve to `Null` (counted `stale`) instead of building a view over a dead wrapper |
| 5 | **pooled pages**: `size_bytes` was the wrapper's `host_bytes` (the page), so a view inside the page but past the suballocation read its neighbour | a buffer's own range is its console `width` (the suballocation); `host_bytes` is used only when `width` is 0 or for a texture |
| 6 | `record_plan` ignored `_kind` on the copy path: `resolve_copied_records` passed a hardcoded `CellKind::Cbv`, so every copied record was rebuilt as a CBV | `record_declared_kind(record)` names the view's own role: constant -> CBV, `ViewDesc::Buffer` and SRV views -> SRV, UAV views -> UAV. `resolve_copied_records` uses it; the resolver's shader-declared kind still wins where it exists |

## 2. Tests, each watched red first

```text
command: cargo test -p riptide-loader --lib view_fits
result: 2 failed (rule_five_refuses_a_buffer_whose_element_size_is_unknown,
        a_multisampled_rtv_over_a_multisampled_resource_fits), 9 passed -> 11 passed after the fix
command: cargo test -p riptide-loader --lib descriptor_record_tests
result: 4 failed (a_record_over_a_hostless_wrapper_resolves_to_null,
        a_pooled_buffer_is_bounded_by_its_own_range,
        a_copied_record_is_rebuilt_as_the_kind_it_names,
        a_kept_target_host_is_named_for_the_list) -> 41 passed after the fix
```

The red reasons, read from the runs:

- rule 5: `expect_err` got `Ok(())` — the unbounded range passed.
- MSAA RTV: `TEXTURE2DMSARRAY is a multisampled view` failed (decode said false).
- liveness: `no host, no view` — a host-null wrapper planned `EntrySrv`.
- pooled: `left: 65536, right: 256` — the page's host_bytes.
- copy kind: `a buffer view is an SRV, not a CBV` — the stub answered `Cbv`.
- kept host: `the list that binds the kept host names it` failed — nothing named it.

Each test also asserts the fitting case (`Constant`/`EntrySrv`, the last three
slices, the SRV/UAV roles), so none is vacuous.

Gates at `c2d3cc8b`:

```text
command: cargo fmt --all -- --check
result: exit 0
command: cargo clippy -p riptide-loader --lib --release -- -D warnings
result: exit 0
command: cargo test -p riptide-loader --lib
result: 994 passed, 0 failed
command: cargo test -p riptide-loader --lib --release
result: 994 passed, 0 failed
```

A first draft of the liveness test used a fake host pointer; the GPU-address
scan then called `GetDesc` on it and the test process faulted. The tests now seed
`resource_width_cache` for that pointer, exactly as a real create does, so the
scan never calls into a fake host — the suite is clean in parallel and
single-threaded.

## 3. WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`)

Both halves: `commit=c2d3cc8b`, runner `24797732…9BB10E`, `warp=True (flag file)`, the
2026-12-13 env list (`RIPTIDE_CPU_PROFILE=1`, `RIPTIDE_DESC_LOCK_CHECK=1`,
`RIPTIDE_BIND_TRACE=1`, …, `run-env.txt` in each cache). Caches
`shape2-warp-off-3`, `shape2-warp-on-3`.

```text
command: tools\run-bounded.ps1 -Exe …\game_scarlett_master.exe -Cache … -Warp (twice, records off then on)
result: timeout=False driver-kill=False both halves; STOP-AT-FRAME n=3, presents=2, no minidump
```

| run | env | presents | dump | `DESC-RECORD` |
|---|---|---|---|---|
| off | records switches unset | 2 | none | absent |
| on | `RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0` | 2 | none | `writes=37 inline=0 no_shadow=0 refused=1 refuse_encode=1 resolves=9 cache_hits=0 rebuilds=3 stale=3 shape_refused=0 window=0 deferred=0 deferred_stale_host=0 inplace_inflight=0 ns=2724100 rebuild_ns=2676300` |
| on | — | — | — | `DESC-RECORD-ENTRY writes=30 resolves=0 stale=0 entries=30`, `DESC-RECORD-TARGET resolves=8 rebuilds=0 stale=4` |
| on | — | — | — | `DESC-CELL-GATE named=6 written=48 inplace_inflight=0 blocked_*=0` |

Boot parity: same STOP, same present count, no device loss, no dump. The OFF half
shows the same `ERASE-FAULT`/`ERASE-NOOP presents=2` diagnostics as every earlier
OFF run. `shape_refused=0` is expected on WARP: it faults before a table bind, so
the entry path is exercised only by the 3 constant/entry rebuilds, which fit.
`run-env.txt` says `dirty=1` only because the launcher's lock file lived at
`tools/game.lock` inside the repository; the tree is clean after the run.

## 4. What this does not prove

1. Crash safety at STOP 3, not the fix on a real GPU. The read is still
   `shape_refused=` at frame ~900 (§5 of the analysis note): `> 0` proves the
   mechanism, `= 0` through 1400 refutes it — and after item 1 that zero is no
   longer excused by an unchecked buffer record.
2. The liveness and kept-host fixes fire only when a re-placement lands under a
   recorded view; WARP reaches neither. Their proof is the unit tests and the
   counters (`stale`, `TARGET-TARGET stale`) on the real run.
3. `record_declared_kind` is a policy choice for a copy (no bind exists at copy
   time). If the title copies a record into a heap it later binds with another
   kind, the resolver's declared kind still wins at the bind; only the copy-time
   host bytes may be one role ahead, which is what a CBV-only rebuild was doing
   for every kind.
