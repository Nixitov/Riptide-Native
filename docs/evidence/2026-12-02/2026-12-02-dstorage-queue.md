# DirectStorage queue and status: offline evidence

Date: 2026-12-02. Claim #19, slice 1 of #4. Base: `ed85783`.
No title or title files were used. Windows CI has not run on this branch.

## ABI and scope

All `dstorage.rs:<lines>` references below are to the reference translator.

| Object | Slots implemented in this slice | Reference |
| --- | --- | --- |
| Factory | 5 `CreateStatusArray`, 10 `CreateQueue` | `dstorage.rs:164-231, 261-278` |
| File | 1 `AddRef` and 2 `Release` retained; reads retain the underlying host file | `dstorage.rs:69-102, 120-162, 487-496` |
| Queue | 1 `AddRef`, 2 `Release`, 3 `EnqueueRequest`, 4 `EnqueueStatus`, 6 `Submit`, 8 `Close` | `dstorage.rs:69-102, 1503-1533, 1594-1617, 2009-2024` |
| Status array | 1 `AddRef`, 2 `Release`, 3 `IsComplete`, 4 `GetHResult` | `dstorage.rs:69-102, 509-547` |

The factory export still rejects an unknown factory IID with `E_NOINTERFACE`.
Factory slots 5 and 10 accept any IID, including null, because the reference
does not check these IIDs. The slot log records each distinct IID and its
first caller. No queue or status IID was inferred from the PC interface.
There is no status `Reset` slot. Queue fence signal, cancellation by tag,
error event, error record and query remain named failures.

The request is `0x48` bytes (`dstorage.rs:1218-1249`). Options zero and bit
0 select raw and zlib file reads into CPU memory. Unsupported BCPack, page
or GPU destinations, memory sources, and unknown option bits fail with
`E_NOTIMPL`. The request log records each unsupported kind once at enqueue.
This slice does not implement GPU resource destinations or read BCPack tables.

`Submit` sends pending commands to one FIFO worker. A status marker reports
the first error since the previous marker, even across `Submit` calls. A
release store publishes the result after the destination writes; status reads
use an acquire load. Short reads report `END_OF_FILE` (`0x80070026`). Invalid
zlib streams or insufficient output space report `INVALID_DATA` (`0x8007000d`).
The implementation uses `zlib-rs` 0.6.9 (Zlib license), the same crate as
`dstorage.rs:1682-1727`.

`Close` waits for submitted and pending commands to finish. Final `Release`
instead cancels commands that were never submitted and waits for submitted
commands. No commands start implicitly at a capacity threshold. Queue
capacity, priorities, lanes, staging limits and stream instrumentation do
not affect this slice.

## RED and GREEN

Tests run through the console vtable with synthetic files in the Wine test
process's temporary directory. The raw request test passes a descriptor
encoded by offset, not a Rust `Request` instance.

```text
RED (offset read, before the queue implementation):
MISSING-DSTORAGE CreateQueue from unknown -> failure
assertion `left == right` failed: CreateQueue at factory slot 10
  left: -2147467263 (E_NOTIMPL)
 right: 0
test result: FAILED. 0 passed; 1 failed

GREEN (same test): test result: ok. 1 passed; 0 failed

RED (before zlib decoding):
zlib_read_inflates_into_cpu_memory: E_NOTIMPL instead of S_OK
an_invalid_zlib_stream_and_a_short_destination_fail_without_writing:
  E_NOTIMPL instead of INVALID_DATA
test result: FAILED. 11 passed; 2 failed

GREEN (all DirectStorage tests): test result: ok. 14 passed; 0 failed
```

The named-failure test run with `--nocapture --test-threads=1` printed one
line each for `BCPack kind=0x1`, `Page/GPU destination kind=0x200000`,
`Memory source kind=0x400000`, and `Unsupported request options kind=0x20`.
The caller is `unknown` in these tests because no title module is loaded.

## Final checks

Rust 1.98.1. Environment:
`CARGO_TARGET_DIR=/arboretum/riptide-dstorage-target`,
`CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine`, `WINEDEBUG=-all`.

- `cargo test -p riptide-loader --target x86_64-pc-windows-gnu`: 105 passed,
  0 failed; no skips, including both resource-watch tests.
- `cargo test -p riptide-loader --target x86_64-pc-windows-gnu hle::dstorage`:
  five consecutive runs; 14 passed and 0 failed on each run.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  passed.
- `cargo fmt --all -- --check`: passed.
- `cargo build --locked --target x86_64-pc-windows-gnu`: passed.
