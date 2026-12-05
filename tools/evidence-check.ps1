<#
.SYNOPSIS
Checks docs/evidence markdown files for the required evidence fields.

.DESCRIPTION
Default (compatibility) mode accepts the forms this repository already uses:

  date    : YYYY-MM-DD in the path, the first heading, or a Date: line;
  command : a Command: line, a non-empty fenced block, or inline code with a command;
  result  : a Result: line, a Result heading, or an explicit success token.

-Strict enforces the contract in docs/evidence/README.md instead:

  date    : YYYY-MM-DD in the path or the first heading; when both carry a
            date they must agree;
  host    : a Host: line;
  command : a Command: line and a non-empty fenced block;
  result  : a Result: line or a Result heading.

README.md and the generated root INDEX.md are skipped: they are not evidence entries.

.PARAMETER Path
Directory to scan. Defaults to ../docs/evidence relative to this script.

.PARAMETER Strict
Use the strict README contract instead of the compatibility checks.

.PARAMETER Changed
Only check evidence files added or modified since this git revision. The evidence
path must be inside a git repository; unchanged legacy notes are left alone.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Strict

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed origin/master -Strict
#>
[CmdletBinding()]
param(
    [string]$Path = '',
    [switch]$Strict,
    [string]$Changed = ''
)

$ErrorActionPreference = 'Stop'

# Windows PowerShell 5.1 raises a terminating NativeCommandError when native stderr is
# redirected while the preference is Stop. Capture it to a temp file under a local
# Continue preference so the caller can still read $LASTEXITCODE and name the failure.
function Invoke-GitCapture {
    param(
        [string]$Repository,
        [string[]]$Arguments
    )

    $stderrPath = [System.IO.Path]::GetTempFileName()
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $stdout = @(& git -C $Repository @Arguments 2> $stderrPath)
        $exitCode = $LASTEXITCODE
        [pscustomobject]@{
            Output = $stdout
            Error = [System.IO.File]::ReadAllText($stderrPath)
            ExitCode = $exitCode
        }
    } finally {
        $ErrorActionPreference = $previousPreference
        Remove-Item -LiteralPath $stderrPath -Force -ErrorAction SilentlyContinue
    }
}

if ([string]::IsNullOrWhiteSpace($Path)) {
    $Path = Join-Path (Split-Path -Parent $PSScriptRoot) 'docs/evidence'
}

if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
    Write-Output ("error: not a directory: {0}" -f $Path)
    exit 2
}

$root = (Resolve-Path -LiteralPath $Path).ProviderPath
$index = Join-Path $root 'INDEX.md'
$files = @(
    Get-ChildItem -LiteralPath $root -Recurse -Filter '*.md' -File -ErrorAction Stop |
        Where-Object { $_.Name -ine 'README.md' -and $_.FullName -ine $index } |
        Sort-Object FullName
)

if ($Changed) {
    $repoRoot = $null
    $resolved = Invoke-GitCapture -Repository $root -Arguments @('rev-parse', '--show-toplevel')
    if ($resolved.ExitCode -eq 0 -and $resolved.Output) {
        $repoRoot = ($resolved.Output | Select-Object -First 1).Trim()
    }
    if (-not $repoRoot) {
        Write-Output ("error: -Changed needs {0} inside a git repository" -f $root)
        exit 2
    }
    $diff = Invoke-GitCapture -Repository $repoRoot -Arguments @('diff', '--name-only', '--diff-filter=AMR', ("{0}...HEAD" -f $Changed))
    $changedPaths = @($diff.Output)
    if ($diff.ExitCode -ne 0) {
        Write-Output ("error: git diff against {0} failed" -f $Changed)
        exit 2
    }
    $changedFiles = @{}
    foreach ($relativePath in $changedPaths) {
        if ([string]::IsNullOrWhiteSpace($relativePath)) { continue }
        $full = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $relativePath))
        $changedFiles[$full] = $true
    }
    $files = @($files | Where-Object { $changedFiles.ContainsKey($_.FullName) })
}

