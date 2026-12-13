# gpu-records-1400 hang: the evidence, and the shape check that must run before the next GPU session

- date: 2026-12-14; branch `research/483-pso-gap` @ `4f6a0302`
- log: `C:\Users\Nix\AppData\Local\Temp\opencode\gpu-records-1400\stderr.log` (records ON, `4e87a9f2`)
- outcome: GPU hang at ~frame 933 (nvlddmkm 153 ×3, RUNNER-KILL); the first records hang was
  also ~900. Records OFF reaches 1370 on the same build.
- **status: analysis only. No fix landed. No real-GPU run may follow until the shape check of
  section 3 is implemented, wired and unit-tested.**

## 1. What the log says (offline read of the existing log)

Last report window before the hang: `resolves=2809 cache_hits=1428 rebuilds=178 stale=33`,
`inplace_inflight=0`, `deferred=0`, `DESC-WINDOW exhausted=0`, `DESC-RECORD-TARGET
resolves=4343 rebuilds=0 stale=610`.

Read: the in-place class is not firing (0), windows are not exhausted (0), so the hang is not a
cell rewritten under a live list. 178 rebuilds in one window is the population that can create a
view over a re-placed resource. Target views never rebuild in this run (`rebuilds=0`), so the
target path is not the producer *here*; it still needs the same check, because `stale=610`
means 610 target resolutions answered a stale record and would rebuild the moment the table
entry is fresh.

The log cannot name the view/resource pair that faulted: a rebuild prints `VIEW-CREATE-ERROR`
only under the debug layer, and none is printed. That is why the counter, not the log, must
carry the answer (section 2).

## 2. The hypothesis, stated so a run can refute it

A record names a console address and a *stored* view description. A re-placement at frame
760-930 puts a different resource at that address. The resolver rebuilds the OLD description over
the NEW resource. If the description demands more than the resource holds — a wider format
family, another dimension, more mips/slices than exist, a buffer range past its size, a CBV
range past its size, an MS view on a single-sample resource — the GPU reads out of bounds and
page-faults. The default path keeps the old, still-valid host and never does this, which is why
records OFF reaches 1370.

Refutation: if the new `shape_refused` counter (section 3) stays 0 through frame 1400 and the
hang still occurs, the hypothesis is wrong and the next suspect is the buffer/image decode path
itself (`record_plan` for `Buffer`/`Image`), not the rebuild.

## 3. The check to implement (not implemented yet)

One pure function, used by **every** record resolution and rebuild (SRV, UAV, CBV, RTV, DSV,
and `resolve_target_view`):

```text
view_fits(view, resource) -> Ok | Incompat(reason)
```

Rules, one red test each:

1. **Format family** — the view's DXGI format is castable within the resource's family, or the
   resource is typeless of that family.
2. **Dimension** — buffer view on a buffer, 1D/2D/3D/array view on the matching resource
   dimension; array views only on array resources.
3. **Mips** — `MostDetailedMip + MipLevels <= resource.MipLevels`.
4. **Array slices** — `FirstArraySlice + ArraySize <= resource.DepthOrArraySize` (and 1 for a
   non-array resource).
5. **Buffer range** — `FirstElement + NumElements * StructureByteStride <= resource size`.
6. **CBV range** — `size <= resource size - address offset`.
7. **Sample count** — an MS view only on a resource with the same `SampleCount`.

Incompatible → the null view of that kind, counted as `DESC-RECORD shape_refused=`, never a
rebuild. The check is pure (no device), so all seven rules are unit-testable offline, and the
counter is what a real run reads first: `shape_refused > 0` before frame 900 proves the
mechanism; `= 0` refutes it.

## 4. What is committed meanwhile

`4f6a0302` (epoch-only refresh + `rebuild_ns`/`epoch_refreshes` counters) is a measured cost
fix, not the hang fix: it removes the rebuilds whose resolved host did not change, so the next
log's `rebuilds=` counts only real re-placements — a smaller, honest population for the shape
check to explain. Gates at that commit: fmt 0, clippy `-D warnings` 0, 977 lib tests debug and
release.
