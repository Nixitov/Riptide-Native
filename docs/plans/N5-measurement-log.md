# N5 measurement-log format

- Status: format proposal; no live N5 record is included here
- Trigger: `docs/PLAN.md` N5 and issue #180
- Related: #126 present statistics, #170 visual-regression format

## Purpose

This file defines one machine-checkable record for each N5 run.
It records the build, route, renderer settings, accepted-present intervals, and proof lines.

## File and run layout

Use JSONL. Each non-blank line is one JSON object for one run.
JSONL keeps numbers and Boolean values typed. It also lets a checker report all invalid rows.

Write `n5-measurements.jsonl` and run logs under the external directory passed to `-Cache`.
Do not store title data or captures in the repository.
Copy a summary into `docs/evidence/YYYY-MM-DD/` only when it serves as evidence.

For an unavailable value, use a string that starts with `not produced: needs `.
Name the producer. Do not use a blank value or `null`.
Use `record_type` to mark synthetic rows.

## How a run is recorded

Run from the repository root. `tools/run-bounded.ps1` builds the release runner and writes its logs under `-Cache`.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe <title.exe> -Cache <outside-repo-run-dir> -TimeoutSeconds 600 -RealDevice
```

Record build metadata before the launch:

```text
git rev-parse HEAD
git status --porcelain
rustc --version
cargo --version
```

The launcher does not emit this JSONL row.
It also does not log the route, scene, internal resolution, ray-tracing state, or present summary.
Record those fields as `not produced` until their sources exist.
Do not treat an incomplete row as an N5 measurement.

## Fields

Use the sentinel form when a required source is not ready.
A measurement row must replace every sentinel with a value of the listed type.

| Field | Type | Unit | Required | Source |
|---|---|---|---|---|
| `schema_version` | integer | version | Yes | This format defines version `1`. |
| `record_type` | string | - | Yes | Set to `measurement` or `SYNTHETIC - NOT A MEASUREMENT`. |
| `run_id` | string | - | Yes | Final path component of the `-Cache` argument. |
| `git_sha` | string | - | Yes | `git rev-parse HEAD`. |
| `worktree_dirty` | Boolean | - | Yes | `git status --porcelain`; `true` when output is non-empty. |
| `toolchain_rustc` | string | - | Yes | `rustc --version`. |
| `toolchain_cargo` | string | - | Yes | `cargo --version`. |
| `build_profile` | string | - | Yes | From `cargo build --release -p riptide-loader --example run` in `tools/run-bounded.ps1`. |
| `renderer_path_id` | string or sentinel | - | Yes | Not produced: needs the N5 runner to log the selected renderer path. |
| `route_id` | string or sentinel | - | Yes | Not produced: needs the N5 runner to log the documented route ID. |
| `scene_id` | string or sentinel | - | Yes | Not produced: needs the renderer to log its scene ID. |
| `time_of_day_note` | string or sentinel | - | Yes | Not produced: needs the N5 run record to capture the route and time-of-day note required by `docs/PLAN.md`. |
| `internal_resolution` | string or sentinel | - | Yes | `docs/PLAN.md` N6 sets `1440p internal`; the measured setting needs a renderer configuration line. |
| `ray_tracing_enabled` | Boolean or sentinel | - | Yes | Not produced: needs the renderer to log the ray-tracing setting. |
| `present_interval_source` | string or sentinel | - | Yes | Not produced: needs the live path to pass accepted `PresentFrame.submitted_at` values to `PresentStats::record`. |
| `sample_count` | integer or sentinel | intervals | Yes | `PresentSummary.interval_count`; also the `intervals=` value in its `Display` line. |
| `p10_interval_ns` | integer or sentinel | ns | Yes | `PresentSummary.p10_ns`; nearest-rank interval percentile, fast side. |
| `p50_interval_ns` | integer or sentinel | ns | Yes | `PresentSummary.p50_ns`; nearest-rank interval percentile. |
| `p90_interval_ns` | integer or sentinel | ns | Yes | `PresentSummary.p90_ns`; nearest-rank interval percentile, slow side. |
| `max_interval_ns` | integer or sentinel | ns | Yes | `PresentSummary.max_ns`. |
| `interval_samples_ns` | array of integers | ns | Optional | `PresentStats::intervals_ns()`. Include every interval when present. |
| `present_stats_line` | string or sentinel | - | Yes | `PresentSummary::Display`; exact line starts `present_stats intervals=`. |
| `accepted_present_count` | integer or sentinel | presents | Yes | Not produced: needs the N5 logger to record the final `PresentFrame.origin_token`. |
| `native_present_probe_line` | string or sentinel | - | Yes | Not produced: needs a log line for the accepted-present counter. |
| `translator_host_d3d12_calls` | integer or sentinel | calls | Yes | Not produced: needs a counter at the translator host-D3D12 boundary. |
| `translator_path_probe_line` | string or sentinel | - | Yes | Not produced: needs the log line for that boundary counter. |

The required interval-source label is `PresentFrame.submitted_at`.
`PresentFrame` counts only accepted, non-test presents.
`PresentStats::record` stores accepted-present timestamps from one monotonic origin.
The summary reports intervals, not FPS.
For `n` intervals and percentile `p`, use one-based rank `ceil(p * n / 100)` after sorting.
p10 is the fast side; p90 is the slow side.
`PresentStats::summary` returns `Empty` or `SingleSample` when it has no interval.

## Validation rules

A future checker should report every error and exit non-zero when it finds one.

| Error | Rule |
|---|---|
| `invalid_json` | Each non-blank line must parse as JSON. |
| `expected_object` | Each line must contain one JSON object. |
| `missing_required_field` | Every required field must exist. |
| `wrong_field_type` | Every value must match its field type or the sentinel form. |
| `duplicate_run_id` | Each `run_id` must be unique in the file. |
| `synthetic_not_measurement` | A synthetic row must not count as evidence. |
| `not_produced_measurement_value` | A measurement row must not contain a sentinel. |
| `resolution_not_1440p` | A measurement row must record `1440p` internal resolution. |
| `build_profile_mismatch` | A measurement row must record the `release` profile from the command above. |
| `present_source_invalid` | A measurement row must use `PresentFrame.submitted_at` as its interval source. |
| `no_present_intervals` | `sample_count` must be greater than zero. |
| `negative_interval` | Interval counts and interval values must not be negative. |
| `present_summary_mismatch` | The summary line must match the row's count and interval statistics. |
| `interval_sample_count_mismatch` | When `interval_samples_ns` exists, its length must equal `sample_count`. |
| `present_count_mismatch` | `accepted_present_count` must equal `sample_count + 1`. |
| `percentile_order_error` | Require p10 <= p50 <= p90 <= max. Recompute nearest rank when `interval_samples_ns` exists. |
| `present_probe_missing` | Require a non-empty accepted-present probe line and a count greater than zero. |
| `translator_path_probe_missing` | Require a non-empty translator-path probe line and a call count of zero. |

The summary fields and display line come from `crates/riptide-render/src/present_stats.rs`.
The live path does not emit them yet.
Validate required fields on synthetic rows, but skip measurement checks.
Never count a synthetic row as evidence.

## SYNTHETIC example row - NOT A MEASUREMENT

The values below only show the field types. They are not run results.

```json
{"schema_version":1,"record_type":"SYNTHETIC - NOT A MEASUREMENT","run_id":"SYNTHETIC-DO-NOT-USE","git_sha":"synthetic","worktree_dirty":false,"toolchain_rustc":"synthetic","toolchain_cargo":"synthetic","build_profile":"release","renderer_path_id":"synthetic-path","route_id":"synthetic-route","scene_id":"synthetic-scene","time_of_day_note":"synthetic","internal_resolution":"1440p","ray_tracing_enabled":true,"present_interval_source":"PresentFrame.submitted_at","sample_count":3,"p10_interval_ns":999999999,"p50_interval_ns":1999999999,"p90_interval_ns":2999999999,"max_interval_ns":2999999999,"interval_samples_ns":[999999999,1999999999,2999999999],"present_stats_line":"present_stats intervals=3 min_ns=999999999 p10_ns=999999999 p50_ns=1999999999 p90_ns=2999999999 max_ns=2999999999 mean_ns=1999999999 histogram=[0,0,0,0,0,3]","accepted_present_count":4,"native_present_probe_line":"synthetic probe only","translator_host_d3d12_calls":0,"translator_path_probe_line":"synthetic probe only"}
```

## Open questions for the maintainer

- Which renderer path, route, and scene IDs should the first N5 record use?
- Which renderer log line supplies the internal resolution and ray-tracing state?
- Which logger will record the accepted-present count and the translator-boundary count?
- Should the JSONL row keep every interval sample, or only the summary line?
