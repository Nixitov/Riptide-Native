# Section views: DiscardVirtualMemory frees the physical pages and the next touch faults

Date: 2026-12-10. Probe `crates/riptide-loader/examples/section_discard_probe.rs`,
run at commit `<probe>`; no game run.

Status: **confirmed** (two runs of the probe, one with the touch, one without).

## Method

A 512 MiB `CreateFileMappingW(INVALID_HANDLE_VALUE)` + `MapViewOfFile` section
view (the same `MEM_MAPPED` shape as the title's pages), dirtied page by page,
then each candidate API applied. `GlobalMemoryStatusEx` before and after.

## Result

```
SLICE-SECTION size=536870912 avail_baseline=22420205568 avail_dirty=21928636416 |
discard rc=0 avail_delta=513126400 |
mem_reset ok=true avail_delta=513130496 |
offer rc=0 avail_delta=511631360 |
noaccess ok=true old=0x1
```

- `DiscardVirtualMemory` **succeeds on a section view** (`rc=0`) and returns
  **513 MB** of the 512 MiB dirtied to free physical RAM.
- `VirtualAlloc(MEM_RESET)` also succeeds (`ok=true`) and sees the same memory.
- `OfferVirtualMemory` succeeds (`rc=0`), same gain.
- `VirtualProtect(..., PAGE_NOACCESS)` succeeds.
- The earlier variant of the probe read `*view` after the discard and died with
  `0xC0000005 STATUS_ACCESS_VIOLATION`: a discarded section page **faults** on
  the next touch instead of returning silent zeros. That is the fault the VEH
  needs, and it is why the handler must be installed *before* the discard.

So the feared blocker does not exist: `VirtualFree(MEM_DECOMMIT)` is invalid on
a view, but `DiscardVirtualMemory` gives the same effect for the metric that
matters (available physical RAM, which is what the guard polls) and leaves the
pages faulting.

## Remaining work (not done)

The probe only proves the OS behaviour. The slice still needs, in the loader:
1. install the VEH for the tracked ranges before the first discard;
2. `DiscardVirtualMemory` + optional `PAGE_NOACCESS` on each eligible range at
   resource creation (`gpu_only_shape` cohort, 2.875 GiB / 547 resources from
   `1ec62423`);
3. on `STATUS_ACCESS_VIOLATION`, `PAGE_READWRITE` the page, GPU-readback the
   host resource into it (readback heap + fence wait), restore protection,
   count `faultbacks`/`faultback_ms`; zero-fill and log once if the readback is
   unavailable;
4. run at STOP 1300 and compare available RAM against `l0-gate-i`
   (acceptance: ≥2 GiB higher, faultbacks <100 ms).

The counters are already printed (`GPU-ONLY ... decommits=0 faultbacks=0`).
