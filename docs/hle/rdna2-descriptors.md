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

## Xbox Series image descriptor, derived from 1,196 pairs

The title also writes the 32-byte image descriptor its own SRV creates used.
It is the same hardware layout the host driver writes for a host view: for the
composite's 3840x2160 texture the host's descriptor in `crash-3` and the
title's cell in `probe-a` agree word-for-word except the base. `decode_image`
rejects it (the base is not shifted by 8, so every later field moves), so
`decode_xbox_image` decodes it when the GFX10 decode rejects.

Derived from the 1,196 distinct `(descriptor, resource description)` pairs the
host's own `CreateShaderResourceView` logged in `crash-3`, plus `probe-a`:

| Field | Bits |
|---|---|
| base address (byte address) | 47:0 (WORD0, WORD1[15:0]) |
| mip levels - 1 | WORD2[31:28] |
| width - 1 | WORD4[13:0] |
| height - 1 | WORD5[13:0] |
| depth / array size - 1 | WORD5[24:17] |
| base level | WORD7[3:0] |
| last level | WORD7[7:4] |
| type: 0 1D, 1 2D (array if depth > 1), 2 3D | WORD4[23:22] |
| format/tile code | WORD3[23:0] |
| marker 0x30 / 0x03 | WORD3[31:24], WORD6[31:24] |

`WORD4[23:22]` is 0 for the 1D, 1 for the 2D and 2 for the 3D pairs; a 2D
descriptor with a nonzero depth field is a 2D array. The `WORD3[23:0]` code is
stable per DXGI format, so it is a lookup (`xbox_format_code_to_dxgi`) rather
than a bit field; the SRGB pair (28/29) and two cross-family pairs share a
code, and the created host view takes its format from the resource.

## Translation

`mirror_table_range` tries the content map first. A view API passes a 64-byte
placed-view record while a cell holds 32 bytes, so the map also records the
32-byte prefix (`descriptor_key_prefix`). On a miss the mirror asks
`srv_descriptors` (the console words the title's own SRV create registered)
and builds the host view for that record's resource and description
(`translate_from_srv_record`, counter `desc_srv_record_hit`). Only after that
does it decode the cell (GFX10 first, then the Xbox layout), find the resource
containing the base address (`resource_containing`), and create the host SRV
at the destination cell (2D/1D/3D/cube/arrays; MSAA and unknown formats are
rejected). Decoded cells are added to the content map and to the host-cell set,
so later frames hit. Outside the declared range the mirror widens to four
cells; a widened cell that is not a valid descriptor is written as a null
descriptor instead of raw bytes. Counters in CPU-PROFILE: `desc_decode_image`,
`desc_decode_buffer`, `desc_decode_no_resource`, `desc_decode_reject`,
`desc_srv_record_hit`.
