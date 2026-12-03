title: Loader title-pointer guard (#452, claim #512)
command: cargo test -p riptide-loader title_pointer && cargo test -p riptide-loader readable_wrappers && cargo test -p riptide-loader

# Loader title-pointer guard: a hostile pointer returns a named refusal

**#452, claim #512, 2026-12-03.** Offline; no game, no GPU.

## Root cause

Run 196 faulted in the loader (`run.exe+0x4d4b1`) when a title-pointer probe
received a value that was not a pointer. The slot 47/70 PSO probes already had a
local commit check, but two vtable probes still dereferenced a title-supplied
pointer before any check:

- `descriptor_heap_parts` read `(*object).vtable`, `host` and `host_start` after
  only a null check (the descriptor-heap probe behind `SetDescriptorHeaps`).
- `host_view_resource` read `(*resource).vtable` and `host` after only a null
  check (the resource-wrapper probe behind every view call).

`list_heaps` also built a slice from the title's heap-array pointer without a
range check. All three are probes: they decide whether a title value is one of
our objects, so they must refuse a hostile or stale value before reading it.

## RED: the hostile-pointer test on the old code

The test asks `descriptor_heap_parts(0x1)` and
`host_view_resource(..., 0x1)` to return `None`. On the unguarded code it
aborted in the loader:

```text
thread '...::a_hostile_title_pointer_is_refused_without_a_dereference' panicked at crates\riptide-loader\src\hle\d3d12_xs.rs:8192:12:
misaligned pointer dereference: address must be a multiple of 0x8 but is 0x1
thread caused non-unwinding panic. aborting.
process didn't exit successfully: ... (exit code: 0xc0000409, STATUS_STACK_BUFFER_OVERRUN)
```

That is the same blind dereference class as run 196, reproduced without a game.

## Fix

One guard, `title_pointer(address, len) -> Result<usize, &'static str>`, uses the
existing `desc_readable` commit/region test and names the refusal:

- `title pointer is null`
- `title pointer is outside the user range`
- `title pointer is not a readable committed range`

Every title-pointer probe now calls it before reading:

- `list_probe_slot` (slots 44/126/47/48/50/70/75): replaces the local
  `0x1_0000..USER_LIMIT && desc_readable` check.
- `list_pipeline` (slot 25 wrapper match): same replacement for its 16-word
  wrapper scan.
- `descriptor_heap_parts`: refuses and returns `None` with a named log.
- `host_view_resource`: refuses and returns `None` with a named log.
- `list_heaps`: refuses the title's heap array by name with `E_NOTIMPL` before
  `slice::from_raw_parts`.

Valid pointers take the same reads in the same order; only an unreadable value
returns early (`None` / `E_NOTIMPL`). No valid-call-order change.

## Tests

Added to `crates/riptide-loader/src/hle/d3d12_xs.rs`:

- `a_hostile_title_pointer_is_refused_without_a_dereference` — `1`,
  `0xdead_beef` and `usize::MAX` return `None` from both probes; the red run
  above is the same test on the unguarded code.
- `title_pointer_refusals_are_named` — each refusal string, plus a readable
  stack range still returns `Ok`.
- `readable_wrappers_are_still_recognized` — a valid `DescriptorHeapObject` and
  `ResourceObject` still hand back their host object.

## Commands and results

```text
cargo test -p riptide-loader title_pointer
  2 passed; 0 failed

cargo test -p riptide-loader readable_wrappers
  1 passed; 0 failed

cargo test -p riptide-loader
  lib: 241 passed; 0 failed
  static_tls: 3 passed; 0 failed
  examples/run: 1 passed; 0 failed

cargo fmt --all -- --check
  clean

cargo clippy -p riptide-loader --all-targets -- -D warnings
  clean

tools/evidence-index.ps1 -Check
  docs/evidence/INDEX.md is up to date
```

## Rules kept

- No game, no GPU test, no master push.
- No loader behavior change for valid pointers; no valid-call-order change.
- The descriptor-heap pointer carried by slot 75 stays logged, never read.
- `#88` stays open; this evidence does not claim a draw or readback.
