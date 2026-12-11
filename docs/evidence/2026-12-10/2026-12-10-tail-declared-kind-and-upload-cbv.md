# The composite's CBV cell: tail path takes the pack's declared kind; a loader upload CBV

Date: 2026-12-10 (run window 2026-12-11). Host: Windows 11 Pro 10.0.26200;
AMD Ryzen 7 7800X3D; NVIDIA RTX 5080 (unused: WARP bench only); Rust 1.98.1.

Commits on `research/483-pso-gap` (no push):

- `2996059a` probe: plan-probe window + `DESC-PLAN-WATCH` before the range caches.
- `f395de71` fix: the tail path uses the pack's declared cell kind, not the root range.
- `c99f93fd` probe: `DESC-TAIL-WATCH`/`DESC-TAIL-NOTE` name the tail decision.
- `2eacfe9f` fix: a CBV over a loader-owned upload rebuilds on the upload's GPU VA.
- docs: this note.

## The failing cell, measured

GBV at `68446522` (before this slice) named `id=939` heap index 372600
(`gbv-after-shadow`). With the new probes at `2996059a` (`descplan-composite`,
STOP 10) the same index resolves to byte offset **0xb5ef00**, which is
**past the 10 MB backed shadow** of the title descriptor heap:

```text
DESC-HEAP-SHADOW va=0x17c90000 logical=39845888 backed=10485760
DESC-TABLE-TARGET frame=2 label=graphics table slot=0 offset=0xb5ef00 cached=false mirrored=0 skipped=[0,1,2,3]
DESC-TAIL-NOTE index=372600 kind=Cbv declared=Some(Cbv)
DESC-TAIL-WATCH index=372600 cell_byte=0xb5ef00 kind=Cbv declared=Some(Cbv) in_table=true plan=rebuild title=[00000000,00000000,00000000,00000010,...] host=[00000000,00000000,00000000,00000000,...] recorded=None
```

The bind-time mirror **skips every cell** (`readable_runs` refuses the unbacked
tail), so the whole table is served by the submit-time tail path
(`tail_bind_in_place`, `d3d12_xs.rs:7566`; `sync_tail_page`,
`d3d12_xs.rs:7679`). Until `f395de71` that path called
`translate_console_cell(&words, kind, None)` (`write_tail_cell`,
`d3d12_xs.rs:7834`): it used only the root range's register type, so a cell the
title's range types SRV but the pack declares `BufferKind::Cbv` was rebuilt as
an SRV. GBV 939 compares the descriptor type in the heap with the shader's
register type, and the PS reads b0 as a CBV.

## Root cause and fixes

1. `note_tail_table_kind` (`d3d12_xs.rs:7528`) now takes the pipeline's
   `buffer_kinds_for_slot` and stores `(CellKind, Option<BufferKind>)` per heap
   cell, using the same `cell_kind_for` decision the bind-time mirror uses
   (`d3d12_xs.rs:11704`). `sync_tail_page`/`write_tail_cell` consume it, so the
   pack's declared kind wins over the range in the tail path too. Red:
   `the_tail_path_takes_the_packs_declared_cbv_over_an_srv_range` (fails with
   the declared kind ignored, passes with it).
2. The plan then became `rebuild` but the write still failed: the recorded view
   is over the **constant-upload book**, a loader-owned resource
   (`loader_owned_gpu`, `d3d12_xs.rs:10905`), which
   `create_decoded_cbv_view` could not resolve (it searched only title
   wrappers), so the cell kept its old descriptor. `cbv_upload_location`
   (`d3d12_xs.rs:11287`) creates the CBV over the upload's own host GPU VA
   (256-aligned, whole-256 size, bounded by the upload). Red:
   `a_cbv_over_a_loader_upload_uses_the_uploads_own_gpu_va`.
3. Host-stride audit of the flagged sites: `7633` (skipped-cell zeroing) used
   `record.stride` on host memory; it now uses `host_offset` (host increment is
   64 on WARP, console stride 32). The other uses are console/title units
   (`6755, 7054, 7648, 8215, 11217-11218, 26630, 26782, 27290`), host units
   already (`17354`), or diagnostics that still read host cells with the console
   stride (`27085, 27554, 27744`) — left as diagnostics, not behavior.

## Gates

