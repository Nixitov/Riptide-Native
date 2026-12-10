# Duplication of GPU resources: measured, and how LARP avoids it

Date: 2026-12-10. Log `l0-gate-h` (parity env, STOP 2200). No code change.

Status: **confirmed** for the measured split; **hypothesis** for the saving.

## 1. The duplicate at frame 1300

Every host resource created from a title VA whose pages are Mapped or
Committed is held twice: once as title xmem pages (CPU-visible, pagefile
sections) and once as the host D3D12 resource. From `D3D12-RESOURCE backing`
plus the `watch page ... state=` line that precedes it, at frame 1300:

| kind | xmem state | n | host bytes |
|---|---|---|---|
| texture, RT/DS/UAV | Mapped | 516 | **2.86 GiB** |
| texture, RT/DS/UAV | Reserved | 644 | 1.48 GiB |
| texture, read-only | Mapped | 16 840 | **1.22 GiB** |
| buffer, RT/DS/UAV | Mapped | 85 | 0.72 GiB |
| texture, read-only | Reserved | 684 | 0.52 GiB |
| buffer / other | Mapped/Committed | 788 | 0.13 GiB |

Host bytes at title VAs: 7.22 GiB. Of that, **4.93 GiB sits on pages the
title has committed (Mapped/Committed), i.e. the same bytes exist as a CPU
copy and a GPU copy**. The other 2.30 GiB sits on Reserved pages: those have
no CPU copy yet, so no duplicate.

The duplication is bounded by the host resources, not by `xmem` (11.5 GiB
mapped): 4.93 GiB of the 11.5 GiB backs these resources; the rest of the pool
is not covered by a host resource we created.

The CPU never reads the RT/DS/UAV cohort (2.86 + 0.72 GiB): their content is
GPU-produced into our resource. The read-only cohort (1.22 GiB) is filled
once from the title pages and then only sampled.

## 2. LARP's model (behaviour only)

`docs/faq.md`, "Why is larp's RAM usage (~10 GB) and FPS so much better":
the console expects 16 GB UMA; "earlier layers spent heavy CPU time
comparing, guarding and mirroring memory pages every frame". LARP instead:

- **heapfeed.rs** — feeds the title's graphics heap (`0x10340000+0xae00000`)
  into **one GPU buffer over the async copy queue** at announcement; "no page
  guards, no byte-by-byte CPU diffing, no readbacks". One copy, GPU-owned.
- **heaps.rs:237-239** — a `D3D12_HEAP_TYPE_CUSTOM` / `MEMORY_POOL_L0` heap,
  with placed resources at :406. `hostmem.rs:156` treats an L1 pool as the
  card, everything else as system memory. Textures are cut from 64 MB heaps
  (`texheap.rs`), sparse/tiled for BVH (`sparse.rs`).

So LARP never keeps a live CPU mirror of a GPU resource: the bytes move once
into graphics-owned memory and the CPU stops caring.

## 3. Proposed change (not implemented)

Drop the CPU copy for the GPU-only cohort. Concretely: after a host resource
is created for a **write-heavy** placement (RT/DS/UAV) and its pages are no
longer needed as a source, decommit that title range (`xmem` `decommit`,
already present at `xmem.rs:504` for remaps) and leave a guard/placeholder so
a later CPU touch re-commits a zero page and, for the read paths that matter,
repopulates from the host resource by a GPU readback (the readback heap at
`d3d12_xs.rs:12960`).

Expected from step 1: **2.86 GiB** for the Mapped RT/DS/UAV textures
(0.72 GiB more if buffers are included), and a further 1.22 GiB for read-only
textures once the readback fill is verified. The Reserved cohorts (2.30 GiB)
already have no CPU copy.

Not implemented in this budget: the slice needs the fault-back path
(unmap to placeholder + VEH + readback) to avoid silent zeros, and the run
to prove it. A red test would assert that a write-heavy placement asks for
its title range to be released, and that a CPU read of that range reports a
repopulation event rather than zeros.
