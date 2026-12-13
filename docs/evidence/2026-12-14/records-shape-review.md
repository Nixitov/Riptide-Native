# Shape check review: coverage, rule fidelity, and the run

- date: 2026-12-14; `research/483-pso-gap` @ `2d30c68d`, change `cbeea38d`; read-only, no run

## 1. Every record-to-view path

`record_plan` (`d3d12_xs.rs:6977`) and `entry_plan` (`:6848`) are the only builders of a host view
from a record, and both are checked. Their callers: the resolver (`:7212`, so bind mirror, tail sync
and window fill), `resolve_copied_records` (`:13371`), and `translate_console_cell_inner` (`:14060`).
The other `Record::decode` sites (`:7447`, `:7554`) are the needs-window pre-pass and build nothing.
`resolve_target_view` checks separately (`:41083`). **Closed.** Caveat: `record_plan` ignores `_kind`,
so `resolve_copied_records` rebuilds every record as a CBV — range-bounded, wrong role.

## 2. Rules

Rules 2, 3 (`UINT_MAX` = all remaining, most-detailed must exist), 4 (cube arrays counted ×6), 6
and 7 match D3D12. Rule 6 needs no alignment case: the create requires `cbv_aligned` and clamps to
64 KiB (`:13120`, `:13438`, `:17731`), so a wider stored size cannot over-read. Two defects:
**rule 5 fails open** — `element_bytes == 0` (unknown typed buffer format) returns `Ok(())`, the one
unchecked OOB case (`view_fits.rs:154-157`); **an MSAA RTV is always refused**, because
`view_shape` sets `multisample` only for SRV 6/7 and DSV 5/6 (`:350-353`), and an RTV has no MS
dimension — the check false-refuses and the target keeps its old host.

## 3. "Targets keep the last valid host"

The kept host is the previous resource at that VA. It is named only if `rtv_resources[handle]` still
maps to it (`stamp_host_for_view`); a refusal leaves `view_descs` stale but does not re-stamp, so
`release_or_defer` can free the host while the cell still holds its descriptor. Shape-wise the
descriptor is self-consistent (wrong target, not OOB).

## 4. Records-only ways to read out of bounds or a freed resource

- **Pooled page:** `ResourceShape::size_bytes` is the wrapper's `host_bytes` (page size), while the
  console resource is a suballocation, so a view larger than its allocation but inside the page
  passes — reads another resource's memory (corruption, not a fault).
- **Retired wrapper:** `entry_plan`'s liveness test is `gpu_address != 0`, not `host != null` and
  registered; retirement nulls `host` and leaves `gpu_address`, so one stale registration is a view
  created over a released resource.
- `placements` may hand a freed host id to `record_cell_next`; key-only, harmless.

## 5. Go / no-go

**GO** for the STOP-1400 run (`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`), on one condition:
read `shape_refused` at frame ~900. **Zero there refutes the hypothesis** — stop the run, do not
spend frames 900-1400 on it. Non-zero with a `class` names the mechanism. Residual: an unknown-format
buffer record is still unchecked, so a hang with `shape_refused=0` is not yet proof of innocence.