`cargo fmt --all -- --check` clean; `cargo clippy -p riptide-loader --lib
--release -- -D warnings` clean; `cargo test -p riptide-loader --lib` 913
passed (debug and `--release`).

## GBV run (`gbv-uploadfix`, STOP 10, pack-warp-3, `2eacfe9f`)

```text
D3D12-MSG sev=ERROR id=646 count=1   (known)
D3D12-MSG sev=ERROR id=527 count=1/2 (known)
D3D12-MSG sev=ERROR id=822 count=1/2 (known)
D3D12-MSG sev=ERROR id=1003 count=1/2 (known static-upload class)
D3D12-MSG sev=ERROR id=709 count=1/2 (known pass-through root constants)
id=939 count=0
```

The composite draws at frames 2-4 ran with GBV (`COMPOSITE-PROBE n=0..2`,
`b0_8=0xb5dea0/0xb7dea0/0xb9dea0`); 939 is gone. No 1016 beyond the startup
message.

## Control 600: blocked at frame 4 (pre-existing on WARP)

`control600-tailfix` (STOP 600, no GBV) ends:

```text
D3D12-STREAM frame=4 lists_frame=0 ... draws_frame=3 dispatches_frame=0 copies_frame=0
D3D12-SUBMIT reason Queue.ExecuteCommandListsX before=0x887a0005 (DXGI_ERROR_DEVICE_REMOVED)
DEVICE-REMOVED reason=0x887a0005 frame=4 presents=3 source=submit
```

The title then int3s (`BREAKPOINT frame 4 game_scarlett_master.exe+0x2474606`)
and writes a dump. This is not this slice: the control at `68446522`
(`stride2-control600`) has the same frame-4 removal (`source=fence-watch`), and
`guard/shadow/placed-control600` have the same three dump sites. No CPU-PROFILE
line is printed (first report is frame 60), so `misses` is unavailable at 600.
Last reachable control frame, STOP 3 (`records-off-s3`):
frames=3, draws_frame=4, `desc_translate_hit=0 desc_translate_miss=0`.

## Descriptor-records slice-2 pair (STOP 600 blocked; measured at STOP 3)

`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0` (`records-on-s3`):

```text
STOP-AT-FRAME n=3
DESC-RECORD writes=7 inline=0 no_shadow=0 refused=1 refuse_encode=1 refuse_stride=0 refuse_unreadable=0 resolves=6 cache_hits=0 rebuilds=0 stale=0 window=0 ns=4406800
D3D12-STREAM frame=3 ... draws_frame=4
```

Off (`records-off-s3`, defaults): no `DESC-RECORD` line; frames=3,
draws_frame=4, `desc_translate_hit=0 desc_translate_miss=0`.

Both runs stop cleanly at frame 3 (no dump); the 600-frame pair needs the
frame-4 WARP removal understood first.

## Follow-up: the frame-4 removal is a WARP worker null read

`dred-frame4` (STOP 6, GBV, `RIPTIDE_DRED=2`, `12853d0e`):

```text
D3D12-DRED enabled level=2 auto-breadcrumbs=forced page-fault=forced
D3D12-DRED page-fault va=0x0 existing=0x0 recent_freed=0x0
D3D12-DRED breadcrumbs none
EXCEPTION first code=0xc0000005 rip=<module-less page> info0=0x0 info1=0x0
EXCEPTION stack depth=4 frames=["ntdll", "ntdll", "ntdll", <module-less page>]
DEVICE-REMOVED reason=0x887a0005 frame=4 presents=3 source=fence-watch
```

