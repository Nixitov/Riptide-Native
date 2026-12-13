# Slice 4 fixes, second adversarial pass: what is closed, what is not, and the run

- date: 2026-12-13/14; branch `research/483-pso-gap` @ `0778c5a5`
- first pass: `records-slice4-review.md` (`212e8ee0`); this pass is read-only, **no run**
- fixes under test: F1 `e0a6edf2 1d8d92ac dd8e548c 2012b295 8e3b4c20`; F2+F10 `fa693d3c`;
  F5 `b91a6fa0`; F4 `1de6835e`; F3 `b5e91cf0`; F6 `e6082291`; F9 `01b430b6`
- labels: **closed** = the code path now asks the gate / the bug is gone by construction;
  **partial** = the named case is fixed and a sibling of it is not; **not closed** = reachable.

## 1. Verdict per finding

| finding | verdict | evidence |
|---|---|---|
| F1 one gate for every writer | **not closed** | the mirror (`:7851`, `:7902`, `:7917`), tail (`:8637`, `:8695`), record resolver (`:6962`), retirement (`:11323-11331`) and the CPU-copy arms (`:19659-19684`, `:19846-19868`) go through `host_cells`. Three writers do not: `create_host_view_checked` (`:12192`, called at `:18800` and `:20527` placed SRV/UAV), `write_null_view`/`_with` (`:18208`, `:18348`) from those create paths, and the ordinary `CopyDescriptors`/`Simple` host call (`:19699`, `:19876`), whose *destination* is usually the shader-visible heap. `Writer::Creation` is never issued (`host_cells.rs:68` is its only use), so `blocked_creation=` is always 0 and the report cannot show this gap. The source test (`host_cells.rs:368`) greps only `to`/`host_cell` spellings and only checks that Create*View sits behind the checked wrapper — annotated, not gated. |
| F2 window per heap | **closed** | key includes `host_start` (`:7192`), pool id in the guard (`descriptor_record.rs` `window_guard(pool,index)`), red test `two_heaps_of_one_size_never_share_a_window`. Residual: the id is packed into 12 bits (`(pool & 0xfff) << 20`) and pools are never removed (`:7140`), so after 4096 heap re-creations two pools alias again, and `release` is O(pools) per bind under `RECORD_POOLS`. |
| F10 predicate retag | **closed** | `pool.release(release_scheduler::unread)` (`:7187`) takes raw ids; `pool.guard`. |
| F5 host-unit ring | **closed for the window** (`:7180`, `:7210`, `:7220`, `reset_record_window` `increment`, fill `:7810`; tests at `TEST_INCREMENT=64`). **Leftover:** the gate names `record.host_start + offset` (`:7719`, `:9155`) while the writes land at `host_start + host_offset(...)`. When `host_increment != console_stride` the pages named are not the pages written, so the writes are ungated on such heaps (DSV 8/128, sampler 32/16, WARP views 64/32). |
| F4 signature of the bytes | **partial** | epoch, generation, buffer kind and an entry view's base are hashed (`:7330-7370`, `write_view_record` names `view.base()`); tests red-first. Residual: still a hash of *inputs*; it is correct only if every mutation of `srv_descriptors`/`desc_translations`/retirement bumps `DESC_GENERATION` — one forgotten bump returns a stale `Reused` window. |
| F3 refused write pins the stale host | **partial** | the record resolver queues `(list, cell)` (`:7104`) and the bind drains it after the title-map guard (`:8002`); `stale_host_named_by` needs the old words in `srv_descriptors`. Not covered: the tail page skips before the resolver when its permit is refused (`:8554`), so a refused tail cell is never pinned; non-record refused cells (`:8637`) are not pinned either. |
| F6 inherited tail permit | **closed for the lock**, **partial for the hazard** | no scheduler query at submit (`:8351`), `without_cell_queries` gone. But the permit is the **bind-time boolean**: a submission that names the page between bind and submit is invisible, and the write then commits under it. Nothing detects this: see F8 below. |
| F7 reset drops names | closed (`release_scheduler.rs:119-134`) | |
| F8 canary | **not closed: dead** | `host_cells::INPLACE_INFLIGHT` (`:98`) and `descriptor_record::INPLACE_INFLIGHT` are only ever `swap`ped by the report; nothing increments them. `inplace_inflight=0` in every evidence file is vacuous, and `write_record_cell`'s only check is a `debug_assert` (`:6955`) compiled out of the release build we would run. |
| F9 fence recreations | closed (`forget_queue` at `:22631`, before signal; test red-first) | |

