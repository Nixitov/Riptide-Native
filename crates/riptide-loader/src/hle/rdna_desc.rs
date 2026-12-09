//! RDNA2 (GFX10) resource descriptors the title writes into memory itself.
//!
//! Some tables hold raw descriptors that never passed a view API, so the
//! per-view content map cannot know them. The decode here follows the field
//! layout of Mesa 24's `src/amd/registers/gfx10-rsrc.json`
//! (`SQ_IMG_RSRC_WORD0..7`, `SQ_BUF_RSRC_WORD0..3`), which is the same layout
//! as the "RDNA 2" Instruction Set Architecture reference, section 8.2.6
//! "Image Resource" (Table 45, 256-bit resource) and section 8.1.8 "Buffer
//! Resource" (Table 37).
//!
//! Image resource (8 dwords, bits 0..255):
//!   39:0   base address, 256-byte aligned (holds address bits 47:8)
//!   51:40  min lod
//!   60:52  format (GFX10_FORMAT)
//!   77:62  width-1
//!   93:78  height-1
//!   95     resource level (must be 1)
//!   107:96 dst_sel_x/y/z/w (3 bits each)
//!   111:108 base level
//!   115:112 last level
//!   124:120 swizzle/tiling (SW_MODE)
//!   127:124 is TYPE (see below); SW_MODE is 20..24
//!   139:128 depth-1
//!   143:140 array pitch, 147:144 max mip
//!   156:144 base array
//! Fields above are compacted into dwords as Mesa's json names them:
//!   WORD0 = base low, WORD1 = base high | min lod | format | width low,
//!   WORD2 = width high | height | resource level,
//!   WORD3 = dst sel | base/last level | sw mode | type,
//!   WORD4 = depth | base array, WORD5..WORD7 = meta/compression.
//!
//! Buffer resource (4 dwords):
//!   47:0   base address
//!   61:48  stride (0..16383)
//!   63:62  cache swizzle | swizzle enable
//!   95:64  num_records
//!   98:96  dst_sel_x, 101:99 y, 104:102 z, 107:105 w
//!   118:108 format (GFX10_FORMAT)
//!   120:119 index stride, 121 add tid, 120 resource level, 121.. type
//!   bit 24 resource level (must be 1), bits 30:31 type (must be 0).

/// One decoded image (T#) descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageDesc {
    /// Byte address (`base_address << 8`).
    pub(crate) base: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: u32,
    pub(crate) base_level: u32,
    pub(crate) last_level: u32,
    pub(crate) base_array: u32,
    /// GFX10_FORMAT value.
    pub(crate) format: u32,
    /// GFX10 image type: 8 1D, 9 2D, 10 3D, 11 cube, 12 1D array,
    /// 13 2D array, 14 2D MSAA, 15 2D MSAA array.
    pub(crate) image_type: u32,
    /// SW_MODE (tiling), recorded but not used for the host view.
    pub(crate) swizzle: u32,
}

/// One decoded buffer (V#) descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BufferDesc {
    pub(crate) base: u64,
    pub(crate) stride: u32,
    pub(crate) num_records: u32,
    /// GFX10_FORMAT value.
    pub(crate) format: u32,
}

