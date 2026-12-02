# N1 shader-visible directory (#87)

`Directory::build(&mut AddressSpace)` takes a snapshot of the mappings. It does
not copy bytes from the backings or keep them alive. The address space can
reuse a freed backing slot. Build a new snapshot after changing the mappings.

The directory covers `[0, 2^37)`. Page `address >> 16` starts at byte
`(address >> 16) * 8` in the serialized directory. Each entry has two
little-endian `u32`s: `(backing + 1, page base offset)`, or `(0, 0)` for a
hole. `resolve()` adds the offset in the page to the page base offset. A
backing is a slot ID in the address space, not an XMem page number. Each
slot currently has one 64 KiB page, so its page base offset is zero.
Aliases use the same backing and offset.

ADR 0002 takes the two-word shape from the reference translator
(`memory.rs:2306-2312`, `shader.rs:55-70`, `lower.rs:4592-4617`). This
directory does not use the reference translator's copy IDs, read-only bit,
or clamping. All slots within the window can be used. A build fails if any
page with backing is at or above `2^37`. `AddressOutOfRange` lists all such
pages in sorted, coalesced, half-open byte ranges.

A successful build charges all 2,097,152 entries (16 MiB), including holes.
This uses the full `LowMemory` allowance for directory entries. After the
caller drops the directory, it must call `release_directory_entries(1 << 21)`
on the same address space. A failed build does not change usage.
`serialize()` returns a separate byte buffer; the entry charge does not
include that buffer.

## Synthetic 40-bit state

State at the first snapshot:

| Page base | State | Directory result at page base |
| --- | --- | --- |
| `0x0` | Free | Hole |
| `0x10000` | Private commit | `(0, 0)` |
| `0x100000000` | Physical mapping | `(1, 0)` |
| `0x100010000` | Reserved after unmap | Hole |
| `0x1fffff0000` | Alias of `0x100000000` | `(1, 0)` |
| `0xffffff0000` | Reserved, outside the window | None |

The test then unmaps `0x100000000` and checks that the first snapshot does
not change. After it drops the snapshot and returns the charge, it commits
the first page at the limit, maps an alias in the next page, and maps the
last page of the 40-bit range. The next build returns all three offending
pages in two ranges. The third page in the reservation at the limit has no
backing, so the error does not include it.

```text
$ cargo test -p riptide-mem --test directory synthetic_40_bit_layout -- --nocapture
BuildReport { mapped_pages: 3, holes: 2097149, aliases: 1 }
LowMemory directory entries: ResourceUsage { in_use: 2097152, cap: 2097152 }
backed ranges outside the shader directory: [
    0x2000000000..0x2000020000,
    0xffffff0000..0x10000000000,
]
test synthetic_40_bit_layout_reports_mappings_holes_and_out_of_range_pages ... ok
```

## Checks

RED: `cargo test -p riptide-mem --test directory` failed before implementation
with `E0432` (missing `Directory`) and `E0599` (missing `backing_bytes`).

GREEN on Linux x86_64 with Rust 1.98.1:

- `cargo test -p riptide-mem`: 30 tests and one doctest passed. The model test
  checks alias identity, backing bytes, offsets and counts at two points per
  seed across 64 seeds. The serialization test decodes all 2,097,152 entries.
- `cargo clippy -p riptide-mem --all-targets -- -D warnings`: passed.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`: passed.
- `cargo fmt --all -- --check`: passed.
- `cargo build --locked`: passed.

No device, title data, native Windows run, or hardware budget test was used.
