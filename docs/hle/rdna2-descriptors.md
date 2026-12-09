# RDNA2 resource descriptors the title writes itself

Date: 2026-12-09

Some tables hold raw RDNA2 descriptors that never passed a view API, so the
per-view content map (`19c821e8`) cannot match them. `crates/riptide-loader/src/
hle/rdna_desc.rs` decodes them and `mirror_table_range` builds the host view.

## Source

- "RDNA 2" Instruction Set Architecture: Reference Guide, section 8.2.6
  "Image Resource" (Table 45) and section 8.1.8 "Buffer Resource" (Table 37).
- Mesa 24 `src/amd/registers/gfx10-rsrc.json`: `SQ_IMG_RSRC_WORD0..7`,
  `SQ_BUF_RSRC_WORD0..3`, and the `GFX10_FORMAT` enum (used for the format
  numbers).

## Image descriptor (T#, 8 dwords)

| Field | Bits |
|---|---|
| base address (byte address = field << 8) | 47:8 (WORD0, WORD1[7:0]) |
| min lod | 51:40 |
| format (GFX10_FORMAT) | 60:52 |
| width-1 | 77:62 |
| height-1 | 93:78 |
| resource level (must be 1) | 95 (WORD2[31]) |
| dst_sel x/y/z/w | 98:96, 101:99, 104:102, 107:105 |
| base level / last level | 111:108 / 115:112 |
| swizzle (SW_MODE) | 124:120 |
| type | 127:124 (8 1D, 9 2D, 10 3D, 11 cube, 12/13 arrays, 14/15 MSAA) |
| depth-1 | 139:128 |
| base array | 156:144 |

`decode_image` rejects all-zero, resource level != 1, type < 8, base 0,
last level < base level, and impossible extents.

## Buffer descriptor (V#, 4 dwords)

| Field | Bits |
|---|---|
| base address | 47:0 |
| stride | 61:48 |
| num_records | 95:64 |
| dst_sel | 107:96 (3 bits each) |
| format (GFX10_FORMAT) | 118:112 |
| resource level (must be 1) | 120 (WORD3[24]) |
| type (must be 0) | 127:126 |

`decode_buffer` rejects all-zero, type != 0, resource level != 1, base 0 and
num_records 0.

The logged cell `[1f9bb000,0,00000100,1bcb6b7d]` decodes as a V#: base
0x1f9bb000, stride 0, 256 bytes, GFX10_FORMAT 54 (`2_10_10_10_UINT`), i.e. a
packed vertex buffer, not a texture. The same 8-dword cell is not an image
(resource level 0), which is why the table range contains vertex data.

## Translation

`mirror_table_range` tries the content map first; on a miss it decodes the
cell, finds the resource containing the base address (`resource_containing`),
and creates the host SRV at the destination cell (2D/1D/3D/cube/arrays; MSAA
and unknown formats are rejected). Decoded cells are added to the content map
and to the host-cell set, so later frames hit. Outside the declared range the
mirror widens to four cells; a widened cell that is not a valid descriptor is
written as a null descriptor instead of raw bytes. Counters in CPU-PROFILE:
`desc_decode_image`, `desc_decode_buffer`, `desc_decode_no_resource`,
`desc_decode_reject`.
