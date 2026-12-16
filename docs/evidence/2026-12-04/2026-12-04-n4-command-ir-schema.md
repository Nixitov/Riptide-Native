command: cargo test --locked -p riptide-cmd
date: 2026-12-04
host: WSL/Linux; Rust 1.98.1; no GPU; no title
result: The typed IR records barrier, set-pipeline, indexed draw, dispatch and buffer copy and replays them in order; 8 existing and 2 new tests pass, and clippy/rustdoc are clean.
title: N4 typed command IR schema (#581)

# N4 typed command IR schema (#581)

`crates/riptide-cmd/src/typed.rs` adds the minimal typed IR the architecture already
grounds: resolved `ResourceId`/`PipelineId` handles, position-independent command ids,
a recorder, and a replay that rejects duplicate ids before emitting. The design and its
explicit exclusions are in `docs/plans/N4-typed-command-ir.md`.

```text
$ cargo test --locked -p riptide-cmd
     Running tests/replay.rs
running 10 tests
test typed_commands_round_trip_through_the_in_memory_sink ... ok
test typed_duplicate_id_is_refused_before_any_command_is_emitted ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

$ cargo clippy --locked -p riptide-cmd --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.12s
```

The round-trip list is barrier -> set pipeline -> indexed draw -> dispatch -> buffer
copy; the replay returns the same commands in the same order. A second test feeds two
commands with id 4 and asserts `DuplicateId { id: 4 }` with zero commands emitted.

Missing fields were reported, not guessed: `docs/ARCHITECTURE.md` does not define replay
semantics for root-signature/descriptor-table/vertex-buffer state, texture copies,
`ExecuteIndirect`, or mesh dispatch, so the design note lists them as excluded until a
command stream documents them. No game data and no device are involved.
