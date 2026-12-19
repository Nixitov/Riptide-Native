# 0028: Record the newer-list slot 85, the type-5 copy size policy, and the present-offscreen probe

- Status: proposed 2026-12-05
- Date: 2026-12-05
- Deciders: maintainer, lead engineer
- Supersedes: -
- Related: #877, #894, #500 (landed `1bcf7594`), #1333, #1431, `b893bf1`,
  `66c0bd02`

## Context

Three console behaviors are implemented in the loader but had no ADR. They are
independent, so each is recorded with its own decision and removal condition.

**Evidence base.** The code citations and pinned links below are checked at
master `40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07` on 2026-12-09. The #500
merge landed as `1bcf7594` on 2026-12-06, and the later #1430 merge moved the
loader lines again; the historical evidence ranges under
`docs/evidence/2026-12-03/` are unchanged and are cited at their current lines.
This ADR changes no code or default.

### Slot 85

The newer console list layout shifts list slots at or above 59 by two. The
reference maps old slot 83 to `copy_texture_region_x`, so the newer slot is 85.
The title's only unknown list call is `call qword ptr [r10 + 0x2a8]` at
`game_scarlett_master.exe+0x4f4819` (`0x2a8/8 = 85`) with the shape
`(this, dst*, x, y, z, src*, source_box*, flags)`. Before the mapping, the call
fell to `List.Unknown` and returned `E_NOTIMPL`.

### Type-5 copy size

The destination of the type-5 copy is a block in a 4 KiB small-block allocator
(SBA) page. The page header at `dest & !0xfff` has magic `0x5fc0`. The table's
bucket array sits at `dest+0x890`, the page end minus `0x50`. The
zero-descriptor default is `0x100` float4s (`0x1000` bytes); it runs past the
bucket array and the page. The page-remainder count to the bucket array is
`0x89` float4s (`0x890` bytes), observed at `dest=0xdfa138720`.

The table's sentinel header at `dest` is four qwords (`0x20` bytes):
`[dest]=dest+9`, `[dest+8]=dest+8`, `[dest+0x10]=owner`, and
`[dest+0x18]=dest+0x10`. The payload starts at `dest+0x20`; the shifted copy
length to the same bucket array is `0x87` float4s (`0x870` bytes).

### Present source

The present copy uses the title's `plane` by default. With
`RIPTIDE_PRESENT_OFFSCREEN=1` and a non-null `LAST_OFFSCREEN_TARGET`, it
substitutes the target of the frame's last depth-format draw. The
`PRESENT-SOURCE frame=... plane=... offscreen=... source=...` log is separate:
`RIPTIDE_PRESENT_SOURCE_LOG=1` enables it without changing the source.

`b893bf1` briefly made the last drawn target the default and inverted the switch
to `RIPTIDE_PRESENT_PLANE=1`. `66c0bd02` withdrew that after `draw_rectangles`
expanded the console rectangle list: the plane then carried the complete frame,
so it became the default again and the last-target path returned to an opt-in
diagnostic.

## Decision

1. **Slot 85 is the newer-layout `CopyTextureRegionX`.** The loader maps
   `table[85]` to a handler with the eight-argument shape above. It accepts a
   subresource destination with a subresource or placed-footprint source, maps
   both title resources to their hosts, rewrites a placed footprint's format to
   the destination's host format, transitions both resources, and calls the host
   `CopyTextureRegion`. This is a layout mapping, not an opt-in: the title calls
   the newer slot, and no old-slot fallback is provided. An unsupported location
   kind fails by name with `E_NOTIMPL`; an unreadable or foreign resource fails
   with `E_INVALIDARG`.
2. **The type-5 copy uses the page remainder, and the fixed 0x89 patch stays
   off by default.** The dynamic hook (`hle/copy_size.rs`) computes `0x89`
   float4s from the SBA page and is enabled only by
   `RIPTIDE_DYNAMIC_COPY_SIZE`. The title-image patch `av-copy-size-89`
   (`hle/image_patch.rs`, site `0x185560`, `mov eax,0x100` -> `mov eax,0x89`,
   env `RIPTIDE_PATCH_AV_COPY_SIZE`) is a separate, byte-checked fallback and is
   off by default. The sentinel header is policy, not copy payload: it is `0x20`
   bytes, the payload starts after it, and the copy to the bucket array is
   `0x87` float4s. The `0x20` shift and restore used in the runs are probes, not
   default behavior; the sentinel must be preserved or initialized before a
   shifted copy overwrites it.
3. **The title's plane is the default present source; the last drawn target is
   a diagnostic.** Current master copies the plane into the swapchain.
   `RIPTIDE_PRESENT_OFFSCREEN=1` substitutes `LAST_OFFSCREEN_TARGET` only when
   it is non-null, and `RIPTIDE_PRESENT_SOURCE_LOG=1` logs the chosen source
   independently. `b893bf1` made the last drawn target the default and used
   `RIPTIDE_PRESENT_PLANE=1` for the fallback, but `66c0bd02` withdrew that
   after `draw_rectangles` fixed the one-triangle plane. The run-257 alpha
   coverage mask (`nonzero=4,147,200 equal=true hash=0xa374632a16076d25`,
   RGB 0) remains correct for the early target. Run 257 selected it through
   `RIPTIDE_PRESENT_OFFSCREEN`, not as the default; presenting it produced an
   alpha-only image. It is not a claim that the current plane is a mask: later
   target readbacks carried RGB, and the current default is the plane. The
   colour fix remains the scene colour/UI composite, not this switch.

## Consequences

