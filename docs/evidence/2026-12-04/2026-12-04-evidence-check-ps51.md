command: powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.tests.ps1; C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.tests.ps1
date: 2026-12-04
host: Windows 11 Pro x64 (10.0.26200); Windows PowerShell 5.1.26100.8115; PowerShell 7.6.2; git 2.54.0; no GPU; no title
result: An unknown -Changed base prints error: git diff against does-not-exist failed and exits 2 under Windows PowerShell 5.1 and pwsh 7, with no NativeCommandError; the self-test passes on both hosts, and the AM diff filter and changed gate are unchanged.
title: Unknown -Changed base named under Windows PowerShell 5.1 (#857, claim #864)

# Unknown -Changed base named under Windows PowerShell 5.1 (#857, claim #864)

`tools/evidence-check.ps1` captured both git calls with `2>$null` while
`$ErrorActionPreference` was `Stop`. Windows PowerShell 5.1 turns that redirection into a
terminating `NativeCommandError`, so the checker exited 1 with a traceback before the
named failure path. `Invoke-GitCapture` now sets a local `Continue` preference, redirects
stderr to a temp file, captures `$LASTEXITCODE`, and restores the preference. The
`--diff-filter=AM` filter, the `...HEAD` base semantics, and the evidence contract are
unchanged.

## Red

Windows PowerShell 5.1, before the change:

```text
$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed does-not-exist -Strict
git.exe : fatal: ambiguous argument 'does-not-exist...HEAD': unknown revision or path not in the working tree.
    + CategoryInfo          : NotSpecified: (git.exe : fatal...e working tree.:String) [], RemoteException
    + FullyQualifiedErrorId : NativeCommandError

exit=1
```

The self-test failed at `changed/unknown-base` with the same `NativeCommandError`.

## Green: unknown base

Windows PowerShell 5.1:

```text
$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed does-not-exist -Strict
error: git diff against does-not-exist failed
exit=2
```

pwsh 7:

```text
$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed does-not-exist -Strict
error: git diff against does-not-exist failed
exit=2
```

## Green: self-test

Windows PowerShell 5.1:

```text
$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.tests.ps1
PASS valid file in default and strict mode
PASS inline command passes compatibility and fails strict
PASS README.md and INDEX.md are skipped
PASS missing command, result and date are named and exit 1
PASS strict requires host and compatibility mode does not
PASS strict rejects a path and heading date mismatch by name
PASS strict accepts matching path and heading dates
PASS missing directory exits 2
PASS -Changed skips unchanged legacy notes
PASS -Changed fails added and modified invalid entries
PASS -Changed accepts an added or modified valid entry
PASS -Changed with an unknown base names the error and exits 2
PASS evidence-check self-test
exit=0
```

pwsh 7:

```text
$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.tests.ps1
PASS valid file in default and strict mode
PASS inline command passes compatibility and fails strict
PASS README.md and INDEX.md are skipped
PASS missing command, result and date are named and exit 1
PASS strict requires host and compatibility mode does not
PASS strict rejects a path and heading date mismatch by name
PASS strict accepts matching path and heading dates
PASS missing directory exits 2
PASS -Changed skips unchanged legacy notes
PASS -Changed fails added and modified invalid entries
PASS -Changed accepts an added or modified valid entry
PASS -Changed with an unknown base names the error and exits 2
PASS evidence-check self-test
exit=0
```

## Changed gate and index

After the commit on this branch:

```text
$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
exit=0

$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
exit=0

$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
exit=0
```

## Unchanged filter

`git diff upstream/master -- tools/evidence-check.ps1` keeps the filter and base
semantics:

```text
-    $changedPaths = @(& git -C $repoRoot diff --name-only --diff-filter=AM ("{0}...HEAD" -f $Changed) 2>$null)
+    $diff = Invoke-GitCapture -Repository $repoRoot -Arguments @('diff', '--name-only', '--diff-filter=AM', ("{0}...HEAD" -f $Changed))
```
