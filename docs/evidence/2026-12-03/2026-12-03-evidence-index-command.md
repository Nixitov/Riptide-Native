command: pwsh -NoProfile -File tools/evidence-index.tests.ps1
date: 2026-12-03
host: Windows PowerShell 5.1 via WSL; synthetic evidence fixtures
result: evidence-index self-test passes; explicit command wins, sh-only falls back, text-only renders no command, and a second generation is byte-identical.

# evidence-index command precedence (#390)

`command:` metadata now always wins. Fallback is limited to shell fences (`sh`, `bash`, `pwsh`, `powershell`, `console`, or unlabeled); `text` fences never become commands. The fixture covers a leading text tree followed by a later shell fence plus an explicit command, and a text-only file.

```text
pwsh -NoProfile -File tools/evidence-index.tests.ps1
PASS evidence-index self-test
```
