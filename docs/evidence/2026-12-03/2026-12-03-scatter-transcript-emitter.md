command: cargo run -q -p riptide-mem --example replay_xmem -- --transcript EVENTS

# Offline XMem scatter transcript emitter

Refs #434 and #435. `--transcript` appends a scatter section after the
unchanged one-page section. It records only fully successful scatter calls,
in application order, including repeated addresses, empty calls and
zero/unmap entries. A failed scatter call can leave an applied prefix in memory,
but it does not produce a transcript line. Replay counters still report
attempts, not just the calls in the transcript.

The external trace was not available. This synthetic run does not verify the
documented real totals: 909 calls (1 boot, 908 world), 75,822 non-zero entries
and 40,793 zero/unmap entries. With a local copy of the trace, keep the trace
and both generated files out of version control:

```sh
python3 tools/xmem_trace_to_events.py "$trace" > "$events"
cargo run -q -p riptide-mem --example replay_xmem -- \
  --budget low-memory --continue-on-error --transcript "$events" > "$transcript"
python3 tools/xmem-replay-parity.py --scatter "$trace" "$transcript"
```

## Synthetic round-trip

```sh
export TMPDIR=/arboretum CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR=/arboretum/riptide-sctran-target CARGO_BUILD_JOBS=2
export PYTHONDONTWRITEBYTECODE=1
fixture="$CARGO_TARGET_DIR/scatter-evidence"
mkdir -p "$fixture"
cat > "$fixture/trace.jsonl" <<'EOF'
{"fn":"XMemVirtualAlloc","seq":1,"frame":0,"at":"0x10000","size":"0x30000","kind":"0x2000","flags":0}
{"fn":"XMemAllocatePhysicalPages","seq":2,"frame":0,"pages":[32,48]}
{"fn":"XMemMapPhysicalPages","seq":3,"frame":0,"address":"0x10000","n":1,"pages":[32]}
{"fn":"XMemMapPhysicalPagesScatter","seq":9,"frame":0,"addresses":["0x30000","0x10000","0x30000"],"n":3,"pages":[32,null,48]}
{"fn":"XMemMapPhysicalPagesScatter","seq":6,"frame":89,"addresses":[],"n":0,"pages":[]}
{"fn":"XMemMapPhysicalPagesScatter","seq":4,"frame":89,"addresses":["0x30000","0x20000"],"n":2,"pages":null}
EOF
python3 tools/xmem_trace_to_events.py "$fixture/trace.jsonl" > "$fixture/trace.events"
```

On the starting revision (`2cbfd19`), the following commands gave
`transcript is missing the applied scatter map section` and checker exit 2:

```sh
cargo run -q -p riptide-mem --example replay_xmem -- --transcript "$fixture/trace.events" > "$fixture/baseline.txt"
python3 tools/xmem-replay-parity.py --scatter "$fixture/trace.jsonl" "$fixture/baseline.txt"
```

On the final code, all three `cmp` checks exited 0 with no output. The
repeated transcript was byte-identical, the output before the new scatter
header matched the baseline, and the counters matched the run without
`--transcript`.

```sh
cargo run -q -p riptide-mem --example replay_xmem -- --transcript "$fixture/trace.events" > "$fixture/transcript.txt"
cargo run -q -p riptide-mem --example replay_xmem -- --transcript "$fixture/trace.events" > "$fixture/repeated.txt"
cargo run -q -p riptide-mem --example replay_xmem -- "$fixture/trace.events" > "$fixture/no-transcript.txt"
cmp "$fixture/transcript.txt" "$fixture/repeated.txt"
sed '/^applied scatter map transcript/,$d' "$fixture/transcript.txt" | cmp "$fixture/baseline.txt" -
sed '/^applied one-page map transcript/,$d' "$fixture/transcript.txt" | cmp "$fixture/no-transcript.txt" -
sed -n '/^applied one-page map transcript/,$p' "$fixture/transcript.txt"
python3 tools/xmem-replay-parity.py "$fixture/trace.jsonl" "$fixture/transcript.txt"
printf 'one-page exit: %s\n' "$?"
python3 tools/xmem-replay-parity.py --scatter "$fixture/trace.jsonl" "$fixture/transcript.txt"
printf 'scatter exact exit: %s\n' "$?"
sed 's/^9 0 0x30000 32 0x10000 0 0x30000 48$/9 0 0x30000 32 0x30000 48 0x10000 0/' "$fixture/transcript.txt" > "$fixture/permutation.txt"
status=0
python3 tools/xmem-replay-parity.py --scatter "$fixture/trace.jsonl" "$fixture/permutation.txt" || status=$?
printf 'scatter permutation exit: %s\n' "$status"
test "$status" -eq 1
```

```text
applied one-page map transcript (seq frame VA trace-page):
3 0 0x10000 32
applied scatter map transcript (seq frame [VA trace-page]...):
9 0 0x30000 32 0x10000 0 0x30000 48
6 89
4 89 0x30000 0 0x20000 0
parity: 1 applied one-page map rows
one-page exit: 0
trace: 3 scatter calls (1 boot, 2 world); 2 non-zero entries, 3 zero/unmap entries
replay: 3 scatter calls (1 boot, 2 world); 2 non-zero entries, 3 zero/unmap entries
parity: 3 applied scatter calls
scatter exact exit: 0
trace: 3 scatter calls (1 boot, 2 world); 2 non-zero entries, 3 zero/unmap entries
replay: 3 scatter calls (1 boot, 2 world); 2 non-zero entries, 3 zero/unmap entries
scatter call 1 (seq=9 frame=0), entry 2: expected VA=0x10000 trace-page=0; actual VA=0x30000 trace-page=48
scatter permutation exit: 1
```

## Offline gates

```sh
cargo test -q -p riptide-mem
cargo clippy -q -p riptide-mem --all-targets -- -D warnings
cargo clippy -q --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked -q
python3 tools/xmem-replay-parity.test.py
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

All commands exited 0. The Rust tests passed: 72 tests, none failed or
ignored. Both Clippy commands, format check and build produced no output.

```text
...........
----------------------------------------------------------------------
Ran 11 tests in 0.204s

OK
wrote docs/evidence/INDEX.md (180 entries; 0 missing dates)
docs/evidence/INDEX.md is up to date
```
