<#
.SYNOPSIS
Checks docs/evidence markdown files for a date, command evidence and a result/pass line.

.DESCRIPTION
Default (compatibility) mode accepts the forms this repository already uses:

  date    : YYYY-MM-DD in the path, the first heading, or a Date: line;
  command : a Command: line, a non-empty fenced block, or inline code with a command;
  result  : a Result: line, a Result heading, or an explicit success token.

-Strict enforces the contract in docs/evidence/README.md instead:

  date    : YYYY-MM-DD in the path or the first heading;
  command : a Command: line and a non-empty fenced block;
  result  : a Result: line or a Result heading.

README.md and the generated root INDEX.md are skipped: they are not evidence entries.

.PARAMETER Path
Directory to scan. Defaults to ../docs/evidence relative to this script.

.PARAMETER Strict
Use the strict README contract instead of the compatibility checks.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Strict
#>
[CmdletBinding()]
param(
    [string]$Path = '',
    [switch]$Strict
)

$ErrorActionPreference = 'Stop'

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

$datePattern = '\d{4}-\d{2}-\d{2}'
$dateHeaderPattern = '(?im)^\s*(?:[-*]\s*)?date\s*:'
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

    $hasDate = $relative -match $datePattern
    if (-not $hasDate -and $heading -and ($heading -match $datePattern)) {
        $hasDate = $true
    }
    if (-not $Strict -and -not $hasDate) {
        foreach ($line in $lines) {
            if ($line -match $dateHeaderPattern -and $line -match $datePattern) {
                $hasDate = $true
                break
            }
        }
    }

    $hasCommandHeader = $text -match $commandHeaderPattern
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

    $missing = New-Object System.Collections.Generic.List[string]
    if (-not $hasDate) { $missing.Add('date') }
    if (-not $hasCommand) { $missing.Add('command') }
    if (-not $hasResult) { $missing.Add('result') }

    if ($missing.Count -gt 0) {
        $missingFiles++
        foreach ($item in $missing) {
            Write-Output ("{0}: missing {1}" -f $relative, $item)
        }
    }
}

$mode = if ($Strict) { 'strict' } else { 'compatibility' }
Write-Output ("checked {0} evidence files in {1} mode; {2} missing" -f $files.Count, $mode, $missingFiles)

if ($missingFiles -gt 0) {
    exit 1
}
exit 0
