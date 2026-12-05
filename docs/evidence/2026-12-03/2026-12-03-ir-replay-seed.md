command: cargo test -q -p riptide-cmd --test replay emits_barrier_draws_and_list_events_in_order -- --nocapture
date: 2026-12-03
host: Windows; Rust toolchain pinned by rust-toolchain.toml; no GPU; no title
result: The offline replay seed emits the barrier, draw, close, and execute events in order, and the six negative cases emit nothing.
title: Native command IR replay seed (#421)

# Native command IR replay seed (#421)

## Replay output

```sh
cargo test -q -p riptide-cmd --test replay emits_barrier_draws_and_list_events_in_order -- --nocapture
```

```text
ResourceBarrier { entry_id: 41, barrier: Transition { resource: 91, subresource: 4294967295, before: ResourceStates(1024), after: ResourceStates(2), flags: None } }
DrawIndexedInstanced(Entry { id: 41, index_count_per_instance: 3, instance_count: 1, start_index: 0, base_vertex: 0, start_instance: 0 })
DrawIndexedInstanced(Entry { id: 7, index_count_per_instance: 6, instance_count: 2, start_index: 3, base_vertex: -2, start_instance: 1 })
Close { list_id: 17 }
ExecuteCommandLists { list_id: 17 }
```

`PackSource` resolved the vertex and pixel shader entries once each.
`StateTracker` inserted the `COPY_DEST` to `INDEX_BUFFER` transition before
draw 41. Draw 7 used the same buffer and did not need another transition.
The fake sink received both draw events in list order, then `Close` and
`ExecuteCommandLists` events.

The six offline tests also check that `DuplicateId`, `Truncated`,
`ExtraEntries`, a pack miss, and a barrier failure emit no events.
The pack-miss test also checks that coverage counts for all stages stay
unchanged.

## Map to loader recording

This is deliberately a test seed, not a loader recording or a capture format.
The fixture uses synthetic shader bytes. It does not create a PSO, use a GPU,
or call the loader. `RecordedCall` is private to the loader crate. The source
locations below refer to `hle/record.rs` and `hle/submit.rs`, which were
removed in #463; they are historical references, not live modules. See
`docs/evidence/2026-12-04/2026-12-04-dead-recorder-removal.md`.

| Seed field or variant | Loader counterpart |
| --- | --- |
| `CommandList.header` | No counterpart in `hle/submit.rs`: the registry stores `Recording`, not a list envelope. |
| `CommandList.entries` | No counterpart in `hle/record.rs`: `record` takes one `RecordedCall` at a time. |
| `Header.list_id` | No counterpart in `hle/submit.rs`: the recorder uses the console list pointer and its registered host handle, not a synthetic ID. |
| `Header.entry_count` | No counterpart in `hle/submit.rs`: `Recording.calls` counts forwarded commands; `submit_x.count` counts lists. Neither is an expected entry count. |
| `Header.vertex_shader` | No counterpart in `hle/record.rs`: the test supplies a vertex shader pack key. |
| `Header.pixel_shader` | No counterpart in `hle/record.rs`: the test supplies a pixel shader pack key. |
| `Header.index_buffer` | No counterpart in `hle/record.rs`: `DrawIndexedInstanced` has no buffer field. |
| `Header.initial_index_state` | No counterpart in `hle/record.rs`: the test supplies the starting state for `StateTracker`. |
| `Entry.id` | No counterpart in `hle/record.rs`: the recorded draw has no command ID. |
| `Entry.index_count_per_instance` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced.index_count_per_instance`. |
| `Entry.instance_count` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced.instance_count`. |
| `Entry.start_index` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced.start_index`. |
| `Entry.base_vertex` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced.base_vertex`. |
| `Entry.start_instance` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced.start_instance`. |
| `HostCall::ResourceBarrier { entry_id, barrier }` | No counterpart in `hle/record.rs`: the seed tags the tracker event with a synthetic draw ID. The emitted `Transition` fields (`resource`, `subresource`, `before`, `after`, `flags`) have no counterpart there. |
| `HostCall::DrawIndexedInstanced(Entry)` | `hle/record.rs`: `RecordedCall::DrawIndexedInstanced`, with the five draw fields above and no `Entry` wrapper or ID. |
| `HostCall::Close { list_id }` | No counterpart as a recorded variant or ID field in `hle/submit.rs`. `Recorder::on_close` marks a registered console list closed. |
| `HostCall::ExecuteCommandLists { list_id }` | No counterpart as a recorded variant or ID field in `hle/submit.rs`. `Recorder::submit_x` validates a batch of console lists and calls `HostQueue::execute` with host handles. |
| `ReplayError::DuplicateId { id }`, `Truncated { expected, actual }`, `ExtraEntries { expected, actual }` | No counterpart in `hle/record.rs` or `hle/submit.rs`: these errors validate the seed envelope. |
| `ReplayError::Pack(SourceError)`, `Barrier(BarrierError)` | No counterpart in `hle/record.rs` or `hle/submit.rs`: these errors come from the pack source and barrier tracker. |

The seed IR cannot represent `DrawInstanced`, `Dispatch`, `CopyBufferRegion`,
`CopyTextureRegion`, or `ExecuteIndirect` from the removed loader decoder.

At the time of this seed, the planned loader counterpart was the removed
`hle/record.rs` decoder and the `hle/submit.rs` `Recorder`. The live loader
submit path is now `execute_lists` and `ListObject` in `d3d12_xs.rs`; the
separate recorder was removed in #463
(`docs/evidence/2026-12-04/2026-12-04-dead-recorder-removal.md`). This test
remains an offline check of validation and event order.
