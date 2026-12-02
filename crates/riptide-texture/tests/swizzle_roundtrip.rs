use riptide_texture::{Desc, Dimension, Layout, Swizzle};

// A fixed xorshift stream keeps every generated description and byte stable.
const SEED: u64 = 0x248_5eed_cafe_f00d;
// Eight descriptions per format/mode bounds the work even at maximum extents.
const ITERATIONS: usize = 8;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x as u32
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

fn generated_extent(rng: &mut Random, limit: u32) -> u32 {
    match rng.next() % 8 {
        0 => 1,
        1 => 257.min(limit),
        2 => 129.min(limit),
        _ => 1 + rng.next() % limit,
    }
}

fn generated_extents(rng: &mut Random, iteration: usize) -> (u32, u32) {
    // Guarantee singleton, maximum, and irregular dimensions; fill remaining
    // cases from the fixed-seed generator.
    match iteration {
        0 => (1, 1),
        1 => (257, 129),
        2 => (3, 5),
        3 => (17, 31),
        _ => (generated_extent(rng, 257), generated_extent(rng, 129)),
    }
}

#[test]
fn fixed_seed_swizzle_round_trips_and_maps_unique_elements() {
    let modes = [
        Swizzle::LINEAR,
        Swizzle::SW_256B_S,
        Swizzle::SW_256B_D,
        Swizzle::SW_4KB_S,
        Swizzle::SW_4KB_D,
        Swizzle::SW_64KB_S,
        Swizzle::SW_64KB_D,
        Swizzle::SW_64KB_R_X,
    ];
    let formats = [(1, 1), (2, 1), (4, 1), (8, 1), (16, 1), (8, 4), (16, 4)];
    let mut rng = Random(SEED);
    let mut descriptions = 0;

    for swizzle in modes {
        for (element_bytes, block) in formats {
            for iteration in 0..ITERATIONS {
                let (width, height) = generated_extents(&mut rng, iteration);
                let mips = 1 + rng.next() % 4;
                let slices = 1 + rng.next() % 3;
                let desc = Desc {
                    dimension: Dimension::Tex2d,
                    width,
                    height,
                    depth: slices,
                    mips,
                    element_bytes,
                    block,
                    samples: 1,
                    swizzle,
                };
                let mut layout = Layout::new(&desc).unwrap();
                if swizzle == Swizzle::SW_64KB_R_X {
                    layout = layout.with_rb_plus_16x8(rng.next() & 0xcf).unwrap();
                }
                let case = format!(
                    "seed {SEED:#x} {swizzle:?} {width}x{height} {element_bytes}-byte block={block} mips={mips} slices={slices} iteration={iteration}"
                );
                let mut occupied = vec![false; layout.size() as usize];
                let n = element_bytes as usize;

                for slice in 0..slices {
                    for mip in 0..mips {
                        let info = layout.mips()[mip as usize];
                        let row_bytes = info.width as usize * n;
                        let row_pitch = row_bytes + 3;
                        let linear_len = (info.height as usize - 1) * row_pitch + row_bytes;
                        let linear: Vec<u8> = (0..linear_len).map(|_| rng.byte()).collect();
                        let mut tiled = vec![0xa5; layout.size() as usize];
                        layout
                            .tile(&mut tiled, mip, slice, &linear, row_pitch, 0)
                            .unwrap_or_else(|error| panic!("{case}: tile: {error}"));
                        let mut detiled = vec![0x5a; linear_len];
                        layout
                            .detile(&tiled, mip, slice, &mut detiled, row_pitch, 0)
                            .unwrap_or_else(|error| panic!("{case}: detile: {error}"));
                        for y in 0..info.height as usize {
                            let active = y * row_pitch..y * row_pitch + row_bytes;
                            assert_eq!(&detiled[active.clone()], &linear[active], "{case}");
                        }

                        // Also start with arbitrary tiled bytes. This checks the reverse
                        // identity independently of the bytes written by tile().
                        for y in 0..info.height as usize {
                            for x in 0..info.width {
                                let at = layout.offset(mip, x, y as u32, slice).unwrap() as usize;
                                assert!(
                                    at.checked_add(n).is_some_and(|end| end <= occupied.len()),
                                    "{case}: offset {at}"
                                );
                                assert!(at.is_multiple_of(n), "{case}: unaligned offset {at}");
                                assert!(
                                    (at..at + n).all(|byte| !occupied[byte]),
                                    "{case}: overlapping element at {at}"
                                );
                                occupied[at..at + n].fill(true);
                            }
                        }

                        let random_tiled: Vec<u8> =
                            (0..layout.size() as usize).map(|_| rng.byte()).collect();
                        let mut random_linear = vec![0; linear_len];
                        layout
                            .detile(&random_tiled, mip, slice, &mut random_linear, row_pitch, 0)
                            .unwrap_or_else(|error| panic!("{case}: random detile: {error}"));
                        let mut random_retiled = vec![0; layout.size() as usize];
                        layout
                            .tile(
                                &mut random_retiled,
                                mip,
                                slice,
                                &random_linear,
                                row_pitch,
                                0,
                            )
                            .unwrap_or_else(|error| panic!("{case}: random tile: {error}"));
                        for y in 0..info.height as usize {
                            for x in 0..info.width as usize {
                                let at =
                                    layout.offset(mip, x as u32, y as u32, slice).unwrap() as usize;
                                assert_eq!(
                                    &random_retiled[at..at + n],
                                    &random_tiled[at..at + n],
                                    "{case}: random bytes at {at}"
                                );
                            }
                        }
                    }
                }
                descriptions += 1;
            }
        }
    }
    assert_eq!(descriptions, modes.len() * formats.len() * ITERATIONS);
}

#[test]
fn named_permutation_property_detects_a_perturbed_offset() {
    // Negative control: emulate a layout-table error by moving the second
    // element onto the first. The same uniqueness property must reject it.
    let layout = Layout::new(&Desc {
        dimension: Dimension::Tex2d,
        width: 2,
        height: 1,
        depth: 1,
        mips: 1,
        element_bytes: 1,
        block: 1,
        samples: 1,
        swizzle: Swizzle::SW_4KB_S,
    })
    .unwrap();
    let offsets = [
        layout.offset(0, 0, 0, 0).unwrap(),
        layout.offset(0, 0, 0, 0).unwrap(), // injected offset perturbation
    ];
    let mut seen = vec![false; layout.size() as usize];
    let has_duplicate = offsets.into_iter().any(|offset| {
        let slot = &mut seen[offset as usize];
        let duplicate = *slot;
        *slot = true;
        duplicate
    });
    assert!(
        has_duplicate,
        "element_offsets_are_unique: negative control"
    );
}
