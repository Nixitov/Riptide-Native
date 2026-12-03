# Repeat wall runs

`run-wall.py --repeat N` runs the same command sequentially in `run-01`,
`run-02`, and subsequent directories under the output directory. The repeated
report lists each run, counts the first `DEVICE-REMOVED` transition label, and
shows the `presents` distribution. A valid capture without a first transition
is reported separately from an invalid capture.

## Synthetic invocation

```sh
python3 tools/run-wall.py --timeout 10 --out /arboretum/riptide-repeat-evidence --repeat 3 -- python3 -c 'import sys; sys.stderr.write("DEVICE-REMOVED first=true label=Device.G reason=0x1\ncounters presents=9\n")'
```

Result:

```text
run-wall: repeated report=/arboretum/riptide-repeat-evidence/wall-report.md
```

Repeated report:

```text
# Repeated wall report

- command: `python3 -c 'import sys; sys.stderr.write("DEVICE-REMOVED first=true label=Device.G reason=0x1\ncounters presents=9\n")'`
- runs: 3/3 with a first DEVICE-REMOVED-TRANSITION label

## Per-run outcomes

- run 1: Device.G
- run 2: Device.G
- run 3: Device.G

## Presents distribution

- presents=9: 3/3 run(s)

- invalid captures: 0/3
```
