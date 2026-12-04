# Lists the open claim issues: the public "someone is on this" signal.
#
#   powershell -File tools/claims.ps1          # table of open claims
#   powershell -File tools/claims.ps1 -Json    # raw gh JSON
#
# A claim is either labelled `claim` or titled `[claim] ...`. The tool adds the
# label when the title has the prefix but the label is missing, so both the
# label filter and this listing see it. A claim's body carries Owner, Status,
# Scope, Files, Acceptance, Stop condition and Related. The protocol is pinned
# in issue #12 and documented in PROCESS.md.
param(
    [switch]$Json
)

$ErrorActionPreference = 'Stop'

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    Write-Output 'gh is not on PATH; install GitHub CLI or read issue #12 on the web.'
    exit 2
}

# gh defaults to 30 issues; page past it so a growing claim queue stays visible.
function Get-OpenIssues {
    gh issue list --state open --limit 200 --json number,title,labels,body
}

$raw = Get-OpenIssues
if ($LASTEXITCODE -ne 0) {
    Write-Output 'gh issue list failed; check `gh auth status` and the repository remote.'
    exit $LASTEXITCODE
}

function LabelNames($issue) {
    @($issue.labels | ForEach-Object { $_.name })
}

function IsClaim($issue) {
    (LabelNames $issue) -contains 'claim' -or $issue.title -match '^\s*\[claim\]'
}

$parsed = $raw | ConvertFrom-Json
$claims = @($parsed | Where-Object { IsClaim $_ })

# A title-only claim is still a claim; make the label match the title.
foreach ($claim in $claims) {
    if ((LabelNames $claim) -notcontains 'claim') {
        try {
            gh issue edit $claim.number --add-label claim | Out-Null
            Write-Output "added label 'claim' to #$($claim.number)"
        } catch {
            Write-Output "could not add label 'claim' to #$($claim.number): $($_.Exception.Message)"
        }
    }
}

if ($Json) {
    Get-OpenIssues
    exit $LASTEXITCODE
}

if ($claims.Count -eq 0) {
    Write-Output 'No open claim issues.'
    exit 0
}

function Field([string]$Body, [string]$Name) {
    $match = [regex]::Match($Body, "(?im)^\s*${Name}\s*:\s*(.+?)\s*$")
    if ($match.Success) { return $match.Groups[1].Value.Trim() }
    return ''
}

$rows = foreach ($claim in $claims) {
    [pscustomobject]@{
        Claim = "#$($claim.number)"
        Owner = Field $claim.body 'Owner'
        Status = Field $claim.body 'Status'
        Title = $claim.title
    }
}

$rows | Format-Table -AutoSize -Wrap | Out-String -Width 220
