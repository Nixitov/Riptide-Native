# Review F1, second attempt: the crash is not the gate's refusals

- date: 2026-12-13, session 3; branch `records-f1-gate` (F1 cherry-picked from
  `16e5de45` onto `c8965d5d`)
- method: minidump + the runner's own fault handler (`examples/run.rs:5581`/`:5646`),
  WARP only, no real GPU.

## 1. The minidump (`gate-warp-on-3`, `-.dmp`, cdb `.ecxr; r; kn 30`)

```
rip=00007ff9`c6125c35 riptide_image_b99f876b74d4a77f+0x2215c35
  c70425 00000000 00000000   mov dword ptr [0],0
exception c0000005 (write to 0), r10=1, rbx=0
#0 riptide_image_b99f876b74d4a77f+0x2215c35
#1 riptide_image_b99f876b74d4a77f+0x2215eca
#2 kernel32!BaseThreadInitThunk
#3 ntdll!RtlUserThreadStart
```

- The faulting image is **the title's prepared image** (`riptide-image-b99f…dll`, the
  120 MB copy of `game_scarlett_master.exe`), on a title worker thread, with **no loader
  frame on the stack**: title code wrote a zero dword through a null pointer.
- `riptide-image-*.dll` is 120 MB in the cache = the title, not our loader.

## 2. What the title was doing (`f1-warp-a` / `f1-warp-b` / `gate-warp-on-3`)

Same point every time: `D3D12-PRESENT accepted presents=1`, two `Close`s, then
`INSERT-FAULT … foreign=true target=0x1 begin=0x0 end=0x0` and
`AV-CONTAINER … c8=0xcccccccccccccccc`, then `EXCEPTION fault r10=0x1`.

The runner's own handler says (`examples/run.rs:5561-5564`): "The fault is a write into
the region `r10` points at; its size tells whether the insert ran past its own
allocation (**a latent title bug the environment layout can expose**)." `begin=end=0` is
an empty/uninitialised container; `0xCC` is MSVC's uninitialised-stack fill.

## 3. Is the signature ours? No.

128 cache dirs were scanned: the identical `INSERT-FAULT`/write-to-0 crash appears in
**30+ runs across many commits, including controls with `RIPTIDE_DESC_RECORDS=0`**
(`bench3-control600`, `celllog100`, `guard-control600`, `stride2-control600`,
`shadow-control600`, `nullplan-control600`, …). The recent records family (`s3a`-`s5`,
`uav-*`, `warp-windows-*`) stops cleanly, so the current baseline is stable — but the
crash is a pre-existing title-side failure mode, not a new one our gate invented.

## 4. F1 still correlates with it, and not through the refusals

| build | runs | outcome |
|---|---|---|
| F1 (`16e5de45`, `records-f1-gate`) | 4 | 4 crashed at presents=1 (same signature) |
| baseline / revert | 3 | 3 stopped at STOP-AT-FRAME n=3, presents=2 |

Isolation runs on the side branch (each one WARP, same env):

| variant | outcome |
|---|---|
| F1 + "any refused bind windows" fix (`f1fix-warp-a`) | crashed |
| refusals disabled (`cell_unread`/`cell_unread_except` → true) | crashed |
| refusals disabled **and** `note_reset` keeping its names (pre-F7) | crashed |

So the crash survives with **no write ever refused** and with the release bookkeeping
restored. It is not "a refused write left a zero/stale cell" (my first hypothesis, now
refuted) and not F7's reset change. The remaining F1 differences are bookkeeping-only:
`note_cell_pages` per bind, `cell_reads`, the per-bind `Vec` in `host_cells::pages_of`,
`check_after` after each write, and the `Counters` field.

The most probable reading, and the one the title's own fault text points at: F1's extra
per-bind allocations (a `Vec` in `pages_of`, a growing `HashMap` per list) shift the
title's allocator layout and surface the latent title bug in §2. That is a *hypothesis*,
not a measured fact. The three experiments above are the evidence against the two code
mechanisms that were plausible.

## 5. What is committed here

- `records-f1-gate` = `c8965d5d` + F1 (`e0a6edf2`) + the window-diversion fix for a
  refused bind (uncommitted until this note). It is **not merged**; the shared branch is
  still the reverted state.
- Next, in order, and each one run on WARP: (a) make `pages_of` allocation-free (inline
  `[(u64,u32); 2]`, the real range covers at most two pages of 64 KiB at a 32/64-byte
  stride), and count allocations; (b) if the crash persists, run F1 five times and the
  baseline five times to put a number on the correlation instead of 4-vs-3; (c) only then
  F2-F5, whose window-identity changes (heap key, host units) are independent of this.

## 6. Gates on the side branch

`cargo fmt --all --check` 0, `cargo clippy -p riptide-loader --lib --release --
-D warnings` 0, `cargo test -p riptide-loader --lib` 962 (debug and release).
