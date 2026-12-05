```text
command: C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.tests.ps1; C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict; C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
date: 2026-12-04
host: Windows x64; PowerShell 7.6.2 and Windows PowerShell 5.1
result: The index reads a command from a leading text or markdown metadata block, accepts an optional bullet prefix, joins wrapped values, strips one pair of surrounding backticks, keeps explicit-command precedence, and the seven legacy entries no longer report no command.
```

# Evidence-index command metadata block (#811, claim #849)

`tools/evidence-index.ps1` now reads a `command:` key from the leading
text or markdown fence even when the fence follows the entry heading. It accepts
an optional `-` or `*` bullet prefix, joins a wrapped value from its continuation
lines, and strips one pair of surrounding backticks. A text fence without
`command:` remains prose. A `command:` line outside a fence still wins, and the
shell-only fallback is unchanged.

## Self-test

`tools/evidence-index.tests.ps1` adds synthetic entries for a leading text block
with a bullet and backticks (followed by a shell fence), a text block without a
bullet, an explicit command that shadows a text-block command, a bulleted command
outside a fence, and a wrapped command whose closing backtick is on the
continuation line. The existing tree-only text fixture still renders
`no command`; the existing shell-only fixture still renders its command.

```text
PS> & 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.tests.ps1
PASS evidence-index self-test
EXIT=0

PS> & 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.tests.ps1
PASS evidence-index self-test
EXIT=0
```

## Index and evidence gates

After regenerating `docs/evidence/INDEX.md` with the updated generator, the
seven entries named in #811 all render a command. No existing evidence file was
rewritten.

```text
PS> & 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
EXIT=0
```

The changed-evidence gate checks this new entry only; unchanged legacy notes are
skipped.

```text
PS> & 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe' -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
EXIT=0
```

The index diff also follows from the new precedence: the explicit command in
`2026-12-02-evidence-index.md` is after its heading, so it now wins over the
shell fence, and already-wrapped explicit commands lose their outer backticks.
