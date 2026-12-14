# The shape check did not stop the hang: the log diff, the candidates, and the instrumented run

- date: 2026-12-14
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- hangs: `gpu-shape-1400` (`2343d40e`, 29 MB log), `gpu-records-1400` (`4e87a9f2`, 27.8 MB)
- clean: `gpu-shape-900` (`2343d40e`, STOP 900), records-OFF `validate-1400` (`abe140cd`,
  165 MB, reaches present 1370 and stops at the VRAM guard)
- change under test: `e6383bcf` (instrumentation only, default off)
- **No real-GPU run was made for this note.** The runs above already exist; only the WARP
  crash-safety pair of §5 was made, with the new switches on.

---

## 1. What the three logs say

| run | last present | last `ExecuteCommandLists` | stall dump | DRED |
|---|---|---|---|---|
| `gpu-shape-1400` | frame 933, token `0x3a5` | `waits present-copy … value=933` (933 submits in the run) | `D3D12-GPU-STALL=0` | `D3D12-DRED=0` |
| `gpu-records-1400` | frame 933, token `0x3a5` | same, 933 submits | 0 | 0 |
| `gpu-shape-900` | frame 900 | — | — | — |

Both hang runs stop logging at the same place: the present-copy submission of frame 933.
`DEVICE-REMOVED=0` and `D3D12-GPU-STALL=0` in both: the process was still blocked in its own
fence wait when the outer `run-bounded.ps1` watcher saw `nvlddmkm` 153 and killed it
(`RUNNER-KILL`). **So neither hang run contains a removal diagnostic at all** — that is the
gap §4 fills.

After the last present both logs carry ~20-22 k further lines: the on-demand placed-SRV
storm (`DESC-PLACED-RESOURCE created …` with `gpu=0x0`, which is harmless — that is
`GetGPUVirtualAddress` on a *texture* — plus `D3D12-VIEW Device.CreatePlacedSRVX`), 2 285
placed resources and 2 289 view creates in `gpu-shape-1400`. The records-OFF run has the
same storm (1 193 placed resources at frames 925-940) and survives it to 1 370, so
**the storm itself is not the trigger**.

## 2. The diff: frames 920-933, both hang runs vs records off

Per-present event counts (frames delimited by `D3D12-PRESENT frame=N`), 925-940:

| token | OFF | ON (`gpu-shape-1400`) |
|---|---|---|
| `D3D12-PRESENT` | 32 | 17 (935-933 only; the log ends) |
| `DESC-PLACED-RESOURCE` | 1 038 | 2 851 |
| `D3D12-VIEW` | 1 056 | 2 864 |
| `D3D12-RESOURCE` | 5 162 | 14 234 |
| `CBV-SOURCE-UNREGISTERED` | 522 | 1 657 |
| `D3D12-LIST` | 304 | 178 |

Read: the OFF log is at a different point of the same loading phase (its placed storm is at a
different frame), and the ON runs spend the window in the storm. Nothing here separates the
runs. The *record* work of 900-933 is not in the log at all: the `DESC-RECORD*` lines are
60-frame reports, and the last one is the frame-900 report:

```
gpu-shape-1400:  resolves=2800 cache_hits=1454 rebuilds=145 shape_refused=13 window=0
                 DESC-WINDOW binds=13 reused=0 filled=13 freed=13 exhausted=0
                 CELL-GATE blocked_creation=806   ENTRY resolves=1399   TARGET resolves=4390 stale=562
gpu-records-1400: resolves=2809 cache_hits=1428 rebuilds=178 window=0 stale=33
                 DESC-WINDOW binds=14 reused=0 filled=14 freed=14
                 blocked_creation=745   TARGET stale=610
```

Both hang at the same present with and without the shape check, and with different
`rebuilds`/`shape_refused` counts. **A shape-fits question is therefore not the trigger**; the
hang is something the resolver does that both builds do identically inside frames 900-933.

## 3. Candidate classes, ranked by what the logs and the code support

1. **A record that resolves to `Null` leaves the previous host descriptor in the cell.**
   `resolve_record_cell_unlisted` writes a null only through `null_plan_requested` on the
   *mirror/tail* path; its own `HostCellPlan::Null` goes to `apply_console_plan` → `false`,
   so no bytes are written, and the key is then noted (`if wrote || (Null && writable)`), so
   it is not retried. The cell keeps whatever descriptor it had, which may name the host the
   re-placement just retired. `stale=31/33` and the new trace's `plan=null wrote=false` lines
   (seen at boot on WARP) are this path. **Supported**: it is record-only, deterministic per
   frame, and invisible to the shape check. It is also the class the shape check cannot
   refuse: the *new* answer (null) is written as nothing.
