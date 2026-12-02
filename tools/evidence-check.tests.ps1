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
        [switch]$Strict
    )

    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $checker, '-Path', $ScanPath)
    if ($Strict) {
        $arguments += '-Strict'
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
New-Item -ItemType Directory -Path $good, $bad, $compat -Force | Out-Null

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

    $compatDefault = Invoke-Checker -ScanPath $compat
    Assert-Code -Result $compatDefault -Expected 0 -Label 'default/compat-inline'
    Assert-Contains -Text $compatDefault.Output -Needle '0 missing' -Label 'default/compat-inline'

    $compatStrict = Invoke-Checker -ScanPath $compat -Strict
    Assert-Code -Result $compatStrict -Expected 1 -Label 'strict/compat-inline'
    Assert-Contains -Text $compatStrict.Output -Needle 'inline.md: missing command' -Label 'strict/compat-inline'

    $missingPath = Invoke-Checker -ScanPath (Join-Path $temp 'does-not-exist')
    Assert-Code -Result $missingPath -Expected 2 -Label 'missing path'

    Write-Output 'PASS valid file in default and strict mode'
    Write-Output 'PASS inline command passes compatibility and fails strict'
    Write-Output 'PASS README.md and INDEX.md are skipped'
    Write-Output 'PASS missing command, result and date are named and exit 1'
    Write-Output 'PASS missing directory exits 2'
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
