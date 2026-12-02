# Offline present-interval statistics

Refs #120 and #116. The tests use synthetic timestamps only. They do not use a
device, GPU, swapchain, or title data. The swapchain and renderer are unchanged
except for the public module declaration.

## Measurement

`PresentStats::record` takes host timestamps in nanoseconds from one monotonic
origin. Record only accepted presents. These are host submission times, not
scanout times or requested sync intervals. Equal timestamps produce a zero
interval. A timestamp earlier than the last accepted one does not change the
record.

`PresentStats::summary` uses the nearest-rank rule on intervals sorted shortest
first. For percentile `p` and `n` intervals, take the value at one-based rank
`ceil(p * n / 100)`. The p10 is on the fast side and the p90 is on the slow side.
Neither is an FPS percentile. The mean rounds down to a whole nanosecond.
`Empty` and `SingleSample` distinguish the two cases with no intervals.

Histogram counts are in ascending bucket order: `[0, 8)`, `[8, 16)`, `[16, 20)`,
`[20, 34)`, `[34, 50)`, and `50` or more, all in milliseconds.

Example for intervals of 30, 0, and 2 milliseconds in recording order:

```text
present_stats intervals=3 min_ns=0 p10_ns=0 p50_ns=2000000 p90_ns=30000000 max_ns=30000000 mean_ns=10666666 histogram=[2,0,0,1,0,0]
```

## Verification

Rust 1.98.1 on Linux, with `CARGO_TARGET_DIR=/arboretum/riptide-pstats-target`.
The final checks used upstream base `b35e3df`.

- RED: `cargo test -p riptide-render --test present_stats` exited 101 with E0432
  before the module existed. The same command exited 101 with E0599 after the
  next tests required `timestamps_ns` and `Display`, before those APIs existed.
- GREEN: `cargo test -p riptide-render` passed 48 tests, including four new
  tests. They check odd and even interval counts, all histogram boundaries,
  duplicate timestamps, named errors, and the exact summary line.
- `cargo clippy -p riptide-render --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
  passed. This was a cross-target check, not a Windows runtime test.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.