/// Decode a title-written 256-bit image descriptor. `None` for anything that
/// is not a structurally valid image: all-zero, resource level not 1, a type
/// outside 8..=15, a zero base, or impossible extents.
pub(crate) fn decode_image(words: [u32; 8]) -> Option<ImageDesc> {
    if words.iter().all(|&word| word == 0) {
        return None;
    }
    let (w0, w1, w2, w3, w4) = (words[0], words[1], words[2], words[3], words[4]);
    // WORD2 bit 31 is RESOURCE_LEVEL and must be 1 for a valid resource.
    if (w2 >> 31) & 1 != 1 {
        return None;
    }
    let image_type = (w3 >> 28) & 0xF;
    // 8..=15 are the image types (8 1D, 9 2D, 10 3D, 11 cube, 12/13 arrays,
    // 14/15 MSAA). 0..=7 are buffers/other resources.
    if image_type & 0x8 == 0 {
        return None;
    }
    let base = (u64::from(w0) | (u64::from(w1 & 0xFF) << 32)) << 8;
    if base == 0 {
        return None;
    }
    let width = ((((w1 >> 30) & 3) | ((w2 & 0xFFF) << 2)) & 0x3FFF) + 1;
    let height = ((w2 >> 14) & 0x3FFF) + 1;
    let depth = (w4 & 0x1FFF) + 1;
    let base_level = (w3 >> 12) & 0xF;
    let last_level = (w3 >> 16) & 0xF;
    if last_level < base_level || width == 0 || height == 0 || depth == 0 {
        return None;
    }
    Some(ImageDesc {
        base,
        width,
        height,
        depth,
        base_level,
        last_level,
        base_array: (w4 >> 16) & 0x1FFF,
        format: (w1 >> 20) & 0x1FF,
        image_type,
        swizzle: (w3 >> 20) & 0x1F,
    })
}

/// Decode a title-written 128-bit buffer descriptor. `None` for anything that
/// is not a structurally valid buffer: all-zero, type not 0, resource level
/// not 1, a zero base, or no records.
pub(crate) fn decode_buffer(words: [u32; 4]) -> Option<BufferDesc> {
    if words.iter().all(|&word| word == 0) {
        return None;
    }
    let (w0, w1, w2, w3) = (words[0], words[1], words[2], words[3]);
    if (w3 >> 30) & 3 != 0 || (w3 >> 24) & 1 != 1 {
        return None;
    }
    let base = u64::from(w0) | (u64::from(w1 & 0xFFFF) << 32);
    if base == 0 || w2 == 0 {
        return None;
    }
    Some(BufferDesc {
        base,
        stride: (w1 >> 16) & 0x3FFF,
        num_records: w2,
        format: (w3 >> 12) & 0x7F,
    })
}