2. **A window bind whose cells are not what the shader reads.** `binds=13/14` per window, all
   `fresh`, all `freed` in the same window, `reused=0`: every window is filled and copied by
   `CopyDescriptors` from the console cells, then freed when the fence completes. If a fill
   races a free (scheduler naming), the GPU reads a mixed cell. **Plausible**: the canary
   covers `write_record_cell`, not window fills; `window_out_of_heap=` now covers the ring's
   range (structurally inside the heap, so expected 0).
3. **A staged create into a cell of the wrong heap kind.** `blocked_creation=745/806` per
   window: the cell gate refuses that many view creates. A refused create leaves the cell as
   it was while the title believes the new view is there. **Plausible**, shared with the
   default path, but records ON changes how many cells are gated.
4. **A kept target host that is released.** `TARGET stale=562/610`, `rebuilds=0`: the target
   path never rebuilds in this run and keeps the recorded host on every refusal. Before
   `c2d3cc8b` nothing named that kept host for the Clear paths. **Plausible**, record-only,
   and now named (but not proven).
5. **A record resolving to a resource whose GPU VA differs from what the table expects**
   (CBV offset/size). The CBV range check bounds it; a *same-shape* different resource gives
   wrong content, not a fault. **Unlikely to fault.**
6. A null RTV/DSV bound with a draw: we never write a null target (the refusal keeps the
   host), and Clear with an all-zero view is the invalid-argument class the code already
   avoids. **Unlikely.**

## 4. The instrumented run (one run, real GPU, user present)

Everything below is added by `e6383bcf`; all of it is default off.

- **DRED names**: `ID3D12Object::SetName` on every host resource we create
  (`riptide:va=<console>:dim=…:…:bytes=…`), every descriptor heap (`riptide:heap:…`) and every
  constant upload (`riptide:upload:title=…`). DRED's `D3D12_DRED_ALLOCATION_NODE` lines now
  carry the name.
- **`D3D12-DRED-PAGE-FAULT-LOOKUP`**: the page-fault VA described against our registry —
  console VA, host, GPU base, bytes, dimension/format, retired/deferred — and the constant
  uploads, else the nearest allocation below. Reads wrappers only, never the removed device.
- **`DESC-RECORD-TRACE-RING`** (last 32 record events) and **`DESC-RECORD-CONTEXT`** (record
  counters plus the placement book and its newest 16 ranges) at every removal and stall.
- **`D3D12-GPU-MARKERS`** at a removal: the submit ring with each list's draws, PSO, largest
  descriptor index and the heap start/stride. Before this the ring printed only at a stall,
  which the watchdog kill never reached.
- **`RIPTIDE_DESC_RECORD_TRACE=1`**: the same events live (`site=rebuild|window|copy|
  target-refused|target-rebuild`, cell, key, kind, plan, host, gpu, offset, size, list,
  wrote, note).

Exact run (the 2026-12-14 real-GPU env, plus four switches):

```text
RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0
RIPTIDE_DRED=2 RIPTIDE_DESC_RECORD_TRACE=1 RIPTIDE_GPU_MARKER=64
RIPTIDE_CPU_PROFILE=1 RIPTIDE_DESC_LOCK_CHECK=1
RIPTIDE_NATIVE_PACK=…\pack-new-17.hsh  VICTORY_VIEW_HEAP_LIMIT=999999
RIPTIDE_STOP_AT_FRAME=1000   (1000 > 933, so the hang is inside the run)

powershell -NoProfile -File tools\run-bounded.ps1 `
  -Exe '…\game_scarlett_master.exe' `
  -Cache '…\gpu-instrumented-1000' -RealDevice
```

Read, in this order:

1. `DEVICE-REMOVED` / `D3D12-DRED page-fault va=` / `D3D12-DRED-PAGE-FAULT-LOOKUP`: the VA
   and the allocation. If it names a `riptide:` allocation, the candidate class is decided
   (which resource, which shape, and whether it was `retired=true`).
2. `D3D12-DRED breadcrumb list=… pso=… last_op=`: the command that faulted with the last PSO.
3. `D3D12-GPU-MARKERS`: the newest submit's lists, draw counts and descriptor index, matched
   to the breadcrumb's list pointer.
4. `DESC-RECORD-TRACE-RING`: the last record events before the submit — look for
   `plan=null wrote=false` (candidate 1), `site=window` near the end (candidate 2), or a
   `target-refused … note=kept` (candidate 4).
5. `DESC-RECORD-CONTEXT`: `shape_refused`, `stale`, `window_out_of_heap`.

If the fault VA is inside a **retired** wrapper or inside no allocation at all, candidates 1
and 4 are the live ones. If it is inside a live wrapper of the wrong shape, the shape check's
input (the stored description) is the problem, not the fits test.

