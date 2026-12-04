command: python tools/schema-drift.test.py
date: 2026-12-04
host: Windows 11; Python 3.14.5; PowerShell 7.6.2; no GPU; no title
result: schema-drift reads the Rust sources at run time, prints one PASS per constant group (3/3), and exits 1 with the differing constant on a temporary histogram, budget, or address edit.
title: Schema-drift test for Python/Rust constants (#738, claim #795)

# Schema-drift test for Python/Rust constants (#738, claim #795)

`tools/schema-drift.test.py` imports `HISTOGRAM_EDGES_NS` from
`tools/measurement-log.py`, and `PROFILE_CAPS`, `RESOURCES`, and
`DIRECTORY_ENTRIES` from `tools/memory-report.py`. It parses
`crates/riptide-render/src/present_stats.rs`,
`crates/riptide-mem/src/budget.rs`, and
`crates/riptide-mem/src/address.rs` at run time. It does not keep a third
copy of any constant value.

The test runs in the existing `tools/*.test.py` loop in
`.github/workflows/ci.yml`; no loop change was needed.

## Green run

```powershell
python tools/schema-drift.test.py
```

```text
PASS present-stats histogram edges: 5 value(s) match (tools/measurement-log.py:60, crates/riptide-render/src/present_stats.rs:9)
PASS memory budget caps: 8 value(s) match (tools/memory-report.py:40, crates/riptide-mem/src/budget.rs:48, crates/riptide-mem/src/budget.rs:49, crates/riptide-mem/src/budget.rs:50, crates/riptide-mem/src/budget.rs:51, crates/riptide-mem/src/budget.rs:67, crates/riptide-mem/src/budget.rs:68, crates/riptide-mem/src/budget.rs:69, crates/riptide-mem/src/budget.rs:70)
PASS memory address constants: 1 value(s) match (tools/memory-report.py:44, crates/riptide-mem/src/address.rs:13)
schema-drift: 3 constant group(s): 3 passed, 0 failed
```

Exit 0.

## Histogram edge mismatch

A temporary edit changed the Python edge at index 1:

```diff
-HISTOGRAM_EDGES_NS = (8_000_000, 16_000_000, 20_000_000, 34_000_000, 50_000_000)
+HISTOGRAM_EDGES_NS = (8_000_000, 16_500_000, 20_000_000, 34_000_000, 50_000_000)
```

```powershell
python tools/schema-drift.test.py
```

```text
FAIL present-stats histogram edges: HISTOGRAM_EDGES_NS[1]: tools/measurement-log.py:60=16500000 != crates/riptide-render/src/present_stats.rs:9=16000000
PASS memory budget caps: 8 value(s) match (tools/memory-report.py:40, crates/riptide-mem/src/budget.rs:48, crates/riptide-mem/src/budget.rs:49, crates/riptide-mem/src/budget.rs:50, crates/riptide-mem/src/budget.rs:51, crates/riptide-mem/src/budget.rs:67, crates/riptide-mem/src/budget.rs:68, crates/riptide-mem/src/budget.rs:69, crates/riptide-mem/src/budget.rs:70)
PASS memory address constants: 1 value(s) match (tools/memory-report.py:44, crates/riptide-mem/src/address.rs:13)
schema-drift: 3 constant group(s): 2 passed, 1 failed
```

Exit 1. The source was restored with `git checkout -- tools/measurement-log.py`.

## Rust source is read at run time

A temporary edit changed the Rust edge at index 1 to `16_500_000`:

```diff
-const HISTOGRAM_EDGES_NS: [u64; 5] = [8_000_000, 16_000_000, 20_000_000, 34_000_000, 50_000_000];
+const HISTOGRAM_EDGES_NS: [u64; 5] = [8_000_000, 16_500_000, 20_000_000, 34_000_000, 50_000_000];
```

```powershell
python tools/schema-drift.test.py
```

```text
FAIL present-stats histogram edges: HISTOGRAM_EDGES_NS[1]: tools/measurement-log.py:60=16000000 != crates/riptide-render/src/present_stats.rs:9=16500000
PASS memory budget caps: 8 value(s) match (tools/memory-report.py:40, crates/riptide-mem/src/budget.rs:48, crates/riptide-mem/src/budget.rs:49, crates/riptide-mem/src/budget.rs:50, crates/riptide-mem/src/budget.rs:51, crates/riptide-mem/src/budget.rs:67, crates/riptide-mem/src/budget.rs:68, crates/riptide-mem/src/budget.rs:69, crates/riptide-mem/src/budget.rs:70)
PASS memory address constants: 1 value(s) match (tools/memory-report.py:44, crates/riptide-mem/src/address.rs:13)
schema-drift: 3 constant group(s): 2 passed, 1 failed
```

Exit 1. The source was restored with
`git checkout -- crates/riptide-render/src/present_stats.rs`.

## Memory budget mismatch

A temporary edit changed the LowMemory staging cap:

```diff
-    "LowMemory": ((7 << 30) // (64 << 10), 1 << 18, 256 << 20, 1 << 21),
+    "LowMemory": ((7 << 30) // (64 << 10), 1 << 18, 257 << 20, 1 << 21),
```

```powershell
python tools/schema-drift.test.py
```

```text
PASS present-stats histogram edges: 5 value(s) match (tools/measurement-log.py:60, crates/riptide-render/src/present_stats.rs:9)
FAIL memory budget caps: LowMemory.staging_bytes: tools/memory-report.py:40=269484032 != crates/riptide-mem/src/budget.rs:69=268435456
PASS memory address constants: 1 value(s) match (tools/memory-report.py:44, crates/riptide-mem/src/address.rs:13)
schema-drift: 3 constant group(s): 2 passed, 1 failed
```

Exit 1. The source was restored with `git checkout -- tools/memory-report.py`.

## Address mismatch

A temporary edit changed the Python directory constant:

```diff
-DIRECTORY_ENTRIES = 1 << 21  # riptide_mem::MAX_PAGE_INDEX
+DIRECTORY_ENTRIES = 1 << 20  # riptide_mem::MAX_PAGE_INDEX
```

```powershell
python tools/schema-drift.test.py
```

```text
PASS present-stats histogram edges: 5 value(s) match (tools/measurement-log.py:60, crates/riptide-render/src/present_stats.rs:9)
PASS memory budget caps: 8 value(s) match (tools/memory-report.py:40, crates/riptide-mem/src/budget.rs:48, crates/riptide-mem/src/budget.rs:49, crates/riptide-mem/src/budget.rs:50, crates/riptide-mem/src/budget.rs:51, crates/riptide-mem/src/budget.rs:67, crates/riptide-mem/src/budget.rs:68, crates/riptide-mem/src/budget.rs:69, crates/riptide-mem/src/budget.rs:70)
FAIL memory address constants: DIRECTORY_ENTRIES vs MAX_PAGE_INDEX: tools/memory-report.py:44=1048576 != crates/riptide-mem/src/address.rs:13=2097152
schema-drift: 3 constant group(s): 2 passed, 1 failed
```

Exit 1. The source was restored with `git checkout -- tools/memory-report.py`.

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
