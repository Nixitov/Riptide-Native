# Saves load, input is live, and lazy backing removes 7 GB

Date: 2026-12-09 (work started the evening of 2026-12-08)

Status: **confirmed in game** for every item below except where marked.

## Why the setup screens kept coming back

The title opens an existing save with `XGameSaveEnumerateBlobInfoByName`
(slot 19) and `XGameSaveReadBlobDataAsync`/`Result` (slots 21/22). All three
answered `E_NOTIMPL`, so no save could be read and the title reported that
settings were not saved. They are implemented in `crates/riptide-loader/src/
hle/xgamesave.rs`; the result call also had the wrong signature (an extra
out-parameter before the blob count, so the title's `uint32_t` count received a
pointer). After the fix the title reads `SettingsProfileSettings` (2 blobs,
7,720 bytes) and `SARC0015` (2 blobs, 244 KB) and skips the first-boot setup
and Legal Terms screens (runs `save-2`, `crash-2`).

Persistent local storage answered `T:`, the runner's per-run temp drive, which
is cleared at every start, so `settings.xml` never survived a boot. It now
answers `S:` mounted at `RIPTIDE_STORAGE_DIR` or `%LOCALAPPDATA%\riptide\storage`
(`RIPTIDE_STORAGE=1`).

An imported save must keep its file times: the title compares the header's save
time with the container's last-modified time and raises Load Error when they
differ (run `save-4`).

## Live input

`RIPTIDE_VINPUT_LIVE=1` merges XInput pads, a DualShock 4 read over raw HID
(USB and Bluetooth) and the keyboard (only while this process owns the
foreground window) into the gamepad reading. The user ticked both Terms boxes
and pressed Confirm with a PS4 controller. The D-pad bits were wrong (Down was
sent as Right); they now follow GameInput.h: Up 0x40, Down 0x80, Left 0x100,
Right 0x200.

## Crashes found by loading the story save

| Run | Removal reason / fault | Cause | Fix |
|---|---|---|---|
| crash-3 | `DXGI_ERROR_INVALID_CALL` at a placed SRV | a placed view resolved the oldest resource at an address; the title reuses placed memory with a different texture (`0xb43800000`: 2560x1440 BC6H then a 2048-wide BC7) | a placed view takes the newest resource whose shape matches the record (`120a4f63`, `f595f93f`) |
| story-2 | same, a 104-byte buffer view | view reached past the buffer | buffer views are clamped to the buffer (`f4641d9d`) |
| story-6 | AV write to the GPU-VA alias of a 174 MiB vertex buffer | the per-resource CPU-touch watch left guard/read-only protections; its handler declined the fault | the watch is opt-in (`RIPTIDE_RESOURCE_WATCH=1`) (`f9155262`) |
| story-8 | AV read at 0x30 after a failed create | a write-heavy placement outside every pool was refused; the title does not check the create | write-heavy placements are created with pages pending (`50d61088`) |

Two safety nets were added after a GPU hang froze the machine (the NVIDIA
driver logged four `UCodeReset TDR` events in eight seconds and the 4-minute log
was lost): `HANG-KILL` ends the process at the first removed device or a
timed-out submit (`e095eadd`), and `MEMORY-GUARD` ends it below
`RIPTIDE_MEMORY_FLOOR_MB` free physical memory (default 2048) (`8fb7fe79`).
The stderr pump now syncs the log to disk when it drains and at least every
250 ms.

## Frame time

The post-save-load menus took ~72 ms per frame with ~33,000 `VirtualQuery`
calls. `region_cache` caches committed-range answers for regions we allocated
(bumped on every xmem map/free/unmap, watch protect change and shadow
alloc/free), and one answer per title region serves a whole constant-refresh
pass. Frame time fell to ~39 ms; median over the whole run is 33.3 ms.

