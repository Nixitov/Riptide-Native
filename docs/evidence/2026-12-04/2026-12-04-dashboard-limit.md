command: python tools/dashboard.test.py
date: 2026-12-04
host: Windows 11 Pro x64; Python 3.14.5; PowerShell 7.6.2; offline synthetic GitHub responses; no GPU; no title
result: The dashboard now reports the 50 results beyond the first page for total_count=150, limit=200, and --days/--limit values 0 and -1 exit 2 with a named positive-integer error; 4 dashboard tests pass, the coverage gate reports 0 failures (3 known Windows-only), and in-range render output is byte-identical.
title: Dashboard limit overflow (#854, claim #862)

# Dashboard limit overflow (#854, claim #862)

`tools/dashboard.py:38` requested `per_page=100`, but `render` compared
`total_count` with `--limit` (`total > limit`, old line 93) and sliced
`items[:limit]` (old line 91). With `--limit 200`, 150 total results and 100
returned items, the slice showed 100 items, `150 > 200` was false, and the
"and N more" line disappeared. The output silently showed 100 of 150.

## Change

- `tools/dashboard.py:91-96` keeps the `items[:limit]` slice as `shown` and
  reports `max(total - len(shown), 0)` instead of `total - limit`. The count now
  describes what was actually omitted, whatever the page size.
- `tools/dashboard.py:103-107` adds a `positive` argparse type that names the
  bad value and requires a positive integer.
- `tools/dashboard.py:114-115` applies it to `--days` and `--limit`, so parsing
  fails before any token read or API request.
- `tools/dashboard.test.py:81-90` adds the acceptance case: `total_count=150`,
  100 items, `limit=200`, asserting 100 rendered items and `and 50 more`.
- `tools/dashboard.test.py:92-131` adds the four non-positive CLI cases,
  asserting exit 2, the flag name, the word "positive", and a byte-identical
  temporary README.

No renderer text or accepted-value formatting changed.

## Before

The new tests failed against the unmodified tool:

```powershell
python tools/dashboard.test.py
```

```text
FAIL: test_render_reports_overflow_beyond_the_first_page
AssertionError: '- _... and 50 more._' not found in '... **Merged PRs: 150** ...'

FAIL: test_cli_rejects_non_positive_days_and_limit (flag='--days', value='0')
AssertionError: 0 != 2
FAIL: test_cli_rejects_non_positive_days_and_limit (flag='--days', value='-1')
AssertionError: 0 != 2
FAIL: test_cli_rejects_non_positive_days_and_limit (flag='--limit', value='0')
AssertionError: 0 != 2
FAIL: test_cli_rejects_non_positive_days_and_limit (flag='--limit', value='-1')
AssertionError: 0 != 2

Ran 4 tests in 0.038s

FAILED (failures=5)
```

All four runs exited 0 and rewrote the temporary README. The two `--days` runs
printed `updated ...: 0 days` and `updated ...: -1 days`; the two `--limit` runs
printed `updated ...: 7 days`, because `--days` kept its default. Zero and
negative values were accepted and wrote the file.

## After

```powershell
python tools/dashboard.test.py
```

```text
....
----------------------------------------------------------------------
Ran 4 tests in 0.017s

OK
```

## Non-positive values fail by name

```powershell
python tools/dashboard.py --days 0
python tools/dashboard.py --days -1
python tools/dashboard.py --limit 0
python tools/dashboard.py --limit -1
```

```text
usage: dashboard.py [-h] [--repo REPO] [--readme README] [--days DAYS]
                    [--limit LIMIT]
dashboard.py: error: argument --days: '0' must be a positive integer
EXIT: 2
usage: dashboard.py [-h] [--repo REPO] [--readme README] [--days DAYS]
                    [--limit LIMIT]
dashboard.py: error: argument --days: '-1' must be a positive integer
EXIT: 2
usage: dashboard.py [-h] [--repo REPO] [--readme README] [--days DAYS]
                    [--limit LIMIT]
dashboard.py: error: argument --limit: '0' must be a positive integer
EXIT: 2
usage: dashboard.py [-h] [--repo REPO] [--readme README] [--days DAYS]
                    [--limit LIMIT]
dashboard.py: error: argument --limit: '-1' must be a positive integer
EXIT: 2
```

Parsing fails before `token()`, `search()`, or the README write.

## In-range output is unchanged

A temporary comparison script loaded `upstream/master:tools/dashboard.py` and
the worktree `tools/dashboard.py`, gave both the same synthetic search results,
and hashed the rendered text:

```powershell
python C:\Users\Usuario\AppData\Local\Temp\opencode\dashboard-854-compare.py
```

```text
total=6 items=3 limit=2 old=8f11bea24a4f13a0 new=8f11bea24a4f13a0 identical=True old_overflow_line=True new_overflow_line=True
total=2 items=2 limit=10 old=215a59ceebce1a94 new=215a59ceebce1a94 identical=True old_overflow_line=False new_overflow_line=False
total=0 items=0 limit=10 old=57403fd799feb0a7 new=57403fd799feb0a7 identical=True old_overflow_line=False new_overflow_line=False
total=150 items=100 limit=200 old=7885f8d1e417fb52 new=440a4077cbbc8f21 identical=False old_overflow_line=False new_overflow_line=True
```

The existing exact-output test (`tools/dashboard.test.py:62-79`) is unchanged
and passes; only the overflow case above changes, and it gains the missing line.

## Tools loop

`tools/dashboard.test.py` is a `tools/*.test.py` file, so the CI loop picks it
up without a workflow edit. The repository coverage gate ran the whole Python
loop:

```powershell
python tools/tool-coverage.test.py
```

```text
PASS     dashboard.test.py: 4 test(s) in 0.17s
tool-coverage: 30 tool(s): 27 covered, 3 allowlisted; 22 Python test file(s) ran, 22 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
```

The three Windows-only failures are the pre-existing allowlisted cases
(`capture-reference.test.py`, `tls-boundary-check.test.py`,
`visual-regressions.test.py`); Linux CI runs the same loop.

## Evidence gates

Run after the commit:

```powershell
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.ps1 -Check -Strict
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both exit 0.
