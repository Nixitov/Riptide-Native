<#
.SYNOPSIS
Self-test for tools/evidence-check.ps1.

Creates temporary evidence trees, runs the checker in default and strict mode, and
asserts the exact missing item lines and exit codes. No network, no title, no game data.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.tests.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$checker = Join-Path $PSScriptRoot 'evidence-check.ps1'
if (-not (Test-Path -LiteralPath $checker -PathType Leaf)) {
    Write-Output ("FAIL: checker not found: {0}" -f $checker)
    exit 1
}

$hostExe = Join-Path $PSHOME 'powershell.exe'
if (-not (Test-Path -LiteralPath $hostExe -PathType Leaf)) {
    $hostExe = (Get-Process -Id $PID).Path
}

function Invoke-Checker {
    param(
        [string]$ScanPath,
        [switch]$Strict,
        [string]$Changed = ''
    )

    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $checker, '-Path', $ScanPath)
    if ($Strict) {
        $arguments += '-Strict'
    }
    if ($Changed) {
        $arguments += @('-Changed', $Changed)
    }
    $output = & $hostExe @arguments 2>&1 | Out-String
    [pscustomobject]@{
        Output = $output
        Code = $LASTEXITCODE
    }
}

function Assert-Code {
    param(
        $Result,
        [int]$Expected,
        [string]$Label
    )

    if ($Result.Code -ne $Expected) {
        throw ("{0}: exit {1}, expected {2}. Output:`n{3}" -f $Label, $Result.Code, $Expected, $Result.Output)
    }
}

function Assert-Contains {
    param(
        [string]$Text,
        [string]$Needle,
        [string]$Label
    )

    if (-not $Text.Contains($Needle)) {
        throw ("{0}: output does not contain '{1}'. Output:`n{2}" -f $Label, $Needle, $Text)
    }
}

$temp = Join-Path ([System.IO.Path]::GetTempPath()) ('evidence-check-selftest-' + [guid]::NewGuid().ToString('N'))
$good = Join-Path $temp 'good'
$bad = Join-Path $temp 'bad'
$compat = Join-Path $temp 'compat'
$hostCase = Join-Path $temp 'host'
$mismatchCase = Join-Path $temp 'mismatch'
$matchCase = Join-Path $temp 'match'
New-Item -ItemType Directory -Path $good, $bad, $compat, $hostCase, $mismatchCase, $matchCase -Force | Out-Null

$valid = @'
# Evidence 2026-12-02

command: powershell -NoProfile -File tools/evidence-check.ps1

date: 2026-12-02
host: self-test

result: pass

```text
checked 1 evidence file; 0 missing
```
'@

$missingCommand = @'
# Evidence 2026-12-02

date: 2026-12-02
result: pass
'@

$missingResult = @'
# Evidence 2026-12-02

command: powershell -File tools/evidence-check.ps1

```text
output with no verdict
```
'@

$missingDate = @'
# Evidence without a date

command: powershell -File tools/evidence-check.ps1

result: pass

```text
ok
```
'@

$missingHost = @'
# Evidence 2026-12-04

command: powershell -File tools/evidence-check.ps1
date: 2026-12-04

result: pass

```text
ok
```
'@

$dateMismatch = @'
# Foo 2026-12-03

command: powershell -File tools/evidence-check.ps1
date: 2026-12-04
host: self-test

result: pass

```text
ok
```
'@

$dateMatch = @'
# Foo 2026-12-04

command: powershell -File tools/evidence-check.ps1
date: 2026-12-04
host: self-test

result: pass

```text
ok
```
'@

$readme = @'
# Evidence directory

This is a directory contract, not an evidence entry.
'@

$inlineCompat = @'
# Evidence 2026-12-02

Run `cargo test -p riptide-mem`.

## Result

All tests passed.
'@

