# `--merge-manifest` translates rows on all cores, byte-identically

## Change

`native_pack --merge-manifest` read, translated, verified and keyed one row at
a time. The 106,001-row merge held one core (>66 min) while 15 sat idle.

The row work is now split at the point where it stops touching the builder:

- `prepare_manifest_row` reads, translates, verifies, keys and encodes one row.
  It has no shared state besides the process-wide host wave cap, which every
  thread reads under the same profile.
- `commit_manifest_row` inserts one prepared row. The parallel pass runs
  `rayon` over a bounded chunk (`threads * 8`, 8..256 rows) and the results are
  committed in manifest order on the calling thread, so dedup, duplicate
  accounting and stderr order are the serial behaviour. A chunk is joined
  before its rows are held, so memory is one chunk of translated rows.
- Threads are all cores, or `RIPTIDE_PACK_THREADS` when it names a positive
  number.

## Unit proof

`parallel_and_serial_manifests_build_identical_packs` builds a manifest with a
duplicate row, a missing file, a key mismatch, a node-masked row and a correct
expected key, then compares pack bytes, `MergeCounts` and the emitted message
order between the plain row-by-row loop and the 4-thread merge.

Red-green: reversing the commit order failed the test on `message order
differs`; restoring it passed.

## Real check

`Get-CimInstance Win32_OperatingSystem` before the run: 18.64 GB free.

Input: first 2,000 rows of `pack-new-10-manifest.tsv`, `VICTORY_VIEW_HEAP_LIMIT=999999`.
The supplied `pack-new-10-seed.hsh` sidecar carries an older translator source
hash (`3bf76b28...`), and the merge correctly refuses it as stale
(`fp_len=886` now). The existing pack was rebuilt for the current build from
the slice's first container:

```
native_pack <packdump-1/0000686fa0463ea9.bin> existing.hsh
native_pack --merge-manifest --allow-partial serial.hsh existing.hsh slice.tsv   # RIPTIDE_PACK_THREADS=1
native_pack --merge-manifest --allow-partial parallel.hsh existing.hsh slice.tsv
```

| run | threads | wall |
| --- | --- | --- |
| serial | 1 | 148.48 s |
| parallel | 16 | 23.93 s |

6.2x on 2,000 rows. Peak parallel working set: 1.31 GB.

Identity: `serial.hsh` and `parallel.hsh` both SHA-256
`121b1f3de5e019e21392506c51dc9c1d0b65c86858fb422e086ade7cb8d3e99b`;
both sidecars SHA-256
`6dd374081dc4c06c09bf615639959925860fc57f05a23e1b1c1e9a8d9c851ad1`.
Both summaries are `merged=1553 failed=446 mismatch=0 duplicate=1
pack=79604360`; all 446 row failure lines are identical and in manifest order.
The `NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999` line is identical.
Only translator-internal stderr diagnostics (`SHADER-HOP`, ...) can interleave
across rows; they are the same set and do not touch the pack.

## Gates

`cargo fmt --all --check`, `cargo clippy -p riptide-render --all-targets --
-D warnings`, `cargo test -p riptide-render --bin native_pack` (44 passed) and
`--test native_pack` (6 passed), all against
`CARGO_TARGET_DIR=target-packpar`.