## 2. New issues these fixes introduced

1. **Dead canaries** (F8). The gate's acceptance line cannot fail. Replace with an increment in
   `host_cells::write_*`/`note_written` when `cell_named_by_submission(page)` is true (a counter
   read, not a lock: it is one atomic load under the scheduler, which the bind path may not do —
   so instead check it once per range in `name_range`, where the mutex is already taken, and count
   the *stale permit* case in the tail path by re-asking at submit, which has no guard).
2. **The records-off (default) path has no diversion.** `needs_window` is computed only under
   `desc_records_enabled()` (`:9114`). With records off a refused bind has no window, so the gate
   now *skips* cells that the mirror used to write unconditionally: a default-path run can render
   differently from `screen-long-f` and leave zeros on a first fill. Either divert in both
   configurations or keep the gate advisory when records are off.
3. **Scheduler mutex under the title-map read guard** in `record_range_needs_window`
   (`:7260` guard, `:7297` `cell_unread`, `:7296` registry probe). No reverse order exists, so it
   is not the ABBA the F1 commits feared, but it holds the title map across a scheduler lock and a
   registry scan — a watchdog-stall risk, not a GPU hazard.
4. Duplicate `RESOLVE_NS.fetch_add` in the resolver (`:7108-7115`); stale
   `// EXPERIMENT: tail sync disabled` at `:8330`.
5. Page-granular naming (64 KiB) means any other open list on the same page refuses the bind:
   more windows, more fills, `Exhausted` reachable under real worker concurrency. Exhaustion is
   safe (stale bytes, no torn write) but it costs pixels and grows `deferred_stale_host`.

## 3. Deadlock review

- The self-deadlock is genuinely fixed: `write_tail_cell_locked` applies the plan itself (`:8695`)
  and never calls `apply_plan_to_cell`; the re-entry panic is in debug/test builds and on
  `RIPTIDE_DESC_LOCK_CHECK=1` (`with_descriptor_write`). A release run should set that
  switch or a regression is a silent 30 s stall.
- No scheduler call sits inside a `with_descriptor_write` closure; every site takes the permit
  first and the lock second (retirement `:11323`, copy `:12759`, plan `:13642`).
- `RECORD_POOLS` is taken before the scheduler (release/reuse inside `record_window_bind`) and
  never the reverse. No fence is waited on while holding a lock: `wait_for_submit` takes the
  scheduler only after `signal` and holds it for one call.
- `pin_deferred_record_hosts` runs after `drop(_title_map)` (`:8002`), which is the one ordering the
  F1 commits had to fix; it is correct at that site. The tail path also drains it there, but the
  tail's own refused cells queue nothing (§1, F3).

## 4. Go / no-go for one short real-GPU run

**Conditional go.** The gated paths are the ones the incident implicated, and every new failure mode
above degrades to stale bytes or a stall, not to a cell rewritten under a live list — except the
three writers F1 did not reach (creation/placed views, `write_null_view` from create paths,
`CopyDescriptors` destination), which are the pre-existing class that hung the GPU on 2026-12-10.

Conditions, in order:
1. `RIPTIDE_DESC_LOCK_CHECK=1` (a release build otherwise self-deadlocks silently).
2. STOP 300, but **read `DESC-RECORD`, `DESC-WINDOW` and `DESC-CELL-GATE` at the first report
   after ~30 frames**, not at 300. Stop the run and read them if `window exhausted` is non-zero,
   `deferred_stale_host` is non-zero, `naming_max_cells` is large, or any `blocked_mirror`
   appears before the first table bind (both mean the gate is firing on a path not yet vetted).
3. Do not read `inplace_inflight=0` as evidence until F8's canary is real; the run cannot prove
   F1 closed, only that the gated paths do not hang.

Residual risk in one sentence: a placed-view or `CopyDescriptors` destination write on a worker
thread can still rewrite a cell a submitted list reads, because those two writers never ask the
gate.
