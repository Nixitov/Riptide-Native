# Python self-tests in Linux CI (#443)

The Linux CI job now runs both standalone Python self-test suites from the
repository root. Each command exits nonzero on failure, so a failed suite
fails the job.

Both suites use inline or synthetic fixtures and require no environment
setup, network access, GPU, or additional dependencies.

## Verification

Command:

```sh
TMPDIR=/arboretum python3 tools/capture-reference.test.py
```

Output:

```text
..............
----------------------------------------------------------------------
Ran 14 tests in 0.041s

OK
```

Command:

```sh
TMPDIR=/arboretum python3 tools/xmem-replay-parity.test.py
```

Output:

```text
...........
----------------------------------------------------------------------
Ran 11 tests in 0.210s

OK
```

Command:

```sh
python3 -c "import yaml,sys; yaml.safe_load(open('.github/workflows/ci.yml'))"
```

Output: no output; exit status 0.

Command:

```sh
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
```

Output: index regenerated.

Command:

```sh
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

Output: passed.
