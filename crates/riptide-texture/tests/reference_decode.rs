use riptide_texture::{Desc, Dimension, Layout, Swizzle, Texture, TextureDesc};

// The MIT addrlib notice for these tables is in src/lib.rs and NOTICE.
// RB+ micro-tile tables from gfx10SwizzlePattern.h: bits are in ascending
// address order. The small integer at each position selects a coordinate bit
// (1..=9: X; 10..=18: Y; 19..=27: slice); 0 contributes nothing.
#[rustfmt::skip]
const MICRO: [[[u32; 8]; 3]; 2] = [
    [
        [0, 0, 1, 2, 10, 11, 12, 3],
        [0, 0, 0, 1, 10, 11, 2, 3],
        [0, 0, 0, 0, 10, 11, 1, 2],
    ],
    [
        [0, 0, 1, 2, 10, 11, 3, 12],
        [0, 0, 0, 1, 10, 2, 3, 11],
        [0, 0, 0, 0, 1, 10, 2, 11],
    ],
];

// R_X, 16 pipes / 8 packers. These groups come from NIBBLE01, NIBBLE2 and
// NIBBLE3, via GFX10_SW_64K_R_X_1xaa_RBPLUS_PATINFO entries 42..=44.
#[rustfmt::skip]
const R_X: [[[u32; 3]; 16]; 3] = [
    [
        [0,0,0], [0,0,0], [1,0,0], [2,0,0], [10,0,0], [11,0,0], [3,0,0], [12,0,0],
        [14,8,17], [21,5,14], [20,15,7], [19,6,16], [4,0,0], [13,0,0], [7,17,0], [16,8,0],
    ],
    [
        [0,0,0], [0,0,0], [0,0,0], [1,0,0], [10,0,0], [2,0,0], [3,0,0], [11,0,0],
        [14,8,17], [21,5,14], [20,15,7], [19,6,16], [12,0,0], [4,0,0], [13,8,0], [7,16,0],
    ],
    [
        [0,0,0], [0,0,0], [0,0,0], [0,0,0], [1,0,0], [10,0,0], [2,0,0], [11,0,0],
        [14,8,17], [21,5,14], [20,15,7], [19,6,16], [3,0,0], [12,0,0], [13,7,0], [4,16,0],
    ],
];

const WIDTH: usize = 519;
const HEIGHT: usize = 271;
const LEVELS: usize = 10;
const SLICES: usize = 3;
// Use a nonzero pipe and bank value. Bits 4 and 5 are column bits, not XOR.
const PIPE_BANK_XOR: u32 = 0x89;

// Explicit addrlib tail-offset sequence, in 256-byte units, for 4 and 64 KiB.
const TAIL_4K: [usize; 8] = [8, 6, 5, 4, 3, 2, 1, 0];
const TAIL_64K: [usize; 12] = [128, 64, 32, 16, 8, 6, 5, 4, 3, 2, 1, 0];

#[derive(Clone, Copy)]
struct Mip {
    width: usize,
    height: usize,
    base: usize,
    pitch: usize,
    tail_x: usize,
    tail_y: usize,
}

struct Reference {
    mode: Swizzle,
    bytes: usize,
    block_bytes: usize,
    bw: usize,
    bh: usize,
    stride: usize,
    first_tail: usize,
    mips: Vec<Mip>,
}

