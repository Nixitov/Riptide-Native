<#
.SYNOPSIS
Generates docs/evidence/INDEX.md, or checks whether it is current.

.DESCRIPTION
The first YYYY-MM-DD in the relative path takes precedence over a date in the
first ATX heading outside code fences. If there is no heading, use the file name.
Within a date, entries are sorted by relative path (ordinal, case-sensitive).

A `title:` field in the leading metadata block (key: value lines before the
first ATX heading and outside any fence) is preferred over the first ATX heading,
which is preferred over the file name.

A `command:` line outside a code fence, with an optional bullet prefix, always
wins. Otherwise, when the first fence in the file is text or markdown, a
`command:` line in it is used as metadata. Otherwise use the first physical line
of the first shell fence (sh, bash, pwsh, powershell, console, or unlabeled),
with whitespace trimmed. A text fence without `command:` is not a command. A
value whose opening backtick is closed on a later line joins its continuation
lines with spaces. One pair of surrounding backticks is stripped from the value.
A blank or absent command is shown as "no command" and is not an error.
An undated file goes in the Missing dates summary and causes exit 1 in either
mode. Only the generated index is written, as UTF-8 without BOM with LF endings.

With `-Strict`, a relative link inside an evidence entry must also resolve.
Fenced code and inline code spans are skipped so a code sample cannot look like
a link. The strict mode is intended for a CI `-Check` gate.

.PARAMETER Path
Evidence directory. Defaults to ../docs/evidence relative to this script.

.PARAMETER Check
Compare the index bytes without writing. Exit 1 if missing or stale.

.PARAMETER Strict
Also validate the relative links inside every evidence entry. Use with -Check.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.ps1

.EXAMPLE
pwsh -NoProfile -File tools/evidence-index.ps1 -Check
#>
[CmdletBinding()]
param(
    [string]$Path = '',
    [switch]$Check,
    [switch]$Strict
)

$ErrorActionPreference = 'Stop'
if ([string]::IsNullOrWhiteSpace($Path)) {
    $Path = Join-Path (Split-Path -Parent $PSScriptRoot) 'docs/evidence'
}
if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
    Write-Output "error: not a directory: $Path"
    exit 2
}

$root = (Resolve-Path -LiteralPath $Path).ProviderPath
$separator = [System.IO.Path]::DirectorySeparatorChar
$prefix = $root.TrimEnd($separator, [System.IO.Path]::AltDirectorySeparatorChar) + $separator
$index = Join-Path $root 'INDEX.md'
$paths = [System.Collections.Generic.List[string]]::new()
foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File) {
    if ($file.Extension -ieq '.md' -and $file.Name -ine 'README.md') {
        $relative = $file.FullName.Substring($prefix.Length).Replace($separator, [char]'/')
        if ($relative -ine 'INDEX.md') { $paths.Add($relative) }
    }
}
$paths.Sort([StringComparer]::Ordinal)

# Keep reference names out of display text. Do not alter evidence paths or files.
$referenceNames = [regex]::new('v[i]ctory|fo[x]hound', 'IgnoreCase, CultureInvariant')
$byDate = @{}
$undated = [System.Collections.Generic.List[string]]::new()
$linkErrors = [System.Collections.Generic.List[string]]::new()
$datePattern = '(?<![0-9])[0-9]{4}-[0-9]{2}-[0-9]{2}(?![0-9])'

