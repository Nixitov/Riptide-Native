# Replay window sums

Date: 2026-12-02. Evidence for #245 and claim #257.

## Command

```sh
cargo run -p riptide-mem --example replay_xmem -- --continue-on-error \
  --window boot=0..=1 --window between=2..=4 --window ring=5..=6 \
  --window tail=7..=7 --window frame-89=89..=89 \
  crates/riptide-mem/tests/fixtures/replay-windows.events
```

## Window report

| Counter | boot | between | ring | tail | frame-89 |
|---|---:|---:|---:|---:|---:|
| `single_page_maps` | 0 | 0 | 6 | 1 | 0 |
| `pages_allocated` | 2 | 1 | 0 | 0 | 0 |
| `aliases_created` | 0 | 0 | 2 | 0 | 0 |
| `scatter_calls` | 0 | 0 | 2 | 0 | 0 |
| `scatter_aliases` | 0 | 0 | 2 | 0 | 0 |
| `scatter_nonzero_entries` | 0 | 0 | 3 | 0 | 0 |
| `scatter_zero_entries` | 0 | 0 | 3 | 0 | 0 |
| `failures` | 0 | 0 | 3 | 0 | 0 |
| `calls.XMemAlloc` | 0 | 1 | 0 | 0 | 1 |
| `calls.XMemMapPhysicalPages` | 0 | 0 | 6 | 1 | 0 |

Frames 0..=7 and frame 89 are covered by disjoint windows. Frame 90 is
after the last window, so it appears in global calls but not in a window.
The fixture also contains an event without a valid frame; it is global-only
because no frame can assign it to a window.

The ring window has two `aliases_created`: one alias is later removed, so
that cumulative event count is not the final live-alias count. The global
report has one live alias. The test compares sums only for shared event
counters, and checks the valid upper bounds for state/set fields instead.

The failed frame-6 scatter keeps its successful prefix. Its prefix alias is
counted in that call's ring window, separately from the single-page map
counters.