try {
    Set-Content -LiteralPath (Join-Path $good 'valid.md') -Value $valid -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $good 'README.md') -Value $readme -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $good 'INDEX.md') -Value '# Generated index, not an evidence entry' -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $bad 'missing-command.md') -Value $missingCommand -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $bad 'missing-result.md') -Value $missingResult -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $bad 'missing-date.md') -Value $missingDate -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $compat 'inline.md') -Value $inlineCompat -Encoding UTF8
    $hostDate = Join-Path $hostCase '2026-12-04'
    $mismatchDate = Join-Path $mismatchCase '2026-12-04'
    $matchDate = Join-Path $matchCase '2026-12-04'
    New-Item -ItemType Directory -Path $hostDate, $mismatchDate, $matchDate -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $hostDate 'no-host.md') -Value $missingHost -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $mismatchDate 'date-mismatch.md') -Value $dateMismatch -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $matchDate 'date-match.md') -Value $dateMatch -Encoding UTF8

    $defaultGood = Invoke-Checker -ScanPath $good
    Assert-Code -Result $defaultGood -Expected 0 -Label 'default/good'
    Assert-Contains -Text $defaultGood.Output -Needle '0 missing' -Label 'default/good'

    $strictGood = Invoke-Checker -ScanPath $good -Strict
    Assert-Code -Result $strictGood -Expected 0 -Label 'strict/good'
    Assert-Contains -Text $strictGood.Output -Needle '0 missing' -Label 'strict/good'

    $defaultBad = Invoke-Checker -ScanPath $bad
    Assert-Code -Result $defaultBad -Expected 1 -Label 'default/bad'
    Assert-Contains -Text $defaultBad.Output -Needle 'missing-command.md: missing command' -Label 'default/bad'
    Assert-Contains -Text $defaultBad.Output -Needle 'missing-result.md: missing result' -Label 'default/bad'
    Assert-Contains -Text $defaultBad.Output -Needle 'missing-date.md: missing date' -Label 'default/bad'

    $strictBad = Invoke-Checker -ScanPath $bad -Strict
    Assert-Code -Result $strictBad -Expected 1 -Label 'strict/bad'
    Assert-Contains -Text $strictBad.Output -Needle 'missing-command.md: missing command' -Label 'strict/bad'
    Assert-Contains -Text $strictBad.Output -Needle 'missing-result.md: missing result' -Label 'strict/bad'
    Assert-Contains -Text $strictBad.Output -Needle 'missing-date.md: missing date' -Label 'strict/bad'

    $strictMissingHost = Invoke-Checker -ScanPath $hostCase -Strict
    Assert-Code -Result $strictMissingHost -Expected 1 -Label 'strict/missing-host'
    Assert-Contains -Text $strictMissingHost.Output -Needle '2026-12-04/no-host.md: missing host' -Label 'strict/missing-host'

    $defaultMissingHost = Invoke-Checker -ScanPath $hostCase
    Assert-Code -Result $defaultMissingHost -Expected 0 -Label 'default/missing-host'
    Assert-Contains -Text $defaultMissingHost.Output -Needle '0 missing' -Label 'default/missing-host'

    $strictDateMismatch = Invoke-Checker -ScanPath $mismatchCase -Strict
    Assert-Code -Result $strictDateMismatch -Expected 1 -Label 'strict/date-mismatch'
    Assert-Contains -Text $strictDateMismatch.Output -Needle '2026-12-04/date-mismatch.md: date mismatch' -Label 'strict/date-mismatch'

    $defaultDateMismatch = Invoke-Checker -ScanPath $mismatchCase
    Assert-Code -Result $defaultDateMismatch -Expected 0 -Label 'default/date-mismatch'
    Assert-Contains -Text $defaultDateMismatch.Output -Needle '0 missing' -Label 'default/date-mismatch'

    $strictDateMatch = Invoke-Checker -ScanPath $matchCase -Strict
    Assert-Code -Result $strictDateMatch -Expected 0 -Label 'strict/date-match'
    Assert-Contains -Text $strictDateMatch.Output -Needle '0 missing' -Label 'strict/date-match'

    $compatDefault = Invoke-Checker -ScanPath $compat
    Assert-Code -Result $compatDefault -Expected 0 -Label 'default/compat-inline'
    Assert-Contains -Text $compatDefault.Output -Needle '0 missing' -Label 'default/compat-inline'

    $compatStrict = Invoke-Checker -ScanPath $compat -Strict
    Assert-Code -Result $compatStrict -Expected 1 -Label 'strict/compat-inline'
    Assert-Contains -Text $compatStrict.Output -Needle 'inline.md: missing command' -Label 'strict/compat-inline'

    $missingPath = Invoke-Checker -ScanPath (Join-Path $temp 'does-not-exist')
    Assert-Code -Result $missingPath -Expected 2 -Label 'missing path'

    # -Changed skips unchanged legacy notes and checks added or modified files.
    $changedRepo = Join-Path $temp 'changed'
    $changedEvidence = Join-Path $changedRepo 'docs/evidence'
    New-Item -ItemType Directory -Path $changedEvidence -Force | Out-Null
    & git -C $changedRepo init -q
    & git -C $changedRepo config user.email 'selftest@example.invalid'
    & git -C $changedRepo config user.name 'self-test'
    $legacyInvalid = @'
