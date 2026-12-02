# XMem replay frame windows

Date: 2026-12-02. Evidence for #132 and claim #133.

## Counting rules

`Replay::with_windows(budget, windows)` takes named, inclusive frame ranges.
Each event counts in every matching window. Reversed ranges and ranges with
no matching events report zero. A repeated name returns an error that gives
the name. Windows do not change global totals or the order of the events.
Replay applies every event in file order, even outside the selected windows.

- Calls by function include well-formed attempts. `single_page_maps` counts
  non-null, one-page contiguous map attempts. Both counts include failures.
- `pages_allocated` counts pages from successful explicit physical
  allocations. `first_mapped_pages` counts trace pages at their first
  successful one-page contiguous map in the full replay. Earlier allocations,
  multi-page maps, and scatter do not count as first maps.
- `aliases_created` counts new aliases from successful one-page contiguous
  maps. A new mapping is an alias if the physical page already has another
  live mapping. An unchanged binding does not count. Unmaps do not subtract
  from the count.
- Scatter has separate call, nonzero entry, zero/unmap entry, and alias
  counts. The call and entry counts include all well-formed attempts.
  `scatter_aliases` counts only new aliases, including those from the
  successful prefix of a failed scatter call.
- A failed operation or malformed line with a valid frame counts as a
  window failure in either replay mode. A line without a valid frame
  cannot count in a window. Global failure handling is unchanged.

`WindowExpectation::check(&report)` checks the counts for one window.
It reports each difference with the window name, field, expected value,
and actual value. An absent function counter is zero.

## Synthetic result

```sh
cargo run -p riptide-mem --example replay_xmem -- --continue-on-error \
  --window boot=0..=0 --window ring=5..=5 --window scatter=6..=6 \
  --window empty=4..=4 crates/riptide-mem/tests/fixtures/replay-windows.events
```

The example prints tables in window name order and function rows in
function name order. Selected rows from this run:

| Counter | Boot 0..=0 | Empty 4..=4 | Ring 5..=5 | Scatter 6..=6 |
|---|---:|---:|---:|---:|
| `single_page_maps` | 0 | 0 | 6 | 0 |
| `first_mapped_pages` | 0 | 0 | 2 | 0 |
| `pages_allocated` | 2 | 0 | 0 | 0 |
| `aliases_created` | 0 | 0 | 2 | 0 |
| `scatter_calls` | 0 | 0 | 0 | 2 |
| `scatter_aliases` | 0 | 0 | 0 | 2 |
| `scatter_nonzero_entries` | 0 | 0 | 0 | 3 |
| `scatter_zero_entries` | 0 | 0 | 0 | 3 |
| `failures` | 0 | 0 | 1 | 2 |
| `calls.XMemAllocatePhysicalPages` | 1 | 0 | 0 | 0 |
| `calls.XMemMapPhysicalPages` | 0 | 0 | 6 | 0 |
| `calls.XMemMapPhysicalPagesScatter` | 0 | 0 | 0 | 2 |

The fixture puts a frame-6 scatter call before a frame-5 remap of the same
address. The final address state confirms that replay did not sort by frame.
Global totals match a replay without any windows: seven single-page map
attempts, two unique pages in successful single-page maps, two live physical
pages, one live alias, two scatter calls, and four failures.

## Verification

RED: the window regression, expectation check, and example parser tests
did not compile before their APIs existed. The example also rejected
`--window` before the option was added. GREEN: the regression tests and
example parser test pass, and the command above prints the window tables.

These checks passed:

```sh
cargo test -p riptide-mem
cargo test -p riptide-mem --example replay_xmem
cargo clippy -p riptide-mem --all-targets -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

The test uses only synthetic events. It does not establish parity with the
external XMem trace or satisfy the N2 live placement gate.
