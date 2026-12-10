# GPU-only v4: every first touch is a title CPU write — the saving is eaten

Date: 2026-12-10. Run `l0-gate-n` (parity env, STOP 1300) vs `l0-gate-i`.

Status: **confirmed** attribution; the discard is self-defeating for this cohort.

## Instrumentation added

`GPU-ONLY` line now carries `first_touch_bytes`, `first_title`, `first_other`,
`tracked_bytes` (current, not cumulative) and `avail_phys`; the VEH logs the
first 12 first touches with thread id, read/write, RIP, module+offset and bytes.

## Result

```
GPU-ONLY first-touch n=1 tid=22444 rw=write rip=0x7ffe1942c460 VCRUNTIME140.dll+0x1c460 va=0xd67fc5000 bytes=4096
GPU-ONLY first-touch n=5 tid=22444 rw=write rip=0x7ffd69b49fe5 riptide-image-b99f876b74d4a77f.dll+0x69fe5 va=0xd690ad000 bytes=12288
GPU-ONLY first-touch n=7 .. riptide-image-...+0x69fe5 va=0xd1ee50000 bytes=110592
```

Every logged touch is **rw=write**, all on one thread, from either
`VCRUNTIME140.dll+0x1c460` (memset/memcpy) or `riptide-image-*.dll+0x69fe5`
(the title's own image, which our loader maps as a DLL). So the RT/UAV pages
are **CPU-initialised by the title after it maps them** — discarding them is
undone by the very next access, which is why working set at 1300 is 14.43 GB
against 14.37 GB without the slice: no saving.

`first_touch_cpu=561` of 45 525 discarded sub-ranges are this CPU writer; the
rest stayed discarded, but the touched ones are exactly the ones that matter
for the frames (the render targets).

## Conclusion

The RT/DS/UAV cohort cannot be released on the CPU-copy side: the CPU is its
producer. The slice should be restricted to resources the CPU never writes —
the read-only textures (1.22 GiB row), where the producer is the GPU/upload
path — or gated on `mark_gpu_written` and a CPU-write-free window, which this
run shows never arrives for render targets.

No crash, no guard, no TITLE-CRASH-REPORT.