Constant uploads used to accumulate (114,088 created, ~9,000 VirtualQuery per
frame, ~317 ms refresh and ~292 ms per new CBV). They now follow live
descriptor cells and are released after two submit boundaries; live uploads
hold at ~13,600. `2918b60a` regressed boot (the GPU spun on submit 6 because
mirrored descriptor cells could still name a freed upload); mirrored cells now
adopt their upload and nothing is freed (`50a85344`), lookup is indexed
(`75a19d53`), and frees and copies are serialized by a title-map RwLock
(`f8948d34`).

## Memory

Host GPU resources reached 19.7 GB cumulative while loading, and the machine hit
99 % memory load. Measured with `CPU-PROFILE`:

- The title aliases one 64 KiB page at up to 312 nearby addresses (298 distinct
  VAs on `0xb2ef50000` at a 64-byte stride; 1,880 pages with overlapping
  intervals). `RIPTIDE_PAGE_POOL=1` gives each console page one host resource
  and carries the offset in the GPU address: live resources at frame 1200 fall
  from 26,121 to 19,716.
- `xmem_committed` was a fixed 4.84 GB and `xmem_mapped` grew to 11.8 GB.
  `RIPTIDE_LAZY_XMEM=1` lazy-commits plain allocations only; mapped pool pages
  stay eager. Run `lazy-e`: private memory at frame 1200 is 23.1 GB against
  30.4 GB, working set 14.2 against 17.9, and the memory guard moves from
  frame ~1450 to 1571. No AV, hang or unhandled lazy fault.
- Lazy backing of mapped pool pages (`=all`) is not ready: it halves memory but
  still crashes after ~1300 frames at a different site each run, on pages that
  are committed, mapped and writable.

## How to run

`Riptide native.cmd` on the Desktop runs `play-native.ps1` with live input,
`S:` storage, `RIPTIDE_PAGE_POOL=1` and `RIPTIDE_LAZY_XMEM=1`.

## The black loading artwork (diagnosed, not fixed)

`RIPTIDE_DRAW_DIAG=1200` (run `diag-a`) names every draw in the loading window
with its viewport, shader and bound textures. Result: every draw is present
(~660 per frame, none skipped for a missing PSO), each covering the full
3840x2160 viewport, and every bound texture is either

- `console`: the descriptor cell is still in the Xbox format and was copied
  verbatim into the host heap (`RIPTIDE_DRAW_DIAG` flag; the same cells print
  `DESC-TABLE-WINDOW-RES ... no-resource`), so the GPU samples the bytes as a
  descriptor and gets nothing, or
- `empty`: a host resource exists but no bytes were ever written into it.

The UI text draws use cells our own translated path wrote (`uploaded`), which
is why text is visible while the artwork is black. Fixing this needs console
descriptor translation for table cells the title writes itself, and the source
of the `empty` textures (the texture-fill pass, possibly among the 663
`slot67` compute misses recorded before frame 60). Neither is a small patch;
both are recorded here for the next session.

## Do not lower the memory floor (machine froze)

Run `floor-a` (commit `3b26e408`, `RIPTIDE_MEMORY_FLOOR_MB=512`) froze the
whole machine and needed a hard reset. System log: four `nvlddmkm` event 153
entries (GPU stopped responding, driver reset) at 01:25:04-01:25:13, the
title's log ends at 01:25:35 (frame 1598, `live_bytes` 10.9 GB at frame 1560
and rising), Kernel-Power 41 at the forced restart. The hang kill did not fire
because the driver itself was resetting. Cause between VRAM exhaustion (the
card has 12 GB) and a hung GPU workload: not yet separated (hypothesis). Keep
the default 2048 MB floor; the next memory work has to reduce what we
allocate, not relax the guard.

## Correction to the black-artwork diagnosis

