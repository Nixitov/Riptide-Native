command: python tools/visual-regressions.test.py
date: 2026-12-04
host: Windows 11 Pro; Python 3.14.5; PowerShell 7.6.2; no GPU; no title; Linux check in WSL with Python 3.14.7
result: POSIX and Windows absolute paths are rejected on Windows and Linux; all 50 self-tests pass on both; tool-coverage passes with visual-regressions.test.py removed from the known Windows failures.
title: Reject POSIX absolute paths on Windows (#870, claim #872)

# Reject POSIX absolute paths on Windows (#870, claim #872)

`_check_path` in `tools/visual-regressions.py` used `os.path.isabs` alone. On Windows
that returns false for `/abs/path.png`, so the validator accepted a POSIX absolute
path. The check now also rejects a leading `/` or `\` and any
`ntpath.splitdrive` drive or UNC prefix:

```python
drive, _tail = ntpath.splitdrive(path)
if drive or path.startswith(("/", "\\")) or os.path.isabs(path):
    return f"[{entry_id}] {field}: absolute path not allowed: {path!r}"
```

`os.path.isabs` remains as the platform-specific backstop. Relative `subdir/file.png`
and `subdir\file.png` stay valid, and the `..` check is unchanged. The TOML schema and
the other validation rules are untouched.

## Acceptance matrix

The same probe ran on Windows with `python` and in WSL on Linux with `python3`. Both
printed the lines below, byte for byte.

```powershell
@'
import importlib.util
spec = importlib.util.spec_from_file_location("vr", "tools/visual-regressions.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
base = {"id": "x", "title": "x", "owner": "o", "status": "open",
        "expected": "ref/x.png", "actual": "run/x.png"}
for path in ["/abs/path.png", "\\abs\\path.png", "C:\\abs\\path.png",
             "C:/abs/path.png", "subdir/file.png", "subdir\\file.png",
             "subdir/../escape.png"]:
    errors = mod.validate([{**base, "expected": path}])
    print(f"{path!r}: {errors or 'accepted'}")
'@ | python -
```

```text
'/abs/path.png': ["['x'] expected: absolute path not allowed: '/abs/path.png'"]
'\\abs\\path.png': ["['x'] expected: absolute path not allowed: '\\\\abs\\\\path.png'"]
'C:\\abs\\path.png': ["['x'] expected: absolute path not allowed: 'C:\\\\abs\\\\path.png'"]
'C:/abs/path.png': ["['x'] expected: absolute path not allowed: 'C:/abs/path.png'"]
'subdir/file.png': accepted
'subdir\\file.png': accepted
'subdir/../escape.png': ["['x'] expected: '..' not allowed in path: 'subdir/../escape.png'"]
```

Each absolute case returns exactly one `absolute path not allowed` error. Both relative
subdirectory forms are accepted. The `..` case keeps its previous `'..' not allowed`
error.

## Self-tests on Windows

```powershell
python tools/visual-regressions.test.py
```

```text
..................................................
----------------------------------------------------------------------
Ran 50 tests in 0.008s

OK
```

Exit 0.

## Self-tests on Linux

The worktree was reached from WSL through its `/mnt/c` path:

```bash
wsl.exe -e bash -lc "cd '/mnt/c/Users/Usuario/.local/share/opencode/worktree/e1240148c0a407295c60373ecfdd7f06b713d925/fix-870-visual-absolute' && python3 tools/visual-regressions.test.py"
```

```text
..................................................
----------------------------------------------------------------------
Ran 50 tests in 0.088s

OK
```

Exit 0. This includes the four existing failures that Windows reported before the fix:
`test_absolute_expected_rejected`, `test_absolute_actual_rejected`,
`test_all_errors_reported`, and `test_absolute_path_skips_existence_check`.

## Coverage gate

`visual-regressions.test.py` is removed from `KNOWN_WINDOWS_FAILURES` in
`tools/tool-coverage.test.py`; the entry above it now says "These two".

```powershell
python tools/tool-coverage.test.py
```

```text
COVERED  visual-regressions.py -> visual-regressions.test.py
PASS     visual-regressions.test.py: 50 test(s) in 0.11s
tool-coverage: 31 tool(s): 28 covered, 3 allowlisted; 23 Python test file(s) ran, 23 reported at least one test, 2 known Windows-only failure(s), 0 failure(s)
```

Exit 0. The two remaining known Windows failures are `capture-reference.test.py` and
`tls-boundary-check.test.py`, both unchanged by this slice.

## Real list

```powershell
python tools/visual-regressions.py
```

```text
regressions: 0

by status:

by owner:
```

Exit 0. The repository list still validates; no TOML change was needed.

## Evidence gates

```powershell
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
```

```text
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

Both commands exit 0.
