# Title buffers in L0: slice 2 (mapped write-back, CPU refresh), WARP pair

Date: 2026-12-11. Commit `fec3ed6b`. Design: `docs/design/title-buffers-l0.md`
§6 slice 2. Switch `RIPTIDE_BUFFERS_L0=1`, default off.

## Change

- A read-only buffer **under 1 MiB** is created on `CUSTOM`/`WRITE_BACK`/`L0`
  (`system_l0_write_back_heap`) when the switch is on; from 1 MiB up it keeps a
  local copy (the reference's `CARD_LEAST` rule, `larp shadow.rs:249-258`). The
  free-RAM floor still applies.
- The host resource is mapped once at creation (`map_l0_buffer`); the entry is
  keyed by the host pointer, so a re-place cannot leave a stale mapping, and it
  is unmapped and forgotten in `resource_release`.
- `refresh_l0_buffers` runs in both submit entries, after
  `refresh_constant_uploads`: one `xmem::read` copy per mapped buffer from the
  title's own pages into the persistent mapping. No staging resource, no copy
  queue, no hash. An unreadable range is counted as `refused` and left as it is.
- Only per-placement buffers take this path. Pooled/revived backings have no
  single console address, so `create_host_backing` downgrades them to the plain
  L0 heap (GPU-filled, as in slice 1); committed (unplaced) resources likewise.

## Tests and gates

Red test `a_buffer_from_one_mib_up_keeps_a_copy_on_the_card` (the size rule)
and `the_switch_wires_through_the_placement_decision` (now expects
`SystemL0Mapped`). 943 tests debug + release; `cargo fmt -p riptide-loader
--check` and `cargo clippy -p riptide-loader --lib --release --no-deps -D
warnings` clean.

## Micro-benchmark (offline, `l0_buffer::tests`)

`L0-BENCH` compares one copy from the title pages into the mapping (the refresh)
with the `upload_committed_ia` CPU path (read out of title memory, FNV-1a over
the bytes, copy into the staging mapping). Best of 200, cached source.

| size | debug refresh | debug upload | release refresh | release upload |
|---|---|---|---|---|
| 64 KiB | 600 ns | 114,100 ns | 400 ns | 50,800 ns |
| 1 MiB | 14,800 ns | 1,838,800 ns | 12,800 ns | 827,000 ns |

The upload path is 65-190x the refresh on the CPU side for these sizes; the
refresh also removes the staging resource and its copy/barrier.

## WARP pair, STOP 3

Bench tree `8e10c73e` + this commit's loader diff: `pack-warp-4` does not exist
yet (only `pack-new-17`, built at 07:57 for the real adapter's caps), and
`fbb21947`/`04163016` changed the translator source hash, so `pack-warp-3`
only loads on a pre-change tree. The shader translator is untouched by this
work.

| switch | end | draws_frame | l0_resources | l0_bytes | L0-BUFFER | ids |
|---|---|---|---|---|---|---|
| off | STOP 3 | 4 | 0 | 0 | 0 | 0 |
| on | STOP 3 | 4 | 7 | 1,245,184 | 3 (307,200 B each) | 0 |

`L0-REFRESH n=1 buffers=3 bytes=921600 refused=0 ... ns=147300`, second pass
`ns=209900`; `l0_fallbacks=0`, `live_resources` 104/103, `calls_frame=87` and
`draws_frame=4` identical, `vram_usage` 783,712,256 (off) vs 783,187,968 (on),
`private_bytes` 10.70 vs 10.76 GiB (the mapped pages are ours).

## Not measured

Steady state. The three mapped buffers are 0.9 MB at frame 3; the class is
~1.1 GB by frame 859, where the refresh cost and the bus read of hot buffers
need the real GPU (design §10 step 4).
