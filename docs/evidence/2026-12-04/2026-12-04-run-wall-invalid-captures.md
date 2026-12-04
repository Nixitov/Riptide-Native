command: python tools/run-wall.test.py
date: 2026-12-04
host: Windows 11; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: run-wall now exits 1 with a named reason for an empty single capture and for repeated runs with invalid captures or no marker; the explicit permissive flag keeps the old exit 0; 18 self-tests pass.
title: run-wall invalid captures fail closed (#739, claim #790)

# run-wall invalid captures fail closed (#739, claim #790)

`tools/run-wall.py` now rejects an empty evidence capture by name instead of
returning the child's exit 0. Repeated runs also fail when any capture is invalid
or when no `Game State` / `D3D12-PRESENT image` marker appears. The old permissive
behaviour is still available through `--allow-empty` (`--permissive`).

## Self-test

```powershell
python tools/run-wall.test.py
```

```text
..................
----------------------------------------------------------------------
Ran 18 tests in 7.730s

OK
```

Exit 0. The suite includes the existing real-log shape test
(`test_run_214_real_log_shapes_are_not_absent`) and the two existing repeated
report tests.

## Empty single run

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\single-empty" -- python -c "pass"
```

```text
run-wall: exit 0; empty capture; report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\single-empty\wall-report.md
```

Exit 1, not the child's 0. The report names the failure:

```text
- result: exit 0; empty capture
- log: empty
```

## Empty repeated run

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\repeat-empty" --repeat 3 -- python -c "pass"
```

```text
run-wall: invalid captures: 3/3; no marker in 3 run(s); report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\repeat-empty\wall-report.md
```

Exit 1. The repeated report keeps the existing per-run format and carries:

```text
- invalid captures: 3/3
```

## Marker requirement

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\require-markers" --require-markers -- python -c "print('probe')"
```

```text
run-wall: exit 0; required marker missing; report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\require-markers\wall-report.md
```

Exit 1. A probe with a real marker exits 0:

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\require-marker-present" --require-markers -- python -c "print('D3D12-PRESENT image 1')"
```

```text
run-wall: exit 0; report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\require-marker-present\wall-report.md
```

Exit 0; the report shows `- D3D12-PRESENT image: 1 line(s)`.

## Explicit permissive flag

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\allow-empty" --allow-empty -- python -c "pass"
```

```text
run-wall: exit 0; report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\allow-empty\wall-report.md
```

Exit 0. The repeated permissive path also returns 0 while still reporting the
captures:

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\repeat-allow-empty" --repeat 3 --allow-empty -- python -c "pass"
```

```text
run-wall: repeated report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\repeat-allow-empty\wall-report.md
```

Exit 0; the report keeps `- invalid captures: 3/3` so the evidence is still
visible.

## Repeated run without a marker

```powershell
python tools/run-wall.py --timeout 5 --out "$env:TEMP\run-wall-739-evidence\repeat-no-marker" --repeat 3 -- python -c "print('probe')"
```

```text
run-wall: no marker in 3 run(s); report=C:\Users\Usuario\AppData\Local\Temp\run-wall-739-evidence\repeat-no-marker\wall-report.md
```

Exit 1, while the report names each run `no marker observed` and keeps
`- invalid captures: 0/3`.

## Evidence gates

```powershell
pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
pwsh -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both commands exit 0.
