command: python tools/xmem_trace_to_events.test.py
date: 2026-12-04
host: Windows 11; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: Records without fn now fail by line and exit 1, the schema/layer run header is skipped, blank lines are ignored and valid fn output is unchanged; 8 self-tests and the tool-coverage gate pass.
title: Reject XMem trace records without fn (#814, claim #824)

# Reject XMem trace records without fn (#814, claim #824)

`convert` in `tools/xmem_trace_to_events.py` now handles every non-blank JSON
object explicitly:

- an object with `fn` converts exactly as before;
- an object with both `schema` and `layer` is the run header recognized by
  `tools/analyze_xmem_trace.py:27`, and is skipped;
- every other object raises `missing fn`, which the existing line wrapper reports
  as `trace line N: missing fn` and `main` turns into exit 1.

Blank lines are still skipped before parsing. A non-object still raises
`expected a JSON object`. No function name is inferred and the event format is
unchanged.

## CLI acceptance matrix

Fixtures are in `target/xmem-trace-no-fn/` (ignored build output). The missing
`fn` case writes its error to stderr:

```powershell
python tools/xmem_trace_to_events.py target/xmem-trace-no-fn/missing-fn.jsonl
```

```text
trace line 1: missing fn
exit: 1
```

A run header is skipped and the following event still converts to stdout:

```powershell
python tools/xmem_trace_to_events.py target/xmem-trace-no-fn/header.jsonl
```

```text
1 0 XMemAlloc
exit: 0
```

An unknown `fn` keeps its named error on stderr:

```powershell
python tools/xmem_trace_to_events.py target/xmem-trace-no-fn/unknown-fn.jsonl
```

```text
trace line 1: 'XMemBogus'
exit: 1
```

Blank lines are ignored and the valid event still converts to stdout:

```powershell
python tools/xmem_trace_to_events.py target/xmem-trace-no-fn/blank.jsonl
```

```text
1 0 XMemAlloc
exit: 0
```

## Self-tests

```powershell
python tools/xmem_trace_to_events.test.py -v
```

```text
test_blank_lines_are_ignored (__main__.ConvertTest.test_blank_lines_are_ignored) ... ok
test_call_marker_is_fn_and_file_order_is_preserved (__main__.ConvertTest.test_call_marker_is_fn_and_file_order_is_preserved) ... ok
test_record_without_fn_is_named_and_exits_1 (__main__.ConvertTest.test_record_without_fn_is_named_and_exits_1) ... ok
test_record_without_fn_raises_from_convert (__main__.ConvertTest.test_record_without_fn_raises_from_convert) ... ok
test_run_header_is_skipped_and_next_event_converts (__main__.ConvertTest.test_run_header_is_skipped_and_next_event_converts) ... ok
test_run_header_needs_schema_and_layer (__main__.ConvertTest.test_run_header_needs_schema_and_layer) ... ok
test_scatter_aliases_convert_through_cli (__main__.ConvertTest.test_scatter_aliases_convert_through_cli) ... ok
test_unknown_fn_keeps_its_named_error (__main__.ConvertTest.test_unknown_fn_keeps_its_named_error) ... ok

----------------------------------------------------------------------
Ran 8 tests in 0.154s

OK
```

`test_record_without_fn_is_named_and_exits_1` asserts the exact stderr text and
exit code through the CLI. `test_record_without_fn_raises_from_convert` and
`test_run_header_needs_schema_and_layer` pin the line wrapper and the
`schema`-plus-`layer` header shape. `test_run_header_is_skipped_and_next_event_converts`
pins header skipping with a following event, and `test_blank_lines_are_ignored`
pins blank-line skipping.

## Coverage gate

```powershell
python tools/tool-coverage.test.py
```

```text
COVERED  xmem_trace_to_events.py -> xmem_trace_to_events.test.py
PASS     xmem_trace_to_events.test.py: 8 test(s) in 0.23s
tool-coverage: 30 tool(s): 26 covered, 4 allowlisted; 22 Python test file(s) ran, 22 reported at least one test, 3 known Windows-only failure(s), 0 failure(s)
```

Exit 0. The three known Windows-only failures are the pre-existing ones recorded
in `docs/evidence/2026-12-04/2026-12-04-tool-coverage.md`.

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
