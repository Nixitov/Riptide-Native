# Opt-in applied ring-map transcript

Date: 2026-12-02. Evidence for #310 and claim #315.

## Behavior

`Replay::with_transcript()` enables an ordered list of successfully applied
contiguous one-page maps. Each record is `(seq, frame, VA, trace-page)`.
Recording occurs only after the apply path maps the page. Failed map attempts
are absent. Scatter maps remain separate and do not enter the transcript.
Without the builder opt-in the transcript stays empty, and the example prints
no transcript section.

Use `replay_xmem --transcript <events-file>` to print the ordered records.
The header labels each output column: `seq frame VA trace-page`.

## Synthetic tests

`crates/riptide-mem/tests/replay_transcript.rs` checks that two input orders
with the same map counts and final mappings have different transcript
sequences. It also checks that a failed map is absent and that recording is
disabled by default. All event data is synthetic.

## Verification

Commands and results:

```sh
CARGO_TARGET_DIR=/arboretum/riptide-transcript-target cargo test -p riptide-mem
CARGO_TARGET_DIR=/arboretum/riptide-transcript-target cargo clippy -p riptide-mem --all-targets -- -D warnings
CARGO_TARGET_DIR=/arboretum/riptide-transcript-target cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
CARGO_TARGET_DIR=/arboretum/riptide-transcript-target cargo fmt --all -- --check
CARGO_TARGET_DIR=/arboretum/riptide-transcript-target cargo build --locked
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

All commands passed. The focused transcript test target passed all three tests.
This evidence does not claim parity with an external XMem trace or satisfy
the N2 live placement gate.
