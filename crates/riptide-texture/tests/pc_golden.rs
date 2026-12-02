//! Golden block placement and byte identity in `SW_4KB_S`.
//! The crate copies compressed blocks without decoding them. Texel decode
//! vectors must wait for a decoder.

use riptide_texture::{Dimension, Swizzle, Texture, TextureDesc};

// AMD addrlib, Mesa be9c2e25f1bd4fd32be5face7e0bd7ec4fd16919:
// src/amd/addrlib/src/gfx10/gfx10SwizzlePattern.h, zero-based rows 3 and 4 of
// GFX10_SW_4K_S_RBPLUS_PATINFO select rows 3 and 4 of GFX10_SW_PATTERN_NIBBLE01.
// In gfx10addrlib.cpp, ConvertSwizzlePatternToEquation maps these entries
// to byte address bits. ComputeSurfaceAddrFromCoordMacroTiled adds no base
// offset for slice 0, mip 0 and the first tile of a single-mip surface.
// Only X0 and Y0 can be set in this 2x2 grid. The order is (0,0), (1,0),
// (0,1), (1,1). A single block uses only (0,0).
const OFFSETS_8: [usize; 4] = [0, 8, 16, 24]; // X0 at bit 3; Y0 at bit 4.
const OFFSETS_16: [usize; 4] = [0, 64, 16, 80]; // X0 at bit 6; Y0 at bit 4.

fn check_blocks<const N: usize>(format: u32, blocks: [[u8; N]; 4], offsets: [usize; 4]) {
    const PADDING: u8 = 0xcd;

    for side in [1, 2] {
        let texels = (side * 4) as u32;
        let texture = Texture::new(&TextureDesc {
            dimension: Dimension::Tex2d,
            width: texels,
            height: texels,
            depth_or_array: 1,
            mips: 1,
            format,
            samples: 1,
            swizzle: Swizzle::SW_4KB_S,
        })
        .unwrap();
        let layout = &texture.planes[0].layout;
        let case = format!("DXGI {format}, {side}x{side} blocks");
        assert_eq!(layout.size(), 4096, "{case}");

        let blocks = &blocks[..side * side];
        let mut tiled = [PADDING; 4096];
        for (block, offset) in blocks.iter().zip(offsets) {
            tiled[offset..offset + N].copy_from_slice(block);
        }

        let row_pitch = side * N;
        let mut linear = vec![PADDING; side * row_pitch];
        layout
            .detile(&tiled, 0, 0, &mut linear, row_pitch, 0)
            .unwrap();
        assert_eq!(linear, blocks.as_flattened(), "{case}: detile");

        let mut retiled = [PADDING; 4096];
        layout
            .tile(&mut retiled, 0, 0, &linear, row_pitch, 0)
            .unwrap();
        let mismatch = retiled
            .iter()
            .zip(tiled)
            .position(|(&got, want)| got != want);
        assert_eq!(mismatch, None, "{case}: first mismatched tiled byte offset");
    }
}

#[test]
fn bc1_sw_4kb_s_golden() {
    // Khronos, COMPRESSED_RGBA_S3TC_DXT1_EXT: two RGB565 endpoints, then
    // sixteen 2-bit indices. Reversing the endpoints selects punch-through.
    // https://registry.khronos.org/OpenGL/extensions/EXT/EXT_texture_compression_s3tc.txt
    let blocks = [
        [0x00, 0xf8, 0x1f, 0x00, 0xe4, 0x39, 0x4e, 0x93],
        [0x1f, 0x00, 0x00, 0xf8, 0xe4, 0x39, 0x4e, 0x93],
        [0xe0, 0x07, 0x1f, 0x00, 0x1b, 0x6c, 0xb1, 0xc6],
        [0x1f, 0x00, 0xe0, 0x07, 0x1b, 0x6c, 0xb1, 0xc6],
    ];
    check_blocks(71, blocks, OFFSETS_8); // DXGI_FORMAT_BC1_UNORM
}

#[test]
fn bc4_sw_4kb_s_golden() {
    // Khronos, COMPRESSED_RED_RGTC1: two unsigned endpoints select the
    // interpolation mode by order. The sixteen 3-bit indices cycle through 0..7.
    // https://registry.khronos.org/OpenGL/extensions/ARB/ARB_texture_compression_rgtc.txt
    let blocks = [
        [0x7e, 0x00, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa],
        [0x14, 0x78, 0x1a, 0xeb, 0x23, 0x1a, 0xeb, 0x23],
        [0xff, 0x01, 0xac, 0x8f, 0x68, 0xac, 0x8f, 0x68],
        [0x40, 0x40, 0x3e, 0xa2, 0xb1, 0x3e, 0xa2, 0xb1],
    ];
    check_blocks(80, blocks, OFFSETS_8); // DXGI_FORMAT_BC4_UNORM
}

#[test]
fn bc7_sw_4kb_s_golden() {
    // Microsoft, "Mode 6": 7 mode bits, two RGBA endpoints with 7 bits per
    // component, one P-bit per endpoint, then indices 0..15 (index 0 uses 3 bits).
    // https://learn.microsoft.com/windows/win32/direct3d11/bc7-format-mode-reference#mode-6
    let blocks = [
        [
            0x40, 0xc0, 0x1f, 0xf0, 0x07, 0xfc, 0x01, 0x7f, 0x11, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ],
        [
            0xc0, 0x05, 0x78, 0x01, 0x5e, 0x80, 0x17, 0xe0, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ],
        [
            0x40, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x11, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ],
        [
            0xc0, 0x1f, 0xf0, 0x07, 0xfc, 0x01, 0x7f, 0xc0, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ],
    ];
    check_blocks(98, blocks, OFFSETS_16); // DXGI_FORMAT_BC7_UNORM
}
