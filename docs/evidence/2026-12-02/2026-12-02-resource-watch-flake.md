command: CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-loader --target x86_64-pc-windows-gnu --lib hle::resource_watch::tests::a_watched_page_counts_a_direct_write -- --exact
date: 2026-12-02
host: Linux x86_64, Wine 11.23, Rust 1.98.1, x86_64-pc-windows-gnu
result: Wine treats a guard at StackBase as stack growth. The test now guards the second page of its allocation.

# Resource watch: avoid the Wine stack boundary (#242, claim #253)

## Cause

The test allocated one committed page with `VirtualAlloc`. In the failing
Wine trace, that page started at the test thread's `StackBase`. The test
armed the watch, wrote one byte, and read the counter on the same thread.
There was no `MapViewOfFile3` call or second writer to wait for.

Wine's
[`is_inside_thread_stack`](https://github.com/wine-mirror/wine/blob/wine-11.23/dlls/ntdll/unix/virtual.c#L4489-L4577)
includes `StackBase`, the exclusive upper bound of the stack. Wine handles
the guard fault as stack growth, clears the guard and retries the store
without delivering a vectored exception. Waiting cannot recover that event.

A standalone Win32 probe used `GetCurrentThreadStackLimits`, `VirtualAlloc`,
`VirtualProtect(PAGE_READWRITE | PAGE_GUARD)`, a vectored handler and one byte
store. Both cases started with protection `0x104` and ended with protection
`0x4` and stored byte `1`. The handler observed these events:

| Page | Guard events |
| --- | ---: |
| `StackBase` | 0 |
| `StackBase + 4096` | 1 (`0x80000001`, access `1` for write) |

## Fixture and runs

Both watcher tests now allocate two pages and watch only the second page.
They check that the watched address is not the current thread's `StackBase`
and release the original allocation base. The counter checks are unchanged.

On the fixed fixture, the Cargo-built direct-write test passed 100/100
isolated runs. The full loader suite passed twice, each time with 162 unit
tests, three integration tests, one example test and no ignored tests.

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-loader --target x86_64-pc-windows-gnu --lib hle::resource_watch::tests::a_watched_page_counts_a_direct_write -- --exact
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-loader --target x86_64-pc-windows-gnu
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked
```

Clippy and the locked build passed. The format check exited 0 with no output.

The isolated baseline used `rustc --test --target x86_64-pc-windows-gnu`
with `resource_watch.rs` from `0e4caac1629f8817472bbca954515a706ca0fa4b`
and the pinned `windows-sys`. The harness replaced only the reporter's
`frame_count()` dependency with a stub; the reporter does not write the
counter. It ran each iteration in a fresh Wine process:

```sh
WINEDEBUG=-all wine watcher-tests.exe hle::resource_watch::tests::a_watched_page_counts_a_direct_write --exact
```

Before: **50/50 failed** with `one write page` (`left: 0`, `right: 1`).
After: **0/100 failed** with the same harness, and both watcher tests passed
together.

## Production follow-up

The production watcher accepts caller-supplied title resource and descriptor
addresses. If a real watched page starts at the touching thread's `StackBase`,
Wine can lose that first touch in the same way. No live title occurrence was
observed in this investigation. The change does not alter production behavior.

## Acceptance run (#242)

On the pushed head `c741cc4`, 20 consecutive full loader suites under Wine passed (20 of 20; each 164 unit, 3 integration and 1 example tests, none ignored):

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all \
  cargo test -q -p riptide-loader --target x86_64-pc-windows-gnu   # run 20 times
```
