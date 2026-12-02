# Host command-list submit (#60)

## Baseline

At `cb20937`, `d3d12_xs.rs:3336` defines the console `ListObject`.
Device slot 73 (`CreateCommandListX`) creates one host
`ID3D12GraphicsCommandList` per successful console creation and stores the
pointer in `ListObject.host` (`d3d12_xs.rs:3766–3897,5776`). List Close and
Reset call the host list (`d3d12_xs.rs:3517–3599`). The stream counters
(`d3d12_xs.rs:3397–3453`) count console calls, including stubs and lifecycle
calls. The `581` lists and `0` draws in #3 are not evidence of host
recording.

`QueueObject.host` is the host `ID3D12CommandQueue` (`d3d12_xs.rs:2134`).
The console queue methods at slot 35 (`ExecuteCommandListsX`) and 32
(`PresentX`) are named stubs on this baseline; slot 10
(`ExecuteCommandLists`) is a separate missing path (`d3d12_xs.rs:2223–2232,
2361–2417`).

The retail queue arguments follow the
[distance map](2026-12-02-distance-map.md) and the reference translator
(`queue.rs:788–793,1014–1019,1482–1508`, `list.rs:666–709,798–842,2733–2746`).
`ExecuteCommandListsX` takes `count` (`u32`), `lists`, `token` (`u64`), and
`flags` (`u32`). `PresentX` takes a plane count (`u32`), a plane-array
pointer, and a parameters pointer, and returns an HRESULT. The stub names
those arguments without reading through either pointer.

## Hooks for #56 in `d3d12_xs.rs`

1. Device slot 73 (`create_command_list_x`): call
   `RECORDER.on_create_list(pointer.cast(), host, requested.kind)` after
   successful host creation and before returning the console pointer.
2. List slots 10 and 139 (`list_reset`): call
   `RECORDER.on_reset(this.cast())` only after a successful host Reset.
   List slot 9 (`list_close`): call `RECORDER.on_close(this.cast())` only
   after a successful host Close.
3. List slot 2 (`list_release`): call `RECORDER.on_release(this.cast())` on
   the last reference, before releasing the host list.
4. Call `RECORDER.note_call(this.cast())` after each command written to the
   host list. Add it as real recording slots land: for example, draws
   12/13, dispatch 14, copies 15–17, and indirect 61. Do not add it to the
   shared `list_call` attempt counter, the current sync stubs at 131/132,
   or the lifecycle methods.
5. Queue slot 35 (`queue_execute_x`): call
   `RECORDER.submit_x(queue_host, count, lists, token, flags, &D3d12HostQueue)`
   with `QueueObject.host`, not the console queue pointer. Keep the void
   ABI; the recorder logs any error and submits nothing on rejection.
6. Queue slot 32 (`queue_present_x`): return
   `RECORDER.present_x(this.cast(), plane_count, planes, parameters)`.
   It reports `Queue.PresentX` and returns `E_NOTIMPL`. It does not present
   or change frame statistics.

Slot 10 (`queue_execute`) is not part of this slice. Its comment about
host list availability is stale. When wiring slots 32 and 35, update
`console_queue_unsupported_methods_are_named_missing`: it currently
requires both slot names in the old `DEVICE_MISSING` set.

The recorder submits the full ordered batch through PC queue slot 10
once. It rejects missing or released host lists, open lists, and invalid
null or empty input. A real, closed host list can be empty. Its recorded
count is zero; for example, a successful slot-35 call can log:

```text
SUBMIT queue=0x3 lists=1 token=0x7 flags=0x0 recorded=[0]
```

This is an example, not live evidence. Each distinct token and each
distinct flag value gets a separate diagnostic with its first caller.

## RED and GREEN

The focused command was:

```sh
cargo test -p riptide-loader --target x86_64-pc-windows-gnu --lib hle::submit::tests
```

- Ordered-submit RED: `0 passed; 1 failed`. The stub submitted no batch;
  the fake expected host handles `[102, 101, 102]`.
- Lifecycle and diagnostics RED: `3 passed; 4 failed`. Reset did not
  reopen the list, release did not remove it, and tag and present
  diagnostics were missing.
- PC slot RED: `7 passed; 1 failed`. The fake COM queue saw no call to
  `ExecuteCommandLists`.
- GREEN: `8 passed; 0 failed`. The fake COM queue saw one call at PC slot
  10 with the mapped lists in order.

## Checks

Rust 1.98.1. Windows GNU tests used Wine with `WINEDEBUG=-all` and
`CARGO_TARGET_DIR=/arboretum/riptide-submit-target`.

- `cargo test -p riptide-loader --target x86_64-pc-windows-gnu`:
  `129` loader tests and `1` example test passed. The Wine `PAGE_GUARD`
  tests `resource_watch::tests::a_watched_page_counts_a_direct_write`
  and `resource_watch::tests::a_watched_page_counts_a_read_then_a_write`
  were excluded with `--skip`.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  passed.
- `cargo fmt --all -- --check` and `cargo build --locked`: passed.

## Live status

**Local Proton: not reached: #56 wiring and the root-signature wall.**
No live title run was attempted. The root-signature serializer stops
the title before submit (#56). This branch does not wire the console
thunks, establish a first live submit, or record a draw or present.