/// Map a GFX10_FORMAT value the loading/menu path uses to a DXGI format.
pub(crate) fn gfx10_format_to_dxgi(format: u32) -> Option<u32> {
    Some(match format {
        1 => 61,   // 8_UNORM -> R8_UNORM
        7 => 56,   // 16_UNORM -> R16_UNORM
        22 => 41,  // 32_FLOAT -> R32_FLOAT
        44 => 24,  // 10_10_10_2_UNORM -> R10G10B10A2_UNORM
        50 => 24,  // 2_10_10_10_UNORM -> R10G10B10A2_UNORM
        54 => 25,  // 2_10_10_10_UINT -> R10G10B10A2_UINT
        56 => 28,  // 8_8_8_8_UNORM -> R8G8B8A8_UNORM
        65 => 11,  // 16_16_16_16_UNORM -> R16G16B16A16_UNORM
        71 => 10,  // 16_16_16_16_FLOAT -> R16G16B16A16_FLOAT
        77 => 2,   // 32_32_32_32_FLOAT -> R32G32B32A32_FLOAT
        130 => 29, // 8_8_8_8_SRGB -> R8G8B8A8_UNORM_SRGB
        169 => 71, // BC1_UNORM
        170 => 72, // BC1_SRGB
        171 => 74, // BC2_UNORM
        172 => 75, // BC2_SRGB
        173 => 77, // BC3_UNORM
        174 => 78, // BC3_SRGB
        175 => 80, // BC4_UNORM
        176 => 81, // BC4_SNORM
        177 => 83, // BC5_UNORM
        178 => 84, // BC5_SNORM
        179 => 95, // BC6_UFLOAT
        180 => 96, // BC6_SFLOAT
        181 => 98, // BC7_UNORM
        182 => 99, // BC7_SRGB
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{ImageDesc, decode_buffer, decode_image, gfx10_format_to_dxgi};

    /// A 3840x2160 8_8_8_8 UNORM 2D image at 0x1062120000, built by hand from
    /// the field table above.
    fn a_3840x2160_rgba8_image() -> [u32; 8] {
        let base = 0x10_6212_0000u64;
        let base_field = base >> 8;
        let width = 3840u32 - 1;
        let height = 2160u32 - 1;
        let w0 = base_field as u32;
        let w1 = ((base_field >> 32) as u32 & 0xFF)
            | (56u32 << 20)          // GFX10_FORMAT_8_8_8_8_UNORM
            | ((width & 3) << 30); // width low two bits
        let w2 = ((width >> 2) & 0xFFF) // width high twelve bits
            | ((height & 0x3FFF) << 14)
            | (1 << 31); // resource level
        let w3 = 4u32 | (5 << 3) | (6 << 6) | (7 << 9) // RGBA dst sel
            | (9 << 28); // TYPE = 2D
        [w0, w1, w2, w3, 0, 0, 0, 0]
    }

    #[test]
    fn a_3840x2160_rgba8_image_decodes() {
        let words = a_3840x2160_rgba8_image();
        let image: ImageDesc = decode_image(words).expect("a valid 2D image");
        assert_eq!(image.base, 0x10_6212_0000);
        assert_eq!(image.width, 3840);
        assert_eq!(image.height, 2160);
        assert_eq!(image.depth, 1);
        assert_eq!(image.base_level, 0);
        assert_eq!(image.last_level, 0);
        assert_eq!(image.image_type, 9);
        assert_eq!(gfx10_format_to_dxgi(image.format), Some(28));
    }

    #[test]
    fn the_logged_float_cells_are_rejected() {
        let cells: [[u32; 8]; 3] = [
            [0, 0, 0, 0, 0xbf80_0000, 0x3f80_0000, 0, 0xffff_ffff],
            [
                0,
                0,
                0xbf80_0000,
                0xbf80_0000,
                0,
                0xffff_ffff,
                0,
                0x3f80_0000,
            ],
            [
                0x3f80_0000,
                0xbf80_0000,
                0,
                0xffff_ffff,
                0x3f80_0000,
                0x3f80_0000,
                0,
                0,
            ],
        ];
        for cell in cells {
            assert!(decode_image(cell).is_none(), "not an image: {cell:08x?}");
            assert!(
                decode_buffer([cell[0], cell[1], cell[2], cell[3]]).is_none(),
                "not a buffer: {cell:08x?}"
            );
        }
    }

    #[test]
    fn the_logged_cell_decodes_as_a_packed_vertex_buffer_descriptor() {
        // [1f9bb000, 0, 00000100, 1bcb6b7d]: base 0x1f9bb000, stride 0,
        // 256 records, GFX10_FORMAT 54 (2_10_10_10_UINT) - a packed vertex
        // buffer, not the composite's texture.
        let words = [0x1f9b_b000u32, 0, 0x100, 0x1bcb_6b7d];
        let buffer = decode_buffer(words).expect("structurally a buffer");
        assert_eq!(buffer.base, 0x1f9b_b000);
        assert_eq!(buffer.stride, 0);
        assert_eq!(buffer.num_records, 0x100);
        assert_eq!(buffer.format, 54);
        assert_eq!(gfx10_format_to_dxgi(buffer.format), Some(25));
        // The same eight dword cell is not an image: its resource level is 0.
        let cell = [
            words[0],
            words[1],
            words[2],
            words[3],
            words[0],
            0,
            0x007e_6ec0,
            0x0080_0000,
        ];
        assert!(decode_image(cell).is_none());
    }

    #[test]
    fn the_path_formats_map_to_dxgi() {
        for (gfx10, dxgi) in [
            (56u32, 28u32), // 8_8_8_8 UNORM
            (130, 29),      // 8_8_8_8 SRGB
            (71, 10),       // 16_16_16_16 FLOAT
            (22, 41),       // 32 FLOAT
            (44, 24),       // 10_10_10_2 UNORM
            (169, 71),      // BC1 UNORM
            (181, 98),      // BC7 UNORM
            (182, 99),      // BC7 SRGB
        ] {
            assert_eq!(gfx10_format_to_dxgi(gfx10), Some(dxgi), "format {gfx10}");
        }
    }
}