# Legacy evidence 2026-12-01

This note predates the metadata contract.
'@
    Set-Content -LiteralPath (Join-Path $changedEvidence 'legacy.md') -Value $legacyInvalid -Encoding UTF8
    & git -C $changedRepo add -A
    & git -C $changedRepo commit -q -m 'base'
    if ($LASTEXITCODE -ne 0) { throw 'changed/fixture: base commit failed' }
    $baseRevision = (& git -C $changedRepo rev-parse HEAD).Trim()

    $unchanged = Invoke-Checker -ScanPath $changedEvidence -Changed $baseRevision -Strict
    Assert-Code -Result $unchanged -Expected 0 -Label 'changed/unchanged'
    Assert-Contains -Text $unchanged.Output -Needle 'checked 0 evidence files' -Label 'changed/unchanged'

    $newBadDir = Join-Path $changedEvidence '2026-12-02'
    New-Item -ItemType Directory -Path $newBadDir -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $newBadDir 'new-bad.md') -Value $legacyInvalid -Encoding UTF8
    & git -C $changedRepo add -A
    & git -C $changedRepo commit -q -m 'add bad'
    $addedBad = Invoke-Checker -ScanPath $changedEvidence -Changed $baseRevision -Strict
    Assert-Code -Result $addedBad -Expected 1 -Label 'changed/added-bad'
    Assert-Contains -Text $addedBad.Output -Needle '2026-12-02/new-bad.md: missing command' -Label 'changed/added-bad'
    Assert-Contains -Text $addedBad.Output -Needle '2026-12-02/new-bad.md: missing result' -Label 'changed/added-bad'

    Set-Content -LiteralPath (Join-Path $newBadDir 'new-bad.md') -Value $valid -Encoding UTF8
    & git -C $changedRepo add -A
    & git -C $changedRepo commit -q -m 'fix bad'
    $addedGood = Invoke-Checker -ScanPath $changedEvidence -Changed $baseRevision -Strict
    Assert-Code -Result $addedGood -Expected 0 -Label 'changed/modified-good'
    Assert-Contains -Text $addedGood.Output -Needle 'checked 1 evidence files' -Label 'changed/modified-good'

    Add-Content -LiteralPath (Join-Path $changedEvidence 'legacy.md') -Value 'Edited 2026-12-03.' -Encoding UTF8
    & git -C $changedRepo add -A
    & git -C $changedRepo commit -q -m 'edit legacy'
    $modifiedLegacy = Invoke-Checker -ScanPath $changedEvidence -Changed $baseRevision -Strict
    Assert-Code -Result $modifiedLegacy -Expected 1 -Label 'changed/modified-legacy'
    Assert-Contains -Text $modifiedLegacy.Output -Needle 'legacy.md: missing command' -Label 'changed/modified-legacy'

    # Pure renames into a new date directory must be checked on the new path.
    Set-Content -LiteralPath (Join-Path $changedEvidence 'rename-bad-src.md') -Value $legacyInvalid -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $changedEvidence 'rename-valid-src.md') -Value $valid -Encoding UTF8
    & git -C $changedRepo add -A
    & git -C $changedRepo commit -q -m 'seed rename sources'
    $renameBase = (& git -C $changedRepo rev-parse HEAD).Trim()

    & git -C $changedRepo mv 'docs/evidence/rename-valid-src.md' 'docs/evidence/2026-12-02/renamed-valid.md'
    & git -C $changedRepo commit -q -m 'rename valid entry'
    $renamedValid = Invoke-Checker -ScanPath $changedEvidence -Changed $renameBase -Strict
    Assert-Code -Result $renamedValid -Expected 0 -Label 'changed/renamed-valid'
    Assert-Contains -Text $renamedValid.Output -Needle 'checked 1 evidence files' -Label 'changed/renamed-valid'

    $renameBadBase = (& git -C $changedRepo rev-parse HEAD).Trim()
    $renameDateDir = Join-Path $changedEvidence '2026-12-05'
    New-Item -ItemType Directory -Path $renameDateDir -Force | Out-Null
    & git -C $changedRepo mv 'docs/evidence/rename-bad-src.md' 'docs/evidence/2026-12-05/renamed-bad.md'
    & git -C $changedRepo commit -q -m 'rename invalid entry'
    $renamedBad = Invoke-Checker -ScanPath $changedEvidence -Changed $renameBadBase -Strict
    Assert-Code -Result $renamedBad -Expected 1 -Label 'changed/renamed-bad'
    Assert-Contains -Text $renamedBad.Output -Needle '2026-12-05/renamed-bad.md: missing command' -Label 'changed/renamed-bad'
    Assert-Contains -Text $renamedBad.Output -Needle '2026-12-05/renamed-bad.md: missing result' -Label 'changed/renamed-bad'

    $unknownBase = Invoke-Checker -ScanPath $changedEvidence -Changed 'does-not-exist' -Strict
    Assert-Code -Result $unknownBase -Expected 2 -Label 'changed/unknown-base'
    Assert-Contains -Text $unknownBase.Output -Needle 'error: git diff against does-not-exist failed' -Label 'changed/unknown-base'
    if ($unknownBase.Output -match 'NativeCommandError|CategoryInfo|FullyQualifiedErrorId') {
        throw ("changed/unknown-base: traceback in output. Output:`n{0}" -f $unknownBase.Output)
    }

    Write-Output 'PASS valid file in default and strict mode'
    Write-Output 'PASS inline command passes compatibility and fails strict'
    Write-Output 'PASS README.md and INDEX.md are skipped'
    Write-Output 'PASS missing command, result and date are named and exit 1'
    Write-Output 'PASS strict requires host and compatibility mode does not'
    Write-Output 'PASS strict rejects a path and heading date mismatch by name'
    Write-Output 'PASS strict accepts matching path and heading dates'
    Write-Output 'PASS missing directory exits 2'
    Write-Output 'PASS -Changed skips unchanged legacy notes'
    Write-Output 'PASS -Changed fails added and modified invalid entries'
    Write-Output 'PASS -Changed accepts an added or modified valid entry'
    Write-Output 'PASS -Changed checks renamed entries on their new path'
    Write-Output 'PASS -Changed with an unknown base names the error and exits 2'
    Write-Output 'PASS evidence-check self-test'
    exit 0
}
catch {
    Write-Output ("FAIL: {0}" -f $_.Exception.Message)
    exit 1
}
finally {
    if (Test-Path -LiteralPath $temp) {
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}
