# Run-wall harness self-test in Linux CI (#451)

The Linux CI job runs the standalone run-wall harness self-test. It uses
synthetic commands only and requires no launcher, GPU, title lock, or network.

## Verification

```sh
TMPDIR=/arboretum python3 tools/run-wall.test.py
```

Output: 7 tests passed.

```sh
python3 -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml'))"
```

Output: no output; exit status 0.
