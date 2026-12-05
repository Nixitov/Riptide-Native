command: python tools/tool-coverage.test.py
date: 2026-12-05
host: Windows 11 Pro; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: The windows job installs tools/requirements-ci.txt and runs the tool-coverage gate; the gate exits 0 with the known Windows-only failures reported (2 on this host, 3 on windows-latest), and exits 1 when a known entry is removed in a scratch worktree. The linux job and all Rust steps are unchanged.
title: Run the Python tool gate on the Windows runner (#869, claim #873)

# Run the Python tool gate on the Windows runner (#869, claim #873)

The `windows` job in `.github/workflows/ci.yml` now installs
`tools/requirements-ci.txt` and runs `python tools/tool-coverage.test.py`
between the changed-evidence check and the Rust toolchain install. The gate
reports `KNOWN_WINDOWS_FAILURES` without failing on Windows and fails on any
other nonzero test. Neither the gate's allowlist semantics nor the `linux` job
and Rust steps changed.

## Workflow step

```yaml
      # The offline Python tools run on Windows too. The gate reports the known
      # Windows-only failures without failing; any unlisted failure fails the
      # job (#869).
      - name: Install the Python test dependencies
        run: python -m pip install -r tools/requirements-ci.txt

      - name: Self-test the offline tools
        run: python tools/tool-coverage.test.py
```

The step names mirror the `linux` job's Python steps; Windows uses the
preinstalled `python` and no venv, as the runner provides one.

## Scope check

```powershell
git diff upstream/master -- .github/workflows/ci.yml
```

```diff
@@ -50,6 +50,15 @@ jobs:
         shell: pwsh
         run: ./tools/evidence-check.ps1 -Changed origin/master -Strict

+      # The offline Python tools run on Windows too. The gate reports the known
+      # Windows-only failures without failing; any unlisted failure fails the
+      # job (#869).
+      - name: Install the Python test dependencies
+        run: python -m pip install -r tools/requirements-ci.txt
+
+      - name: Self-test the offline tools
+        run: python tools/tool-coverage.test.py
+
       - name: Install the pinned Rust toolchain
         run: rustup toolchain install
```

This is the only hunk in the file. The `linux` job, its existing Python loop,
and every Rust step are untouched.

## Green run on this Windows host

```powershell
python tools/tool-coverage.test.py
```

```text
tool-coverage: checking 31 tool script(s) in tools/
COVERED  analyze_xmem_trace.py -> analyze_xmem_trace.test.py
COVERED  capture-reference.py -> capture-reference.test.py
COVERED  capture-report.py -> capture-report.test.py
COVERED  claims.ps1 -> claims.tests.ps1
COVERED  cli_utf8.py -> cli_utf8.test.py
COVERED  dashboard-commit.sh -> dashboard-commit.tests.sh
COVERED  dashboard.py -> dashboard.test.py
COVERED  dxil-validate.ps1 -> dxil-validate.tests.ps1
COVERED  dxil-validate.sh -> dxil-validate.tests.sh
COVERED  evidence-check.ps1 -> evidence-check.tests.ps1
COVERED  evidence-index.ps1 -> evidence-index.tests.ps1
COVERED  hle-module-diff.py -> hle-module-diff.test.py
COVERED  measurement-log.py -> measurement-log.test.py
COVERED  memory-report.py -> memory-report.test.py
COVERED  pe_census.py -> pe_census.test.py
COVERED  pe_exports.py -> pe_exports.test.py
ALLOWED  pe_test_fixture.py: Shared synthetic-PE builder imported by the PE tool tests; it has no CLI and is not a tool itself.
COVERED  progress.py -> progress.test.py
ALLOWED  run-bounded-proton.sh: Needs Proton, Wine, a live title image and a GPU; the offline CI runner cannot exercise it.
COVERED  run-bounded.ps1 -> run-bounded.tests.ps1
COVERED  run-wall.py -> run-wall.test.py
COVERED  slot-scan.py -> slot-scan.test.py
COVERED  status-check.py -> status-check.test.py
COVERED  status-refresh.py -> status-refresh.test.py
COVERED  tls-boundary-check.py -> tls-boundary-check.test.py
COVERED  triage.py -> triage.test.py
COVERED  visual-regressions.py -> visual-regressions.test.py
ALLOWED  wall-lookup.py: Ships its own --self-test mode, which the wall-lookup CI step runs; a separate .test.py would duplicate that self-test.
COVERED  wall-probe.py -> wall-probe.test.py
COVERED  xmem-replay-parity.py -> xmem-replay-parity.test.py
COVERED  xmem_trace_to_events.py -> xmem_trace_to_events.test.py
tool-coverage: running 24 Python test file(s)
PASS     analyze_xmem_trace.test.py: 7 test(s) in 0.39s
PASS     capture-e2e.test.py: 4 test(s) in 0.46s
WINDOWS  capture-reference.test.py: 21 test(s), exit 1; known Windows-only failure (Asserts POSIX '/' paths in diagnostic messages; Windows renders '\'.)
PASS     capture-report.test.py: 20 test(s) in 0.62s
PASS     cli_utf8.test.py: 7 test(s) in 0.56s
PASS     dashboard.test.py: 4 test(s) in 0.17s
PASS     hle-module-diff.test.py: 6 test(s) in 0.59s
PASS     measurement-log.test.py: 20 test(s) in 4.08s
PASS     memory-report.test.py: 14 test(s) in 2.75s
PASS     pe_census.test.py: 4 test(s) in 0.35s
PASS     pe_exports.test.py: 3 test(s) in 0.25s
PASS     progress.test.py: 22 test(s) in 0.09s
PASS     run-wall.test.py: 20 test(s) in 8.86s
PASS     schema-drift.test.py: 3 test(s) in 0.06s
PASS     slot-scan.test.py: 9 test(s) in 1.13s
PASS     status-check.test.py: 7 test(s) in 0.65s
PASS     status-refresh.test.py: 5 test(s) in 0.12s
WINDOWS  tls-boundary-check.test.py: 4 test(s), exit 1; known Windows-only failure (Its fixtures call objdump, which is not on this Windows host; Linux CI installs it.)
SELF     tool-coverage.test.py: skipped; this gate runs the remaining loop
PASS     triage.test.py: 24 test(s) in 1.22s
PASS     visual-regressions.test.py: 50 test(s) in 0.10s
PASS     wall-probe.test.py: 7 test(s) in 0.91s
PASS     xmem-replay-parity.test.py: 15 test(s) in 1.18s
PASS     xmem_trace_to_events.test.py: 2 test(s) in 0.16s
tool-coverage: 31 tool(s): 28 covered, 3 allowlisted; 23 Python test file(s) ran, 23 reported at least one test, 2 known Windows-only failure(s), 0 failure(s)
```

Exit 0.

## Runner failure and the known entry

The first `windows-latest` run of this change (run 47451977990) failed in the
new step exactly as designed: the gate found an unlisted Windows failure. The
job annotation named it:

```text
FAIL     run-wall.test.py: 20 test(s), exit 1; FAIL: test_repeat_reports_settings_label_and_presents_distribution (__main__.RunWallTest.test_repeat_reports_settings_label_and_presents_distribution)
```

`run-wall.test.py:335` compares the child process's `Path.cwd()` with
`cwd.resolve()`:

```python
self.assertEqual(Path(stdout.rstrip("\n")), cwd.resolve())
```

On the runner the temporary root is an 8.3 short path
(`C:\Users\RUNNER~1\AppData\Local\Temp\...`). The child keeps the short alias
while `cwd.resolve()` returns the long path, so the two differ even though they
name the same directory. The same assertion fails on this host when the temp
root is reached through an alias; a `subst X:` drive reproduced it:

```text
AssertionError: WindowsPath('X:/tmp0ac30mke/work') != WindowsPath('C:/Users/Usuario/AppData/Local/Temp/openc[30 chars]ork')
```

The test needs to resolve the child path too, or compare with
`os.path.samefile`. The test file is outside this slice's file scope, so it is
named in `KNOWN_WINDOWS_FAILURES` instead, with the reason. The gate's list
semantics are unchanged: the entry is only non-fatal on Windows, Linux still
fails on a real regression, and the gate still fails on every unlisted
failure. The comment now reads "These three".

## Unlisted failure fails the gate

A scratch worktree held the gate file from this change with the
`capture-reference.test.py` entry removed from `KNOWN_WINDOWS_FAILURES`:

```diff
 KNOWN_WINDOWS_FAILURES = {
-    "capture-reference.test.py": (
-        "Asserts POSIX '/' paths in diagnostic messages; Windows renders '\\'."
-    ),
     "run-wall.test.py": (
```

```powershell
python tools/tool-coverage.test.py
```

```text
tool-coverage: checking 31 tool script(s) in tools/
COVERED  analyze_xmem_trace.py -> analyze_xmem_trace.test.py
COVERED  capture-reference.py -> capture-reference.test.py
COVERED  capture-report.py -> capture-report.test.py
COVERED  claims.ps1 -> claims.tests.ps1
COVERED  cli_utf8.py -> cli_utf8.test.py
COVERED  dashboard-commit.sh -> dashboard-commit.tests.sh
COVERED  dashboard.py -> dashboard.test.py
COVERED  dxil-validate.ps1 -> dxil-validate.tests.ps1
COVERED  dxil-validate.sh -> dxil-validate.tests.sh
COVERED  evidence-check.ps1 -> evidence-check.tests.ps1
COVERED  evidence-index.ps1 -> evidence-index.tests.ps1
COVERED  hle-module-diff.py -> hle-module-diff.test.py
COVERED  measurement-log.py -> measurement-log.test.py
COVERED  memory-report.py -> memory-report.test.py
COVERED  pe_census.py -> pe_census.test.py
COVERED  pe_exports.py -> pe_exports.test.py
ALLOWED  pe_test_fixture.py: Shared synthetic-PE builder imported by the PE tool tests; it has no CLI and is not a tool itself.
COVERED  progress.py -> progress.test.py
ALLOWED  run-bounded-proton.sh: Needs Proton, Wine, a live title image and a GPU; the offline CI runner cannot exercise it.
COVERED  run-bounded.ps1 -> run-bounded.tests.ps1
COVERED  run-wall.py -> run-wall.test.py
COVERED  slot-scan.py -> slot-scan.test.py
COVERED  status-check.py -> status-check.test.py
COVERED  status-refresh.py -> status-refresh.test.py
COVERED  tls-boundary-check.py -> tls-boundary-check.test.py
COVERED  triage.py -> triage.test.py
COVERED  visual-regressions.py -> visual-regressions.test.py
ALLOWED  wall-lookup.py: Ships its own --self-test mode, which the wall-lookup CI step runs; a separate .test.py would duplicate that self-test.
COVERED  wall-probe.py -> wall-probe.test.py
COVERED  xmem-replay-parity.py -> xmem-replay-parity.test.py
COVERED  xmem_trace_to_events.py -> xmem_trace_to_events.test.py
tool-coverage: running 24 Python test file(s)
PASS     analyze_xmem_trace.test.py: 7 test(s) in 0.39s
PASS     capture-e2e.test.py: 4 test(s) in 0.49s
FAIL     capture-reference.test.py: 21 test(s), exit 1; FAIL: test_differing_pixels_respect_image_area (__main__.ManifestTest.test_differing_pixels_respect_image_area) (count=7)
PASS     capture-report.test.py: 20 test(s) in 0.63s
PASS     cli_utf8.test.py: 7 test(s) in 0.57s
PASS     dashboard.test.py: 4 test(s) in 0.18s
PASS     hle-module-diff.test.py: 6 test(s) in 0.59s
PASS     measurement-log.test.py: 20 test(s) in 4.09s
PASS     memory-report.test.py: 14 test(s) in 2.74s
PASS     pe_census.test.py: 4 test(s) in 0.34s
PASS     pe_exports.test.py: 3 test(s) in 0.25s
PASS     progress.test.py: 22 test(s) in 0.10s
PASS     run-wall.test.py: 20 test(s) in 8.84s
PASS     schema-drift.test.py: 3 test(s) in 0.08s
PASS     slot-scan.test.py: 9 test(s) in 1.15s
PASS     status-check.test.py: 7 test(s) in 0.65s
PASS     status-refresh.test.py: 5 test(s) in 0.11s
WINDOWS  tls-boundary-check.test.py: 4 test(s), exit 1; known Windows-only failure (Its fixtures call objdump, which is not on this Windows host; Linux CI installs it.)
SELF     tool-coverage.test.py: skipped; this gate runs the remaining loop
PASS     triage.test.py: 24 test(s) in 1.24s
PASS     visual-regressions.test.py: 50 test(s) in 0.11s
PASS     wall-probe.test.py: 7 test(s) in 0.89s
PASS     xmem-replay-parity.test.py: 15 test(s) in 1.20s
PASS     xmem_trace_to_events.test.py: 2 test(s) in 0.17s
tool-coverage: 31 tool(s): 28 covered, 3 allowlisted; 23 Python test file(s) ran, 23 reported at least one test, 1 known Windows-only failure(s), 1 failure(s)
```

Exit 1. The scratch edit was never committed. Restoring and checking the
scratch worktree printed no status lines:

```powershell
git -C C:\Users\Usuario\AppData\Local\Temp\opencode\rt-869-negative-final checkout -- tools/tool-coverage.test.py
git -C C:\Users\Usuario\AppData\Local\Temp\opencode\rt-869-negative-final status --porcelain
```

```text
(no output)
```

The worktree was then removed with `git worktree remove --force`.

## Evidence gates

```powershell
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.ps1 -Check -Strict
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
git diff --check
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both evidence commands exit 0, and `git diff --check` reports no whitespace
errors.