The `console`/`empty` flags above came from a wrong table walk: it took the
mirror-window count as the SRV count, so constants and neighbouring cells were
reported as textures (`0x3f800000bf800000` is the floats 1.0/-1.0). With
`RIPTIDE_PRESENT_OFFSCREEN=1` (run `offs-b`) the offscreen target shows the
real frame: menu backdrop with button prompts at frame 240, the loading
letterbox band from 780, black where the artwork belongs. Separately, the
present plane is only ever cleared in runs since `combo-a`, so without that
switch nothing reaches the screen; runs `lazy-e` and `pool-a` still wrote the
plane (intro movie). Both under investigation.

## Address-0 placed views (fix/zero-view-null, 3b26e408)

Records whose view address is 0 name no memory; each created a new committed
texture that never received content (11,292 per run). They now take the null
view: `zero_view_null` ~17k per run, run reached frame 1642 instead of 1551.
Remaining growth after frame 1440 (run `null-a`): 3.6 GB unmapped outside the
pool, 3.5 GB on-demand textures, 0.8 GB committed outside the pool; 1.2 GB of
it is title re-placements over a VA whose old host resource is never released.

## Four hard freezes in the loading burst (do not run past frame ~1300)

| Run | Commit | Last frame | Note |
|---|---|---|---|
| floor-a | 3b26e408 | 1598 | memory floor lowered to 512 MB |
| diag-b | 30c4b0a0 | 793 | burst early in that run |
| diag-e | 16929cce | 787 | live_bytes 7.76 -> 11.53 GB in 60 frames |
| l0-c | b6810b27 | 1587 | VRAM held at 8.65 GB by L0 overflow; working set 14.9 -> 19.2 GB |

Each: four `nvlddmkm` event 153 resets within ~10 s, the title's log ends in the
same second as the first, Windows hangs until a hard reset. Nothing in the
process can react, so the guards added tonight (device-removed kill,
Breakpad-report kill, runner event-log kill, VRAM guard) only help when the
machine stays responsive. l0-c rules out plain VRAM over-commit as the whole
cause. Probable: a TDR during the burst cannot recover with RAM+VRAM near the
machine's limit. Until the footprint is reduced, captures stop before frame
~1300, and the native launcher should not be used to reach gameplay.

## Descriptor heap correctness (fix/bindless-heap, 9191e290)

Windows Graphics Tools (debug layer, GPU-based validation) found the defects
that a CPU-side review missed:

- Shaders index the CBV/SRV/UAV heap directly (title cell index = address >> 5)
  and read cells nobody had written (GBV id 938) or past the 1,000,000-cell host
  limit (title heap is 1,245,184). Fix: null-fill the heap at creation (staged
  in a CPU-only heap), activate the existing `set_view_heap_limit` clamp, and
  sync the title-written tail cells before each submit.
- Title-written RDNA2 descriptors (V#/T#) are now decoded (`rdna_desc.rs`,
  fields from AMD's RDNA2 ISA via Mesa `gfx10-rsrc.json`) into host views.
- Our hand-built SRV descriptions lacked the 4-byte pad before the union, so
  every decoded and null view was malformed; all view creates now go through
  one validated call that checks the final struct against the resource's own
  `GetDesc` and writes a null on failure.
- A race between title threads on shared staging and caches removed the device
  only when timing allowed (the removal trace serialized calls and hid it).
- Per-frame costs: a 10 MiB descriptor-shadow diagnostic scan ran every 60
  frames (~400 ms); it is now opt-in (`RIPTIDE_DESC_SCAN=1`).

Result (perf-f, stop at frame 600): no device removal, no crash, avg 24 fps,
p50 33.4 ms (the title's own 30 fps pace), p99 175 ms, 4 spikes (3 of them
first-use shader preparation). Screen: the title's frame is in target B; the
present plane is only cleared to transparent `[0,0,0,0]`, so the launcher uses
`RIPTIDE_PRESENT_OFFSCREEN=1` until plane composition is implemented.

## Open

- Loading screens render black artwork: see above for the measured cause.
- Game play is not reached yet: loading ends at the memory guard (frame ~1571)
  or a later crash.
- 4K, ray tracing and max quality are still to do.
