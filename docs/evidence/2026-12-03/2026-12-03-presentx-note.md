# PresentX reference-translator contract

Status: **source-only**, revision-pinned to `c795faecc`. This note records behavior
from that pinned reference translator revision. It is **not proven to be the exact
70fb13b/title contract**.

The cached reference source snapshot was found at `c795faecc`. The citations below
were checked directly against that revision.

## Observed behavior

- The retail plane structure has a 72-byte layout (the reference translator,
  `queue.rs:718-762`).
- The third argument is unused, and the method returns `S_OK` (the reference
  translator, `queue.rs:1014-1019,1191-1239`).
- PresentX lazily creates a separate DXGI swapchain; the runtime fetches its back
  buffer (the reference translator, `host.rs:12436-12445,12513-12519,12822-12895`).

## Explicitly unverified

- Whether this behavior is the exact contract of the `70fb13b` title build.
- Title packet binding, including which title resources correspond to the plane
  entries.
- Occlusion behavior.
- Any differences between this pinned revision and `70fb13b`.

This note is evidence only. It does not establish title behavior or authorize
PresentX wiring.