The repeated AV is a thread whose entire stack is ntdll plus a module-less
executable page (WARP's JIT), reading address 0; DRED has no breadcrumbs and no
page fault on WARP. The `INSERT-FAULT`/`ERASE-FAULT` lines that print with it are
the loader's own container-guard context (node in rsi), present identically at
`68446522` (14 vs 16), so they are not the cause. All `WARP-SKIP` draws remain
no-ops: the run has 0 `DrawInstanced without a bound host pipeline` and 1305
"not in the pack" lines by frame 4.

`bf830345` makes a plan whose GPU base is 0 a null descriptor
(`null_if_gpu_va_zero`; tests `a_descriptor_naming_gpu_va_zero_is_a_null_not_a_view`,
`a_host_cell_recording_a_zero_base_view_rebuilds_to_null`). It does not clear
the removal: `control600-nullfix` still ends at frame 4 with the same AV.

`c47c59fa` (`RIPTIDE_NULL_DESC=1`) sweeps bound table cells for a descriptor
whose dwords 0-1 are 0 with a non-zero size/format. It names the composite's
cell 2 (`[00000000,00000000,00000000,00000020,…]`), but the D3D12 host descriptor
layout is opaque: on WARP a valid CBV need not keep its VA in dwords 0-1, so the
sweep is a console-side probe only, not proof of a null resource.

Control 600 remains blocked at frame 4 (WARP device removal); GBV 150 and the
600-frame records pair cannot run until it is understood.

## Bisect with RIPTIDE_SKIP_WORK: not one command

`282a283f` adds `WORK-ID seq frame kind detail vs ps` (`RIPTIDE_WORK_LOG_FROM`)
and `RIPTIDE_SKIP_WORK from-to[,...]` for draws, dispatches and (with
`4082e32e`) render-target clears; binds and barriers stay recorded.

Work ids: frame 3 = clear 8, draws 9/10/11 (vs3035/ps1983, vs2619/ps2949,
vs4577/ps3321); frame 4 = clear 12, draws 13/14/15.

| skip | result |
|---|---|
| 8-10 (frame-4 draws) | removal frame 4, fence-watch |
| 5-7 (frame-3 draws) | removal frame 4, fence-watch |
| 8-15 (frames 3-4 draws + clears) | removal frame 4, fence-watch |
| + `RIPTIDE_SKIP_PRESENT_COPY=1` | removal frame 4 |
| + `RIPTIDE_MAP_UPLOAD=0` | removal frame 4 |
| 1-15 (all work frames 0-4) | **frame 5 reached**; removal at frame 6 as soon as work resumes |

So the fault is not one draw/dispatch/copy/clear: it needs a *second frame of
executed GPU work*. That points at resource/descriptor lifetime across frames,
not at one command. `RIPTIDE_RELEASE_PROBE=1` shows no
`D3D12-RELEASE-VIOLATION`; the one release-probe line has `refs=2`. DRED stays
empty on WARP. The removal debug string is raised in `try_upload_root_srv`
(loader PDB: `run+0x1143b7`) called from `list_draw` — the first API call after
the async removal, not the trigger.

Diagnostics `27085` (TINT-RESOLVE), `27554` (COMPOSITE-STATE) and `27744`
(COMPOSITE-VA) now read host cells with `host_offset` (host increment), not the
console stride.

## The title's Release is not early (measured)

`62035514`: `resource_release` now asks the release scheduler
(`release_or_defer`); a host named by an open list or a pending submission is
kept and freed by `drain_deferred_host_releases` when the wait observes its
fence. Red tests: `a_title_release_of_an_in_flight_host_defers`,
`a_title_release_with_no_named_list_is_immediate`. 919 tests pass, fmt/clippy
clean.

`control600-defer` (STOP 600, no GBV): `D3D12-RELEASE-INFLIGHT` count **0**,
`D3D12-RELEASE-DRAIN` count 0, removal unchanged at frame 4
(fence-watch). Every `ExecuteCommandLists` waits on the host fence
(`RIPTIDE_SUBMIT_WAIT_SECS=30`) and records the completion before returning, so
at a title Release no list naming the host is in flight. The early-free race
the title could have on console cannot occur here; the frame-4 removal is not
this.

The fence-mirror experiment (do not publish the enqueued Signal value) was
reverted: suppressing it caused a deterministic frame-1 write-to-0 in the title
(`game_scarlett_master.exe+0x2215c35`), so the title reads that word as
progress. `GetCompletedValue`/`SetEventOnCompletion` already pass through to the
host fence and report the real completed value on every queue.

## Minimal-set bisect: no single command is the trigger

Work ids (new numbering, clears included): frame 1 = clear 1; frame 2 = clear 2,
draw 3, clear 4, draws 5/6/7 (vs3035/ps1983, vs3035/ps1983, vs2619/ps2949,
vs4577/ps3321); frames 3/4 = clears 8/12 + draws 9-11/13-15.

| skip | removal |
|---|---|
| 1-4 | frame 4 |
| 5-7 | frame 4 |
| 1-7 (all frames 0-2 work) | frame 4, with only frame-3 work executed |
| 8-15 (frames 3-4 work) | frame 4 |
| 8-15 + `SKIP_PRESENT_COPY` | frame 4 |
| 1-15 | first work frame 5, removal frame 6 |
| 1-999999 (no work at all) | **STOP 6 clean** |

Work is necessary, but **no proper subset of work avoids the removal**: every
proper subset that still executes a frame leaves the fault, while skipping all
work is clean and moving the first executed frame moves the removal to the next
frame after it. The minimal set is therefore empty; the trigger is a *per-frame
GPU cycle* (a complete frame of work followed by another), not a command,
descriptor or release. A dump tied to one command cannot name it; the next
target is the producer target (cell 1, the 3840x2160 scene texture) and its
barrier/view state across the first two complete frames, where the known
527/1003 state classes repeat. No behavioral guess was committed: the previous
tail-kind, VA-0 and release hypotheses are all refuted by measurement.

## The trigger is ResourceDescriptorHeap indexing: a WARP JIT limit

Inverse bisect: execute exactly one work id, skip all others (`184a3bd0` adds
`RIPTIDE_SHADER_DUMP=<dir>`, which writes each bound stage's DXIL).

| only id | draw (vs/ps) | result |
|---|---|---|
| 3 | vs3035/ps1983, no sampling | **STOP 6 clean** |
| 5 | vs3035/ps1983 | clean |
| 6 | vs2619/ps2949 | removal frame 4 |
| 7 | vs4577/ps3321 (composite) | removal frame 4 |
| none | — | clean |

`dxc -dumpbin` on the dumped stages: the triggering shaders carry
`; Note: shader requires additional functionality: Resource descriptor heap
indexing`; the clean ones do not.

```text
ps-1983 (clean)   1983 0067A1CF...CEE41
ps-2949 (trigger) 2949 6973A71B...690D28   Resource descriptor heap indexing
ps-3321 (trigger) 3321 C6F3FAF2...F63346A  Resource descriptor heap indexing
vs-2619 (clean)   2619 AC3DB6AD...7EFF8
vs-3035 (clean)   3035 AEF6F42C...859A0
vs-4577 (trigger) 4577 EE614EE8...F38CF1440 Resource descriptor heap indexing
```

The DXIL is valid (dxc disassembles it without errors; the D3D12 PSO was created
and the debug layer reported no shader error). The crash is a null read inside
WARP's module-less JIT on a worker thread. Conclusion: **WARP fails on the first
draw whose PSO contains a shader using SM 6.6 `ResourceDescriptorHeap` dynamic
indexing**. That is a WARP JIT limitation with valid DXIL, not a descriptor or
lifetime defect of the port; the same draws ran on the real GPU. WARP is a
usable bench only up to the first heap-indexing draw; control 600, GBV 150 and
the records pair at 600 are unattainable on WARP until a WARP-only non-heap
path exists (root descriptors or descriptor records).

### Over-limit heap ruled out (`a18428f5`)

`heap_counts_to_try` tried the console count (1,245,184) first and kept it when
the driver accepted it (`DESC-HEAP-FULL`). A shader-visible CBV/SRV/UAV heap
above the D3D12 limit of 1,000,000 (debug layer id=645) is undefined. The fix
clamps on every device: `heap_counts_to_try(requested, cap)` returns
`vec![requested.min(cap)]`, and the full-size path is gone. Red test
`a_capped_heap_never_tries_a_count_above_the_cap`; 920 tests, fmt/clippy clean.

With the cap in effect (`D3D12-DESC heap created ... count=1245184
host_count=1000000 capped=true`):

| only id | result |
|---|---|
| 6 (ps-2949 heap indexing) | removal frame 4 |
| 7 (ps-3321 + vs-4577 heap indexing) | removal frame 4 |

So the over-limit heap is **not** the cause. It is still a real correctness fix
(the API limit is 1,000,000; NVIDIA refused the oversized heap anyway). The
conclusion stands: WARP fails on the first draw whose shader uses SM 6.6
`ResourceDescriptorHeap` indexing, with valid DXIL; WARP is a bench only up to
that draw.






