# Descriptor records slice 4: a changed cell is served from a per-list window

- date: 2026-12-13
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- design: `docs/design/descriptor-records.md` §5 (windows), §5.5 (failure modes), §5.2
- change: `923fbd6a` on top of `d845da52`
- labels: **confirmed** = read in the code or the log at the cited line; **probable** =
  follows from confirmed code; **hypothesis** = not measured.
- line numbers in the incident section are as of `d845da52` (the commit the run made);
  line numbers in the mechanism section are as of `923fbd6a`.
- **No real-GPU run was made.** The 2026-12-10/13 GPU-hang rules stay in force.

---

## 1. The incident, read from the log

Run `C:\Users\Nix\AppData\Local\Temp\opencode\validate-records-1400`
(`RIPTIDE_DESC_RECORDS=1 RIPTIDE_DESC_WINDOW=0`, real NVIDIA GPU, STOP 1400).
`stderr.log:150475`, the last report before the driver hung (`nvlddmkm` id 153):

```
DESC-RECORD writes=3067 inline=0 no_shadow=0 refused=0 refuse_encode=0 refuse_stride=0
  refuse_unreadable=0 resolves=2855 cache_hits=1512 rebuilds=289 stale=18 window=105
  ns=209013100
DESC-RECORD-ENTRY   writes=4527 resolves=882 stale=0 entries=4496
DESC-RECORD-TARGET  resolves=4381 rebuilds=0 stale=572
```

`D3D12-PRESENT frame=900` is the last present in the log; the report at 150475 is the
frame-900 report. The counters name three paths, all of them in the record resolver:

| counter | site at `d845da52` | what it counted |
|---|---|---|
| `window=105` | `d3d12_xs.rs:6970`, the `CellRewrite::NeedsWindow` arm of `resolve_record_cell` | a cell whose bytes had to change while a list was recording; slice 2 **wrote it in place anyway** (the arm only counted, the write followed at `:6975`) |
| `rebuilds=289` | `d3d12_xs.rs:6982`, from the write at `:6975` | the host view was re-created **into the same host cell** (`apply_console_plan(host_cell, …)`) |
| `resolves`/`cache_hits` | `:6920`, `:6933`/`:6959` | the resolver ran from `mirror_table_range_typed` (`:7398`, the bind path) and `sync_tail_page` (`:8072`, the pre-submit tail path) |

So the 105 is produced by one site (the `NeedsWindow` arm) and the 289 by the write that
follows it. Both callers of `resolve_record_cell` (`:7398` bind mirror, `:8072` tail
sync) reach the same write, so an in-place rewrite of a cell a submitted list reads was
possible from either path. **Confirmed by the code; the attribution of the hang to it is
probable, not proven** — see §5 for what the log cannot show.

### 1.1 Other records paths that write a shader-visible cell in place

- **A first resolution or a rebuild** — `:6975` (both callers). Slice 2's `InPlace` arm
  is the same hazard as `NeedsWindow`: a cell that has never been *resolved* may still
  have been *bound* by an earlier list (its bytes were the title translate), so
  `rewrite(None, next, …) = InPlace` was not safe either.
- **View creation** — `create_host_view_checked` (`:11702` at `d845da52`) writes the host
  cell when a `Create*View` runs, including the constant-record path
  (`write_constant_record`) and `copy_view_to_shadow`. The title re-uses handles, so this
  is the same class of write. **Not changed by slice 4**; see §5.2.
- **Title-cell translation** — `translate_console_cell_inner` (`:12875`…`:12928`) and
  `create_srv_record_view` (`:12940`…`:12969`) write the destination cell for cells that
  are *not* records. This is the pre-existing mirror behaviour the design keeps
  (§7.3, slice 3), not a record-path regression.
- **`resolve_target_view`** — `:39230` (`TARGET_REBUILDS`) rebuilds an RTV/DSV into the
  same host cell. **`rebuilds=0` in this run**, so it did not contribute to the incident.

### 1.2 RTV/DSV rebuilds: verified, and why they keep the same cell

D3D12 copies an RTV/DSV descriptor **at the `OMSetRenderTargets`/`Clear*View` call**; the
bug in `d845da52`'s rows was a wrong cell copied, not an in-flight read of a changed one:

- reference implementation, `larp/crates/larp-gpu/src/host.rs:46-55`: "A view lives only
  until the command that names it is recorded (`OMSetRenderTargets` or a `Clear*View`:
  D3D12 copies the descriptors at that call)…".
