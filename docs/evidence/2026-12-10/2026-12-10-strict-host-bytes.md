# Strict host bytes and the composite V# / CBV

Date: 2026-12-10. Run: `gbv-k` (pack-new-12, build 3d585ec4), composite probe at frame 3.

Status: **confirmed offline** (unit tests; no game run).

## The misfire

`translate_console_cell` returned `HostBytes` whenever a decoded base resolved
to a live resource. The page pool maps console GPU VAs 1:1, so a title-built
RDNA V# resolved like a host descriptor. The composite's cell 0
(`1dffde20,3,1f,504f6c02,…`) and cell 2 (`033ce000,3,200,1bcb6b7d,…`) are V#s:
base `0x3_1dffde20` / `0x3_033ce000`, `num_records` `0x1f` / `0x200`, format
`0x76` / `54`. Cell 2's base `0x3_1e004000` is the constant-upload book
(`CBV-DATA gpu=0x31e004000`). The VS's raw buffer (`buffer_kinds` slot 0,
offset 0) therefore held RDNA bytes and the host read an NVIDIA descriptor.

## Fix

Host bytes now copy only on an exact recorded host-cell match:
`srv_descriptors` key (with a live resource) or `host_cell_known`. A resolving
base alone never implies host form. Otherwise the order is V# → Xbox image →
GFX10 image → null.

`decode_buffer` (`crates/riptide-loader/src/hle/rdna_desc.rs:246`) now accepts
the title's type/resource-level bit patterns (cell 0 has type 1, level 0) and
rejects only a zero base, zero record count, or zero format. `translate_console_cell`
resolves the Xbox image and creates the view instead of copying
(`d3d12_xs.rs`).

## GBV 939

`Draw Index [1]`, PIXEL, heap index 372600 + 4096k (the table's cell at offset
0x40). The range says SRV, but the shader declares CBV. `BufferKind` gains
`Cbv`; the lowering records it from the `used` table entries because a CBV is
read through scalar loads and never reaches `handle`. It is pack tag 3, and
`cell_kind_for` lets the shader's role beat the table range.

## Tests and gates

Red tests: `the_composite_cells_decode_as_resources_not_host_bytes` (cells 0/2
buffer, cell 1 image unless recorded), `the_shader_declared_role_beats_the_table_range`,
`a_declared_cbv_table_range_is_recorded_as_a_cbv`. Gates: fmt, clippy
`-D warnings`, 230 shader and 787 loader lib tests, release shader bins, `run`,
`riptide-cmd`.

Commit `30a18c49`. The shader-source change moves the fingerprint, so
pack-new-12 is stale and a new pack is required.
