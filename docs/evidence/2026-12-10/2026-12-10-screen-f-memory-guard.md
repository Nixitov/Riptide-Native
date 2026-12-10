# screen-f: the silent death is the memory guard, not a stack overflow

Date: 2026-12-10. Run: `screen-f`, pack-new-12, coordinator build `3d585ec4`.

Status: **confirmed** (one forced-trip run; no code change).

## Exit code

`screen-f` exited **71** (`0x47`), not `0xC00000FD` or `0xC0000409`. The
log has no stack-overflow or fast-fail exception; the only exception is
`0xE06D7363` (an MSVC C++ throw the title handles), and there is no Breakpad
or WER event.

## Cause

`spawn_memory_guard` polls free physical memory once a second and ends the
process below `RIPTIDE_MEMORY_FLOOR_MB` (default 2048):

- trip check `crates/riptide-loader/src/boot.rs:350`
- thread and poll `boot.rs:356`
- log line `boot.rs:376`
- `std::process::exit(71)` `boot.rs:382`

`screen-f/stderr.log:3315` is the trip:
`MEMORY-GUARD available=1640 MB floor=2048 MB load=94 %`. The process then
sleeps 750 ms (to let the stderr pump flush) and exits 71. Lines 3316-3467 —
including the last line `NATIVE-PSO registered slot67=42 ... dxil=2368`
(`:3467`) — are work that ran during that grace window, which is why the log
tail looks like an unexplained death at a PSO.

A deterministic run with `RIPTIDE_MEMORY_FLOOR_MB=30000` (floor above the
machine's total) logged the same line and exited `71` (`0x47`), confirming
the path.

## Why now

The trip is system memory, not a translator fault: `load=94 %` with 1640 MB
free. pack-new-12 registers more PSOs than pack-new-8 (the new translations
fill previously-missing slots), but the ~1.6 GB free is mostly the machine's
other work (Memory Compression, Roblox, osu). A run needs free physical
memory; `RIPTIDE_MEMORY_FLOOR_MB=0` removes the guard and risks thrash, so it
is not the default fix.
