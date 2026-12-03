command: python3 tools/triage.py --resource-watch "$log"
date: 2026-12-03
result: The synthetic log shows all three watch states and unknown; 13 tests pass.

# Resource-watch evidence triage (#436, for issue #2)

[Issue #2](https://github.com/Nixitov/Riptide-Native/issues/2) distinguishes a
watch that waits for mapping from one that arms and measures zero CPU touches.
[Run 22](../2026-12-02/2026-12-02-loader-live-22.md) shows the pending line.
[Run 34](../2026-12-02/2026-12-02-loader-live-34.md) shows the descriptor watch and
its contribution to the aggregate.

- `pending-only`: the log records a pending watch but no matching arm. The
  watch can arm on a later mapping. Pending is not a measured zero.
- `armed-with-observed-zero`: the latest observation for an armed range shows
  zero CPU read pages, write pages, and measurement failures. The tool accepts a
  matching release or a sample that reports zero for all accounted active
  watches. This does not predict later access.
- `absent`: no watch is reported for the range, with no unresolved watch
  evidence for it. This describes the supplied log, not events outside it.
- `unknown`: the log does not support one of those conclusions. For example,
  nonzero aggregate counts across multiple active watches do not identify
  which range was touched.

The tool uses file order and page-aligned ranges. It reports interval and frame
counters as separate snapshots, not as totals that it can add across samples.
It does not assign descriptor counters or copy-back counters to the 174 MiB range.
The test log is synthetic. No game data or live run was used.

## Commands

```bash
export TMPDIR=/arboretum PYTHONDONTWRITEBYTECODE=1 POWERSHELL_TELEMETRY_OPTOUT=1
set -e
log=$(mktemp "$TMPDIR/watch-triage.XXXXXX")
trap 'rm -f "$log"' EXIT
python3 -c 'import runpy; print(runpy.run_path("tools/triage.test.py")["WATCH_LOG"], end="")' > "$log"
python3 tools/triage.py --resource-watch "$log"
python3 tools/triage.test.py
legacy=docs/evidence/2026-12-02/2026-12-02-triage-redacted.log
cmp <(python3 <(git show bc433ac:tools/triage.py) "$legacy") <(python3 tools/triage.py "$legacy")
cmp <(python3 <(git show bc433ac:tools/triage.py) --json < "$legacy") <(python3 tools/triage.py --json < "$legacy")
printf 'Legacy text and stdin JSON match bc433ac.\n'
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

## Output

```text
resource watches:
  va=0x10000000 bytes=182452224: pending-only
  va=0x20000000 bytes=4096: absent
  va=0x30000000 bytes=4096: armed-with-observed-zero
  va=0x40000000 bytes=10485760: unknown
resource-watch aggregates (all active watches, including descriptors):
  line=8 interval=1s watched=1 cpu_read_pages=0 cpu_write_pages=0 read_bytes=0 write_bytes=0 tail_read_pages=0 tail_write_pages=0 uploads=0 upload_bytes=0 copybacks=0 copyback_bytes=0 copyback_reason=no-read-observed maps=0 gpu_writes=0 failures=0 page=4096 first_touch=per-page
  line=11 interval=1s watched=2 cpu_read_pages=0 cpu_write_pages=2560 read_bytes=0 write_bytes=10485760 tail_read_pages=0 tail_write_pages=0 uploads=0 upload_bytes=0 copybacks=0 copyback_bytes=0 copyback_reason=no-read-observed maps=0 gpu_writes=0 failures=0 page=4096 first_touch=per-page
.............
----------------------------------------------------------------------
Ran 13 tests in 0.405s

OK
Legacy text and stdin JSON match bc433ac.
wrote docs/evidence/INDEX.md (181 entries; 0 missing dates)
docs/evidence/INDEX.md is up to date
```
