command: python tools/pe_census.test.py
date: 2026-12-04
host: DESKTOP-6E325B7, Windows 11 Pro 10.0.26200 x64, Python 3.14.5, pefile 2024.8.26
result: PASS: pe_census exits 2 with named messages for a missing path, a directory, a zero-byte file and a non-PE; the valid census output is byte-identical.

# Name pe_census load errors (#850, claim #858)

`tools/pe_census.py` guarded only the missing-argument case. The
`pefile.PE(path, fast_load=False)` load was outside any `try`, so an unreadable
or malformed input raised `OSError` or `pefile.PEFormatError`, printed a
traceback and exited 1. The loop now catches those two errors around the load,
writes one `pe_census:` line to stderr and returns 2. Import/export parsing and
the report text are untouched.

## Before the fix

Command:

```powershell
python tools/pe_census.py <missing>
python tools/pe_census.py <zero-byte>
python tools/pe_census.py <non-PE>
```

Result: all three exited 1 with a traceback ending in
`FileNotFoundError`, `pefile.PEFormatError: 'The file is empty'` or
`pefile.PEFormatError: 'Unable to read the DOS Header, possibly a truncated file.'`.

## Acceptance 1: missing path

Command:

```powershell
python tools/pe_census.py C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\missing.exe
```

Result: exit 2, empty stdout, no traceback.

```text
pe_census: cannot read C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\missing.exe
```

## Acceptance 2: zero-byte file and other malformed inputs

Command:

```powershell
python tools/pe_census.py C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\zero.bin
python tools/pe_census.py C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\adir
python tools/pe_census.py C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\notpe.txt
```

Result: each exits 2, empty stdout, no traceback.

```text
pe_census: not a PE (PEFormatError): C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\zero.bin: 'The file is empty'
pe_census: not a PE (PEFormatError): C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\adir: 'The file is empty'
pe_census: not a PE (PEFormatError): C:\Users\Usuario\AppData\Local\Temp\opencode\pe850\notpe.txt: 'Unable to read the DOS Header, possibly a truncated file.'
```

## Acceptance 3: valid census byte-identical

The pre-change tool was read from `upstream/master` and both tools were run
against the same synthetic fixture. The default and `--full` reports match.

Command:

```powershell
git show upstream/master:tools/pe_census.py | Set-Content -LiteralPath "$env:TEMP\pe850\pe_census_upstream.py" -Encoding utf8
python -c "import subprocess, sys; from pathlib import Path; root = Path(sys.argv[1]); fixture = root / 'valid' / 'fixture.dll'; [print(f'{label}: old_exit={old.returncode} new_exit={new.returncode} stdout_identical={old.stdout == new.stdout} stderr_identical={old.stderr == new.stderr} bytes={len(new.stdout)}') for label, extra in (('default', []), ('full', ['--full'])) for old in [subprocess.run([sys.executable, str(root / 'pe_census_upstream.py'), str(fixture), *extra], capture_output=True)] for new in [subprocess.run([sys.executable, 'tools/pe_census.py', str(fixture), *extra], capture_output=True)]]" "$env:TEMP\pe850"
```

Result: exit 0 for both tools; stdout and stderr are byte-identical.

```text
default: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True bytes=376
full: old_exit=0 new_exit=0 stdout_identical=True stderr_identical=True bytes=445
```

## Acceptance 4: tests and coverage gate

`tools/pe_census.test.py` gained `test_missing_path_is_named` and
`test_empty_file_is_named_not_a_pe`. Both failed with `1 != 2` before the fix.

Command:

```powershell
python tools/pe_census.test.py
python tools/tool-coverage.test.py
```

Result: PASS, 4 tests, and the coverage gate runs the file and counts all 4.

```text
Ran 4 tests in 0.250s

OK
```

```text
COVERED  pe_census.py -> pe_census.test.py
PASS     pe_census.test.py: 4 test(s) in 0.34s
tool-coverage: 30 tool(s): 27 covered, 3 allowlisted; 22 Python test file(s) ran, 22 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
```

## Acceptance 5: evidence gates

Command:

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

Result: PASS, the index is current and the changed evidence file satisfies the
strict contract.

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```
