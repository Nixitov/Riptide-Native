# GPU-only census: the bound target resolves to title_address 0, so nothing promotes

Date: 2026-12-10. Runs `l0-gate-q` (STOP 300, diagnostic) and `l0-gate-r`
(STOP 1300, census), parity env, dry run.

Status: **confirmed** — the trigger reads a wrapper that is not the placed RT.

## What the log says

```
GPU-ONLY submit n=4   list=0x272e504cc10 targets=1 0x272d043dfb0(va?false armed=None near=None)
GPU-ONLY resolve n=4  wrapper=0x272d043dfb0 va=0x0 armed=None near=None
GPU-ONLY resolve n=100 wrapper=0x2120ed2df70 va=0x0 armed=None near=None
```

`ListObject.target_resources[i]` holds a stable wrapper pointer across every
list, and dereferencing it as a `ResourceObject` gives `title_address = 0x0`.
That is a host-owned resource (the UI/plane or a loader-created stand-in), not
the title's placed render target. So the armed range can never match, and
`mark_gpu_written` is never called for a placed RT.

At 1300 (`l0-gate-r`): `eligible=547`, `decommits=0`, `faultbacks=0`,
`first_touch_cpu=34 / 55.1 MB` (14 title, 20 ours), `tracked_bytes=2.62 GB`.
No crash, no guard, dumps kept (`DUMPS removed=0`).

## Consequence

The decision rule cannot be applied: no range was promoted, so there are no
post-promotion reads or writes to count. The census must be repeated after the
recorder takes the title VA from the **view's descriptor record** at
`OMSetRenderTargets` (the record carries the resource description and the title
address; `view_handle` resolves the handle to that record) rather than from
`target_resources`, which points at the host stand-in.

No discard was enabled; nothing was lost. UAV and copy destinations remain
unrecorded.
