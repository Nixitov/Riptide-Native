# N4 typed command IR

Status: minimal schema implemented; draw/dispatch/copy round-trip, declared-count
rejection and duplicate-ID refusal are tested offline.

`docs/ARCHITECTURE.md` ("The command IR") makes the IR the unit of replay (N4) and live
submission (N5). It records typed commands with **resolved handles**, not guest
addresses, and it must not be fed from a translator capture. `docs/PLAN.md` (N4) repeats
that constraint; `docs/STATUS.md` records N4 as blocked on the runtime IR.

This note fixes only the part the repository can already ground: the command shape, the
recorder boundary, and the device-free round-trip. Anything that needs title-call
semantics the architecture does not document stays out (see "Excluded").

## Handles

- `ResourceId` is the runtime's resource handle (`riptide-render::barrier`).
- `PipelineId` is the runtime's resolved pipeline-state handle. The caller resolves a
  pack key or a created PSO to this id **before** handing the command to the recorder;
  `Recorder` only stores the resolved id. It performs no pack lookup and stores no
  guest address, so replay never looks up a shader pack or a title VA. The same split
  applies to `ResourceId`: the caller resolves it, the recorder stores it.
- Command ids are position-independent and unique within a recorded list. The recorder
  assigns 1, 2, 3, ...; a decoder supplies its own and replay rejects duplicates before
  emitting anything.

## Commands

| command | fields | notes |
|---|---|---|
| `Barrier` | `barrier` | carries `riptide-render`'s `Barrier` unchanged |
| `SetPipeline` | `pipeline: PipelineId` | compute or graphics state already resolved |
| `Draw` | `DrawKind::{Instanced, Indexed}` | indexed form carries the resolved `index_buffer` |
| `Dispatch` | `thread_group_count_{x,y,z}` | compute only |
| `CopyBuffer` | source/destination `ResourceId`, offsets, `byte_count` | buffer-to-buffer only |

`DrawKind::Instanced` carries `vertex_count_per_instance`, `instance_count`,
`start_vertex`, `start_instance`. `DrawKind::Indexed` adds `index_buffer`,
`index_count_per_instance`, `start_index`, `base_vertex`.

## Recorder boundary

A title call that only changes runtime state is applied to the object model and recorded
as a command only when a later frame needs to replay it. The recorder appends in call
order; it does not schedule, split lists, or insert barriers. Barriers are explicit
commands so the replay path stays deterministic; `riptide-render`'s `StateTracker` may
still compute the transitions that the recorder then stores.

`Recorder` -> `RecordedList` -> `replay` is the offline path. `RecordedList` carries the
list header (the same `Header` shape as the preflight path, including the declared
`entry_count`) and the commands. `replay` first checks the declared count against the
command count and refuses a truncated or extra list before it emits anything, then
validates the command IDs. It opens no device and touches no pack.

## Excluded until documented

The architecture does not define replay semantics for these, so they are not guessed:

- root signature, descriptor tables/heap bindings, root constants, and vertex/index
  buffer views as separate state commands;
- texture copies, texture-to-buffer copies, and subresource footprint arithmetic;
- `ExecuteIndirect`, mesh-shader dispatch, and bundle/secondary lists;
- translator captures as an input (hard constraint in ADR 0001 and N4).

A later slice may add them with evidence from a real command stream. The integration
test for the five commands above, the independent expected payload, and the
header/count refusals is in `crates/riptide-cmd/tests/replay.rs` (the `typed_*` tests).
