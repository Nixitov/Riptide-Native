command: powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.ps1 -Check -Strict
date: 2026-12-03
host: Windows 11; PowerShell 5.1; no GPU, no network
result: the strict evidence contract passes the clean tree and fails a stale index, a missing entry, and a broken entry link.

# Strict evidence contract in Windows CI (#464)

Windows CI now runs the evidence index as a strict contract:

```sh
./tools/evidence-index.ps1 -Check -Strict
```

`-Check` already fails a stale `docs/evidence/INDEX.md` and a missing index
entry. `-Strict` adds one rule: every relative link inside an evidence entry
must resolve. Fenced code and inline code spans are skipped, so a code sample
that looks like `](path)` is not a link. External URLs and anchors are skipped.

The self-test covers a valid relative link, a link inside a fenced code sample,
and a broken link that must be named and exit 1.

## Verification

Clean tree:

```text
docs/evidence/INDEX.md is up to date
```

Exit status 0.

Broken index entry (one link pointed at a missing file):

```text
entry INDEX.md -> 2026-12-03/2026-12-03-missing-note.md not found
docs/evidence/INDEX.md is stale; run tools/evidence-index.ps1
```

Exit status 1.

Missing index entry (a dated evidence file added without regenerating the index):

```text
docs/evidence/INDEX.md is stale; run tools/evidence-index.ps1
```

Exit status 1.

Broken relative link inside an evidence entry:

```text
entry 2026-12-03/2026-12-03-capture-finite.md: broken link 2026-12-03-gone.md not found
```

Exit status 1.

The same tree restored:

```text
docs/evidence/INDEX.md is up to date
```

Exit status 0.

## Scope

`tools/evidence-check.tests.ps1` still self-tests the metadata checker. The
metadata checker itself is not gated on the tree: its compatibility mode
reports 12 pre-existing gaps in older entries. This issue's acceptance is the
index contract (broken link, missing entry, stale index), so the CI gate uses
the strict index check and leaves the metadata gaps to a separate change.

Everything here is offline, deterministic, and uses only the repository tree.
