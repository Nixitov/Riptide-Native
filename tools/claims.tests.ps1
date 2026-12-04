<#
.SYNOPSIS
  Offline self-test for tools/claims.ps1 with a temporary fake gh on PATH.

.DESCRIPTION
  The fake gh serves a 31-issue fixture and mirrors gh's 30-issue default when
  --limit is absent, so the test fails on the pre-#817 truncation instead of
  only checking the command line. It also records every invocation: the table
  and -Json runs must both ask for --limit 200, and the single title-only claim
  must produce exactly one `gh issue edit --add-label claim`. No network and no
  real gh binary are used.

.EXAMPLE
  pwsh -NoProfile -File tools/claims.tests.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'claims.ps1'
$hostExe = (Get-Process -Id $PID).Path
$root = Join-Path ([System.IO.Path]::GetTempPath()) ('claims-selftest-' + [guid]::NewGuid().ToString('N'))
$shimDir = Join-Path $root 'bin'
$log = Join-Path $root 'gh.log'
$edits = Join-Path $root 'gh-edits.log'
$marker = Join-Path $root 'label-added'
$unlabeledFixture = Join-Path $root 'issues-unlabeled.json'
$labeledFixture = Join-Path $root 'issues-labeled.json'

$previousPath = $env:PATH
$previousEnv = @{}
foreach ($name in 'GH_FAKE_LOG', 'GH_FAKE_EDITS', 'GH_FAKE_MARKER', 'GH_FAKE_UNLABELED', 'GH_FAKE_LABELED') {
    $previousEnv[$name] = [Environment]::GetEnvironmentVariable($name)
}

function Invoke-Claims {
    param([string[]]$Arguments = @())

    $output = & $hostExe -NoProfile -ExecutionPolicy Bypass -File $script @Arguments 2>&1 | Out-String
    [pscustomobject]@{
        ExitCode = $LASTEXITCODE
        Output = $output
    }
}