impl Reference {
    // Work in elements as Addr2ComputeSurfaceAddrFromCoord does. The
    // placement extent is ceil(mip0_elements / 2^mip), not the active extent.
    fn new(mode: Swizzle, bytes: usize, texels: usize) -> Self {
        let (block_bytes, tail): (usize, &[usize]) = match mode {
            Swizzle::LINEAR => (256, &[]),
            Swizzle::SW_256B_S | Swizzle::SW_256B_D => (256, &[]),
            Swizzle::SW_4KB_S | Swizzle::SW_4KB_D => (4096, &TAIL_4K),
            Swizzle::SW_64KB_S | Swizzle::SW_64KB_D | Swizzle::SW_64KB_R_X => (65536, &TAIL_64K),
            _ => unreachable!(),
        };
        let (bw, bh) = if mode == Swizzle::LINEAR {
            (256 / bytes, 1)
        } else {
            let bits = (block_bytes / bytes).ilog2();
            (1 << bits.div_ceil(2), 1 << (bits / 2))
        };
        let padded = |extent: usize, i| extent.div_ceil(texels << i);
        let first_tail = (0..LEVELS)
            .find(|&i| {
                LEVELS - i <= tail.len() && padded(WIDTH, i) <= bw / 2 && padded(HEIGHT, i) <= bh
            })
            .unwrap_or(LEVELS);
        let mut stride = usize::from(first_tail < LEVELS) * block_bytes;
        let mut mips = Vec::new();
        for i in (0..LEVELS).rev() {
            let (base, pitch, tail_x, tail_y) = if i >= first_tail {
                let at = tail[i - first_tail];
                let even = (at & 1) | ((at & 4) >> 1) | ((at & 16) >> 2) | ((at & 64) >> 3);
                let odd = ((at & 2) >> 1) | ((at & 8) >> 2) | ((at & 32) >> 3) | ((at & 128) >> 4);
                let (mw, mh) = match bytes {
                    4 => (8, 8),
                    8 => (8, 4),
                    16 => (4, 4),
                    _ => unreachable!(),
                };
                (0, 0, odd * mw, even * mh)
            } else {
                let pitch = padded(WIDTH, i).div_ceil(bw) * bw;
                let rows = padded(HEIGHT, i).div_ceil(bh) * bh;
                let base = stride;
                stride += pitch * rows * bytes;
                (base, pitch, 0, 0)
            };
            mips.push(Mip {
                width: (WIDTH >> i).max(1).div_ceil(texels),
                height: (HEIGHT >> i).max(1).div_ceil(texels),
                base,
                pitch,
                tail_x,
                tail_y,
            });
        }
        mips.reverse();
        Self {
            mode,
            bytes,
            block_bytes,
            bw,
            bh,
            stride,
            first_tail,
            mips,
        }
    }

    // Evaluate one destination byte address per element, without production
    // lookup tables, address helpers, mip info, or contiguous-run copying.
    fn address(&self, mip: Mip, x: usize, y: usize, slice: usize) -> usize {
        let base = self.stride * slice + mip.base;
        if self.mode == Swizzle::LINEAR {
            return base + (y * mip.pitch + x) * self.bytes;
        }
        let block = (y / self.bh) * (mip.pitch / self.bw) + x / self.bw;
        let xyz = [x + mip.tail_x, y + mip.tail_y, slice];
        let get = |bit: u32| -> usize {
            if bit == 0 {
                0
            } else {
                (xyz[((bit - 1) / 9) as usize] >> ((bit - 1) % 9)) & 1
            }
        };
        let elem = self.bytes.ilog2() as usize - 2;
        let mut offset = 0;
        if self.mode == Swizzle::SW_64KB_R_X {
            for (out, [a, b, c]) in R_X[elem].into_iter().enumerate() {
                offset |= (get(a) ^ get(b) ^ get(c)) << out;
            }
            offset ^= (PIPE_BANK_XOR as usize) << 8;
        } else {
            let display = matches!(
                self.mode,
                Swizzle::SW_256B_D | Swizzle::SW_4KB_D | Swizzle::SW_64KB_D
            );
            let micro = MICRO[usize::from(display)][elem];
            for (out, bit) in micro.into_iter().enumerate() {
                offset |= get(bit) << out;
            }
            let mut x_bit =
                (micro.iter().filter(|&&bit| (1..10).contains(&bit)).count() + 1) as u32;
            let mut y_bit = (micro.iter().filter(|&&bit| bit >= 10).count() + 10) as u32;
            for out in 8..self.block_bytes.ilog2() {
                if out % 2 == 0 {
                    offset |= get(y_bit) << out;
                    y_bit += 1;
                } else {
                    offset |= get(x_bit) << out;
                    x_bit += 1;
                }
            }
        }
        base + self.block_bytes * block + offset
    }
}

