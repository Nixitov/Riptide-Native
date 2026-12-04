command: pwsh -NoProfile -ExecutionPolicy Bypass -File tools/claims.tests.ps1
date: 2026-12-04
host: DESKTOP-6E325B7, Windows 11 Pro x64, PowerShell 7.6.2, Windows PowerShell 5.1.26100.8115, Python 3.14.5; no network, no real gh, no title
result: PASS: a fake gh serving 31 issues (30 without --limit) is fully listed, both list code paths carry --limit 200, -Json returns 31 issues, and the title-only claim gets exactly one label edit.
title: Page the claim listing past gh's 30-issue default (#817, claim #830)

# Page the claim listing past gh's 30-issue default (#817, claim #830)

`tools/claims.ps1` asked `gh issue list` for open issues twice without `--limit`.
gh defaults to 30 issues, so the table, the label repair, and `-Json` silently
lost every claim after the first 30. Both code paths now share `Get-OpenIssues`,
which asks for `--limit 200`.

`tools/claims.tests.ps1` puts a temporary `gh.ps1` shim first on `PATH`. The shim
serves a 31-issue fixture; when `--limit` is absent it serves the first 30, so the
test fails with the pre-fix truncation rather than only matching a command line.
It logs every call and records the label edits. No network and no real gh binary
are used.

## Before the fix

Removing `--limit 200` from a temporary copy of `claims.ps1` and running the
self-test against that copy fails:

```powershell
$tmp = Join-Path $env:TEMP ('claims-red-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
Copy-Item tools\claims.ps1,tools\claims.tests.ps1 -Destination $tmp
$text = [IO.File]::ReadAllText((Join-Path $tmp 'claims.ps1'))
[IO.File]::WriteAllText((Join-Path $tmp 'claims.ps1'), $text.Replace(' --limit 200',''))
pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $tmp 'claims.tests.ps1')
Remove-Item -LiteralPath $tmp -Recurse -Force
```

Result: exit 1, `Expected 31 claim rows, got 30`. The 31st fixture issue is the
title-only claim, so the pre-fix table and label repair never saw it.

## Acceptance 1-5: self-test

Command:

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/claims.tests.ps1
```

Result: exit 0.

```text
PASS: claims.ps1 lists all 31 claims, both gh issue list calls carry --limit 200, -Json returns 31 issues, and the title-only claim is edited once.
```

The same test under Windows PowerShell 5.1:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\claims.tests.ps1
```

Result: exit 0.

```text
PASS: claims.ps1 lists all 31 claims, both gh issue list calls carry --limit 200, -Json returns 31 issues, and the title-only claim is edited once.
```

What the test asserts:

- 31 rows, `#101` through `#131`, including the title-only `#131`.
- `claims.ps1 -Json` parses to 31 issues.
- Three `gh issue list` invocations (the table once; `-Json` once for the
  claim pass and once for the raw output), each carrying
  `--state open --limit 200 --json number,title,labels,body`.
- Exactly one `issue edit 131 --add-label claim`.
- The temporary shim is the only gh on `PATH`; no network and no real gh binary.

## Coverage gate

Adding the test makes the `claims.ps1` entry in the
`tools/tool-coverage.test.py` allowlist stale; that gate requires the entry to
be removed once the matching test exists.

Command:

```powershell
python tools/tool-coverage.test.py --timeout 60
```

Result: exit 0.

```text
COVERED  claims.ps1 -> claims.tests.ps1
tool-coverage: 30 tool(s): 27 covered, 3 allowlisted; 22 Python test file(s) ran, 22 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
```

## Evidence contract

Commands:

```powershell
pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
pwsh -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

Result: both exit 0 on the committed tree.

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```