$datePattern = '\d{4}-\d{2}-\d{2}'
$dateHeaderPattern = '(?im)^\s*(?:[-*]\s*)?date\s*:'
$hostHeaderPattern = '(?im)^\s*(?:[-*]\s*)?host\s*:'
$commandHeaderPattern = '(?im)^\s*(?:[-*]\s*)?command\s*:'
$resultHeaderPattern = '(?im)^\s*(?:[-*]\s*)?result\s*:'
$resultHeadingPattern = '(?im)^\s*#{1,6}\s*(?:result|first failure|conclusion)\b'
$resultValuePattern = '(?im)^\s*(?:[-*]\s*)?result\s*(?::|->|=)'
$fencePattern = '(?ms)^```[^\r\n]*\r?\n(?<body>.*?)^```'
$inlineCommandPattern = '(?i)`[^`\r\n]*(?:cargo|python3?|pwsh|powershell|bash|gh\s|git\s|objdump|rabin2|dumpbin|nix\s)[^`\r\n]*`'
$successPattern = '(?i)\b(?:pass(?:ed|es)?|success(?:ful(?:ly)?)?|succeeded|ok|S_OK|exit\s*0|0\s+failed|accepted|works|conclusion|verified|confirmed|clean)\b'

function Get-RelativePath {
    param(
        [string]$Root,
        [string]$Full
    )

    $separator = [System.IO.Path]::DirectorySeparatorChar
    $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd($separator, [System.IO.Path]::AltDirectorySeparatorChar)
    $fileFull = [System.IO.Path]::GetFullPath($Full)
    if ($fileFull.StartsWith($rootFull + $separator, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $fileFull.Substring($rootFull.Length + 1).Replace('\', '/')
    }
    return $fileFull.Replace('\', '/')
}

$missingFiles = 0
foreach ($file in $files) {
    $text = [System.IO.File]::ReadAllText($file.FullName)
    if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
        $text = $text.Substring(1)
    }

    $relative = Get-RelativePath -Root $root -Full $file.FullName
    $lines = $text -split "\r?\n"
    $heading = $lines | Where-Object { $_ -match '^\s*#' } | Select-Object -First 1

    $pathDate = [regex]::Match($relative, $datePattern).Value
    $headingDate = ''
    if ($heading) {
        $headingDate = [regex]::Match($heading, $datePattern).Value
    }
    $hasDate = [bool]($pathDate -or $headingDate)
    if (-not $Strict -and -not $hasDate) {
        foreach ($line in $lines) {
            if ($line -match $dateHeaderPattern -and $line -match $datePattern) {
                $hasDate = $true
                break
            }
        }
    }

    $dateMismatch = ''
    if ($Strict -and $pathDate -and $headingDate -and $pathDate -ne $headingDate) {
        $dateMismatch = "path $pathDate, heading $headingDate"
    }

    $hasCommandHeader = $text -match $commandHeaderPattern
    $hasHost = $text -match $hostHeaderPattern
    $hasFence = $false
    foreach ($match in [regex]::Matches($text, $fencePattern)) {
        if ($match.Groups['body'].Value.Trim().Length -gt 0) {
            $hasFence = $true
            break
        }
    }
    $hasInlineCommand = $text -match $inlineCommandPattern

    if ($Strict) {
        $hasCommand = $hasCommandHeader -and $hasFence
        $hasResult = ($text -match $resultHeaderPattern) -or ($text -match $resultHeadingPattern)
    } else {
        $hasCommand = $hasCommandHeader -or $hasFence -or $hasInlineCommand
        $hasResult = ($text -match $resultHeaderPattern) -or
            ($text -match $resultHeadingPattern) -or
            ($text -match $resultValuePattern) -or
            ($text -match $successPattern)
    }

    $problems = New-Object System.Collections.Generic.List[string]
    if (-not $hasDate) { $problems.Add('missing date') }
    if ($Strict -and -not $hasHost) { $problems.Add('missing host') }
    if (-not $hasCommand) { $problems.Add('missing command') }
    if (-not $hasResult) { $problems.Add('missing result') }
    if ($dateMismatch) { $problems.Add(("date mismatch: {0}" -f $dateMismatch)) }

    if ($problems.Count -gt 0) {
        $missingFiles++
        foreach ($problem in $problems) {
            Write-Output ("{0}: {1}" -f $relative, $problem)
        }
    }
}

$mode = if ($Strict) { 'strict' } else { 'compatibility' }
$scope = if ($Changed) { " (changed since $Changed)" } else { '' }
Write-Output ("checked {0} evidence files in {1} mode{2}; {3} missing" -f $files.Count, $mode, $scope, $missingFiles)

if ($missingFiles -gt 0) {
    exit 1
}
exit 0
