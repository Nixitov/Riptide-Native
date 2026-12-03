# Offline PE metadata tool tests (#572, claim #601)

Run these commands from the repository root. The local run used Python 3.14.10
and `pefile==2024.8.26`, the pin in `tools/requirements-ci.txt`.

```sh
TMPDIR=/arboretum PYTHONDONTWRITEBYTECODE=1 python3 tools/pe_census.test.py
TMPDIR=/arboretum PYTHONDONTWRITEBYTECODE=1 python3 tools/pe_exports.test.py
TMPDIR=/arboretum PYTHONDONTWRITEBYTECODE=1 python3 tools/hle-module-diff.test.py
```

- `pe_census`: exit 0, one test passed. The report lists `KERNEL32.dll`,
  `GetCurrentProcessId`, and both named exports.
- `pe_exports`: exit 0, one test passed. The report maps ordinal 7 to
  `FixtureBeta` and ordinal 8 to `FixtureAlpha`.
- `hle-module-diff`: exit 0, one test passed. The report lists `kernel32.dll`
  with one static import and one missing reference export out of two.

The test helper writes a synthetic AMD64 PE32+ DLL in a temporary directory.
`llvm-readobj --file-headers --sections --coff-imports --coff-exports` confirmed
that the entry-point RVA is zero, the only section is read-only `.rdata`, and
the DLL has one import and two named data exports. The tests read the fixture
as data. They do not load or execute it, use game files, or access the network.

The hosted CI dependency install is **UNVERIFIED** locally. The tests used the
already installed version because the local system Python has no `pip`.