- our call sites resolve *before* the copy and on the same thread:
  `resolve_target_view` is called at `d3d12_xs.rs:28569` (`OMSetRenderTargets`), whose host
  handle is committed at `:28603`; and at `:34867` (`list_clear_rtv`, `:34852`), whose
  mapped handle is what the host call receives.

Consequence: a list that already called `OMSetRenderTargets` holds its own copy, so a
later rebuild of the same host cell cannot change what it renders. **No window is needed
for RTV/DSV**, and slice 4 leaves `resolve_target_view` writing in place. What remains is
a *cross-thread* window (thread A resolves, thread B resolves the same handle for another
resource, thread A calls `OMSetRenderTargets`): LARP avoids it with per-thread target
slots; ours shares the title's handle. Reported in §5.2, not fixed here.

---

## 2. The mechanism (slice 4)

The rule is one question, asked at every write: **can any list that named this cell still
read it?** If not, the bytes may change; if it can, the bind is served from a window.

| piece | site (`923fbd6a`) | what it does |
|---|---|---|
| `Scheduler::unread(id)` | `release_scheduler.rs:118` | no open list and no pending submission names `id`. Unlike `releasable` it does not need an observed fence: nothing named it, nothing can read it |
| submission recorded before its wait | `d3d12_xs.rs:21980`, inside `wait_for_submit` | the lists are moved into a pending submission stamped with the real fence value *before* the poll loop; `note_completed` after it is what frees them. Before, both calls ran after the wait, so `unread` saw an always-empty pending set |
| guard ids | `descriptor_record.rs:620-634` | a cell is `1<<62 \| addr`, a window `0x6000… \| index`: no collision with resource host ids (< 2^48) |
| `cell_unread` | `descriptor_record.rs:637` | the write permission, one scheduler probe |
| `WindowPool` | `descriptor_record.rs:658` | the reserved tail ring as windows named by the **bytes** they hold: `acquire(signature)` → `Reused` (identical bytes, safe while read), `Fresh` (a slot no list names), `Exhausted`; `release(unread)` recycles |
| `Counters` | `descriptor_record.rs:558` | named fields; adds `deferred`, `inplace_inflight`, `window_binds/reused/filled/freed/exhausted` |
| `write_record_cell` | `d3d12_xs.rs:6931` | the only record write. Not provably unread → refuses, counts `deferred`, leaves the bytes (debug assert + `inplace_inflight` canary on a committed write) |
| `resolve_record_cell` | `d3d12_xs.rs:6964` | resolves, then names the cell against the recording list (after the write decision, so a bind never blocks itself) |
| `record_range_needs_window` | `d3d12_xs.rs:7185` | cheap pre-pass: a cell whose record, kind and placement epoch are unchanged is skipped; only a moved key costs the resolve probe, and only `previous != next && !cell_unread` asks for a window |
| `record_window_signature` | `d3d12_xs.rs:7249` | only when a window is required: blake3 over the title words, each cell's declared kind and a record cell's resolved key |
| `record_window_bind` | `d3d12_xs.rs:7101` | pool per (heap kind, host slots, ring start); a fresh window zeroes its block and forgets its keys (`reset_record_window`, `:8758`), so the fill writes every cell |
| the bind | `mirror_bound_table`, `d3d12_xs.rs:8780` | a windowed bind passes `window = Some(offset)` into `mirror_table_range_typed` and rebases the table's `b0` through `set_table_offset`; the console-index host cells are never written by it, and the range cache is bypassed (its bytes belong to the window) |
| tail path | `sync_tail_page`, `d3d12_xs.rs:8413` | has no bind to rebase, so a refused write stays refused (`deferred`) and the cell keeps the bytes the in-flight list expects |

Windows are implied by `RIPTIDE_DESC_RECORDS=1`: the design's `RIPTIDE_DESC_WINDOWS`
switch was for the title-cell window path, and `desc_records_on` still refuses that one
(it copies records verbatim into the heap). There is no setting under which records run
with the in-place hazard on.

### 2.1 Report lines

```
DESC-RECORD writes= inline= no_shadow= refused= … resolves= cache_hits= rebuilds= stale=
            window= deferred= inplace_inflight= ns=
DESC-WINDOW binds= reused= filled= freed= exhausted=
```

`inplace_inflight` must stay 0 (a committed write into a cell a live list reads; refused
even in release). `deferred` is the honest counterpart: a needed write that no window
could serve, named so a non-zero value is investigated rather than hidden.

---

## 3. Tests

