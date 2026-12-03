command: python3 tools/xmem-replay-parity.test.py

# XMem scatter replay parity

Date: 2026-12-03. Synthetic evidence for #432.

The checker compares calls in file order. It compares each virtual address
and trace page in entry order, including repeated addresses and unmaps.
It reports totals for both inputs. Frame 0 counts as boot; later frames count
as world. The checker reports the first differing entry in each mismatched
call. The default one-page mode is unchanged.

## Scatter transcript

Run this command when the raw trace and a separate applied scatter transcript
are available:

```sh
python3 tools/xmem-replay-parity.py --scatter TRACE.jsonl TRANSCRIPT.txt
```

Start the scatter section with `applied scatter map transcript (seq frame [VA trace-page]...):`.
Use one line per call. Put `seq` and `frame` first, then each `VA trace-page`
pair in the order applied. A line with only `seq` and `frame` represents an
empty call. Use trace page `0` for an unmap. For example:

```text
applied scatter map transcript (seq frame [VA trace-page]...):
9 0 0x30000 32 0x10000 0 0x30000 48
3 89 0x20000 0 0x10000 0
```

The current offline harness applies scatter calls but does not produce an
independent scatter transcript. The tests use hand-written transcripts. The
raw trace is external and was not available for this check. The documented
totals (909 calls: 1 boot and 908 world; 75,822 non-zero and 40,793 zero/unmap
entries) were not verified. Run the same check when the raw trace and an
applied transcript are available.

## Synthetic CLI results

```sh
export TMPDIR=/arboretum PYTHONDONTWRITEBYTECODE=1
python3 - <<'PY'
import runpy

suite = runpy.run_path('tools/xmem-replay-parity.test.py')
fixture = suite['ScatterParityTest']
first, second = fixture.rows.splitlines()
for label, rows in (
    ('match', fixture.rows),
    ('permutation', '9 0 0x30000 32 0x30000 48 0x10000 0\n' + second + '\n'),
    ('truncation', first + '\n3 89 0x20000 0\n'),
):
    result = suite['run_scatter'](fixture.raw, rows)
    print(f'{label}: exit {result.returncode}')
    print(result.stdout, end='')
PY
```

```text
match: exit 0
trace: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries
replay: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries
parity: 2 applied scatter calls
permutation: exit 1
trace: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries
replay: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries
scatter call 1 (seq=9 frame=0), entry 2: expected VA=0x10000 trace-page=0; actual VA=0x30000 trace-page=48
truncation: exit 1
trace: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries
replay: 2 scatter calls (1 boot, 1 world); 2 non-zero entries, 2 zero/unmap entries
scatter call 2 (seq=3 frame=89), entry 2: expected VA=0x10000 trace-page=0; actual <missing>
```

## Gates and tool hash

```sh
python3 tools/xmem-replay-parity.test.py
sha256sum tools/xmem-replay-parity.py
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

```text
..........
----------------------------------------------------------------------
Ran 10 tests in 0.203s

OK
81fca206feec914f776c5f9fcdaf7b1201943a7b343596725d19838cad55c68d  tools/xmem-replay-parity.py
wrote docs/evidence/INDEX.md (178 entries; 0 missing dates)
docs/evidence/INDEX.md is up to date
```
