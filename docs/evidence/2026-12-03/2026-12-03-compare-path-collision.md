command: `TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-collide-target CARGO_NET_OFFLINE=true cargo test -q -p riptide-render --test frame_compare_cli`
date: 2026-12-03
host: WSL/Linux; offline Cargo; synthetic raw RGBA frames; no GPU
result: Frame comparison rejects JSON and diff paths that collide with either input, and rejects output aliases with redundant separators and trailing separators. Refused runs return exit status 2 before writing, and input bytes remain unchanged. A valid run writes both outputs.

# Frame compare output path collision checks (#489)

The CLI now canonicalizes output and input paths before comparison or output. It checks both outputs against both inputs and checks JSON against diff. The regression test uses real files in Cargo's test temporary directory.

```text
cargo test -q -p riptide-render --test frame_compare_cli
```
