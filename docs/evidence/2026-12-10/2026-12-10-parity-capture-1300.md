# Slot-86 capture, parity run to 1300, pack-new-15

command: `native_pack --merge-manifest` (VICTORY_VIEW_HEAP_LIMIT=999999); `run-bounded.ps1` with the `l0-gate-r/run-env.txt` parity env plus `RIPTIDE_SHADER_DUMP`/`RIPTIDE_PSO86_DUMP`
date: 2026-12-10
host: Windows 11 Pro 10.0.26200; AMD Ryzen 7 7800X3D; NVIDIA GeForce RTX 5080; Rust 1.98.1
result: packet-new-14 +1,031 entries; slot-86 dumps mesh; a clean parity capture reaches 1300; the captured Ms are the already-known 479, the other 5,116 are never requested by that env

## pack-new-14 (final)

```text
NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999
merged=11976 failed=6314 mismatch=0 duplicate=28621 pack=457637889
```

pack-new-13 was merged=10945, failed=6314: **+1,031 entries**, failures
unchanged.

## Capture gap: fixed

`stream_pipeline` now calls `dump_stream_containers` (first Ms/Vs, paired Ps,
As) with the same `dump_slot67_container` naming, so slot-86 containers are
written as `<blake3[:16]>.bin`. Red test:
`a_stream_mesh_container_is_dumped_like_a_slot_67_container` fails when the
helper is a no-op. Committed in `7b4808ad` (the parallel agent's commit picked
the edit up with its own change).

## Why the first dump run stopped at 158

`screen-capture-1300` ends after a normal `D3D12-LIST close` with no STOP, no
INT3, no device-removal and no VRAM-guard line. Its window overlapped the
helper's `l0-gate-g/h` runs (7:16-7:18), which launch `run.exe` directly and do
not take `tools/game.lock`. A clean run reaches 1300 (`STOP-AT-FRAME n=1300`).

## Parity capture and pack-new-15

`screen-capture-parity-1300`: STOP at 1300, 10,704 shader containers
(Cs 9,604, Ps 6,596, Ms 3,138, Vs 2,070 keys), 72 PSO86 streams; 5,710
`not in the pack` lines on pack-new-13.

pack-new-15 (`pack-new-14` + the new dump):

```text
merged=1053 failed=2102 mismatch=0 duplicate=7549 pack=467473908
```

13,029 entries (+1,053). The parity check with pack-new-15 still reports
**48,706** `not in the pack` lines and the same 8,555 distinct keys: the dump
contains only the already-known 479 Ms + 553 Vs (plus 2,086 Cs); the other
5,116 Ms + 126 Vs + 195 Ps are not requested by this env. The pack-15 check
stopped at frame 865 on the VRAM guard (`RIPTIDE_VRAM_GUARD=0` keeps it alive).
