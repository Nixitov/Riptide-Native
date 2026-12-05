command: cargo test -p riptide-loader
date: 2026-12-04
host: Windows 11 Pro 10.0.26200; Rust 1.98.1 x86_64-pc-windows-msvc; no GPU; no title
result: Direct hostile-pointer tests call list_heaps, list_pipeline and list_probe_slot, assert the shared guard's named refusal, no fault and no host call, and capture the named lines; 262 loader library tests pass (up from 259).
title: Direct hostile-pointer coverage for the loader probes (#521, claim #709)

# Direct hostile-pointer coverage for the loader probes (#521, claim #709)

`list_heaps`, `list_pipeline` and `list_probe_slot` already sent title-supplied
values through `title_pointer`, but two of them dropped the guard's named
reason:

- `list_heaps` logged `refused: {reason}` for the heap array. Its direct test is
  new coverage; production logging did not change.
- `list_pipeline` scanned only when the wrapper pointer was readable and then
  logged the generic "not a registered host pipeline" line, losing why the
  pointer was refused.
- `list_probe_slot` skipped an unreadable argument silently.

The slice is test and logging only. A successful guard check takes the same
reads, in the same order, and reaches the same host call. Refusals still return
`E_NOTIMPL`; no vtable slot, ABI, valid-pointer path or host-call order changed.

## Changes

`crates/riptide-loader/src/hle/d3d12_xs.rs`:

- `list_pipeline`: keeps `title_pointer`'s `Err` and logs
  `D3D12-LIST SetPipelineState pso=... refused: <reason>; <n> host PSO fields in its first 16 words from=<caller> -> E_NOTIMPL`
  when the wrapper is not readable. A readable but unregistered wrapper keeps
  the existing "not a registered host pipeline" line.
- `list_probe_slot`: logs
  `D3D12-LIST probe slot=<slot> arg=<a|b>=<value> refused: <reason>` for each
  non-null argument the shared guard refuses, then skips that read as before.
  A null argument keeps the old silent skip; it is an absent value, not a
  hostile pointer.
- Tests: three direct tests call the probes with a non-pointer (`0x1`; `usize::MAX`
  for the second probe argument). Each supplies a non-null fake host whose
  recorded calls must stay at zero; each test then calls its fake slot once as a
  positive control, so the zero is not vacuous. A child
  process with `--nocapture` captures `stderr` so the exact named line is
  asserted. The child-capture pattern is the same one
  `hle::dstorage::tests::bcpack_requests_and_table_errors` uses.

The new tests are:

- `hle::d3d12_xs::tests::list_heaps_refuses_a_hostile_pointer_by_name_without_a_host_call`
- `hle::d3d12_xs::tests::list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call`
- `hle::d3d12_xs::tests::list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call`

## RED

This RED run already contained the three new tests and the old logging, so it
ran 262 library tests; the standalone before/after counts below compare against
the base commit, before any new test existed. The two tests that assert a named
line failed with the generic or missing text (the heap test already passed
because #516 added its named line):

```text
test hle::d3d12_xs::tests::list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call ... FAILED
D3D12-LIST probe slot=47 this=0x8de71fe940 a=0x1 b=0xffffffffffffffff c=0x0 d=0x0 e=0x0 f=0x0 a_pso=false b_pso=false from=0x0

test hle::d3d12_xs::tests::list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call ... FAILED
D3D12-LIST SetPipelineState pso=0x1 is not a registered host pipeline and has 0 host PSO fields in its first 16 words from=0x0 -> E_NOTIMPL

test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 258 filtered out
```

## GREEN

```text
$ cargo test -p riptide-loader hostile
running 4 tests
test hle::d3d12_xs::allocator_callback_tests::a_hostile_title_pointer_is_refused_without_a_dereference ... ok
test hle::d3d12_xs::tests::list_heaps_refuses_a_hostile_pointer_by_name_without_a_host_call ... ok
test hle::d3d12_xs::tests::list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call ... ok
test hle::d3d12_xs::tests::list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 258 filtered out
```

Captured named lines from the child runs (`--nocapture`):

```text
D3D12-LIST SetDescriptorHeaps heaps=0x1 count=1 refused: title pointer is outside the user range -> E_NOTIMPL
D3D12-LIST SetPipelineState pso=0x1 refused: title pointer is outside the user range; 0 host PSO fields in its first 16 words from=0x0 -> E_NOTIMPL
D3D12-LIST probe slot=47 arg=a=0x1 refused: title pointer is outside the user range
D3D12-LIST probe slot=47 arg=b=0xffffffffffffffff refused: title pointer is outside the user range
```

The unchanged valid-path guard tests still pass:
`hle::d3d12_xs::allocator_callback_tests::readable_wrappers_are_still_recognized`
and
`hle::d3d12_xs::allocator_callback_tests::title_pointer_refusals_are_named`.

## Test counts

Before: `cargo test -p riptide-loader` ran 259 library tests, 3 `static_tls`
tests and 1 `examples/run` test (263 total, 0 failed).

After: 262 library tests, 3 `static_tls` tests and 1 `examples/run` test
(266 total, 0 failed). The three added tests are the direct probe tests.

```text
$ cargo test -p riptide-loader
test result: ok. 262 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

## Gates

```text
$ cargo fmt --all -- --check
(no output; clean)

$ cargo clippy -p riptide-loader --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.66s

$ C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date
```

## Rules kept

- One title instance was not needed and not launched; no game data, no GPU.
- No vtable slot, ABI, valid-pointer read, or host-call order changed.
- `list_heaps` keeps the named line added by #516; #521 requested the direct
  test and the other two probes now keep their guard reason too.
- #521 stays open until the PR lands; #88 and the other claims are untouched.
