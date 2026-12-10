# GPU-only: the dump is gone, the correct trigger is not built, dry run armed

Date: 2026-12-10. Work after `cf106639`; no game run this turn.

## 1. The l0-gate-o minidump cannot be read

The launcher removed it (`DUMPS removed=1 bytes=26151042 crash_logs=1`); the
cache holds no `.dmp`, and neither `cdb` nor `windbg` is installed here, so
`!analyze -v` / `.ecxr; k` cannot be run. The faulting site is **unconfirmed**.

The log shows `GPU-ONLY first-touch n=1 tid=21968 rw=write
rip=VCRUNTIME140.dll+0x1c460 va=0xd67fc5000` — a `memset` on a range the RTV
hook had already promoted. Consistent with the stated cause (view created before
the CPU init), not proof of the crash site.

## 2. Trigger status

The correct trigger (promote at `ExecuteCommandLists` for a list that wrote the
resource) is not built: it needs writers recorded per list at record time
(`OMSetRenderTargets`, UAV root/table binds, `CopyResource` dest) and promoted at
submit. `CreateRenderTargetView`/`CreateDepthStencilView` are not that signal and
stay reverted (`d3d12_xs.rs:15316`/`:15333`).

## 3. Dry run armed

`mark_gpu_written` now promotes with `VirtualProtect(PAGE_NOACCESS)` only
(`guard_subranges`) while `RIPTIDE_GPU_ONLY_DRYRUN` is not `0` (the default): no
`DiscardVirtualMemory`, so no data can be lost. A fault on a promoted range
restores protection, untracks, and counts `TOUCH_READ`/`TOUCH_WRITE` with bytes
and RIP module+offset (first 16 logged). Non-dry mode keeps the discard.

No run was made: with no call site nothing is promoted, so the counters would be
zero. The list-writer recorder is the one piece missing before the read/write
histogram that decides whether a readback provider is needed.
