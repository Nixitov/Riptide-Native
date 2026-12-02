# Offline XMem replay

Date: 2026-12-02. Evidence for #101. This checks the replay harness with synthetic
data. It does not claim parity with the external XMem trace or satisfy the N2
placement gate.

## Event format

Each line is `seq frame fn key=value...`. The parser ignores blank lines and
lines that start with `#`. Use unsigned decimal or `0x` hexadecimal integers.
Separate list items with commas and no spaces. Use `-` for an empty list.
Field order does not matter. File order is replay order; the tool does not
sort by address, sequence, or frame.

| `fn` | Fields |
|---|---|
| `XMemVirtualAlloc` | `at`, `size`, `kind`, `flags` |
| `VirtualFree` | `address`, `size`, `kind`, `return` |
| `XMemAllocatePhysicalPages`, `XMemFreePhysicalPages` | `pages` |
| `XMemMapPhysicalPages` | `address`, `n`, `pages` |
| `XMemMapPhysicalPagesScatter` | `addresses`, `n`, `pages` |
| `D3D12ConfigureVirtualMemoryX` | `page_table_pages` |
| `XMemAlloc`, `XMemFree`, `XMemGetWorkingSetStatistics` | None |

For a contiguous map, `pages=null` unmaps `n` pages. Otherwise, `n` must
equal the page list length. Scatter has one explicit address per entry
(see [ADR 0002](../../decisions/0002-memory-page-table-and-xmem-abi.md)).
Both lists must have length `n`. A scatter page of `0` or `null` unmaps
only its paired address. `pages=null` unmaps every listed address.

The converter uses the presence of `fn` to find call records. In the JSONL,
an argument named `kind` can replace the record-level `kind`. The converter
accepts the scatter address array under `addresses` or `address` and does not
infer addresses from a scalar. It writes null scatter entries as zero. The
external JSONL was not available to verify the field layout.

## Replay rules

- `XMemVirtualAlloc` uses the returned `at`, not the requested `base`. The
  model uses 64 KiB-aligned ranges. `kind & 0x1000` commits private backing;
  `kind & 0x2000` is reserve. A commit-only call can use an existing reservation.
  If there is no reservation at `at`, the replay reserves before it commits.
  The replay reads `flags` but does not apply host address selection, protection,
  GPU flags, or 2 MiB alignment rules.
- `VirtualFree` kind `0x8000` releases. Kind `0x4000` decommits. A zero size uses
  the reservation at the given base. Kind `0x8002` splits a reservation in
  replay metadata without releasing its pages. A later uncommitted allocation
  with the `0x4000` replace bit accepts the exact reserved segment and leaves
  it available for mapping. The model does not implement host placeholders.
  A null allocation result or zero free result reports `RecordedFailure`.
- Physical allocations link trace page numbers to model page numbers.
  Maps translate all supplied page numbers. Physical frees remove the link
  after the model frees the backing. The model rejects a free while the page
  has mappings. An unknown trace page reports `UnknownTracePage`.
- General heap calls are observations; the address space does not run title
  allocation hooks. D3D configuration and working-set statistics are also
  observations and do not change the device-free model.
- Strict mode returns the first parse or operation error. Continue mode
  records that error and goes to the next line. If a scatter entry fails,
  later entries in that call do not run. Earlier successful entries remain.
  The replay does not roll back model changes on error.

`Replay::new(budget)` selects the memory budget. `Replay::run(reader, mode)`
streams events from a `BufRead`. Use `Replay::space().query(address)` for
exact page state and `Replay::report()` for counters and failures. To check
intermediate states, run successive parts of the input on the same replay.

## Synthetic result

```sh
cargo run -p riptide-mem --example replay_xmem -- \
  --budget low-memory crates/riptide-mem/tests/fixtures/xmem.events
```

```text
XMem replay (local, LowMemory)
calls by function:
  D3D12ConfigureVirtualMemoryX: 1
  XMemAlloc: 1
  XMemAllocatePhysicalPages: 1
  XMemMapPhysicalPages: 3
  XMemMapPhysicalPagesScatter: 1
  XMemVirtualAlloc: 1
single-page maps: 3
unique physical pages (single-page maps): 2
live physical pages: 2
live aliases (all paths): 1
scatter calls: 1; nonzero entries: 1; zero/unmap entries: 2
failures: 0
```

Call and entry counts include all well-formed attempts, even on error.
The unique-page count includes only successful one-page contiguous maps.
Live alias counts come from `AddressSpace` and include all paths at the
end of replay. They are not the repeat count for one frame in ADR 0003.

## Optional local run

Keep both files outside the checkout. Run only on a host with memory available
for the replay. Each physical page uses 64 KiB of backing; expect about 7 GiB
for physical pages alone, plus private commits and model metadata. The
`--budget low-memory` option selects the existing 7 GiB physical pool cap and
alias cap. It does not lower the backing size or cap private commits, and it
does not make an 8 GB host sufficient. Use synthetic data on smaller hosts.

```sh
python3 tools/xmem_trace_to_events.py /path/outside/repo/xmem.jsonl \
  > /path/outside/repo/xmem.events
cargo run -p riptide-mem --example replay_xmem -- \
  --budget low-memory --continue-on-error /path/outside/repo/xmem.events
```

The real run is local and unverified here. Keep both the trace and any generated
events out of version control. Remove `--continue-on-error` to stop with a
nonzero exit status on the first failure.
