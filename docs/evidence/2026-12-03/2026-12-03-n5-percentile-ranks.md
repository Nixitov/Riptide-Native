command: TMPDIR=/arboretum python3 tools/measurement-log.test.py
date: 2026-12-03
host: Linux x86_64; Python 3.14.10; no GPU or title run
result: Before the fix, the checker accepted three contradictory percentiles. After the fix, all 19 tests passed.
title: N5 summary percentile ranks (#651)

# N5 summary percentile ranks (#651)

Refs #651 and #653. These are offline checker tests with synthetic data, not
N5 measurements.

## RED

Ran on base `4844805699cd332f31d15683e353f3ae7b4d58d3` with the regression
test added and the checker unchanged. The summary line and row fields agreed,
but each test put one percentile in an occupied bucket that did not contain
its nearest rank. In the p10, p50, and p90 subtests of
`test_summary_only_checks_nearest_rank_buckets`, the checker returned `0`
instead of `1`.

```text
$ TMPDIR=/arboretum python3 tools/measurement-log.test.py
Ran 19 tests in 1.401s

FAILED (failures=3)
```

The test suite exited `1`.

## GREEN

The checker and tests are in commit `86d96a5427ef20f03efe865951f0974bed867d12`.
The suite checks rejection of all three contradictions and acceptance of
valid sparse buckets, exact bucket boundaries, and a mean rounded down to
whole nanoseconds. The existing extrema tests also passed.

```text
$ TMPDIR=/arboretum python3 tools/measurement-log.test.py
Ran 19 tests in 1.986s

OK
```

The test suite exited `0`. The standalone plan fixture check also exited `0`:

```text
$ TMPDIR=/arboretum python3 tools/measurement-log.py
rows: 1; measurement rows: 0; synthetic rows: 1 (not evidence)
```
