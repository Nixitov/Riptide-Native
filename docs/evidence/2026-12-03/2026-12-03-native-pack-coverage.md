command: cargo run -q -p riptide-render --bin native_pack_coverage -- <dump-dir|id-stream.txt> <pack.hsh>
date: 2026-12-03
host: Linux; synthetic files only
result: The audit reports a present VS key, a missing PS key, and an absent PS dump file.

# Offline native pack coverage (#477)

Pass a directory of slot-86 dumps or one `<id>-stream.txt` file. Keep each stream
text file next to its `<id>-vertex.bin` and `<id>-pixel.bin` files. The report
names the captured input layout and gives one result per recorded VS or PS
with a nonzero byte count. The totals count stage references, not unique keys
or PSOs. A `missing-input` row has no key because the container file is absent.

Use the same translator revision, build profile, features, and translation
settings as the loader. For a release pack and loader, use `cargo run --release`
with the same settings. The slot-86 loader passes a node mask and PSO flags of
zero (`crates/riptide-loader/src/hle/d3d12_xs.rs:2624` and `:2632`).
The audit uses `native_pack_key` (`crates/riptide-render/src/roots.rs:38`),
which includes the translation fingerprint. A mismatch in build or settings
can cause a miss even when the pack was built from the same container.

Coverage applies only to the supplied dumps. A present key does not prove
that the loader can use its shader or create the PSO.

## Synthetic check

The test `reports_pack_hits_misses_and_absent_files_for_the_selected_streams`
creates two stream text files and two containers in a temporary directory.
The pack has the VS key at `(0, 0)` and a PS key for the same PS bytes at
`(0, 1)`. The second stream references a PS file that does not exist.
The test first failed on the absent report, then passed for both directory
and single-stream input. No title, game data, or GPU was used.

```text
Coverage is limited to the supplied slot-86 dumps.
Keys use this build and its translation settings (node mask=0, flags=0).
present stream=01-stream.txt layout="[0] POSITION index=0 format=6 slot=0 offset=0 class=0 step=0" stage=VS file=01-vertex.bin key=c427166f26473bb262c235635ce3d4e36e8991208f936d054369cc330cfad145
missing stream=01-stream.txt layout="[0] POSITION index=0 format=6 slot=0 offset=0 class=0 step=0" stage=PS file=01-pixel.bin key=33355267b26daacd74fc01de3ef67b184548428c772114c44fc44a8e5b4f83e6
missing-input stream=02-stream.txt layout="[0] POSITION index=1 format=6 slot=0 offset=0 class=0 step=0" stage=PS file=02-pixel.bin
totals streams=2 present=1 missing=1 missing-input=1
```