foreach ($relative in $paths) {
    $file = Join-Path $root $relative
    $metaTitle = ''
    $heading = ''
    $command = $null
    $commandHeader = ''
    $metadataCommand = ''
    $pendingCommand = ''
    $pendingCommandKind = ''
    $closingFence = ''
    $fenceOrdinal = 0
    $metadataFence = $false
    $takeCommand = $false
    $seenHeading = $false
    foreach ($line in [System.IO.File]::ReadLines($file)) {
        if ($pendingCommand) {
            if ($line -cmatch '^ {0,3}(`{3,}|~{3,})') {
                # Leave an unterminated wrapper raw; do not swallow the fence.
                $pendingCommand = ''
                $pendingCommandKind = ''
            } else {
                $continuation = $line.Trim()
                if ($continuation) { $pendingCommand = "$pendingCommand $continuation" }
                if ($continuation.EndsWith('`')) {
                    if ($pendingCommandKind -eq 'metadata') {
                        $metadataCommand = $pendingCommand
                    } else {
                        $commandHeader = $pendingCommand
                    }
                    $pendingCommand = ''
                    $pendingCommandKind = ''
                }
                continue
            }
        }
        if ($closingFence) {
            if ($line -cmatch $closingFence) {
                $closingFence = ''
                $metadataFence = $false
                if ($takeCommand) { $command = '' }
            } else {
                if ($takeCommand) {
                    $command = $line.Trim()
                    $takeCommand = $false
                }
                if ($metadataFence -and -not $metadataCommand -and
                    $line -imatch '^[ \t]*(?:[-*][ \t]+)?command[ \t]*:[ \t]*(.+)$') {
                    $metadataCommand = $Matches[1].Trim()
                    if ($metadataCommand.StartsWith('`') -and -not $metadataCommand.EndsWith('`')) {
                        $pendingCommand = $metadataCommand
                        $pendingCommandKind = 'metadata'
                    }
                }
            }
        } elseif ($line -cmatch '^ {0,3}(`{3,}|~{3,})(.*)$') {
            $fence = $Matches[1]
            $label = $Matches[2].Trim()
            # A backtick fence cannot have backticks in its info string.
            if ($fence[0] -eq [char]0x60 -and $label.Contains('`')) { continue }
            $closingFence = '^ {0,3}' + $fence[0] + '{' + $fence.Length + ',}[ \t]*$'
            $fenceOrdinal++
            # Only the first fence can carry metadata, and only when it is text
            # or markdown. A text fence without command: remains prose.
            $metadataFence = ($fenceOrdinal -eq 1 -and $label -in @('text', 'markdown'))
            $takeCommand = ($null -eq $command -and
                $fence[0] -eq [char]0x60 -and
                $label -in @('', 'sh', 'bash', 'pwsh', 'powershell', 'console'))
        } elseif ($line -imatch '^[ \t]*(?:[-*][ \t]+)?command[ \t]*:[ \t]*(.+)$') {
            if (-not $commandHeader) {
                $commandHeader = $Matches[1].Trim()
                if ($commandHeader.StartsWith('`') -and -not $commandHeader.EndsWith('`')) {
                    $pendingCommand = $commandHeader
                    $pendingCommandKind = 'explicit'
                }
            }
        } elseif (-not $seenHeading -and $line -cmatch '^title:[ \t]+(.+)$') {
            if (-not $metaTitle) { $metaTitle = $Matches[1].Trim() }
        } elseif (-not $heading -and $line -cmatch '^ {0,3}#{1,6}[ \t]+(.+)$') {
            $heading = ($Matches[1] -replace '[ \t]+#+[ \t]*$', '').Trim()
            $seenHeading = $true
        }
    }
    if ($commandHeader) {
        $command = $commandHeader
    } elseif ($metadataCommand) {
        $command = $metadataCommand
    }
    if ($command -and $command.Length -ge 2 -and
        $command[0] -eq [char]0x60 -and $command[$command.Length - 1] -eq [char]0x60) {
        $command = $command.Substring(1, $command.Length - 2).Trim()
    }

    $date = [regex]::Match($relative, $datePattern).Value
    if (-not $date) { $date = [regex]::Match($heading, $datePattern).Value }
    $displayTitle = if ($metaTitle) { $metaTitle } elseif ($heading) { $heading } else { [System.IO.Path]::GetFileName($file) }
    $displayTitle = $referenceNames.Replace($displayTitle, '<reference-translator>') -replace '([\\`*_\[\]<>~&])', '\$1'
    $link = ($relative.Split('/') | ForEach-Object { [Uri]::EscapeDataString($_) }) -join '/'
    # Verify the link target exists under the evidence root and does not escape it.
    $decoded = [Uri]::UnescapeDataString($link)
    $linkSegments = $decoded.Split('/')
    $escapes = $linkSegments | Where-Object { $_ -eq '..' -or [System.IO.Path]::IsPathRooted($_) }
    if ($escapes) {
        $linkErrors.Add("entry $relative -> $link escapes docs/evidence/")
    } else {
        $resolved = Join-Path $root $decoded
        $resolvedFull = [System.IO.Path]::GetFullPath($resolved)
        if (-not $resolvedFull.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            $linkErrors.Add("entry $relative -> $link escapes docs/evidence/")
        } elseif (-not [System.IO.File]::Exists($resolved)) {
            $linkErrors.Add("entry $relative -> $link not found")
        }
    }
    if ($Strict) {
        # Validate relative links inside the entry. Skip fenced code and inline
        # code spans so a code sample cannot be mistaken for a markdown link.
        $inFence = $false
        $fenceChar = ''
        $fenceLength = 0
        foreach ($line in [System.IO.File]::ReadLines($file)) {
            if ($inFence) {
                if ($line -cmatch ('^ {0,3}' + [regex]::Escape($fenceChar) + '{' + $fenceLength + ',}[ \t]*$')) {
                    $inFence = $false
                }
                continue
            }
            if ($line -cmatch '^ {0,3}(`{3,}|~{3,})') {
                $fenceChar = [string]$Matches[1][0]
                $fenceLength = $Matches[1].Length
                $inFence = $true
                continue
            }
            $prose = [regex]::Replace($line, '(`+)([^`]*?)\1', '')
            foreach ($match in [regex]::Matches($prose, '\]\(\s*(<[^>]*>|[^)\s]+)')) {
                $target = $match.Groups[1].Value.Trim()
                if ($target.StartsWith('<') -and $target.EndsWith('>')) {
                    $target = $target.Substring(1, $target.Length - 2)
                }
                if ($target -match '^(?:https?://|mailto:|#)' -or $target.StartsWith('//')) { continue }
                $target = ($target -replace '#.*$', '') -replace '\?.*$', ''
                if (-not $target) { continue }
                $target = [Uri]::UnescapeDataString($target)
                try {
                    $targetPath = Join-Path (Split-Path -Parent $file) $target
                    $targetFull = [System.IO.Path]::GetFullPath($targetPath)
                } catch {
                    $linkErrors.Add("entry ${relative}: broken link $target (invalid path)")
                    continue
                }
                if (-not [System.IO.File]::Exists($targetFull) -and
                    -not [System.IO.Directory]::Exists($targetFull)) {
                    $linkErrors.Add("entry ${relative}: broken link $target not found")
                }
            }
        }
    }
    $summary = 'no command'
    if ($command) {
        $command = $referenceNames.Replace($command, '<reference-translator>')
        # Make the code span delimiter longer than any backtick run in the line.
        $width = 1
        foreach ($run in [regex]::Matches($command, '`+')) {
            $width = [Math]::Max($width, $run.Length + 1)
        }
        $delimiter = '`' * $width
        $summary = if ($width -eq 1) { "$delimiter$command$delimiter" } else { "$delimiter $command $delimiter" }
    }
    $entry = '- [{0}]({1}): {2}' -f $displayTitle, $link, $summary
    if ($date) {
        if (-not $byDate.ContainsKey($date)) { $byDate[$date] = [System.Collections.Generic.List[string]]::new() }
        $byDate[$date].Add($entry)
    } else {
        $undated.Add("$entry; missing date")
        Write-Output "${relative}: missing date"
    }
}

