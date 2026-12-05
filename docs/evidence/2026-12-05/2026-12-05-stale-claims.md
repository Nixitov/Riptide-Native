command: python tools/stale-claims.test.py
date: 2026-12-05
host: Windows 11 Pro; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: The offline self-test covers a closed parent (STALE), an open parent (OK), no parent (UNKNOWN), a merged parent, a missing parent and the --check exit codes; the live snapshot has no STALE row.
title: Flag a claim whose parent issue is already closed (#962, claim #963)

# 2026-12-05: flag a claim whose parent issue is already closed (#962, claim #963)

`tools/stale-claims.py` complements `tools/claims.ps1` (which lists the open
claims) and `tools/claim-conflicts.py` (which checks the PR that closes a
claim). Claims are supposed to be closed when the slice lands; when the parent
closes first, the claim is left open. The tool reports those rows and never
closes anything.

A claim is an open issue carrying the `claim` label or a title starting with
`[claim]`. Its parent is any `#N` in the title, or an explicit `Parent:` field
in the body. A historical number under `Related:` is not a parent, so #52's
closed `Related` list does not make it stale. A closed or merged parent is
`STALE`; an open parent is `OK`; no parent, or a parent that cannot be read, is
`UNKNOWN`. `--check` exits 1 only on `STALE`. `--json` prints the same rows for
machine use.

All GitHub reads go through `gh api`; the parser and the verdict are pure
functions, so the self-test uses fixture payloads only and makes no network
call. The tool exposes no write path and has no code that can close an issue.

## Fixture rows

The fixtures use the real 2026-12-05 shapes. #933 stayed open after its parent
#914 closed; #963's parent #962 is still open; #921 names no parent in the
title. A label-only claim with a body `Parent:` field, a merged parent and a
missing parent are also covered.

```text
#921 -> - none UNKNOWN
#933 -> #914 closed STALE
#963 -> #962 open OK
#933 -> #914 merged STALE
#933 -> #914 unknown UNKNOWN
#700 -> #699 closed STALE
```

## Offline self-test

Command:

```powershell
python tools/stale-claims.test.py
```

```text
........................
----------------------------------------------------------------------
Ran 24 tests in 0.001s

OK
```

Result: exit 0. The test asserts the exact row text and the `main()` exit code:
1 with a `STALE` row, 0 when every row is `OK` or `UNKNOWN`, and 1 for
`--check --json` with a stale row. It also asserts that a `Related:` list alone
is not a parent, that non-claim issues are skipped, and that each parent is
looked up once.

## Live `--check`

The house rule for this session forbids running `gh` directly. The current open
claim set was read from `Nixitov/Riptide-Native` with the GitHub MCP on
2026-12-05 and passed to the tool's `--check` path through a read-only snapshot
client. The snapshot holds the fields the parser reads (number, title, body,
labels) for the 15 open claim issues; the body keeps only the `Related`/`Parent`
lines, and no claim carries a `Parent` field.

```text
#52 -> - none UNKNOWN
#632 -> #581 open OK
#654 -> #652 open OK
#666 -> #665 open OK
#694 -> #693 open OK
#713 -> #453 open OK
#771 -> #740 open OK
#772 -> #758 open OK
#774 -> #735 open OK
#792 -> #741 open OK
#824 -> #814 open OK
#868 -> #734 open OK
#921 -> - none UNKNOWN
#950 -> - none UNKNOWN
#963 -> #962 open OK
```

Result: exit 0, 0 `STALE`, 12 `OK`, 3 `UNKNOWN`. The three unknown rows name no
parent in the title and carry no `Parent:` field, so the tool reports them
rather than guessing. `--json` prints the same rows as objects with `claim`,
`reference`, `state` and `verdict` keys.

## Tool coverage

Command:

```powershell
python tools/tool-coverage.test.py
```

Relevant excerpt (the full run names all 34 tools; filter
`stale-claims|^tool-coverage:`):

```text
tool-coverage: checking 34 tool script(s) in tools/
COVERED  stale-claims.py -> stale-claims.test.py
tool-coverage: running 27 Python test file(s)
PASS     stale-claims.test.py: 24 test(s) in 0.10s
tool-coverage: 34 tool(s): 31 covered, 3 allowlisted; 26 Python test file(s) ran, 26 reported at least one test, 0 known Windows-only failure(s), 0 failure(s)
```

Result: exit 0. The gate discovers `tools/stale-claims.test.py` automatically,
so `tools/tool-coverage.test.py` needs no explicit entry.

## CI wiring

`.github/workflows/ci.yml` runs the check next to the claim-conflict step in
the `linux` job, in the same advisory family:

```yaml
      # Advisory like the conflict check: a claim's parent can close in another
      # lane, so the report is reviewed before anyone closes the claim (#962).
      # The tool never closes anything; --check exits 1 only on a STALE row.
      - name: Check stale claims
        continue-on-error: true
        env:
          GH_TOKEN: ${{ github.token }}
        run: python3 tools/stale-claims.py --check --repo "${{ github.repository }}"
```

`continue-on-error: true` keeps a `STALE` row visible without blocking the PR
while the open claim set is reviewed. The workflow already grants
`issues: read` for the token.

## Evidence gates

Command:

```powershell
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.ps1 -Check -Strict
& 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Result: exit 0 for both.

## Scoped change

```text
.github/workflows/ci.yml
CONTRIBUTING.md
docs/evidence/2026-12-05/2026-12-05-stale-claims.md
docs/evidence/INDEX.md
tools/stale-claims.py
tools/stale-claims.test.py
```

No Rust source, claim protocol, `claim-label.yml`, other claim or issue
mutation is part of this change.
