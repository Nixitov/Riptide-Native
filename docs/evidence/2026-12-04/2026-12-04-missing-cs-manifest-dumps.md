command: python tools/missing-cs.test.py -v
date: 2026-12-04
host: Windows 11 x64; Python 3.14.5; synthetic log, no title data

# missing-cs manifests require dumps (#741, claim #792)

`tools/missing-cs.py --manifest` used to write empty `container` fields when
`--dump` was absent, and it returned 0 even when a named `.bin` was missing.
`native_pack` then rejected every row. A manifest now requires `--dump`, unless
the caller names the explicit `--placeholder-containers` reproduction mode. A
missing dump exits 2 and names `dumps_missing=N`; `--require-dumps` applies the
same failure to report-only runs.

This branch is stacked on `upstream/research/483-pso-gap` at `58fc669`, the
current head of open PR #500, because `master` does not carry
`tools/missing-cs.py` yet. The tool and its test come from that base unchanged; only the #741 delta,
this note, and the regenerated index change. The stack must not merge before
#500; retarget it to `master` after #500 lands.

## Tests: red, then green

Command:

```pwsh
python tools/missing-cs.test.py -v
```

Red before the change:

```text
test_manifest_requires_dump ... FAIL
test_manifest_missing_dump_fails_closed_without_the_flag ... FAIL
test_require_dumps_names_the_missing_count ... ERROR
test_placeholder_containers_writes_the_historical_empty_manifest ... ERROR
test_successful_manifest_output_is_unchanged ... ok
Ran 8 tests in 0.048s
FAILED (failures=2, errors=2)
```

A review then found a second known-missing path in `--graphics`: a named miss
without a dump line was dropped, so the gate could still pass. The red run for
that gap:

```text
test_graphics_miss_without_a_dump_fails_closed ... FAIL
AssertionError: 0 != 2
Ran 10 tests in 0.035s
FAILED (failures=1)
```

Green after both fixes:

```text
test_graphics_miss_without_a_dump_fails_closed ... ok
test_graphics_placeholder_keeps_the_historical_dump_selection ... ok
test_manifest_missing_dump_fails_closed_without_the_flag ... ok
test_manifest_requires_dump ... ok
test_placeholder_containers_writes_the_historical_empty_manifest ... ok
test_require_dumps_fails_report_only_runs ... ok
test_require_dumps_names_the_missing_count ... ok
test_successful_manifest_output_is_unchanged ... ok
test_graphics_manifest_joins_the_dump_key ... ok
test_joins_missing_keys_with_compute_node_masks ... ok
test_missing_compute_call_is_inferred ... ok
Ran 11 tests in 0.036s
OK
```

Result: all 11 tests pass, including the 3 unchanged tests from the base tool.

## Acceptance 1: a manifest without a dump exits 2

The fixture is a synthetic loader log with two unique keys (`aaaa1111`,
`bbbb2222`), not title output.

```pwsh
$root = Join-Path $env:TEMP 'opencode\missing-cs-741'
python tools/missing-cs.py --log "$root\stderr.log" --manifest "$root\requires-dump.tsv"
```

```text
missing-cs: manifest requires --dump (or --placeholder-containers for historical reproduction)
exit=2
manifest_written=False
```

## Acceptance 2: a missing container exits 2 with the count

Only `aaaa1111.bin` exists in the dump directory, so `bbbb2222` is missing.

```pwsh
python tools/missing-cs.py --log "$root\stderr.log" --dump "$root\dump" --manifest "$root\require-dumps.tsv" --require-dumps
```

```text
missing-cs: dumps_missing=1
missing-cs: lines=3 unique=2 dumps=1/1 inferred=0 stages={'Cs': 2} node_masks={'0/0x0': 1, '1/0x0': 1}
exit=2
manifest_written=False
```

The same manifest without `--require-dumps` also exits 2, so no default path
can emit a known-missing manifest:

```text
missing-cs: dumps_missing=1
exit=2
```

## Acceptance 2b: a graphics miss without a dump also exits 2

The graphics log names `aaaa...` as a miss but has a dump line only for
`bbbb...`; the dump directory holds only `dddd4444.bin` for that key. Before
the fix the row was dropped and the manifest was written. Now the named miss
stays in the rows and the same gate stops it.

```pwsh
python tools/missing-cs.py --log "$root\graphics.log" --graphics --dump "$root\graphics-dump" --manifest "$root\graphics.tsv"
```

```text
missing-cs: dumps_missing=1
missing-cs: lines=1 unique=2 dumps=1/1 inferred=1 stages={'Vs': 2} node_masks={'0/0x0': 2}
exit=2
manifest_written=False
```

`--placeholder-containers` keeps the historical graphics selection: with no
dump directory it writes only the dumped key and exits 0, so reproduction
bytes are unchanged.

## Acceptance 3: placeholder mode preserves the historical manifest

The old script (`upstream/research/483-pso-gap` at `0156d06`) is run without
`--dump`; the new script is run with `--placeholder-containers`.

```pwsh
git show upstream/research/483-pso-gap:tools/missing-cs.py > "$root\missing-cs-old.py"
python "$root\missing-cs-old.py" --log "$root\stderr.log" --manifest "$root\old-empty.tsv"
python tools/missing-cs.py --log "$root\stderr.log" --manifest "$root\placeholder.tsv" --placeholder-containers
```

```text
old_exit=0
new_exit=0
old_sha256=be07f7b35402ae44fb64ee45d97ff5993835900125abd5a90cbef131401a79bc
new_sha256=be07f7b35402ae44fb64ee45d97ff5993835900125abd5a90cbef131401a79bc
identical=True
```

The manifest body keeps the historical empty `container` field:

```text
container	node_mask	flags	key	blake3	bytes	line
	0	0x0	aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa	aaaa1111	10	3
	1	0x0	bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb	bbbb2222	20	5
```

## Successful manifest bytes are unchanged

Both dumps exist. The old script and the new script with `--require-dumps`
write identical manifests:

```text
old_exit=0
new_exit=0
old_sha256=34de2bd484d08301e502818e43fbb414ecfd6e629927a7e253b47bf23fd6767e
new_sha256=34de2bd484d08301e502818e43fbb414ecfd6e629927a7e253b47bf23fd6767e
identical=True
```

## Evidence gates

```pwsh
$pwsh = 'C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe'
& $pwsh -NoProfile -File tools/evidence-index.ps1
& $pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
& $pwsh -NoProfile -File tools/evidence-check.ps1 -Changed upstream/research/483-pso-gap -Strict
```

```text
wrote docs/evidence/INDEX.md (278 entries; 0 missing dates)
docs/evidence/INDEX.md is up to date
checked 1 evidence files in strict mode (changed since upstream/research/483-pso-gap); 0 missing
```

Result: the index is current and the changed evidence entry passes the strict
contract.