#[test]
fn detile_matches_independent_addrlib_decode() {
    let cases = [
        Swizzle::LINEAR,
        Swizzle::SW_256B_S,
        Swizzle::SW_256B_D,
        Swizzle::SW_4KB_S,
        Swizzle::SW_4KB_D,
        Swizzle::SW_64KB_S,
        Swizzle::SW_64KB_D,
        Swizzle::SW_64KB_R_X,
    ];
    for mode in cases {
        for (format, bytes, texels) in [(28, 4, 1), (71, 8, 4), (98, 16, 4)] {
            let mut texture = Texture::new(&TextureDesc {
                dimension: Dimension::Tex2d,
                width: WIDTH as u32,
                height: HEIGHT as u32,
                depth_or_array: SLICES as u32,
                mips: LEVELS as u32,
                format,
                samples: 1,
                swizzle: mode,
            })
            .unwrap();
            let mut layout: Layout = texture.planes.remove(0).layout;
            if mode == Swizzle::SW_64KB_R_X {
                layout = layout.with_rb_plus_16x8(PIPE_BANK_XOR).unwrap();
            }
            let reference = Reference::new(mode, bytes, texels);
            assert_eq!(layout.size() as usize, reference.stride * SLICES);
            assert_eq!(layout.first_tail_mip() as usize, reference.first_tail);
            let mut tiled = vec![0x5a; layout.size() as usize];
            let mut written = vec![false; tiled.len()];
            let mut retiled = tiled.clone();
            let case = format!("{mode:?} DXGI {format}");
            for slice in 0..SLICES {
                for (level, &mip) in reference.mips.iter().enumerate() {
                    let width_bytes = mip.width * bytes;
                    let pitch = width_bytes + 3;
                    let len = pitch * (mip.height - 1) + width_bytes;
                    let mut expected = vec![0xcc; len];
                    for y in 0..mip.height {
                        for x in 0..mip.width {
                            let src = reference.address(mip, x, y, slice);
                            assert_eq!(
                                layout.offset(level as u32, x as u32, y as u32, slice as u32),
                                Ok(src as u64),
                                "{case} mip {level} slice {slice} at {x},{y}",
                            );
                            for at in src..src + bytes {
                                assert!(!written[at], "{case} overlapping element at {at:#x}");
                                written[at] = true;
                                let byte = ((at as u32).wrapping_mul(0x9e37_79b9) >> 24) as u8;
                                tiled[at] = byte;
                                expected[y * pitch + x * bytes + at - src] = byte;
                            }
                        }
                    }
                    let mut linear = vec![0xcc; len];
                    layout
                        .detile(&tiled, level as u32, slice as u32, &mut linear, pitch, 0)
                        .unwrap();
                    assert_eq!(linear, expected, "{case} mip {level} slice {slice}");
                    layout
                        .tile(&mut retiled, level as u32, slice as u32, &linear, pitch, 0)
                        .unwrap();
                }
            }
            // All active bytes vary with address. Padding starts at 0x5a
            // in both tiled buffers; neither direction may write padding.
            assert_eq!(retiled, tiled, "{case}");
        }
    }
}

// MIT: generated by Mesa addrlib at be9c2e25f1bd4fd32be5face7e0bd7ec4fd16919.
// Addr2ComputeSurfaceInfo gives size and first tail mip. The last value is
// FNV-1a over the little-endian u64 offsets from Addr2ComputeSurfaceAddrFromCoord,
// in mip / slice / row / column order. See NOTICE and the N4 evidence file.
#[test]
fn rx_matches_mesa_addrlib_vectors() {
    let vectors = [
        (1, 1, 1_966_080, 3, 0xa3c5_8fb0_a2b7_bf6e),
        (2, 1, 2_949_120, 3, 0x89ce_9c90_063f_13c0),
        (4, 1, 4_915_200, 4, 0x04fd_c4c7_8156_5842),
        (8, 4, 1_179_648, 2, 0x2991_ff88_198d_e4a8),
        (16, 4, 1_966_080, 3, 0xb376_0d8d_b286_ed1d),
    ];
    for (element_bytes, block, size, first_tail, hash) in vectors {
        let layout = Layout::new(&Desc {
            dimension: Dimension::Tex2d,
            width: WIDTH as u32,
            height: HEIGHT as u32,
            depth: SLICES as u32,
            mips: LEVELS as u32,
            element_bytes,
            block,
            samples: 1,
            swizzle: Swizzle::SW_64KB_R_X,
        })
        .unwrap()
        .with_rb_plus_16x8(PIPE_BANK_XOR)
        .unwrap();
        assert_eq!((layout.size(), layout.first_tail_mip()), (size, first_tail));
        let mut got = 0xcbf2_9ce4_8422_2325u64;
        for l in 0..LEVELS as u32 {
            let w = ((WIDTH as u32) >> l).max(1).div_ceil(block);
            let h = ((HEIGHT as u32) >> l).max(1).div_ceil(block);
            for s in 0..SLICES as u32 {
                for y in 0..h {
                    for x in 0..w {
                        for b in layout.offset(l, x, y, s).unwrap().to_le_bytes() {
                            got = (got ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
                        }
                    }
                }
            }
        }
        assert_eq!(got, hash, "{element_bytes} bytes per element");
    }
}
