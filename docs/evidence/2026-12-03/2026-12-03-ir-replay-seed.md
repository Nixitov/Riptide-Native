# Native command IR replay seed (#421)

```text
cargo test -q -p riptide-cmd --test replay replays_in_order_and_submits_the_closed_list -- --nocapture
ResourceBarrier { entry_id: 41, barrier: Transition { resource: 91, subresource: 4294967295, before: ResourceStates(1024), after: ResourceStates(2), flags: None } }
DrawIndexedInstanced(Entry { id: 41, index_count_per_instance: 3, instance_count: 1, start_index: 0, base_vertex: 0, start_instance: 0 })
DrawIndexedInstanced(Entry { id: 7, index_count_per_instance: 6, instance_count: 2, start_index: 3, base_vertex: -2, start_instance: 1 })
Close { list_id: 17 }
ExecuteCommandLists { list_id: 17 }
```

`PackSource` resolved the vertex and pixel shader entries once each.
`StateTracker` inserted the `COPY_DEST` to `INDEX_BUFFER` transition before
draw 41. Draw 7 used the same buffer and did not need another transition.
The fake sink recorded both draws in list order, then close and submit.

The six offline tests also check that `DuplicateId`, `Truncated`,
`ExtraEntries`, a pack miss, and a barrier failure emit no host calls.
The fixture uses synthetic shader bytes. It does not create a PSO, use a GPU,
or call the loader.
