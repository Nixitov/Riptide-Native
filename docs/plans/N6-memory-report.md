# N6 memory-report format

- Status: format proposal; no live N6 report is included here
- Trigger: `docs/PLAN.md` N6 and issue #180
- Related: ADR 0007 (LowMemory caps), ADR 0015 (resource policy), ADR 0016 (GPU-local backing), #148

## Purpose

This file defines one machine-checkable memory record for each N6 run.
It pairs every `MemoryUsage` cap with its measured value.

ADR 0007 defines the `LowMemory` profile and its caps. ADR 0015 defines resource placement. The cap values come from `MemoryBudget` in `crates/riptide-mem/src/budget.rs`.

## File and run layout

Use JSONL. Each non-blank line is one JSON object for one run.
JSONL keeps counts, byte values, strings, and arrays typed.

Write `n6-memory-report.jsonl` and run logs under the external directory passed to `-Cache`.
Keep any directory output outside the repository.
Copy a summary into `docs/evidence/YYYY-MM-DD/` only when it serves as evidence.

For an unavailable value, use a string that starts with `not produced: needs `.
Name the producer. Do not use a blank value or `null`.
Use `record_type` to mark synthetic rows.

## How a run is recorded

Run from the repository root. This is the current bounded live-run command shape:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe <title.exe> -Cache <outside-repo-run-dir> -TimeoutSeconds 600 -RealDevice
```

The launcher builds the release runner and writes logs under `-Cache`.
It does not select or log a memory profile.
It does not capture `AddressSpace::usage()`, sample process peak RSS, report current GPU-local bytes, or call `Directory::write_to`.
No N6 JSONL report command exists yet.
Do not treat offline replay or the directory-write benchmark as a live N6 report.

## Fields

Use the sentinel form when a required source is not ready.
A measurement row must replace every sentinel with a value of the listed type.

| Field | Type | Unit | Required | Source |
|---|---|---|---|---|
| `schema_version` | integer | version | Yes | This format defines version `1`. |
| `record_type` | string | - | Yes | Set to `measurement` or `SYNTHETIC - NOT A MEASUREMENT`. |
| `run_id` | string | - | Yes | Final path component of the `-Cache` argument. Use the same ID as the N5 row for that run. |
| `git_sha` | string | - | Yes | `git rev-parse HEAD`. |
| `worktree_dirty` | Boolean | - | Yes | `git status --porcelain`; `true` when output is non-empty. |
| `toolchain_rustc` | string | - | Yes | `rustc --version`. |
| `toolchain_cargo` | string | - | Yes | `cargo --version`. |
| `profile` | string or sentinel | - | Yes | `MemoryUsage.profile`, formatted by `Profile::name`; the live N6 row needs a runner to record it. |
| `hardware_status` | string enum or sentinel | - | Yes | Not produced: the N6 run record must identify hardware, as ADR 0007 requires. Allowed values: `target-12gb-card`, `real-8gb-non-rebar`, `capped-card-proxy`, or `other`. |
| `peak_rss_bytes` | integer or sentinel | bytes | Yes | Not produced: needs a process peak-RSS sampler for the N6 title run. |
| `gpu_local_bytes` | integer or sentinel | bytes | Yes | Not produced: needs live GPU-local usage telemetry. `D3D12-RESOURCE backing ... bytes=` is cumulative created bytes, not current or peak usage. |
| `physical_pages_budget` | integer or sentinel | 64 KiB pages | Yes | `MemoryUsage.physical_pages.cap`, from `MemoryBudget.physical_pages`. |
| `physical_pages_measured` | integer or sentinel | 64 KiB pages | Yes | `MemoryUsage.physical_pages.in_use`, from `AddressSpace::usage()`. |
| `alias_pages_budget` | integer or sentinel | additional 64 KiB mappings | Yes | `MemoryUsage.alias_pages.cap`, from `MemoryBudget.alias_pages`. |
| `alias_pages_measured` | integer or sentinel | additional 64 KiB mappings | Yes | `MemoryUsage.alias_pages.in_use`, from `AddressSpace::usage()`. |
| `staging_bytes_budget` | integer or sentinel | bytes | Yes | `MemoryUsage.staging_bytes.cap`, from `MemoryBudget.staging_bytes`. |
| `staging_bytes_measured` | integer or sentinel | bytes | Yes | `MemoryUsage.staging_bytes.in_use`, from `AddressSpace::usage()`. |
| `shader_directory_entries_budget` | integer or sentinel | entries | Yes | `MemoryUsage.shader_directory_entries.cap`, from `MemoryBudget.shader_directory_entries`. |
| `shader_directory_entries_measured` | integer or sentinel | entries | Yes | `MemoryUsage.shader_directory_entries.in_use`, from `AddressSpace::usage()`. |
| `directory_entries_total` | integer or sentinel | entries | Yes | `MAX_PAGE_INDEX`; `Directory::build` allocates this many entries. |
| `directory_mapped_pages` | integer or sentinel | pages | Yes | Not produced: needs the N6 report writer to record `Directory::report().mapped_pages`. |
| `directory_holes` | integer or sentinel | pages | Yes | Not produced: needs the N6 report writer to record `Directory::report().holes`. |
| `directory_aliases` | integer or sentinel | additional mappings | Yes | Not produced: needs the N6 report writer to record `Directory::report().aliases`. |
| `directory_write_to_status` | string enum or sentinel | - | Yes | Not produced: needs the N6 report writer to record the `Directory::write_to` result. Allowed values: `ok` or `error`. |
| `memory_usage_fields_charged` | array of strings | - | Yes | The four `MemoryUsage` fields: `physical_pages`, `alias_pages`, `staging_bytes`, and `shader_directory_entries`. |

Fields ending in `_budget` hold caps.
Fields ending in `_measured` hold values from the run snapshot.
`AddressSpace::usage()` returns the four `ResourceUsage` values.
Each value has `in_use` and `cap`.
`Directory::build` charges every directory entry, including holes.
`Directory::write_to` writes little-endian `(backing + 1, page base offset)` pairs.
It writes `(0, 0)` for a hole.

The existing resource log can identify a GPU-local resource and its created size.
It cannot report live GPU-local usage.
The existing directory benchmark measures a synthetic address space, not an N6 title run.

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
| `unknown_profile` | `profile` must be `Default` or `LowMemory`. |
| `budget_profile_mismatch` | Each budget value must match the selected `MemoryUsage.*.cap`. |
| `usage_over_budget` | Each measured value must be less than or equal to its budget. |
| `charged_fields_mismatch` | Require exactly the four named `MemoryUsage` fields. |
| `directory_count_mismatch` | `directory_mapped_pages + directory_holes` must equal `directory_entries_total`; `directory_aliases` must equal `alias_pages_measured` and be fewer than mapped pages (or zero when none are mapped); after a successful directory write, `shader_directory_entries_measured` must be at least `directory_entries_total`. |
| `directory_write_to_failed` | A measurement row must report a successful `Directory::write_to`. |
| `peak_rss_not_produced` | A measurement row must contain a sampled peak RSS value. |
| `gpu_local_bytes_not_produced` | A measurement row must contain a live GPU-local usage value. |
| `hardware_status_missing` | A measurement row must use `target-12gb-card`, `real-8gb-non-rebar`, `capped-card-proxy`, or `other`. |

Validate required fields on synthetic rows, but skip measurement checks.
Never count a synthetic row as evidence.

## SYNTHETIC example row - NOT A MEASUREMENT

The values below only show the field types. They are not run results.

```json
{"schema_version":1,"record_type":"SYNTHETIC - NOT A MEASUREMENT","run_id":"SYNTHETIC-DO-NOT-USE","git_sha":"synthetic","worktree_dirty":false,"toolchain_rustc":"synthetic","toolchain_cargo":"synthetic","profile":"synthetic","hardware_status":"synthetic","peak_rss_bytes":999999999,"gpu_local_bytes":999999999,"physical_pages_budget":999999999,"physical_pages_measured":999999999,"alias_pages_budget":999999999,"alias_pages_measured":999999999,"staging_bytes_budget":999999999,"staging_bytes_measured":999999999,"shader_directory_entries_budget":999999999,"shader_directory_entries_measured":999999999,"directory_entries_total":999999999,"directory_mapped_pages":999999999,"directory_holes":999999999,"directory_aliases":999999999,"directory_write_to_status":"synthetic","memory_usage_fields_charged":["physical_pages","alias_pages","staging_bytes","shader_directory_entries"]}
```

## Open questions for the maintainer

- Which sampler should provide process peak RSS for a live title run?
- Which host counter should report current or peak GPU-local bytes?
- Which N6 runner should capture `MemoryUsage` and the directory report for the same run?
- Which adapter and ReBAR source should populate `hardware_status`?
- Should the report retain a directory output file, or only its counts and `write_to` result?