- `descriptor_record::tests::a_cell_a_submitted_list_reads_is_never_rewritten_in_place`
  — the incident shape on the pure pieces: list A submitted naming cell k generation g,
  re-placement, list B must not touch the bytes A reads, and gets a window; A's fence
  completes → k writable again, B's window recycled only after B's fence.
- `descriptor_record::tests::a_window_a_live_list_reads_is_not_given_other_bytes` —
  `Exhausted` for a second signature while the only window is read; recycled after the
  fence.
- `d3d12_xs::descriptor_record_tests::a_record_cell_a_live_list_reads_is_not_rewritten_in_place`
  — the same shape against the real resolver: bytes unchanged, `deferred` grows,
  `rebuilds` does not, `inplace_inflight` 0, and the write happens after the fence.
- `release_scheduler::tests::an_id_nothing_named_is_unread_even_before_a_fence_is_observed`,
  `an_id_an_open_list_named_is_read_until_its_submission_completes`,
  `a_reset_list_still_makes_its_ids_read`.

## 4. Gates

```
cargo fmt --all --check                                      exit 0
cargo clippy -p riptide-loader --lib --release -- -D warnings exit 0
cargo test -p riptide-loader --lib                           953 passed, 0 failed
cargo test -p riptide-loader --lib --release                 953 passed, 0 failed
```

### 4.1 WARP pair, STOP 3 (`pack-warp-4`, `VICTORY_VIEW_HEAP_LIMIT=802815`)

Both runs: `commit=d845da52 dirty=4`, runner `8421B5CE…D0068`, `warp=True (flag file)`,
same env as the 2026-12-11 pairs (list in each `run-env.txt`).
Cache dirs `warp-windows-off-3`, `warp-windows-on-3`.

| run | STOP-AT-FRAME | presents | dump | `DESC-RECORD` |
|---|---|---|---|---|
| off | n=3 | 2 | none | absent |
| on | n=3 | 2 | none | `writes=37 inline=0 no_shadow=0 refused=1` `refuse_encode=1 resolves=9 cache_hits=0 rebuilds=0 stale=3 window=0 deferred=0 inplace_inflight=0 ns=2154000` |
| on | — | — | — | `DESC-WINDOW binds=0 reused=0 filled=0 freed=0 exhausted=0` |
| on (control flags) | — | — | — | `DESC-RECORD-ENTRY writes=30 resolves=0 entries=30`, `DESC-RECORD-TARGET resolves=8 rebuilds=0 stale=4` |

Boot parity: same frame, same present count, no device loss, no minidump. WARP faults
before a table bind (AGENTS.md), so `window=`/`DESC-WINDOW` are unexercised there: this
pair validates that the switch is crash-safe, **not** that windows work (hypothesis until
a real-GPU session with the user present).

## 5. Limits, and what the log cannot prove

1. **The hang's cause is probable, not proven.** Every `ExecuteCommandLists` waits for its
   own fence (`d3d12_xs.rs:22256` at `d845da52`), so at any instant at most one of *our*
   submissions is on the GPU and the CPU is blocked in its wait. The hazard needs a
   **second thread** recording a list while one submission is in flight (the title uses
   workers: `vq_*` sites). The log cannot show which thread wrote which cell; it shows
   the two sites that could, and that `resolve_target_view` rebuilds did not run.
2. **Remaining unguarded writers** (§1.1): `create_host_view_checked` (view creation) and
   the non-record translate path still write shader-visible cells in place. They are
   pre-existing, not records-specific, and slice 4 does not claim to fix them.
3. **Windows can be exhausted** (all named by unfenced lists). The bind then keeps the
   console offset and the writes are refused: wrong pixels for that bind, never a changed
   byte under a reader. `exhausted=` names it. 256 windows of 32 cells cover ~3 frames of
   binds at the measured rate.
4. **A list that is never submitted blocks its cells and windows** (fail closed, the
   scheduler's documented policy). `deferred` and `exhausted` are the counters to watch.
5. **Cross-thread RTV handle reuse** is unchanged (§1.2).
6. **No real-GPU run.** The 8 192-cell ring, the extra guard probe per resolved cell and
   the pre-pass cost are unmeasured at frame 900 on the real device.
7. **Environment deviation**: free physical RAM was 16.5-16.8 GB, below the 17.5 GB the
   idle rule asks for, with no `run`/`cargo` contention; both WARP runs completed the
   STOP 3 boot. Recorded because the rule is a gate, not a preference.
8. One ON attempt was launched *without* the bench env (only the pack, heap limit and the
   record switches): it ran with the default STOP and crashed. It is **not** evidence and
   was discarded; the pair above is the valid one, both runs on one runner hash.
