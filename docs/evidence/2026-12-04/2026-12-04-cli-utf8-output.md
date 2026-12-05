command: python tools/cli_utf8.test.py -v
date: 2026-12-04
host: DESKTOP-6E325B7, Windows 11 Pro 10.0.26200 x64, Python 3.14.5, pefile 2024.8.26, capstone 5.0.7, PowerShell 7.6.2; no GPU; no title
result: PASS: all four sampled tools print a Unicode path under PYTHONIOENCODING=cp1252, ASCII output is byte-identical to upstream/master, and the new offline test plus the evidence gates pass.
title: CLI output survives legacy Windows code pages (#853, claim #866)

# CLI output survives legacy Windows code pages (#853, claim #866)

`tools/pe_census.py` and `tools/pe_exports.py` printed a user-supplied path with the
process-default stdout encoding. `tools/wall-probe.py` did the same for `--exe`, and
`tools/capture-report.py` reconfigured stdout only for `newline="\n"`. With redirected
output and a legacy code page, a path outside that code page ended the report with
`UnicodeEncodeError`.

`tools/cli_utf8.py` now owns one `configure_utf8_stdio` helper
(`tools/cli_utf8.py:13`). It reconfigures both streams to UTF-8 with
`errors="backslashreplace"`; the optional `newline` argument is forwarded to stdout
only so capture-report keeps its LF output. The four tools call it before parsing
arguments or printing anything:

- `tools/pe_census.py:18`
- `tools/pe_exports.py:20`
- `tools/capture-report.py:234`
- `tools/wall-probe.py:231`

`tools/missing-cs.py` is untouched: it is held by the stacked #794 and is not present
on this branch.

## Before the fix: the failing test

`tools/cli_utf8.test.py` was written first. With the helper absent and the tools
unchanged, the CLI cases failed for the named reason, not a typo:

```powershell
python tools/cli_utf8.test.py -v
```

```text
FAIL: test_pe_census_reads_a_valid_pe_under_a_unicode_path
AssertionError: 1 != 0 : Traceback (most recent call last):
  File "...\tools\pe_census.py", line 46, in main
    print(f"file: {path}")
UnicodeEncodeError: 'charmap' codec can't encode character '\u03a9' in position 54: character maps to <undefined>

FAIL: test_pe_exports_reads_a_valid_pe_under_a_unicode_path
UnicodeEncodeError: 'charmap' codec can't encode character '\u03a9' in position 54: character maps to <undefined>

FAIL: test_wall_probe_reads_a_valid_pe_under_a_unicode_path
UnicodeEncodeError: 'charmap' codec can't encode character '\u03a9' in position 55: character maps to <undefined>

FAIL: test_capture_report_names_a_malformed_report_under_a_unicode_path
AssertionError: '...\Ω\a.compare.json: malformed JSON' not found in
'...\\u03a9\\a.compare.json: malformed JSON: Expecting property name enclosed in double quotes'

Ran 7 tests in 0.428s

FAILED (failures=4, errors=2)
```

The two errors were the helper import, because `tools/cli_utf8.py` did not exist yet.
capture-report did not traceback because stderr uses `backslashreplace` by default; it
escaped the directory to `\u03a9` instead of printing `Ω`.

## Acceptance 1: pe_census on a valid PE under a Unicode directory

The fixture is a synthetic PE built by `tools/pe_test_fixture.py` under
`target/cli-utf8-acceptance/Ω/`.

```powershell
$env:PYTHONIOENCODING = 'cp1252'
python tools/pe_census.py 'target\cli-utf8-acceptance\Ω\fixture.dll'
```

```text
file: C:\Users\Usuario\.local\share\opencode\worktree\e1240148c0a407295c60373ecfdd7f06b713d925\fix-853-cli-utf8\target\cli-utf8-acceptance\Ω\fixture.dll
machine: 0x8664
image_base: 0x180000000
entry_rva: 0x2000
sections: 3
imported_dlls: 1; delay_imported_dlls: 0
imported_symbols: 1

== memory-relevant imports ==

== xmem.dll imports ==

== d3d12 / xg / bvh imports ==

== exports ==
  FixtureAlpha rva=0x1104
  FixtureBeta rva=0x1100
pe_census exit=0
```

Exit 0, the path prints as `Ω`, and there is no `UnicodeEncodeError` or traceback.

## Acceptance 2: capture-report on a malformed report under a Unicode directory

`a.compare.json` contains `{` and the list names one valid regression id.

```powershell
$env:PYTHONIOENCODING = 'cp1252'
python tools/capture-report.py --dir 'target\cli-utf8-acceptance\Ω' --list 'target\cli-utf8-acceptance\Ω\list.toml'
```

```text
C:\Users\Usuario\.local\share\opencode\worktree\e1240148c0a407295c60373ecfdd7f06b713d925\fix-853-cli-utf8\target\cli-utf8-acceptance\Ω\a.compare.json: malformed JSON: Expecting property name enclosed in double quotes
compared: 0
exact: 0
within threshold: 0
over threshold: 0
missing: 1
capture-report exit=1
```

Exit 1, the error names the literal `Ω` path, and there is no traceback.

## The other two sampled tools

`pe_exports` and `wall-probe` ran under the same environment and directory.

```powershell
$env:PYTHONIOENCODING = 'cp1252'
python tools/pe_exports.py 'target\cli-utf8-acceptance\Ω\fixture.dll' 7
python tools/wall-probe.py --exe 'target\cli-utf8-acceptance\Ω\fixture.dll' --hle crates/riptide-loader/src/hle --top 5
```

```text
file: ...\target\cli-utf8-acceptance\Ω\fixture.dll
name: fixture.dll
ordinal_base: 7 functions: 2 names: 2
timestamp: 0x0
sha256: df80294cdf7e1a47ea7eae41549da6c68beb88b8b60e0bbc7b55fc96fd1dcd1c
  #7 -> FixtureBeta
exported: 2
pe_exports exit=0

image: ...\target\cli-utf8-acceptance\Ω\fixture.dll
imports: 1 symbols, 1 DLLs; console DLLs: 9
HLE: 11 module files, 60 exports; reference exports: 0
time to parse: 0.0s

== uncovered console imports: 0 ==

== console imports by static call sites (top 5) ==

total: 0.1s
wall-probe exit=0
```

## Acceptance 3: ASCII output is unchanged

A scratch comparator under `target/cli-utf8-acceptance/compare_ascii.py` extracted the
four tools from `git show upstream/master:tools/...` (base `08a7bf5`) and compared the
raw stdout, stderr and exit code of the old and new copies against one ASCII fixture.
wall-probe's two elapsed-time lines were normalized before the comparison.

```powershell
python target/cli-utf8-acceptance/compare_ascii.py
```

```text
pe_census.py [utf-8]: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True same=True
pe_exports.py [utf-8]: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True same=True
capture-report.py [utf-8]: old_exit=1 new_exit=1 stdout_identical=True stderr_identical=True same=True
wall-probe.py [utf-8]: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True same=True
pe_census.py [cp1252]: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True same=True
pe_exports.py [cp1252]: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True same=True
capture-report.py [cp1252]: old_exit=1 new_exit=1 stdout_identical=True stderr_identical=True same=True
ascii_fixture=C:\Users\Usuario\AppData\Local\Temp\cli-utf8-ascii-_4_n6emu\fixture.dll
malformed_report=C:\Users\Usuario\AppData\Local\Temp\cli-utf8-ascii-_4_n6emu\a.compare.json
all_identical=True
```

The only difference is the new test and helper; ASCII reports do not change.

## Acceptance 4: the new test is offline and code-page independent

`tools/cli_utf8.test.py:34-53` builds a fresh environment for every child:

- `PYTHONIOENCODING` is set explicitly, `PYTHONUTF8` is removed.
- the Unicode directory is created under `tempfile.TemporaryDirectory()`.
- the PE is the synthetic `tools/pe_test_fixture.py` image.
- no title, GPU, network or console code-page API is read.

`python tools/cli_utf8.test.py -v` after the fix:

```text
test_pe_census_ascii_report_does_not_depend_on_the_code_page ... ok
test_configures_both_streams_for_utf8_with_backslashreplace ... ok
test_forwards_the_stdout_newline_choice_and_leaves_stderr_alone ... ok
test_capture_report_names_a_malformed_report_under_a_unicode_path ... ok
test_pe_census_reads_a_valid_pe_under_a_unicode_path ... ok
test_pe_exports_reads_a_valid_pe_under_a_unicode_path ... ok
test_wall_probe_reads_a_valid_pe_under_a_unicode_path ... ok

Ran 7 tests in 0.448s

OK
```

## Acceptance 5: missing-cs.py is untouched, follow-up named

```powershell
git diff --name-only upstream/master -- tools/missing-cs.py
Test-Path tools/missing-cs.py
```

```text
(no output)
False
```

Follow-up: when the stacked #794 lands `tools/missing-cs.py`, add
`cli_utf8.configure_utf8_stdio()` at the start of its `main` and cover it with the same
`PYTHONIOENCODING=cp1252` plus `Ω` subprocess test. This slice does not edit that file.

## Acceptance 6: existing tests and the coverage gate

```powershell
python tools/pe_census.test.py
python tools/pe_exports.test.py
python tools/capture-report.test.py
python tools/wall-probe.test.py
```

```text
Ran 4 tests in 0.276s
OK
Ran 3 tests in 0.159s
OK
Ran 20 tests in 0.533s
OK
Ran 7 tests in 0.818s
OK
```

```powershell
python tools/tool-coverage.test.py
```

```text
COVERED  cli_utf8.py -> cli_utf8.test.py
COVERED  capture-report.py -> capture-report.test.py
COVERED  pe_census.py -> pe_census.test.py
COVERED  pe_exports.py -> pe_exports.test.py
COVERED  wall-probe.py -> wall-probe.test.py
PASS     capture-report.test.py: 20 test(s) in 0.62s
PASS     cli_utf8.test.py: 7 test(s) in 0.55s
PASS     pe_census.test.py: 4 test(s) in 0.34s
PASS     pe_exports.test.py: 3 test(s) in 0.25s
PASS     wall-probe.test.py: 7 test(s) in 0.90s
tool-coverage: 31 tool(s): 28 covered, 3 allowlisted; 23 Python test file(s) ran, 23 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
```

The three known Windows-only failures are the pre-existing entries in
`tools/tool-coverage.test.py` (`capture-reference.test.py`,
`tls-boundary-check.test.py`, `visual-regressions.test.py`). Exit 0.

## Acceptance 7: evidence gates

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both commands exit 0.
