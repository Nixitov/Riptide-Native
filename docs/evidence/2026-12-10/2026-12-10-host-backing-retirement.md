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

## Overlap rule: cell nulling landed, sweep still crashes (2026-12-10, second pass)

Commits `f00339e0`..`f57f2cf4` add: `note_console_descriptor` now registers
every view kind (RTV/DSV/UAV included); retirement purges the content map,
target map and retired words; the `HostCellPlan::Copy` path refuses retired
words so a re-used cell decodes to the current resource at its VA; the CPU
staging cell `copy_view_to_shadow` writes is registered and nulled too; a
clear on a retired view is skipped.

Measured `screen-long-e` (read-only overlap, targets opt-in, retirement on):
retired=22 / 37 617 664 bytes by frame 300, revived=0, live 2.00/2.36 GB,
vram 2.50/2.82 GB, then a D3D12Core `com_error` during a
CreateCommittedResource and `List.Close hr=0x80070057` at present 336.
Control with `RIPTIDE_RETIRE_FRAMES=0` reached STOP 600 with no fault.
Dumps f.100/200/300 are all-zero. The remaining hole is a descriptor cell the
loader never observed (never mirrored/translated), so it still names the
released host.

## Next step

`RIPTIDE_RETIRE=1` gates the sweep; default is off so the shipped default
cannot fault. To re-enable: scan every registered descriptor heap range for
the retired host words before release (not only observed cells), or resolve a
reference to the current placement at the VA without creating a resource while
a list is recording. Until then the safe rule frees 126.6 MiB, not 3.47 GiB.