## 5. Gates and the WARP crash-safety pair (`e6383bcf`)

```text
command: cargo fmt --all -- --check
result: exit 0
command: cargo clippy -p riptide-loader --lib --release -- -D warnings
result: exit 0
command: cargo test -p riptide-loader --lib
result: 997 passed, 0 failed
command: cargo test -p riptide-loader --lib --release
result: 997 passed, 0 failed
```

New tests, each watched red by mutating its own predicate (the `<=` of the ring bound, the
"inside" test of the VA lookup, the switch itself):

- `descriptor_record::tests::a_window_ring_is_bounded_by_the_host_heap`
- `d3d12_xs::descriptor_record_tests::a_page_fault_va_is_named_by_its_wrapper`
- `d3d12_xs::descriptor_record_tests::the_record_trace_switch_follows_its_env_and_dred`

WARP pair, STOP 3 (`pack-warp-4`, heap limit 802815), cache `inst-warp-off-3` (plain) and
`inst-warp-on-3` (records on + `RIPTIDE_DRED=1 RIPTIDE_DESC_RECORD_TRACE=1
RIPTIDE_GPU_MARKER=32`): both `timeout=False driver-kill=False`, `STOP-AT-FRAME n=3`,
`presents=2`, no minidump. The ON half prints `D3D12-DRED enabled level=1`,
`DESC-RECORD-TRACE …` live, and the new report fields
(`… window_out_of_heap=0`, `DESC-WINDOW … out_of_heap=0`). So the instrumentation is
crash-safe on the bench; it is not exercised for a real removal there (no fault occurs).

## 6. Limits

1. The candidates in §3 are ranked, not proven. The run in §4 decides between 1, 2 and 4 from
   the fault VA and the trace ring.
2. DRED on NVIDIA shows the page-fault VA and the allocation lists only when the driver
   reports a page fault; a pure hang (no fault) gives breadcrumbs only, which is why the
   marker ring and the record ring are printed at a removal *and* a stall.
3. `RIPTIDE_DRED=2` needs Windows 10 2004+ and the D3D12 layer's DRED interfaces; WARP
   reports them as available at level 1.

## 7. Candidate 1 is fixed (`d5a79f7e`)

A plan that resolves to nothing now writes the **null view of the declared kind** into the
record cell, through the same gate and lock as any view, and only then is the key noted.
Before this, `resolve_record_cell_unlisted` passed `Null` to `apply_console_plan`, which
wrote nothing, and then noted the key: the cell kept the previous descriptor, which could
name the host the re-placement had just retired. `NullIncompatible` writes its null from the
same helper (the `apply_console_plan` arm no longer writes, so there is one null write per
path), and the `write_tail_*` skip is bypassed deliberately: it answers for a cell this
layer last wrote, and a record cell may hold a title descriptor it never recorded.

The audit of the other plans that note a key without a write:

| plan | bytes written | key noted | reference risk |
|---|---|---|---|
| `Null` | **now** the null view of the kind | only when the null was written | none: a null SRV/CBV read and a null UAV write are defined |
| `NullIncompatible` | same helper | same | none |
| gate refused (any plan) | nothing (old bytes stay) | **not** noted, deferred, host pinned (`pin_deferred_record_hosts`) | none: the old host cannot be released while the list reads it |
| view create failed (writable permit) | nothing | not noted, retried | none: the cell's existing bytes were already named to the registry, so retirement still sees the reference |
| `CellRewrite::Unchanged` (epoch only) | nothing needed | refreshed | none: same record, kind and host |
| kept target (`resolve_target_view`) | nothing | n/a | none: `rtv_resources`/`depth_resources` and `note_shadow_cell` still name the recorded host, and `keep_target_host` names it for the list |
| `resolve_copied_records` failure | `zero()` over the cell | n/a | none |

Red test: `d3d12_xs::descriptor_record_tests::a_null_plan_leaves_no_reference_to_the_previous_host`
— a cell whose bytes name host H, resolved through an entry record no table holds (plan
`Null`), must not name H afterwards (`stale_host_named_by` → `None`) and no longer decode as
a record. Watched red first: with the old code the cell still named H. The fake host device
must be `#[repr(C)]` (a Rust-layout struct may put the vtable anywhere) and the fake creates
use `desc_host_readable`, not `desc_readable` (the latter commits a title page).

Gates: fmt 0, clippy `-D warnings` 0, **998** lib tests debug and release.
WARP pair, STOP 3 (`pack-warp-4`, heap limit 802815), caches `null-warp-off-3` / `null-warp-on-3`:
both `timeout=False driver-kill=False`, `STOP-AT-FRAME n=3`, `presents=2`, no minidump,
`inplace_inflight=0`; the ON half counts the three boot null writes as `rebuilds=6` (was 3).


