# Lazy host backing (step 1): no memory at placement, created at first use

Date: 2026-12-10. Commit `0fb2af5b` on `research/483-pso-gap`.
Switch `RIPTIDE_LAZY_BACKING=1`, default **off**; eager path unchanged.

## Code / correctness points (file:line in `crates/riptide-loader/src/hle/d3d12_xs.rs`)

1. **Initial content.** The create still copies nothing. A deferred buffer is
   filled by `upload_bound_table_srv` at its first SRV bind (~11840: title bytes
   → upload staging → `CopyBufferRegion`), a sampled texture by the title's own
   `CopyTextureRegionX` dst or alias read, a target/DSV/UAV by the GPU write
   after its bind/clear. Lazy creation happens earlier in that same first-use
   chain, so the fill reads the title pages as they are then.
   `lazy_initial_fill` (~34690) names the path per class and logs it.
2. **Initial state / barriers.** The placement's `layout` and `clear` value are
   stored in `DeferredBacking` and passed to `create_host_backing`, which selects
   `legacy_state(layout)` (~32953) and `host_clear_for` (~38260) exactly as the
   eager path. View/target state maps are keyed by the host resource and start
   empty; the first bind records them after lazy creation.
3. **Creation during recording.** `create_deferred_backing` (~34965) takes the
   record under `RETIREMENT`, **drops it**, then calls `create_host_backing`.
   Stamp sites drop the registry/target/descriptor locks before stamping
   (`resource_at`/`resource_containing*`/`resource_for_console_gpu` ~36000-36400,
   `host_view_resource` ~6200, `create_placed_view_impl` ~15600, `list_targets`
   ~24200). `create_host_backing` takes no ranked lock (lock_order.rs:10-90);
   `vram_guard_request` only reads atomics and calls the adapter. A failure
   logs the full desc/layout/clear and re-inserts the record for the next use;
   zero `D3D12-LAZY create-failed` in both runs.
4. **RT/DS/UAV and copy dst.** First use is view creation (`create_view_impl` /
   `create_unordered_access_view` / `create_placed_view_impl`, all stamp through
   `host_view_resource` or the explicit placed-view stamp), a bind
   (`list_targets`), a clear (stamps through `rtv_resources`), or a copy endpoint
   (`host_view_resource`). Depth twins are made at lazy creation, not placement.
5. **State.** Wrapper `bits` = `RESOURCE_BITS_DEFERRED` (0x1) / `RETIRED` (0x2);
   a deferred placement reuses `existing_placement` (host may be null, not
   retired). Counters: `LAZY-BACKING deferred= created= never_used_bytes=
   create_ms=` per CPU-profile report. 5 red-first unit tests in
   `lazy_backing_tests` (~35350).

## Measurement (coordinator worktree, `screen-long-f/run-env.txt`, STOP 2400)

Reports are every 60 frames; 1020/1380 are the nearest to 1000/1400.

| run | frame 600 live/vram | 1020 | 1380 | guard | last |
|---|---|---|---|---|---|
| A (off) | 6.099/6.699 GB | 6.754/7.424 | 8.417/9.102 | usage 10.643/11.640 GB, frame 1457 | 1457 |
| B (on) | 5.993/6.592 | 6.646/7.315 | 8.411/9.083 | usage 10.234/11.444, frame 1432 | 1432 |

B counters: frame 600 deferred=2270 created=2246 never_used=105 783 296
create_ms=660; frame 1020 11401/11372/112 992 256/2734; last report (1320)
25413/24440/2 622 644 224/5945. No `create-failed`. Both runs ended at the
VRAM guard (no minidump); dumps `f.100`…`f.1400` are all-zero 960x540 RGBA.

**Result:** live host bytes are 0.10–0.17 GB lower through the run (≈2% at the
guard); the guard still trips at almost the same frame. Step 1 alone defers the
first-touch copies, it does not stop one backing per re-placement (that is step
5.2-B), so the 9+ GB pile-up remains.
