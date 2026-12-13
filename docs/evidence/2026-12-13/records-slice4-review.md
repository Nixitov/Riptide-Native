# Slice 4 adversarial review: can the GPU still read a cell that changes, or a freed descriptor?

- date: 2026-12-13
- branch: `research/483-pso-gap` @ `fd899e47`
- reviewed: `923fbd6a` ("descriptor records slice 4") and its parents `d845da52..fd899e47`
- method: static reading only. **No game run, no build, no GPU.** Line numbers are as of `fd899e47`
  unless a commit is named. Labels: **confirmed** = read in the code at the cited line;
  **probable** = follows from confirmed code and the recorded evidence; **hypothesis** = unmeasured.
- the claim under review: "`write_record_cell` refuses a write it cannot prove unread", "the
  window ring is recycled only when unread", "RTV/DSV need no window".

## 0. The frame this review is judged in

`execute_lists` blocks in `wait_for_submit` (`d3d12_xs.rs:22745`) until its own fence signs, so
a single-threaded title cannot race its own GPU work: by the time the CPU writes a cell again,
the submission that read it has completed. Every hazard below therefore needs a **second
thread** recording (or a second queue submitting) while one submission is in flight, which is
the incident's own condition (`2026-12-13-descriptor-records-slice-4.md` §5.1) and the title's
`vq_*` worker sites. That is not a small set: the title records lists on workers.

The second precondition is that a **writer other than `write_record_cell`** changes the cell.
Slice 4 guards exactly one writer. Everything below is about the others, and about the three
places where the window machinery itself is wrong.

## 1. Findings, ranked by GPU-hang risk

### F1 (confirmed, highest): the guard covers only record cells, so most in-place writers are unguarded

