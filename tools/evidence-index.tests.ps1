<#
.SYNOPSIS
Self-test for tools/evidence-index.ps1 with a temporary evidence tree. No Pester.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.tests.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$generator = Join-Path $PSScriptRoot 'evidence-index.ps1'
$hostExe = (Get-Process -Id $PID).Path
$root = Join-Path ([System.IO.Path]::GetTempPath()) ('evidence-index-selftest-' + [guid]::NewGuid().ToString('N'))
$index = Join-Path $root 'INDEX.md'

function Assert-Run {
    param([int]$Code, [string]$Message, [switch]$Check, [switch]$Strict)

    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $generator, '-Path', $root)
    if ($Check) { $arguments += '-Check' }
    if ($Strict) { $arguments += '-Strict' }
    $output = & $hostExe @arguments | Out-String
    if ($LASTEXITCODE -ne $Code -or -not $output.Contains($Message)) {
        throw "Expected exit $Code and '$Message'; got exit ${LASTEXITCODE}: $output"
    }
}

try {
    $day = Join-Path $root '2026-12-02'
    $nested = Join-Path $day 'a'
    New-Item -ItemType Directory -Path $nested -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $day 'a #.md'), @'
~~~text
# This is output, not the title
~~~
# Path date [2026-12-01] #
```json
skip this block
```
```PoWeRsHeLl
echo `hi` | Write-Output
skip this line
```
'@)
    [System.IO.File]::WriteAllText((Join-Path $day 'z.md'), @'
# Empty first fence
```sh

echo not the first line
```
```
echo not the first fence
```
'@)
    [System.IO.File]::WriteAllText((Join-Path $nested 'INDEX.md'), @'
```
echo bare fence
```
'@)
    [System.IO.File]::WriteAllText((Join-Path $day 'README.md'), '# Ignore this readme')
    $headingFixture = Join-Path $root 'heading.md'
    $headingText = @'
## Heading date 2026-12-03 ({0})
```text
echo {1}
```
'@ -f ('Vi' + 'cTory'), ('FOX' + 'hound')
    [System.IO.File]::WriteAllText($headingFixture, $headingText)

    # title: present — preferred over the heading; heading carries the date
    $titlePresentFixture = Join-Path $root 'title-present.md'
    $titlePresentText = @'
title: Explicit title
command: some-tool
## Heading ignored when title present 2026-12-04
```sh
run-tool --flag
```
'@
    [System.IO.File]::WriteAllText($titlePresentFixture, $titlePresentText)

    # heading only — no title: field
    $headingOnlyFixture = Join-Path $root 'heading-only.md'
    $headingOnlyText = @'
## Heading only 2026-12-04
```sh
run-heading-only
```
'@
    [System.IO.File]::WriteAllText($headingOnlyFixture, $headingOnlyText)

    # neither title: nor heading — file name contains the date
    $neitherFixture = Join-Path $root 'neither-2026-12-04.md'
    $neitherText = @'
```sh
run-neither
```
'@
    [System.IO.File]::WriteAllText($neitherFixture, $neitherText)

    # title: containing a reference name in mixed case — redacted; heading carries date
    $titleRedactFixture = Join-Path $root 'title-redact.md'
    $titleRedactText = ('title: Probe of {0} and {1}' -f ('Vi' + 'cTory'), ('FoX' + 'houND')) + @'

## Heading with reference name 2026-12-04
```sh
run-redact
```
'@
    [System.IO.File]::WriteAllText($titleRedactFixture, $titleRedactText)

    # A leading text metadata block contributes its command: optional bullet,
    # surrounding backticks, and a leading H1 before the block.
    $textMetadataFixture = Join-Path $root 'text-metadata-2026-12-04.md'
    $textMetadataText = @'
# Text metadata 2026-12-04

```text
- command: `cargo test -p riptide-index`
date: 2026-12-04
host: synthetic
result: pass
```

```sh
echo shell-fallback
```
'@
    [System.IO.File]::WriteAllText($textMetadataFixture, $textMetadataText)

    # The bullet prefix is optional in a text metadata block.
    $textMetadataBareFixture = Join-Path $root 'text-metadata-bare-2026-12-04.md'
    $textMetadataBareText = @'
# Text metadata bare 2026-12-04

```text
command: cargo test -p riptide-bare
date: 2026-12-04
host: synthetic
result: pass
```
'@
    [System.IO.File]::WriteAllText($textMetadataBareFixture, $textMetadataBareText)

    # Explicit command metadata wins over a leading text metadata block.
    $explicitOverTextFixture = Join-Path $root 'explicit-over-text-2026-12-04.md'
    $explicitOverText = @'
command: cargo test -p riptide-explicit

# Explicit over text 2026-12-04

```text
command: cargo test -p riptide-shadowed
```
'@
    [System.IO.File]::WriteAllText($explicitOverTextFixture, $explicitOverText)

    # A bulleted command outside a fence accepts the optional prefix, and its
    # surrounding backticks are stripped.
    $bulletCommandFixture = Join-Path $root 'bullet-command-2026-12-04.md'
    $bulletCommandText = @'
# Bullet command 2026-12-04

- Command: `cargo test -p riptide-bullet`
'@
    [System.IO.File]::WriteAllText($bulletCommandFixture, $bulletCommandText)

    # A wrapped command continues onto an indented line; the bullet can be '*'
    # and the closing backtick is on the continuation line.
    $wrappedCommandFixture = Join-Path $root 'wrapped-command-2026-12-04.md'
    $wrappedCommandText = @'
# Wrapped command 2026-12-04

* Command: `cargo test -p riptide-wrapped
  --all-targets`
'@
    [System.IO.File]::WriteAllText($wrappedCommandFixture, $wrappedCommandText)

    Assert-Run 1 'docs/evidence/INDEX.md is missing' -Check
    Assert-Run 0 'INDEX.md'
    $firstBytes = [System.IO.File]::ReadAllBytes($index)
    $first = [System.Text.Encoding]::UTF8.GetString($firstBytes)
    $expected = @'
## 2026-12-03

- [Heading date 2026-12-03 (\<reference-translator\>)](heading.md): no command

## 2026-12-02

- [Path date \[2026-12-01\]](2026-12-02/a%20%23.md): `` echo `hi` | Write-Output ``
- [INDEX.md](2026-12-02/a/INDEX.md): `echo bare fence`
- [Empty first fence](2026-12-02/z.md): no command
'@ -replace "`r`n", "`n"
    if (-not $first.Contains($expected) -or $first -match 'README\.md|missing date|(?i:v[i]ctory|fo[x]hound)') {
        throw "Index does not match the fixture: $first"
    }
    if ([System.IO.File]::ReadAllText($headingFixture) -cne $headingText) {
        throw 'Input evidence changed.'
    }
    if ($first.Contains("`r") -or $first[0] -eq [char]0xFEFF -or -not $first.EndsWith("`n")) {
        throw 'Expected UTF-8 without BOM and LF line endings.'
    }

    # title: present — entry uses explicit title, not heading
    if (-not $first.Contains('[Explicit title](title-present.md)')) {
        throw "title-present fixture: expected explicit title in index. Index: $first"
    }
    if ($first -match '\[Heading ignored when title present') {
        throw "title-present fixture: heading must not appear when title: is set. Index: $first"
    }

    # heading only — entry uses heading
    if (-not $first.Contains('[Heading only 2026-12-04](heading-only.md)')) {
        throw "heading-only fixture: expected heading as title in index. Index: $first"
    }

    # neither — entry uses file name
    if (-not $first.Contains('[neither-2026-12-04.md](neither-2026-12-04.md)')) {
        throw "neither fixture: expected file name as title in index. Index: $first"
    }

    # title: with reference name — redacted in index, evidence file unchanged
    $redactedTitle = 'Probe of \<reference-translator\> and \<reference-translator\>'
    if (-not $first.Contains("[$redactedTitle](title-redact.md)")) {
        throw "title-redact fixture: expected redacted title in index. Index: $first"
    }
    if ([System.IO.File]::ReadAllText($titleRedactFixture) -cne $titleRedactText) {
        throw 'title-redact evidence file changed.'
    }

    # Explicit command wins over a leading text tree and a later shell fence.
    $commandTreeFixture = Join-Path $root 'command-tree-2026-12-04.md'
    $commandTreeText = @'
command: cargo test -p riptide-pack

# Command tree 2026-12-04

~~~text
/reference-root/tree-only/
~~~

```sh
echo fallback
```
'@
    [System.IO.File]::WriteAllText($commandTreeFixture, $commandTreeText)

    # A text-only file has no command.
    $textOnlyFixture = Join-Path $root 'text-only-2026-12-04.md'
    $textOnlyText = @'
# Text only 2026-12-04

~~~text
/reference-root/tree-only/
~~~
'@
    [System.IO.File]::WriteAllText($textOnlyFixture, $textOnlyText)

    Assert-Run 0 'INDEX.md'
    $first = [System.Text.Encoding]::UTF8.GetString([System.IO.File]::ReadAllBytes($index))
    if (-not $first.Contains('[Command tree 2026-12-04](command-tree-2026-12-04.md): `cargo test -p riptide-pack`')) {
        throw "command-tree fixture: explicit command must win. Index: $first"
    }
    if (-not $first.Contains('[Text only 2026-12-04](text-only-2026-12-04.md): no command')) {
        throw "text-only fixture: text must not become a command. Index: $first"
    }
    if (-not $first.Contains('[Explicit title](title-present.md): `some-tool`')) {
        throw "title-present fixture: explicit command must win. Index: $first"
    }
    if (-not $first.Contains('[Text metadata 2026-12-04](text-metadata-2026-12-04.md): `cargo test -p riptide-index`')) {
        throw "text-metadata fixture: leading text command with a bullet and backticks must be indexed. Index: $first"
    }
    if (-not $first.Contains('[Text metadata bare 2026-12-04](text-metadata-bare-2026-12-04.md): `cargo test -p riptide-bare`')) {
        throw "text-metadata-bare fixture: the bullet prefix must be optional. Index: $first"
    }
    if (-not $first.Contains('[Explicit over text 2026-12-04](explicit-over-text-2026-12-04.md): `cargo test -p riptide-explicit`')) {
        throw "explicit-over-text fixture: explicit command must win. Index: $first"
    }
    if ($first.Contains('riptide-shadowed')) {
        throw "explicit-over-text fixture: the text command must not override an explicit command. Index: $first"
    }
    if (-not $first.Contains('[Bullet command 2026-12-04](bullet-command-2026-12-04.md): `cargo test -p riptide-bullet`')) {
        throw "bullet-command fixture: an optional bullet prefix and surrounding backticks must be accepted. Index: $first"
    }
    if (-not $first.Contains('[Wrapped command 2026-12-04](wrapped-command-2026-12-04.md): `cargo test -p riptide-wrapped --all-targets`')) {
        throw "wrapped-command fixture: a wrapped command must join its continuation line and strip the backtick pair. Index: $first"
    }
    if (-not $first.Contains('[Heading only 2026-12-04](heading-only.md): `run-heading-only`')) {
        throw "heading-only fixture: the shell-only fallback must still work. Index: $first"
    }
    $firstBytes = [System.IO.File]::ReadAllBytes($index)

    Assert-Run 0 'INDEX.md'
    if ([Convert]::ToBase64String($firstBytes) -cne [Convert]::ToBase64String([System.IO.File]::ReadAllBytes($index))) {
        throw 'Second run changed the index bytes.'
    }
    Assert-Run 0 'docs/evidence/INDEX.md is up to date' -Check

    [System.IO.File]::WriteAllText($index, ($first -replace "`n", "`r`n"))
    Assert-Run 1 'docs/evidence/INDEX.md is stale' -Check
    if (-not [System.IO.File]::ReadAllText($index).Contains("`r`n")) {
        throw '-Check rewrote the stale index.'
    }

    [System.IO.File]::WriteAllText((Join-Path $root 'undated.md'), 'No heading, date, or fence.')
    Assert-Run 1 'undated.md: missing date'
    $summary = [System.IO.File]::ReadAllText($index)
    if (-not $summary.Contains('## Missing dates') -or
        -not $summary.Contains('[undated.md](undated.md): no command; missing date')) {
        throw "Index does not name the undated evidence: $summary"
    }
    Assert-Run 1 'undated.md: missing date' -Check

    # -- Link-target fixture tests --

    # Remove undated.md and regenerate a clean index as the base for link tests.
    Remove-Item -LiteralPath (Join-Path $root 'undated.md') -Force
    Assert-Run 0 'INDEX.md'
    $cleanBytes = [System.IO.File]::ReadAllBytes($index)

    # Valid link: the fixtures already in the tree produce clean link targets; confirm
    # that -Check passes (no link errors) on a freshly generated, current index.
    Assert-Run 0 'docs/evidence/INDEX.md is up to date' -Check

    # -- Evidence-content link fixtures --
    # A relative link inside an entry resolves; a fenced code sample that looks like
    # a link is ignored; an external URL is ignored.
    $linkTarget = Join-Path $root 'linked-target-2026-12-04.md'
    [System.IO.File]::WriteAllText($linkTarget, "# Linked target 2026-12-04`n")
    $linkOk = Join-Path $root 'link-ok-2026-12-04.md'
    [System.IO.File]::WriteAllText($linkOk, @'
# Link ok 2026-12-04

See [the target](linked-target-2026-12-04.md#top) and [outside](https://example.invalid/x).

```python
result = suite['run_scatter'](fixture.raw, rows)
```
'@)
    $linkBroken = Join-Path $root 'link-broken-2026-12-04.md'
    [System.IO.File]::WriteAllText($linkBroken, @'
# Link broken 2026-12-04

See [the missing target](missing-target-2026-12-04.md).
'@)
    Assert-Run 0 'INDEX.md'
    # Default -Check keeps the index contract only.
    Assert-Run 0 'docs/evidence/INDEX.md is up to date' -Check
    # -Strict names the broken entry link and exits 1.
    Assert-Run 1 'link-broken-2026-12-04.md: broken link missing-target-2026-12-04.md not found' -Check -Strict

    Remove-Item -LiteralPath $linkBroken -Force
    Assert-Run 0 'INDEX.md'
    Assert-Run 0 'docs/evidence/INDEX.md is up to date' -Check -Strict

    Remove-Item -LiteralPath $linkTarget, $linkOk -Force
    Assert-Run 0 'INDEX.md'

    # Dead link: add a dated file, regenerate (index now references it), delete the
    # file, and confirm -Check reports the named error.
    $deadFixture = Join-Path $root 'dead-link-2026-12-04.md'
    [System.IO.File]::WriteAllText($deadFixture, "# Dead link target 2026-12-04`n")
    Assert-Run 0 'INDEX.md'
    Remove-Item -LiteralPath $deadFixture -Force
    Assert-Run 1 'dead-link-2026-12-04.md not found' -Check

    # Restore the clean index so the escape test starts from a known state.
    [System.IO.File]::WriteAllBytes($index, $cleanBytes)

    # Escaping link: craft an INDEX.md whose sole link escapes docs/evidence/ via '..'.
    # -Check must report the named error without altering the index file.
    $escapeText = "# Evidence index`n`nGenerated by ``tools/evidence-index.ps1``. Do not edit this file directly.`n`n## 2026-12-04`n`n- [Outside](./../outside.md): no command`n"
    [System.IO.File]::WriteAllText($index, $escapeText)
    Assert-Run 1 './../outside.md escapes docs/evidence/' -Check
    if ([System.IO.File]::ReadAllText($index) -cne $escapeText) {
        throw '-Check altered the index while checking an escaping link.'
    }

    Write-Output 'PASS evidence-index self-test'
    # The last Assert-Run expects a stale exit (1); without an explicit exit the
    # dot-sourced pwsh -Command step inherits that $LASTEXITCODE.
    exit 0
}
finally {
    if (Test-Path -LiteralPath $root) {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}
