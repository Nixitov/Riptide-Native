# PresentX packet parser and fake backend

Refs #364 and [#356](2026-12-03-presentx-note.md). This test uses an offline
capture envelope, not a title packet or a live queue ABI. All envelope
integers are little-endian.

| Capture offset | Size | Field | Rule and evidence |
| ---: | ---: | --- | --- |
| 0 | 4 | Plane count | Nonzero. The copied array must fit in a `u32` byte length, a capture limit, not a title limit. Count is the first argument in #356 (the reference translator, `queue.rs:1014-1019,1191-1239`). |
| 4 | 4 | Plane stride | Must be 72 bytes as recorded in #356 (the reference translator, `queue.rs:718-762`). The stride field belongs to the capture envelope only. |
| 8 | 8 | Plane-array pointer value | Nonzero; never dereferenced. This is the second argument in #356 (the reference translator, `queue.rs:1014-1019,1191-1239`). |
| 16 | 8 | Parameters pointer value | Kept as an opaque value, including zero. The third argument is ignored in #356 (the reference translator, `queue.rs:1014-1019,1191-1239`). |
| 24 | Count x 72 | Copied plane records | The capture must contain exactly this many bytes. Individual offsets, flags and resource bindings are **UNVERIFIED** in #356. No plane fields are decoded or assumed to be ignored. |

For one plane, the fake backend recognizes the full opaque record as a
render target. It returns an index, dimensions and format for that record.
Submit checks them against the current back buffer before it calls present.
An unknown record returns `UnverifiedRenderTarget`. The backend returns its
status or error unchanged; this does not establish title occlusion or removal
behavior. #356 records a separate swapchain and a runtime back-buffer lookup
(the reference translator, `host.rs:12436-12445,12513-12519,12822-12895`).

For two planes, the parser accepts two 72-byte records. Submit returns
`UnsupportedPlane { index: 1 }` because the copy/flip encoding is
**UNVERIFIED**. The exact backend call sequence is empty: no plane lookup,
back-buffer lookup or present.

```sh
cargo test -q -p riptide-render
```