`resolve_record_cell` names the cell against the list **only when the title cell decodes as one
of our records** (`d3d12_xs.rs:6964-6980`; the `NotOurs` return skips the `note_reference`). Every
other cell a bind reads is named by nothing, so `cell_unread` returns true for it and every
writer below commits in place while a cross-thread list may read it. All are reachable with
`RIPTIDE_DESC_RECORDS=1` (which forces `RIPTIDE_DESC_WINDOW=0`, `:6687`), and all are the
demonstrated mechanism (a shader-visible cell's bytes changed under a submitted list):

| writer | site | what it changes |
|---|---|---|
| bind mirror, title cell | `:7735` `copy_nonoverlapping` | the verbatim title bytes of a non-record cell |
| bind mirror, retired redirect | `:7786` | the cell moved to the newest backing at its VA |
| bind mirror, dead cell | `:7801`, `:7828` | zeroed |
| bind mirror, translate | `:7815` → `:13358`, `:13367-13452` | the created host view / null of a title cell |
| tail sync, skipped cells | `:8265` | zeroed at submit |
| tail sync, translated page | `:8529` `apply_console_plan`; `:8546-8548` null writers | every changed cell of a title page, at submit |
| `CopyDescriptors` destination | `:19032` host call; `:12185`, `:12191` (`resolve_copied_records`) | the whole destination range |
| `CopyDescriptorsSimple` destination | `:19204` host call | the whole destination range |
| view creation | `:17695` (in `write_null_view_with`), `:18147`, `:19860` | the cell a `Create*View` targets, including a shader-visible one |
| retirement nulling | `:10767` (`null_cells_naming`) | cells naming a released host, written at Release |
| `record_window_signature`/`needs_window` pre-pass | `:7235`, `:7726` call sites | read-only, but they inherit this blind spot |

The commit message's "impossible by construction" is true of `write_record_cell` and false of the
class: a title cell that is **not** a record today, or a record cell that a title overwrite turns
back into a title descriptor, gets its host-cell bytes rewritten under whatever list is in flight.

Fix: name the **whole read range** at every bind — one `note_reference_range(list, first_host_cell,
count)` per table (and per tail page), for records, title descriptors and windows alike. Then every
row of the table above asks `cell_unread` before writing, and refuses + counts otherwise. This
also closes the second half of row 1.1 of the design table (a first resolution is `InPlace` even
when an earlier list bound the cell as a title descriptor). Add one blocked-counter per writer so
a run proves coverage rather than asserting it.

### F2 (confirmed, high): the window pool is keyed without the heap, so two heaps of one size share windows

`record_window_bind` keys the pool `(record.kind, record.host_count, start)` (`:7126`), and `start`
is a function of the same two fields (`table_window_reserved_start`, `:7384`). Two live heaps of
the same kind and cell count — a per-frame double buffer is the obvious case — therefore share one
`WindowPool`. `acquire` reuses a slot **by signature** (`descriptor_record.rs:691-709`), so heap B
can be served a `Reused` window whose bytes were filled into heap A's cells, while B's window cells
were never written (zeros, or a previous table's bytes). B's shader then reads a null or a stale
descriptor at a cell that claims to hold live bytes.

`window_guard(index)` (`descriptor_record.rs:630`) also tags only the index, so the two heaps'
windows alias in the scheduler: B's acquire of slot 3 is blocked by A's list (conservative), but
B's `Reused` is not blocked at all — nothing writes it.

Fix: include the heap identity (`host_start`, or a monotonic heap id) in the pool key **and** in
`window_guard`; never let two heaps resolve to the same slot. Add a counter for a pool key reused
with a different `host_start`.

### F3 (probable, high): `deferred` leaves a descriptor that may name a released resource

When `write_record_cell` refuses (`:6931-6940`), the cell keeps its previous bytes. Those bytes are
a valid descriptor of some *other* view — including a host resource that the title has since
released — and the list that just bound it reads them. `resolve_record_cell` names the **cell**
(`:6976`), never the host the stale bytes point at, so `release_or_defer` (`:42922`) sees no
reference and frees the resource. The cell is not nulled either: `null_cells_naming` only knows
cells in `desc_named_cells`/`srv_descriptors` (`:10712-10735`), which a record resolution never
populates.

So the answer to "stale or null data, wrong but safe?" is: **stale, and not safe by construction.**
A null would be safe; a stale descriptor naming a freed resource (or a different view *kind* than
the shader declares) is a GPU fault path.

Fix: on refusal, read the existing host words, resolve them to a host if they name one, and stamp
it against the submitting list, so retirement cannot free it while the cell is read; count those
as `deferred_stale_host`.

### F4 (confirmed, medium-high): windows are recycled by the *input* signature, not the bytes they hold

The design says a window is "named by the bytes it holds" (`descriptor-record.rs:658`); the
implementation hashes the inputs (`record_window_signature`, `:7249-7307`): the title words, the
cell kind and a record cell's key. Omitted, all of which change the filled bytes without changing
the signature:

- the declared `buffer_kind` (only `CellKind` is hashed, `:7290`; `record_plan` uses the buffer kind,
  and `cell_kind_for` (`:12656`) maps Raw/Structured/Typed to the same `Srv`/`Other`);
- `PLACEMENT_EPOCH` and `DESC_GENERATION`;
- the translate maps `srv_descriptors`/`desc_translations` and the retirement redirect, which are
  exactly what the fill of a *non-record* cell reads;
- for `entry` records `record_cell_next` sets `host` to 0 (`record_cell_next` uses
  `constant_address()` only, `:6906-6924`), so a re-placement of an entry record's resource does
  not change the key and the fast path (`:7006`) keeps the stale host view forever.

A `Reused` window can therefore serve bytes that name a freed resource, to a list in flight.

Fix: hash the **produced host bytes** per cell (or the plan plus epoch/generation/buffer kind), and
recycle a window on any epoch/generation bump. `entry` records must name their view base in
`Placements` so a re-placement bumps the epoch.

### F5 (confirmed, medium): the window ring is addressed in console strides, not host increments

`record_window_bind` computes the window byte offset as `pool.cell(index) * record.stride`
(`:7145`, `:7158`), `reset_record_window` clears `cell * stride` (`:8758-8775`) and the fill writes
`record.host_start + window + cell * stride` (`:7690-7694`). Every other path maps through
`host_offset` / `host_increment` (`:6540-6549`), and the project's own bench measurement is a
**64-byte** host descriptor for a 32-byte console cell (`descriptor-records.md` §5.6, WARP bench). On any heap where the two
differ, the window's cells are written at the wrong addresses and `set_table_offset(slot, offset)`
(`:8957`) points the shader at the wrong cells: it reads garbage instead of the fill.

Fix: compute the window base and the fill step with `host_increment(record.kind)` (i.e.
`host_offset`) on both sides; add `refuse_window_stride` when `host_increment != record.stride`
until the arithmetic is proven on the real device.

### F6 (confirmed, medium): the pre-submit tail refresh can never write a record cell

`sync_tail_binds` runs before `execute` (`:22736`) and passes the **binder's** list (`:8239-8246`).
That list is still open and has named the cell at bind, so `cell_unread` is false and
`write_record_cell` refuses every record cell of the submitting cycle; `tail_binds.take()` empties
the list, so the update is never retried. `deferred` will be non-zero every frame and the shader
runs on the bind-time bytes. Today that is "wrong pixels"; with F3 it can be a freed descriptor.

Fix: add `unread_except(list)` (ignore only the submitting list's own open references, which the
GPU has not executed yet) and use it for the pre-submit sync; keep the fail-closed rule for every
other list and for pending submissions.

### F7 (confirmed, low-medium): a reset list pins every cell it ever bound, and exhaustion then degrades to F3

`note_reset` deliberately keeps the open hosts (`release_scheduler.rs:66-74`; `d3d12_xs.rs:27797-27799`).
A list that is reset and never resubmitted pins those cells forever; its windows are never
reclaimed, `acquire` returns `Exhausted`, the bind keeps the console offset and every record write
is refused. The comment's justification ("the reset may be followed by a submit") does not hold:
the reset destroys that recording, so it cannot be executed.

Fix: drop `open[list].hosts` on reset (keep `pending` untouched — a submitted recording is already
there), then let the re-record add what the new recording reads.

### F8 (confirmed, low-medium, evidence integrity): the post-write canary can fire without a hazard

`write_record_cell` re-probes `cell_unread` after the write (`:6946`). Another thread naming the
cell *between* the check and the write (a legitimate bind of the new bytes, no submit yet) trips it.
`inplace_inflight` is the next run's acceptance gate; a false positive would make a clean run look
dirty, and a genuine one hard to tell apart.

Fix: post-probe **pending submissions only** (`Scheduler::named_by_submission`), not the union with
open lists.

### F9 (confirmed, low probability, high severity): a re-created queue can free a live window

`completed` is a monotonic maximum keyed by `queue as usize` (`release_scheduler.rs:100-112`) and
fence values restart at 1 on a new fence object (`:21963-21964`). If a queue/fence object is
destroyed and re-created at the same address, the first completion (`done` still holds the old
queue's high value) drops every new pending submission with `fence <= done` — including one on the
GPU — and `pool.release` reclaims its windows.

Fix: key `completed` by the fence object (or clear the entry when `submit_fence` is created,
keeping the old pending submissions as pinned), or stamp each submission with the fence generation.

### F10 (confirmed, low): a predicate is passed where a raw scheduler id is expected

`pool.release(descriptor_record::cell_unread)` (`:7121`) is called with `window_guard(index)`, and
`cell_unread` re-tags with `CELL_GUARD_TAG`. It happens to give the same id only because
`cell_guard(window_guard(i)) == window_guard(i)` for the current tag constants
(`descriptor_record.rs:625-635`). The unit test uses the raw `scheduler.unread` instead
(`descriptor_record.rs:1130-1156`), so the coincidence is not tested.

Fix: pass `release_scheduler::unread` (raw ids) in production, or give `WindowPool::release` a
typed predicate; add a test that pins the two tag constants' relationship.

## 2. The specific questions

**Lists recorded on other threads and not yet closed.** The bind passes the list object, not
`CURRENT_LIST`, for tables (`:8952`, `:9090`) and tail binds carry `list` (`:8969`). Good — but
`CURRENT_LIST` is still what `stamp_host` and `stamp_host_for_view` use (`:39580`, `:39598`,
`:33341`), and the evidence note already records that this left a target unnamed before (`GBV id=921`).
Threads are therefore handled for the cell guard, not for host stamps.

**COMPUTE/COPY queues.** Compute tables go through `mirror_bound_table` (label `compute table`,
`:8814`) with the list, so their cells are named. Copy queues bind no tables. Internal lists
(upload, present copy) bind no tables and write no cells — they do not need guards.

**Bundles.** `ExecuteBundle` is not implemented (`:22327` is a name table only), so it cannot be
reached today. If it is added: our bind path names the *bundle* as the list, and
`note_submitted` only receives the lists passed to `ExecuteCommandLists`, so the bundle's guards
would never move to `pending` and would pin its cells and windows forever.

**A list reset and re-recorded.** Re-recording re-names what the new recording reads (correct);
the old recording's names stay (`F7`).

**The fence value recorded vs the one waited.** `value = submit_value + 1`, signalled (`:21966`),
recorded (`:21980`), waited (`:21998`) and completed (`:22030`) — the same value, correct. The
record-before-wait fix is right, and the `execute`→`note_submitted` gap is covered because the
list's names are still in `open` until that call. The only defect is the queue-id key (`F9`).

**Window exhaustion.** `Exhausted` → no rebase, in-place path, record writes refused (`:7163-7177`).
It does not wrap onto a cell in use; the failure is `F3`, not a torn write.

**Base rebase for a table bound by root offset.** `set_table_offset` writes the byte offset into the
slot, the slot reaches `b0` (`native_bind.rs:611-615`, `roots.rs:214-219`, test `:759-767`), and the
shader index is derived from that byte offset. That is consistent **iff** the window offset is a
host byte offset — which it is not today (`F5`). A table bound twice in one list gets the window
offset on the second bind only, so the first bind's earlier `b0` is unaffected; but a shader that
reads past its declared range (the comment at `:8873` says it does) now reads the neighbouring
window or stale ring cells instead of the title's neighbours — a descriptor of another kind is a
fault path. Bound the window fill to the full 32-cell block, or keep the title neighbours in the
window's spare cells.

**Signature collisions.** A truncated blake3 collision is negligible. The *semantic* collision
(`F4`) is not.

**RTV/DSV: verified.** The D3D12 Resource Binding Functional Spec (chapter "Non Shader Visible
Descriptor Heaps") makes an RTV/DSV descriptor's required lifetime end at the recording call —
`OMSetRenderTargets`, `ClearRenderTargetView`, `ClearDepthStencilView` — because D3D12 copies the
descriptors there; the reference states the same and relies on it (`larp/crates/larp-gpu/src/host.rs:46-55`).
The claim holds for an in-flight list. It does **not** cover two threads resolving the same title
handle into the same host cell: thread A resolves (writes the cell) and thread B resolves it for
another resource before A calls `OMSetRenderTargets`, so A copies B's descriptor
(`resolve_target_view`, `:28569`/`:28603`, `:34852`/`:34867`). LARP avoids exactly this with
per-thread target heaps (`TargetViews`, `host.rs:60-70`). Not a read race, a wrong-target race;
fix by giving each recording thread its own target cells or by holding a resolve+record critical
section per handle.

## 3. What the next real-GPU run should therefore read

Before trusting any frame count: `deferred=` and `exhausted=` at 0 (F3/F6/F7), `inplace_inflight=0`
(F8), `window_binds/reused/filled/freed` consistent with `binds == reused + filled` after warm-up,
and the new per-writer blocked counters from F1. If `deferred` is non-zero on the first report, the
run has a bind whose bytes were not written and F3 applies to it — stop, do not let it reach frame
900.

## 4. Limits of this review

- Static only; the three wrong-window findings (F2/F4/F5) would show as wrong pixels first, and
  wrong pixels are not distinguishable from F3's stale descriptors in a hang dump.
- I did not audit the shader-side table index arithmetic past `b0` (only that the offset is a byte
  offset); F5's severity depends on it.
- The `mirror_table_range_typed` window fill and `reset_record_window` both use `record.stride`
  consistently with each other, so F5 is not a torn write — it is a consistently wrong address.
