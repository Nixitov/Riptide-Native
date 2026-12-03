# Issue #52: the trace-registration bridge is gated, the native path is default

command: `cargo test -p riptide-loader` in the `feat/52-int3-removal` worktree
date: 2026-12-03
host: Windows x86_64, Rust 1.98.1, MSVC toolchain; no game and no GPU run
result: 242 tests pass. The default path installs no `int3` at `0x5c8f990`;
`RIPTIDE_TRACE_BRIDGE=1` restores the ADR 0023 bridge for A/B evidence.

## What changed

- New `riptide_loader::trace` module:
  - `TRACE_REGISTER_RVA = 0x5c8f990` and `TRACE_CALLBACK_RVA = 0x56a2a60`.
  - `TraceRegistration::{Native, Bridge}` and `registration_from`.
  - `installs_bridge` and `is_title_trace_callback`.
- `RIPTIDE_TRACE_BRIDGE` gate:
  - unset, `0`, `off`, `native`, or an unknown value selects `Native`;
  - `1`, `on`, or `bridge` selects `Bridge`;
  - an unknown value is native, so a typo cannot install a trap.
- `examples/run.rs` installs the `0x5c8f990` `int3` only for `Bridge`.
  The `0x56a2a60` filter hook stays available for observation in both paths.
  The `0x31d50` phase guard still needs `RIPTIDE_PHASE_PROBE`.
- The bridge dispatch still uses `xmem::map_pool_range` with the same
  callback, the same chain record, and the same 64 KiB cursor loop. The only
  change is the predicate, now `trace::is_title_trace_callback`.

The gate log line is explicit:

```text
HOOK trace-registration native: no int3 at <base+0x5c8f990>; the title registers and dispatches its callback
HOOK installed filter rvas=<base+0x5c8f990>/<base+0x56a2a60> phase_probe=false registration=Native
```

## Tests

`cargo test -p riptide-loader`: 237 library, 3 static TLS, 2 example tests.
`cargo clippy -p riptide-loader --all-targets -- -D warnings`: clean.
`cargo fmt --all -- --check`: clean.

The new tests are written first and were watched fail before the code:

- `trace::tests::the_default_registration_path_leaves_the_int3_out`
- `trace::tests::the_bridge_is_opt_in`
- `trace::tests::an_explicit_native_value_is_native`
- `trace::tests::an_unknown_value_falls_back_to_native`
- `trace::tests::only_the_title_trace_callback_is_bridged`
- `trace::tests::the_registration_rvas_are_the_measured_ones`
- `windows_impl::tests::the_gate_controls_only_the_registration_hook`

## Why the native dispatch is not implemented here

The title reaches its registration when the gate is `Native`, but the loader
cannot yet know that the registration happened, and cannot invoke it through
the real mapping path. The missing piece is the live title state:

1. `0x5c8f990` stores `(callback, range, object)` in a global list and jumps to
   `0x4deb500`. The list address and record layout are not named in the
   repository.
2. The deferred callback `0x56a2a60` is a pool mapping/commit callback. Our
   port reserves the `0x89700000` 0x283 pool as one flat region, so no 64 MiB
   pool block map happens after registration. ADR 0023 records that the title
   makes no XMem mapping call between registration and the assert.
3. Without the live title, a dispatcher would have to guess the list layout or
   write `title+0x75e6ff0` directly. Both are forbidden by ADR 0021 and the
   no-fake rule.

The branch therefore removes the default trap and preserves the old bridge
behind the gate; it does not claim the native callback was observed.

## What the live session must verify

Run one bounded instance with the lock held, no other live run:

1. `RIPTIDE_TRACE_WATCH=1` and no `RIPTIDE_TRACE_BRIDGE` (or `=0`).
   Check the `HOOK trace-registration native` line and the absence of any
   `HOOK filter-register` line.
2. If the title's own registration dispatches `0x56a2a60`:
   - `HOOK filter` appears for the callback;
   - `TRACE-WATCH title+0x75e6ff0` becomes nonzero;
   - no `BREAKPOINT span` and no `+0x247af2d`.
3. If the callback does not fire, record the first wall and the registration
   arguments (`rcx`, `rdx`, `r8`) at `0x5c8f990`. That run names the missing
   list/mapping link; do not force the global.
4. A/B check with `RIPTIDE_TRACE_BRIDGE=1`: the bridge still runs 1024
   callbacks, the global is nonzero, and the trace wall stays passed.

Only the A/B run is expected to pass today. The native run is the experiment
that decides whether the bridge can be deleted at all.
