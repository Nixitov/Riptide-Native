# Decode and record console list calls (#88, claim #94)

This change adds an offline recording module. It does not wire the console
list and does not need a GPU or game files.

## Slot and argument evidence

Console signatures and slots come from the reference translator. In
`list.rs:2736-2768`, the newer console list adds two slots before the older
slot 59. Thus newer console `ExecuteIndirect` is 61, different from PC 59.
PC signatures and order come from `ID3D12GraphicsCommandListVtbl` in the
MinGW-w64 `d3d12.h:4679-5027`.

| Console slot | Method and console arguments after `this`, in order | PC slot | Console source |
| ---: | --- | ---: | --- |
| 12 | `DrawInstanced(u32 vertices, u32 instances, u32 first_vertex, u32 first_instance)` | 12 | `list.rs:2033-2043,2673` |
| 13 | `DrawIndexedInstanced(u32 indices, u32 instances, u32 first_index, i32 base_vertex, u32 first_instance)` | 13 | `list.rs:2077-2088,2674` |
| 14 | `Dispatch(u32 x, u32 y, u32 z)` | 14 | `list.rs:2045-2047,2675` |
| 15 | `CopyBufferRegion(resource dst, u64 dst_offset, resource src, u64 src_offset, u64 bytes)` | 15 | `list.rs:1009-1017,2676` |
| 16 | `CopyTextureRegion(location* dst, u32 x, u32 y, u32 z, location* src, box* optional_src_box)` | 16 | `list.rs:1124-1145,2677` |
| 61 | `ExecuteIndirect(signature, u32 max_count, resource args, u64 args_offset, resource optional_count, u64 count_offset)` | 59 | `list.rs:2143-2160,2707,2736-2745` |
| 80 | `DispatchX(u32 x, u32 y, u32 z, u32 flags)` | 14 with zero flags | `list.rs:1656-1664,2727,2736-2745` |
| 85 | `CopyTextureRegionX`, slot 16 arguments plus `u32 flags` | 16 with zero flags | `list.rs:1429-1440,2715,2736-2745` |
| 17 / 86 | `CopyResource(dst, src)` / `CopyResourceX(dst, src, flags)` | Not forwarded | `list.rs:1053,1120-1122,2678,2716,2736-2745` |
| 62 | `CopyMemoryToMemoryX(u64 dst, u64 src, u64 bytes, u32 flags)` | Not forwarded | `list.rs:1625-1627,2708,2736-2745` |

The reference translator's `list.rs:1124-1132` and `resource.rs:785-794`
describe the copy location. Both the console and PC use a 48-byte location
with the resource pointer at offset 0, the 32-bit type at offset 8, and the
payload at offset 16. Type 0 selects a 32-bit subresource index; type 1 selects
a 32-byte placed footprint. The decoder reads only the active payload. The
optional source box holds six `u32` coordinates. The PC layouts are in
`d3d12.h:1574-1581,1892-1914`. The reference translator is an ABI source;
this change does not port its staging or recording code.

## Hooks for the wiring session

The console `ListObject` starts with a vtable pointer and has its own host
list pointer (`d3d12_xs.rs:3631-3660`). The existing table has draw, indexed
draw, dispatch and a shared copy stub at 12-17 (`d3d12_xs.rs:4021-4036`).
Slot 61 currently uses the default unknown stub. The PC list table in
`d3d12_xs.rs:593-596` names only Close and Reset. The new adapter uses the
same live COM pointer/vtable lookup pattern as `d3d12_xs.rs:615-625`.

1. Replace the stubs for 12, 13 and 14. Split the shared copy stub so 15
   and 16 have their own methods. Install methods for 61, 80 and 85. Use the
   exact console argument types and void `extern "system"` return. Slot 85
   has seven arguments after `this`, not the generic stub's six.
2. Pass each method's slot and arguments (without `this`) to `decode`. Use
   `v as u32 as u64` for the signed base vertex and `expose_provenance() as
   u64` for pointers. Supply a `ResourceResolver` that checks the wrapper and
   obtains `ResourceObject.host`; do not pass the wrapper to PC D3D12. The
   loader already returns the raw host command signature
   (`d3d12_xs.rs:3413-3417`), so do not resolve it as a resource.
3. After decoding succeeds, use `D3d12HostList::new` with `ListObject.host`
   and call `record(this.cast(), call, &mut host, &*submit::RECORDER)`. Log
   errors without forwarding. On success, `record` calls `note_call` once
   after invoking the void host method. Do not also count in `list_call`.
   Wire the separate registration, reset, close and release hooks in the
   order specified by `submit.rs`.
4. Give 17, 62 and 86 their named `UnsupportedMethod` errors. They are
   follow-ups, as are nonzero X flags and older console list layouts. Keep
   state transitions, format/pitch conversion, and resource staging out of
   this decoder. The caller must provide compatible resources and an open
   host list in the correct state.
5. For #89, bridge the signature and buffer `u64` values to `SignatureHandle`
   and `BufferHandle` in the same argument order: signature, maximum count,
   argument buffer, argument offset, optional count buffer and offset. With
   no count buffer the PC adapter passes a null pointer and offset zero.
   This change has no dependency on #89.

## Verification

- RED: the signed indexed-draw test failed to compile with missing `decode`
  and `RecordedCall` before implementation.
- GREEN: `cargo test -p riptide-loader --target x86_64-pc-windows-gnu
  hle::record::tests` passed 3 tests. The fake host list saw exact arguments
  for each supported slot. Named errors did not call the host or increment
  the recorder. A fake COM object had entries only at the six expected PC
  slots. It received the expected arguments, including wide offsets, the
  signed base vertex, and both indirect count-buffer forms.
- `x86_64-w64-mingw32-gcc -std=c11 -x c -fsyntax-only -` passed C static
  assertions against `d3d12.h` for the six vtable offsets and copy layouts.
- The Windows GNU loader suite passed under Wine: 144 loader tests and one
  example test. Two known Wine `PAGE_GUARD` tests were excluded with
  `--skip`: `resource_watch::tests::a_watched_page_counts_a_direct_write`
  and `resource_watch::tests::a_watched_page_counts_a_read_then_a_write`.
  The runner was `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine` with
  `WINEDEBUG=-all` and `CARGO_TARGET_DIR=/arboretum/riptide-record-target`.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --
  -D warnings`, `cargo fmt --all -- --check`, and `cargo build --locked`
  passed on Rust 1.98.1.

No live recording was attempted. The console hooks remain to be installed.
