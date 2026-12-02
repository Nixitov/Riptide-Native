# Generated evidence index

command: pwsh -NoProfile -File tools/evidence-index.tests.ps1
date: 2026-12-02
host: Linux x86-64, PowerShell 7.7.0
result: 82 entries; no missing dates; two runs produced identical bytes; `-Check` found a stale copy.

## Reproduce

```sh
pwsh -NoProfile -File tools/evidence-index.ps1
first=$(git hash-object docs/evidence/INDEX.md)
pwsh -NoProfile -File tools/evidence-index.ps1
test "$first" = "$(git hash-object docs/evidence/INDEX.md)"
pwsh -NoProfile -File tools/evidence-index.ps1 -Check
pwsh -NoProfile -File tools/evidence-index.tests.ps1
pwsh -NoProfile -File tools/evidence-check.tests.ps1
```

The index self-test uses a temporary evidence tree. It checks that `-Check`
returns 1 for a missing index and for a copy with changed line endings. It also
checks first-fence selection, link escaping, name redaction, and missing dates.

## Index rules

- The first `YYYY-MM-DD` in the relative path wins. If the path has no date,
  use that pattern in the first ATX heading outside code fences. The heading
  supplies the title. If there is no heading, use the file name.
- Skip `README.md` and the generated `INDEX.md`. Group dates from newest to
  oldest. Within a date, sort relative paths in ordinal order.
- Use the first physical line of the first backtick fence labeled `sh`,
  `powershell`, or `text`, or with no label. Labels are case-insensitive.
  The fence can have up to three leading spaces and at least three backticks.
  Trim the command line. If it is blank or absent, display `no command`.
  Display text uses `<reference-translator>` in place of reference names.
  Links and source evidence do not change.
- List files with no date under **Missing dates**. Print each path with
  `missing date` and return 1 in both modes. `-Check` never writes files.
- The generated file is UTF-8 without a byte order mark, with LF line
  endings. The existing Windows CI job runs `-Check` with `pwsh`. Windows
  PowerShell 5.1 was not available for the local run.
