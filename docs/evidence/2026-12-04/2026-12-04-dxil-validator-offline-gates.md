command: TMPDIR=/arboretum bash tools/dxil-validate.tests.sh && TMPDIR=/arboretum /arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.tests.ps1
date: 2026-12-04
host: Linux x86_64, Bash 5.3.20, PowerShell 7.7.0
result: Both offline gate tests exited 0. Hosted Windows is not yet verified.

# Offline DXIL validator gate tests (#570, claim #615)

Implementation: `55926b4ba523c9fef4379e3fcdb77f4215c4e4d5`.

`TMPDIR=/arboretum bash tools/dxil-validate.tests.sh` exited 0:

```text
dxil-validate: DXC archive not found: /arboretum/tmp.yyKeDGx1lj/cache/dxc_2026_11_26.zip (use --fetch to download it)
dxil-validate: DXC archive SHA-256 mismatch: dxc_2026_11_26.zip
DXIL validator archive gate passed.
```

`TMPDIR=/arboretum /arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.tests.ps1` exited 0:

```text
DXIL validator prerequisite gates passed.
```

The PowerShell test checks for exit 2 and the expected error for a missing input,
a missing offline archive, and a SHA-256 mismatch. The mismatch uses placeholder
bytes, not a DXC archive. The Bash test blocks and detects network and tool calls.
The PowerShell test blocks and detects download calls. Neither test ran DXC or
Wine, compiled a shader, or validated shader content.

The workflow adds one test step per host. A scratch comparison with PR #622 at
`7bcf1f07d897be6966ca29eab406791d673bcccb` found a text conflict next to the Linux
checkout step. Both DXIL steps can still be inserted after their unchanged
anchors. Removing those two steps restores the #622 workflow byte for byte.
The standalone DXIL workflow leaves all existing gates, including PE, unchanged.