foreach ($err in $linkErrors) { Write-Output $err }
$lines = [System.Collections.Generic.List[string]]::new()
$lines.Add('# Evidence index')
$lines.Add('')
$lines.Add('Generated by `tools/evidence-index.ps1`. Do not edit this file directly.')
[string[]]$dates = @($byDate.Keys)
[Array]::Sort($dates, [StringComparer]::Ordinal)
[Array]::Reverse($dates)
foreach ($date in $dates) {
    $lines.Add('')
    $lines.Add("## $date")
    $lines.Add('')
    $lines.AddRange($byDate[$date])
}
if ($undated.Count) {
    $lines.Add('')
    $lines.Add('## Missing dates')
    $lines.Add('')
    $lines.AddRange($undated)
}
$encoding = [System.Text.UTF8Encoding]::new($false)
$bytes = $encoding.GetBytes(($lines -join "`n") + "`n")
if ($Check) {
    if (-not [System.IO.File]::Exists($index)) {
        Write-Output 'docs/evidence/INDEX.md is missing; run tools/evidence-index.ps1'
        exit 1
    }
    # Scan the committed index for link targets that do not exist or escape the root.
    $committedLinkPattern = [regex]::new('\]\(([^)]+)\)')
    $committedErrors = [System.Collections.Generic.List[string]]::new()
    foreach ($indexLine in [System.IO.File]::ReadLines($index)) {
        foreach ($m in $committedLinkPattern.Matches($indexLine)) {
            $rawLink = $m.Groups[1].Value
            # Skip external URLs.
            if ($rawLink -match '^https?://') { continue }
            $decodedLink = [Uri]::UnescapeDataString($rawLink)
            $segs = $decodedLink.Split('/')
            $esc = $segs | Where-Object { $_ -eq '..' -or [System.IO.Path]::IsPathRooted($_) }
            if ($esc) {
                $committedErrors.Add("entry INDEX.md -> $rawLink escapes docs/evidence/")
            } else {
                $resolvedLink = Join-Path $root $decodedLink
                $resolvedLinkFull = [System.IO.Path]::GetFullPath($resolvedLink)
                if (-not $resolvedLinkFull.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                    $committedErrors.Add("entry INDEX.md -> $rawLink escapes docs/evidence/")
                } elseif (-not [System.IO.File]::Exists($resolvedLink)) {
                    $committedErrors.Add("entry INDEX.md -> $rawLink not found")
                }
            }
        }
    }
    foreach ($err in $committedErrors) { Write-Output $err }
    $actual = [System.IO.File]::ReadAllBytes($index)
    if ([Convert]::ToBase64String($actual) -cne [Convert]::ToBase64String($bytes)) {
        Write-Output 'docs/evidence/INDEX.md is stale; run tools/evidence-index.ps1'
        exit 1
    }
    if (-not $undated.Count -and -not $linkErrors.Count -and -not $committedErrors.Count) { Write-Output 'docs/evidence/INDEX.md is up to date' }
    if ($committedErrors.Count) { exit 1 }
} else {
    [System.IO.File]::WriteAllBytes($index, $bytes)
    Write-Output ("wrote docs/evidence/INDEX.md ({0} entries; {1} missing dates)" -f $paths.Count, $undated.Count)
}
if ($undated.Count -or $linkErrors.Count) { exit 1 }
exit 0