- Slot 85 executes the title's only observed call, a 256x1 buffer-to-texture
  upload. It is not a colour blit; in the slot-85 runs the readbacks of
  `0x1062120000` and `0xd5cd70000` were unchanged (both were the same coverage
  mask), so this decision makes no colour claim.
- The dynamic copy-size hook and the fixed `av-copy-size-89` patch are both
  opt-in. Without either variable, the title's `0x100` float4 default and the
  known overrun remain. The ADR does not enable them.
- The `0x20` sentinel header is documented so a later default copy-size change
  does not overwrite it. The current baseline `0x89` hook still copies from
  `dest`; the `0x87` shift is a probe until the header is preserved or
  re-initialized in the title path.
- The plane is the default present source. The last-target path is an opt-in
  A/B diagnostic. The early target could make the present image non-zero with
  alpha only, which was useful for diagnosis and misleading as a colour result;
  `b893bf1` measured a later target with full-frame colour, and `66c0bd02`
  restored the plane after the rectangle fix. `RIPTIDE_PRESENT_SOURCE_LOG=1`
  names the source a present actually used.
- Old-layout slot 83 is not mapped. A title build that calls the old layout
  fails by name at the unknown slot instead of copying the wrong region.

**Removal conditions.**

| deviation | remove when |
|---|---|
| slot 85 hardcoded newer layout | the list version is carried by the console object and the vtable is selected from it, or the title stops calling slot 85 |
| dynamic copy size and fixed `av-copy-size-89` | the title's resource descriptor carries the destination length, or the bucket array is outside the destination block; then drop both; the fixed patch also goes when the dynamic hook is default |
| present-source gate | the scene colour/UI composite is wired into the present copy and the plane-versus-last-target comparison is no longer needed |

## Alternatives considered

| alternative | why not |
|---|---|
| Leave the behavior only in the evidence notes | The three sites have different defaults and removal conditions; an ADR is the durable record the issue asks for |
| Make slot 85 opt-in or only map old slot 83 | The title calls the newer slot; opting in would leave `List.Unknown` and drop the upload, and old slot 83 is not the called layout |
| Make the dynamic copy size the default | The page remainder is a measured heuristic, not the buffer length; the descriptor does not carry the length, and the baseline hook does not preserve the `0x20` sentinel header |
| Make the last drawn target the default | Tried in `b893bf1`. After `66c0bd02` expanded the console rectangle list, the plane carried the complete frame and became the correct scanout again; the target stays an opt-in comparison. The early target read back as an alpha coverage mask when selected for diagnosis; `b893bf1` later measured a full-colour target, so the mask is not the reason the default was withdrawn |
| Delete the alpha coverage mask evidence as obsolete | It is the measurement that explains the early black/alpha-only readbacks when the target was selected through `RIPTIDE_PRESENT_OFFSCREEN`. The later `b893bf1` full-colour result is recorded separately. The mask stays as a dated observation of the early target, not as a claim about the current plane |

## Evidence

| claim | source |
|---|---|
| slot 85 is the newer-layout `CopyTextureRegionX`; old slot 83; call shape | `crates/riptide-loader/src/hle/d3d12_xs.rs:18600-18602` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L18600-L18602)), `:18605-18613` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L18605-L18613)), `:20717-20718` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L20717-L20718)), `:30216-30222` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L30216-L30222)); `docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:3398-3437` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#L3398-L3437)) |
| the only slot-85 call is a 256x1 upload; no colour change | evidence `:3435-3461` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#L3435-L3461)) |
| `TABLE_RESERVE=0x50`, `SENTINEL_HEADER=0x20`, page remainder `0x89`, payload `0x87` | `crates/riptide-loader/src/hle/copy_size.rs:20-26` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/copy_size.rs#L20-L26)); evidence `:2849-2878` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#L2849-L2878)); tests `the_page_remainder_is_the_type5_copy_length`, `the_type5_sentinel_header_is_four_qwords_before_the_payload` (`:79-93`) |
| fixed `av-copy-size-89` is byte-checked and off by default | `crates/riptide-loader/src/hle/image_patch.rs:30-43` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/image_patch.rs#L30-L43)); test `the_av_copy_size_deviation_is_well_formed_and_off_by_default` (`:154-175`) |
| the plane is the default present source; the last drawn target is opt-in; the log is behind `RIPTIDE_PRESENT_SOURCE_LOG` | `crates/riptide-loader/src/hle/d3d12_xs.rs:12379-12399` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L12379-L12399)), `:17878-17886` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L17878-L17886)), `:17613` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/crates/riptide-loader/src/hle/d3d12_xs.rs#L17613)); `b893bf1` and `66c0bd02` |
| the early offscreen target was an alpha coverage mask, not colour | evidence `:3112-3141` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#L3112-L3141)), `:6350-6380` ([pinned](https://github.com/Nixitov/Riptide-Native/blob/40ad7460f8a6f1e522b2ae31bc20cf1a90b8ff07/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#L6350-L6380)); later target RGB and the withdrawn default: `b893bf1`, `66c0bd02` |

## Follow-up

- Recheck every code citation after loader edits. This recheck is at master
  `40ad7460`, 2026-12-09; the checked table is in
  `docs/evidence/2026-12-07/2026-12-07-adr-0028-present-recheck.md`.
- Do not make any of the three deviations a new dependency. The slot-85 mapping
  stays the single `CopyTextureRegionX` path; the copy-size hooks stay opt-in;
  the present gate stays diagnostic.
- Update this ADR if the list layout is selected from the object, if the copy
  destination length is carried by the resource, or if the present colour
  composite lands. If the last-target default is reinstated, replace decision 3
  and cite the new gate; do not reuse the run-257 alpha-mask result without a
  new readback.
