# Superseded host backings: 3.47 GiB measured, retirement design, not implemented

Date: 2026-12-10. Log `screen-long-c` (guard at line 1 285 565, frame 1360,
`live_bytes=9 208 754 176`, `usage=9 897 091 072 / budget=11 402 010 624`).

Status: measurement **confirmed**; implementation **not started**.

## Measurement

22 279 backings, 8.49 GiB, before the guard. **19 299 backings (3.47 GiB)** have
a newer live placement overlapping their console range and were never retired:
`committed/outside-pool` 1.92, `unmapped/outside-pool` 1.19,
`ReadOccasionally/on-demand` 0.32, `title-pool/committed` 0.04. Release paths
exist (`resource_release` d3d12_xs.rs:35802/:35864; superseded queue
:34396/:13677) but never fire for title-owned re-placements
(`supersede_candidate` requires `loader_owned`).

## Design (the safety rule)

A backing is retired only when **all** hold:
1. a newer backing fully covers its range (the console placement replaced it);
2. its `ResourceObject` has not been named by any bind, descriptor creation or
   translation, or map, for `RIPTIDE_RETIRE_FRAMES` (default 120) frames;
3. the fence of the last submit that used it has completed.

Retire = release the ID3D12Resource, mark the object retired. A later reference
re-creates the backing from the stored desc (`revived`), content not preserved —
matching the console, where the newer placement overwrote the bytes. Log the
first 8 revivals with the RVA. Counters:
`HOST-BACKING retired=… bytes=… revived=… pending=…` per second.

## Why it is not in this turn

The blocker is real and mechanical: `ResourceObject` has no last-use field, and
`d3d12_xs.rs` builds it in **11** places (`ResourceObject {`), so adding
`last_use_frame: AtomicU64` and updating every bind/descriptor/map site is a
multi-file change that must not land untested: freeing an RT the title aliases
across frames would corrupt frames, exactly the risk the safety rule exists for.

## Tests and run, ready

Tests: covered+idle+fence → retired; covered+used within N → kept; revival
re-creates. Then STOP 2400, `RIPTIDE_STREAM_BUDGET_MB=4096`, pack-new-16, parity
env: live_bytes/VRAM at 1300/1360/2000, retired/revived, guard, last frame, dump
non-blackness.
