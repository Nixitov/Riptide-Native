command: python tools/status-check.test.py && python tools/status-refresh.test.py && python tools/status-check.py --report docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md
date: 2026-12-04
host: Windows 11; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: The last `## Counters` block alone supplies counters, an empty last block stays authoritative instead of falling back, a same-date tie exits 2 unless `--report` names a report, an all-absent report exits 2 as `no comparable counters`, and 18 status-check plus 12 status-refresh tests pass.
title: Newest Counters block and no-comparable guard (#734, claim #868)

# Newest Counters block and no-comparable guard (#734, claim #868)

`tools/status-check.py` returned the first `## Counters` block in a report and
merged keys across blocks. `compare` also skipped every missing or non-numeric
counter, so a report with all three counters `absent` printed `counters agree`
and exited 0 after comparing nothing. `tools/status-refresh.py` inherited both
behaviors and reported a successful no-op.

The offline half now:

- reads only the last `## Counters` block, so a key absent from that block is
  not borrowed from an earlier one;
- exits 2 on a same-date tie unless `--report <path>` names the report to use;
- exits 2 with `no comparable counters in <report>` when none of `pso`,
  `presents` or `draws` is numeric;
- makes `status-refresh.py` raise `no comparable counters in <report>` before
  writing STATUS, README or the SVG, in `--check` and write mode.

`docs/STATUS.md`, `README.md`, `docs/status.svg` and the run-144 evidence are
untouched by this slice.

## Tests

```text
$ python tools/status-check.test.py -v
test_absent_counter_makes_no_claim ... ok
test_absent_in_last_counters_block_does_not_leak ... ok
test_all_absent_counters_is_a_no_comparable_error ... ok
test_drifted_presents_fails ... ok
test_drifted_psos_fails ... ok
test_empty_last_counters_block_does_not_fall_back ... ok
test_empty_last_counters_block_is_a_tie ... ok
test_last_counters_block_is_exclusive ... ok
test_malformed_counter_is_not_numeric ... ok
test_matching_counters_pass ... ok
test_newest_report_wins ... ok
test_no_wall_report_is_an_input_error ... ok
test_one_numeric_counter_still_compares ... ok
test_report_flag_on_empty_last_block_is_no_comparable ... ok
test_report_flag_resolves_a_same_date_tie ... ok
test_same_date_tie_is_an_input_error ... ok
test_stale_last_counters_block_fails ... ok
test_status_without_progress_block_is_an_input_error ... ok
Ran 18 tests in 1.508s
OK
EXIT=0

$ python tools/status-refresh.test.py -v
test_check_cli_fails_when_no_counter_is_comparable ... ok
test_check_does_not_write ... ok
test_check_fails_when_last_counters_block_is_empty ... ok
test_check_fails_when_no_counter_is_comparable ... ok
test_explicit_empty_last_block_is_no_comparable ... ok
test_explicit_report_resolves_same_date_tie ... ok
test_missing_progress_block_is_an_error ... ok
test_refresh_missing_readme_marker_leaves_outputs_unchanged ... ok
test_refresh_writes_nothing_when_last_counters_block_is_empty ... ok
test_refresh_writes_nothing_when_no_counter_is_comparable ... ok
test_refresh_writes_status_and_progress ... ok
test_updates_measured_counters_and_skips_absent ... ok
Ran 12 tests in 0.129s
OK
EXIT=0
```

`test_last_counters_block_is_exclusive` puts `pso=54` and `draws=9` in a first
block and only `presents=22` in the last; STATUS keeps `psos=53`, `draws=0`,
`presents=22`, and the run exits 0. `test_absent_in_last_counters_block_does_not_leak`
puts `pso=absent` in the last block and a stale `pso=54` in the first; the run
still exits 0. `test_stale_last_counters_block_fails` has a matching first
block and a last block with `presents=5`; the run exits 1 with `presents=5` and
no `pso=54` in stderr, proving the last block, not the first, is compared.
`test_empty_last_counters_block_does_not_fall_back` leaves the newest report's
last block empty and puts matching counters in an older report; the run exits 2
with `no comparable counters in <newest>` rather than validating against the
older report. The same empty block on a newest date with a numeric peer makes
`test_empty_last_counters_block_is_a_tie` exit 2, and
`test_report_flag_on_empty_last_block_is_no_comparable` covers the explicit
path. `test_malformed_counter_is_not_numeric` uses `pso=--5`: it is skipped as
non-numeric and `presents=22` still agrees. The refresh empty-last tests assert
the error and byte-identical STATUS/README with no SVG written while an older
report with counters is present.

`test_check_fails_when_no_counter_is_comparable` and its CLI subprocess case
exercise all three counters as `absent`; the all-absent status-check case
asserts exit 2 and the report path in `no comparable counters in <report>`.
`test_one_numeric_counter_still_compares` keeps only `presents=22` numeric and
still exits 0.

## Same-date tie in this tree

Two 2026-12-03 reports carry `## Counters`, so the default selection is now
ambiguously unusable and exits 2. The explicit run-142 report still agrees with
the current STATUS values.

```text
$ python tools/status-check.py
status-check: same-date tie on 2026-12-03: docs\evidence\2026-12-03\2026-12-03-native-wall-harness-removal-bracket.md, docs\evidence\2026-12-03\2026-12-03-present-target-instruments.md; pass --report <path>
EXIT=2

$ python tools/status-check.py --report docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md
status-check: counters agree with docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md
EXIT=0

$ python tools/status-refresh.py --check --report docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md
EXIT=0
```

The tie is deliberately left for the #500/#794 lane, which owns the newer
canonical report and the STATUS/README/SVG refresh. This slice does not choose
between the two 2026-12-03 reports or edit STATUS.

## Coverage gate

```text
$ python tools/tool-coverage.test.py
COVERED  status-check.py -> status-check.test.py
COVERED  status-refresh.py -> status-refresh.test.py
...
PASS     status-check.test.py: 18 test(s) in 1.55s
PASS     status-refresh.test.py: 12 test(s) in 0.23s
tool-coverage: 31 tool(s): 28 covered, 3 allowlisted; 23 Python test file(s) ran, 23 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
EXIT=0
```

The three known Windows-only failures are the allowlisted pre-existing cases
for POSIX paths and a missing `objdump`; the gate executes and names them.

## Evidence gates

```text
$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
EXIT=0

$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
EXIT=0
```