try {
    New-Item -ItemType Directory -Path $shimDir -Force | Out-Null

    $issues = @(
        foreach ($number in 101..130) {
            [pscustomobject]@{
                number = $number
                title = "labeled claim $number"
                labels = @([pscustomobject]@{ name = 'claim' })
                body = "Owner: @tester`nStatus: active`n"
            }
        }
        [pscustomobject]@{
            number = 131
            title = '[claim] title-only claim 131'
            labels = @()
            body = "Owner: @tester`nStatus: active`n"
        }
    )
    $labeled = @(
        foreach ($issue in $issues) {
            [pscustomobject]@{
                number = $issue.number
                title = $issue.title
                labels = @([pscustomobject]@{ name = 'claim' })
                body = $issue.body
            }
        }
    )
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($unlabeledFixture, (ConvertTo-Json -InputObject $issues -Depth 5), $utf8)
    [IO.File]::WriteAllText($labeledFixture, (ConvertTo-Json -InputObject $labeled -Depth 5), $utf8)

    # gh serves 30 rows unless --limit asks for at least the fixture size, like
    # the real 30-issue default. An edit records the new label for later lists.
    $shim = @'
# The real gh is a native binary, so PowerShell joins the comma-separated
# --json list into one argv entry. Normalize the script shim the same way.
$arguments = @(
    foreach ($argument in $args) {
        if ($argument -is [array]) { $argument -join ',' } else { [string]$argument }
    }
)
[IO.File]::AppendAllText($env:GH_FAKE_LOG, (($arguments -join ' ') + "`n"))
if ($arguments.Count -lt 2 -or $arguments[0] -ne 'issue') { exit 1 }
if ($arguments[1] -eq 'edit') {
    [IO.File]::AppendAllText($env:GH_FAKE_EDITS, (($arguments -join ' ') + "`n"))
    [IO.File]::WriteAllText($env:GH_FAKE_MARKER, 'labeled')
    exit 0
}
if ($arguments[1] -ne 'list') { exit 1 }
$limit = 0
for ($i = 2; $i -lt $arguments.Count - 1; $i++) {
    if ($arguments[$i] -eq '--limit') { $limit = [int]$arguments[$i + 1] }
}
$fixture = if (Test-Path -LiteralPath $env:GH_FAKE_MARKER) { $env:GH_FAKE_LABELED } else { $env:GH_FAKE_UNLABELED }
$all = @(Get-Content -LiteralPath $fixture -Raw | ConvertFrom-Json)
# Windows PowerShell 5.1 returns a JSON array as one nested array object.
if ($all.Count -eq 1 -and $all[0] -is [array]) { $all = @($all[0]) }
$take = if ($limit -ge $all.Count) { $all.Count } else { [Math]::Min(30, $all.Count) }
$selected = @($all[0..($take - 1)])
ConvertTo-Json -InputObject $selected -Depth 5
exit 0
'@
    [IO.File]::WriteAllText((Join-Path $shimDir 'gh.ps1'), $shim, $utf8)

    $env:PATH = "$shimDir$([IO.Path]::PathSeparator)$previousPath"
    $env:GH_FAKE_LOG = $log
    $env:GH_FAKE_EDITS = $edits
    $env:GH_FAKE_MARKER = $marker
    $env:GH_FAKE_UNLABELED = $unlabeledFixture
    $env:GH_FAKE_LABELED = $labeledFixture

    # 1. The table lists every claim, including the 31st title-only one.
    $table = Invoke-Claims
    if ($table.ExitCode -ne 0) {
        throw "claims.ps1 exited $($table.ExitCode): $($table.Output)"
    }
    $rows = [regex]::Matches($table.Output, '(?m)^#\d+\s')
    if ($rows.Count -ne 31) {
        throw "Expected 31 claim rows, got $($rows.Count): $($table.Output)"
    }
    foreach ($number in 101..131) {
        if ($table.Output -notmatch ("(?m)^#" + $number + "\s")) {
            throw "Claim #$number is missing from the table: $($table.Output)"
        }
    }

    # 2. -Json returns all 31 issues, not the 30-row default.
    $json = Invoke-Claims @('-Json')
    if ($json.ExitCode -ne 0) {
        throw "claims.ps1 -Json exited $($json.ExitCode): $($json.Output)"
    }
    $parsed = @($json.Output | ConvertFrom-Json)
    # Windows PowerShell 5.1 returns a JSON array as one nested array object.
    if ($parsed.Count -eq 1 -and $parsed[0] -is [array]) { $parsed = @($parsed[0]) }
    if ($parsed.Count -ne 31) {
        throw "Expected 31 JSON issues, got $($parsed.Count): $($json.Output)"
    }

    # 3. Every list call carries the limit; the title-only claim was edited
    #    once. The table run lists once; the -Json run lists once for the
    #    claim pass and once for the raw output, so the two code paths appear
    #    as three invocations in one table-plus-Json run.
    $listLines = @(Get-Content -LiteralPath $log | Where-Object { $_ -match '^issue list ' })
    if ($listLines.Count -ne 3) {
        throw "Expected three gh issue list invocations, got $($listLines.Count): $($listLines -join '; ')"
    }
    foreach ($line in $listLines) {
        if ($line -notmatch '--limit 200') {
            throw "gh issue list did not carry --limit 200: $line"
        }
        if ($line -notmatch '--json number,title,labels,body') {
            throw "gh issue list lost the JSON field list: $line"
        }
    }
    $editLines = @(Get-Content -LiteralPath $edits -ErrorAction SilentlyContinue | Where-Object { $_ })
    if ($editLines.Count -ne 1) {
        throw "Expected exactly one gh issue edit, got $($editLines.Count): $($editLines -join '; ')"
    }
    if ($editLines[0] -ne 'issue edit 131 --add-label claim') {
        throw "Unexpected label edit: $($editLines[0])"
    }

    Write-Output 'PASS: claims.ps1 lists all 31 claims, both gh issue list calls carry --limit 200, -Json returns 31 issues, and the title-only claim is edited once.'
} finally {
    $env:PATH = $previousPath
    foreach ($name in $previousEnv.Keys) {
        if ($null -eq $previousEnv[$name]) {
            Remove-Item -LiteralPath ('Env:' + $name) -ErrorAction SilentlyContinue
        } else {
            Set-Item -LiteralPath ('Env:' + $name) -Value $previousEnv[$name]
        }
    }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
