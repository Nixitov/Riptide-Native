# Synthetic N2 ring replay

Date: 2026-12-02. Evidence for #115 and claim #119.

`crates/riptide-mem/tests/ring_replay.rs` generates event lines in memory and
runs them through `riptide_mem::replay` in strict mode. Both shapes start at
`0xe1fe00000`. The full shape ends at `0xead110000` (last page start).
Its 36,146 pages of 64 KiB give 2,368,864,256 bytes (2,259.125 MiB).
This agrees with the table in ADR 0003 and the analyzer output, not the
2,366,864,256-byte figure in their prose. The counts agree:
6,345 physical pages plus 29,801 aliases give 36,146 maps.

The test emits single-page maps from high to low, but swaps the first two
alias calls. The final layout repeats the physical pool. The test queries
the state after the first pass and checks every final mapping and both
boundaries. The scaled negative tests check that an incorrect alias count
gives `RingMismatch::Count` and that an unallocated page gives
`UnknownTracePage`. The latter replays a single batch and queries the state
left at the failure: the earlier high pages are mapped and the later low
pages are still reserved. Sorting the maps by address in either direction
would change that state.

## Local measurements

Single successful replays of each shape under GNU `time` on Linux x86-64.
The debug executable's wall time and peak resident set size (RSS) exclude compilation.

| Shape | Maps | Physical pages | Aliases | Wall time | Peak RSS |
|---|---:|---:|---:|---:|---:|
| Scaled | 361 | 63 | 298 | 0.00 s (timer resolution) | 3,924 KiB |
| Full | 36,146 | 6,345 | 29,801 | 0.15 s | 61,776 KiB |

Aliases are 82.5% of maps in the scaled shape and 82.4% in the full shape.
The full test runs by default. The scaled shape is used only for negative
tests. The model allocates 396.5625 MiB of zeroed backing for the full
shape. The test does not touch those bytes, so the observed RSS is not a
limit for other hosts or allocators.

## Verification

RED: `cargo test -p riptide-mem --test ring_replay wrong_alias_expectation_reports_a_named_mismatch -- --exact`
failed because the check returned `Ok(())` instead of the named count
mismatch (expected 299 aliases, got 298). GREEN: the same test passed with
the count check in place.

Checks passed on base `b35e3df`:

```sh
cargo test -p riptide-mem
cargo clippy -p riptide-mem --all-targets -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked
```

No parity with the external XMem trace is claimed. The test does not use
real trace or title data, reproduce the trace order or reuse distribution,
or cover the boot and scatter calls. It does not satisfy the N2 live
placement gate or show temporal reuse.
