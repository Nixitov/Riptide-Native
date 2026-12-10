# Host-backing retirement: implementation, tests, and the coverage-rule limit

Date: 2026-12-10. Branch `research/483-pso-gap`.
Commits: `46429801` (state, scan, revival, counter, tests), `968ba534`
(placed-view stamp), `9d0bee75` (re-bound target fallback), `d6281fb8`
(overlap sweep, reverted), `7f619abc` (strict containment, measured).

## Sites stamped

`stamp_use(resource, frame)` records `(frame, SUBMITS)` in a side table keyed by
the `ResourceObject` pointer; `SUBMITS` advances only after `wait_for_submit`
reports the host fence completed. Stamped at:

- `host_view_resource` (d3d12_xs.rs ~6203): SRV/UAV/RTV/DSV creation and every
  copy src/dst that resolves a wrapper.
- `create_placed_view_impl` (~15605): `CreatePlacedSRVX`/`CreatePlacedUAVX`,
  the streaming-texture path (`resource_for_placed_view`).
- `resource_at`, `resource_containing`, `resource_containing_gpu`,
  `resource_for_console_gpu`, `resource_covering_gpu` (~36011-36230): CBV
  translation, mirrored-cell translation, console-GPU-VA alias, GPU-VA views.
- `resource_map` (~37590): `Resource.Map`.
- `list_targets` / OMSetRenderTargets (~24107): bound colour targets, with the
  view's title VA as fallback when the target map still holds a retired host.

Retirement runs at most once per frame from `refresh_constant_uploads`
(`retire_superseded_backings`, ~13689), bounded to 512 releases and a 65 536
entry registry, and releases through the existing two-submit aging queue.
Revival recreates the backing from the stored console description.

## Gates

`cargo fmt`, `cargo clippy -p riptide-loader --lib --release -- -D warnings`,
`cargo test -p riptide-loader --lib` and `--release`: **822 passed**.

## Measured run (`screen-long-d`, HEAD `7f619abc`)

Env from `screen-long-c/run-env.txt` (`RIPTIDE_STREAM_BUDGET_MB=4096`,
`RIPTIDE_PAGE_POOL=1`, pack-new-16), STOP 2400, dump `movie-frames\f` every 100.

- `STREAM-BUDGET title=6236 answered=4096 source=env physical=11943
  process=11175 categories=1855,246,200,80,100,64,8,64,1,0->1218,161,131,52,65,42,5,42,0,0`
- `HOST-BACKING` at frame 1320/1380/1440: `retired=128
  bytes=132771840 revived=0 pending=128` (126.6 MiB). No revival line.
- `CPU-PROFILE` live_bytes 7 409 795 072 / 7 729 217 536 / 8 577 843 200;
  vram usage 8 127 578 112 / 8 428 761 088 / 9 257 734 144 of 11 717 836 800 /
  11 717 836 800 / 11 491 336 192.
- `VRAM-GUARD usage=10408001536 budget=11658133504 request=2818048
  live_bytes=9730228224 frame=1466 source=committed`.
- Last frame 1466; no `STOP-AT-FRAME`. Dumps `f`, `f.100` … `f.1400` are
  2 073 600-byte 960x540 RGBA files; every one is all-zero (first non-zero byte
  absent), including the 33 177 600-byte `f`.

## Coverage rule: 3.47 GiB is the overlap set, not containment

Parsing the 22 279 `D3D12-RESOURCE backing` lines of `screen-long-c`:
strict containment by a newer backing is **4 660 backings / 463 MB**; a newer
backing whose start lies inside the old range is **19 048 / 3.42 GB**; any
intersection (union) is **19 639 / 3.72 GB = 3.47 GiB** — the recorded figure.
The implementation first used strict containment (specified rule).

`d6281fb8` switched the sweep to overlap to reach the 3.47 GiB set. That run
crashed at present 340: `D3D12-LIST close hr=0x80070057` then reset
`0x80004005` and a title `BREAKPOINT` at `+0x2474ce1`, after releasing a backing
a later list still named. `revived=0`, so the later bind never reached a stamp
site (a descriptor cell kept the old host pointer). `7f619abc` reverted to
containment.

## Next step

Either make every descriptor-cell writer register the named host and revive it
on re-reference, or refuse to retire any host a live cell still names; then
re-enable the overlap rule behind a default-off flag and re-measure. Until then
the safe rule frees 126.6 MiB, not 3.47 GiB.
