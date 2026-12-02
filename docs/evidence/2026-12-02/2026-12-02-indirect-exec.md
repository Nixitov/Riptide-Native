command: CARGO_HOME=$HOME/.cache/riptide-native/cargo RUSTUP_HOME=$HOME/.cache/riptide-native/rustup cargo +1.98.1 test --locked -p riptide-render --test indirect_exec
date: 2026-12-02
host: WSL Kali Linux; cargo 1.98.1 pinned; no title, no GPU
result: the new indirect_exec tests pass (6/6) and the full riptide-render suite is 12 unit + 10 barrier + 6 indirect_exec + 10 pso; fmt and clippy are clean.

## Indirect execution

```text
running 6 tests
test dispatch_and_mesh_keep_their_signature ... ok
test draw_indexed_reads_the_count_buffer ... ok
test draw_uses_max_count_when_there_is_no_count_buffer ... ok
test random_small_inputs_do_not_panic ... ok
test validation_errors_make_no_host_call ... ok
test zero_count_is_a_valid_host_call ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The fake host captures the signature, max count, decoded count, argument offset/bytes,
count-buffer offset/bytes. The four argument kinds are covered; the count-buffer and
max-count paths are both exercised. Every validation error creates no call.

## Full render crate

```text
Running unittests src/lib.rs
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

Running tests/barrier.rs
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

Running tests/indirect_exec.rs
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

Running tests/pso.rs
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

`cargo +1.98.1 fmt --all -- --check` clean.
`cargo +1.98.1 clippy -p riptide-render --all-targets -- -D warnings` clean.

## Scope

New `riptide-render::indirect_exec` module and tests only. No submit, no recording, no
`d3d12_xs.rs` wiring, no device. The argument records are decoded for validation only;
the fake host proves the exact call.

## Indirect edge cases (#246)

Table-driven fake-host regression cases in `tests/indirect_exec.rs`:

| Input | Expected result | Rule pinned |
| --- | --- | --- |
| Empty argument bytes, Draw stride 16, max count 1 | `Indirect(Truncated { needed: 16, have: 0 })`; no host call | `indirect::decode` requires the full stride for every requested record |
| One Draw record, max count 2 | `Indirect(Truncated { needed: 32, have: 16 })`; no host call | `indirect::decode` requires the full argument span; no partial execution |
| Draw stride 12 | `Indirect(StrideTooSmall { stride: 12, minimum: 16 })`; no host call | `Signature::validate` enforces the argument-kind minimum |
| Draw stride 17 | `Indirect(Misaligned { what: "stride" })`; no host call | `Signature::validate` enforces four-byte stride alignment |
| Empty argument bytes, Draw stride 16, count buffer value 0 | one host call with `count: Some(0)` | `decode` docs: zero records read no bytes; D3D12 ExecuteIndirect uses the count-buffer value |
| Unsupported kind 99 | `UnsupportedKind(99)` | `ArgumentKind::try_from` accepts only supported argument kinds |

The single-call host API does not represent a sequence of per-entry commands or report a
number executed before an invalid entry. Therefore the mixed valid/invalid/valid stream
case cannot be exercised without changing the API or implementation, outside this
claim's tests-only scope.
