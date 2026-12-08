# Placed-buffer host pooling: distribution and design

- Status: plan only; no implementation
- Trigger: `mem-a`/`mem-b`/`mem-c` memory runs, 61 k live host resources at frame 1500
- Related: ADR 0015 (resource policy), `docs/plans/N6-memory-report.md`, commits `1819394c`, `ec2fe963`, `8f532042`, `b09b02e8`

## Question

For the many <= 64 KiB placed buffers, does the title place them at distinct,
non-overlapping offsets inside one console page, or do the placements alias
the same pages? The answer decides whether a host heap can hold them at their
console offsets.

## Method

`mem-a` (`RIPTIDE_RELEASE_SUPERSEDED` off) stderr, `D3D12-RESOURCE backing`
lines with `created_total` between the `CPU-PROFILE frame=1200` and
`CPU-PROFILE frame=1500` values (26 116 -> 61 124), so the cohort is exactly
the resources created in frames 1200-1500 and still registered at 1500.
Sizes are parsed from the line's hex `size=`, VAs from `va=`.

## Measured distribution

Cohort: 35 008 resources, 4 880 564 224 bytes (4.55 GiB).

| size | n | bytes |
|---|---|---|
| <= 64 KiB | 31 755 | 1.94 GiB |
| <= 1 MiB | 2 389 | 0.69 GiB |
| <= 16 MiB | 864 | 1.92 GiB |

Of the <= 64 KiB group, 31 754 can be addressed (`va != 0`): all but one are
exactly `size=0x10000` (65 536 bytes), 1.86 GiB in `30 402` placements with
distinct nonzero VAs. The remaining 1 353 at `va=0` are the
`placed-view/record` resources handled by `b09b02e8`.

They are buffers (`dimension=1`): widths 64, 320, 1152, 1344 bytes and up.

Placements are not spread over distinct offsets. Grouping by console 64 KiB
page (`va >> 16`) gives **2 267** pages, and **1 880** of them contain
placements whose 64 KiB intervals **overlap** (775 250 overlapping pairs).
The busiest page (`0xb2ef50000`) holds 312 placements over 298 distinct VAs,
spanning only 0x400 bytes at a **64-byte stride**, each claiming 0x10000.
Grouping by 4 MiB region gives 162 regions, up to 1 265 placements in one.

Conclusion: the console aliases the same 64 KiB page at nearby bases. The
placements are not a packed allocation, so a host heap cannot hold them as
non-overlapping placed resources at their console offsets.

## Why one host allocation per placement now

`create_gpu_local_resource` (`crates/riptide-loader/src/hle/d3d12_xs.rs:27355`)
asks `GetResourceAllocationInfo` (:27404) and calls `CreateCommittedResource`
(:27439) for each placement. The host reports `size=0x10000 align=0x10000`
for a 64-byte buffer, so every placement costs one 64 KiB committed resource.
The reuse at `existing_placement` (:25313) keys on the exact title VA, so
placements 64 bytes apart never share. Note D3D12 also requires placement at
the reported alignment: merely putting these into one heap at their console
offsets would still reserve 64 KiB each, so pooling only saves memory if the
intra-page offset is carried in the view/VA, not in a heap offset.

## Design: one host backing per console page, offset carried by the VA

1. **Page backing.** Key `console_va >> 16` -> `PageBacking { host, gpu_base,
   bytes, refs }`. First placement on a page creates one 64 KiB default-heap
   buffer; later placements on that page take a reference. Registered in
   `existing_placement`'s place, before the per-placement allocation at
   :27404.
2. **Offset carried by the GPU address.** A placement at page offset
   `o = va & 0xffff` gets `ResourceObject.gpu_address = gpu_base + o` and
   `host = PageBacking.host`; it owns no resource of its own. For SRV, UAV,
   VBV, IBV and root descriptors the loader already rewrites the host view
   from the title view words, so the page offset is added once, at view
   creation, exactly where the console address was.
3. **Uploads stay page-coherent.** The watched/region upload path writes
   `title_va -> gpu_base + o + inner`, so a write seen through one aliased
   placement is visible through every other, matching the console, instead of
   two private copies diverging.
4. **Release.** A `PageBacking` is released when its last placement is
   released, on the existing two-boundary aging. No D3D12 aliasing barrier is
   needed: the host sees one resource per page, not overlapping placed
   resources.
5. **CBV arena (required by alignment).** A constant-buffer view carries a
   GPU VA and the host requires 256-byte alignment, while the observed
   offsets stride by 64 bytes. CBV-bound placements therefore copy their
   bytes into a 256-aligned slot of a shared arena buffer and the CBV points
   at the slot; the slot is refilled when the page's watched bytes change.
   This is the one place that cannot use the page VA directly.

Step 0 before writing code: count descriptor kinds created against
64-byte-offset placements (CBV, SRV, UAV, VBV, IBV). If most are CBVs, the
arena, not the page table, is the effective change and its saving must be
measured separately.

## Expected saving

30 402 one-page buffers cost 30 402 x 64 KiB = 1.86 GiB. One backing per
console page costs 2 267 x 64 KiB = 142 MiB, so pages remove ~1.72 GiB and
~28 100 live host resources (~46 % of the cohort). The record release
(`b09b02e8`) removes up to a further 1.76 GiB when cells are rewritten.
Together they are the difference between the observed 6.7 -> 13 GB growth and
a flat live set at roughly 7-8 GB.

## Risks

- **Aliasing fidelity.** Sharing is the console's semantics, not a shortcut.
  A debug mode must compare the bytes at two aliased VAs (e.g. `0xb2ef50040`
  and `0xb2ef50080`) for a frame before this is enabled by default; if the
  title treats them as independent, the shared page corrupts one.
- **Offset legality.** CBV needs 256-byte alignment (arena above); raw SRV/UAV
  16 bytes, structured 16/4; VBV/IBV 16/4. Any offset that cannot be
  expressed falls back to today's private allocation, counted and named.
- **Ranges past the page.** A placement at offset `o` spans `[o, o + 64 KiB)`
  and crosses into the next page. The backing can be two pages (128 KiB) with
  the next page's backing placed after it, or such placements fall back.
- **Descriptors and resume.** Title-written descriptors bake GPU VAs and are
  already retranslated at bind time; after a resume host GPU bases change, so
  every host VA must be re-derived from the page table, never remembered. The
  title VA stays the source of truth for content.
- **No game data in the repository.** Page tables and counters are runtime
  state only.

## Measurement

Add to `CPU-PROFILE`: `page_backings`, `page_backing_bytes`,
`placements_on_backings`, `offset_fallbacks`, `arena_bytes`. Accept the step
when `live_bytes` and `live_resources` stay flat through frames 1200-1500
while frames still advance, and the aliased-VA probe reports identical bytes.
