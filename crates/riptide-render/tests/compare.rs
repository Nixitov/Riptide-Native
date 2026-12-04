use riptide_render::compare::{CompareError, Image, compare, diff_image, write_png};

#[test]
fn exact_match_ignores_padding_and_trailing_bytes() {
    let a = [1, 2, 3, 4, 80, 5, 6, 7, 8, 90, 91];
    let b = [1, 2, 3, 4, 70, 71, 5, 6, 7, 8];
    let image = |data, pitch| Image {
        width: 1,
        height: 2,
        pitch,
        data,
    };

    let result = compare(image(&a, 5), image(&b, 6)).unwrap();
    assert!(result.exact);
    assert_eq!(result.hash_a, result.hash_b);
    assert_eq!(result.hash_a, blake3::hash(&[1, 2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(result.psnr_db, f64::INFINITY);
    assert_eq!(result.differing_pixels, 0);
    assert_eq!(result.diff_bbox, None);
}

#[test]
fn psnr_counts_alpha_and_all_samples() {
    let a = [0; 16];
    let mut b = a;
    b[7] = 255; // Alpha at (1, 0).
    let image = |data| Image {
        width: 2,
        height: 2,
        pitch: 8,
        data,
    };

    let result = compare(image(&a), image(&b)).unwrap();
    assert!(!result.exact);
    assert_ne!(result.hash_a, result.hash_b);
    // One squared error of 255^2 over 16 samples: 10 * log10(16).
    assert!((result.psnr_db - 12.041_199_826_559_248).abs() < 1e-12);
    assert_eq!(result.differing_pixels, 1);
    assert_eq!(result.diff_bbox, Some((1, 0, 2, 1)));
}

#[test]
fn bbox_encloses_disjoint_pixels_once_each() {
    let a = [0; 48];
    let mut b = a;
    b[8] = 20; // Red at (2, 0).
    b[36..40].fill(40); // All channels at (1, 2).
    let image = |data| Image {
        width: 4,
        height: 3,
        pitch: 16,
        data,
    };

    let result = compare(image(&a), image(&b)).unwrap();
    assert_eq!(result.differing_pixels, 2);
    assert_eq!(result.diff_bbox, Some((1, 0, 3, 3)));
}

#[test]
fn malformed_images_and_mismatched_dimensions_are_named_errors() {
    let valid = Image {
        width: 1,
        height: 2,
        pitch: 4,
        data: &[0; 8],
    };
    let zero_width = Image { width: 0, ..valid };
    let zero_height = Image { height: 0, ..valid };
    let row_overflow = Image {
        width: usize::MAX / 4 + 1,
        pitch: usize::MAX,
        ..valid
    };
    let span_overflow = Image {
        pitch: usize::MAX,
        ..valid
    };
    assert_eq!(compare(zero_width, zero_width), Err(CompareError::ZeroSize));
    assert_eq!(
        compare(zero_height, zero_height),
        Err(CompareError::ZeroSize)
    );
    assert_eq!(
        compare(valid, Image { pitch: 3, ..valid }),
        Err(CompareError::PitchTooSmall { pitch: 3, min: 4 })
    );
    assert_eq!(
        compare(
            Image {
                pitch: 6,
                data: &[0; 9],
                ..valid
            },
            valid,
        ),
        Err(CompareError::ShortBuffer { len: 9, min: 10 })
    );
    assert_eq!(
        compare(row_overflow, row_overflow),
        Err(CompareError::Overflow)
    );
    assert_eq!(compare(valid, span_overflow), Err(CompareError::Overflow));
    // Both shapes have eight active bytes. Equal byte counts do not make a match.
    assert_eq!(
        compare(
            valid,
            Image {
                width: 2,
                height: 1,
                pitch: 8,
                ..valid
            },
        ),
        Err(CompareError::DimensionMismatch {
            a: (1, 2),
            b: (2, 1)
        })
    );
}

#[test]
fn diff_image_highlights_changed_pixels_and_writes_png() {
    let a = [
        1, 2, 3, 9, 10, 20, 30, 31, 40, 50, 60, 61, 70, 80, 90, 91, 100, 110, 120, 121, 130, 140,
        150, 151,
    ];
    let mut b = a;
    b[4..8].copy_from_slice(&[15, 10, 30, 40]);
    b[20..24].copy_from_slice(&[140, 150, 160, 161]);
    let image = |data| Image {
        width: 3,
        height: 2,
        pitch: 12,
        data,
    };
    let diff = diff_image(image(&a), image(&b)).unwrap();
    assert_eq!(&diff.data[4..8], &[20, 40, 0, 255]);
    let comparison = compare(image(&a), image(&b)).unwrap();
    assert_eq!(comparison.diff_bbox, Some((1, 0, 3, 2)));
    for y in 0..2 {
        for x in 0..3 {
            let offset = (y * 3 + x) * 4;
            let changed = a[offset..offset + 4] != b[offset..offset + 4];
            if changed {
                let (x0, y0, x1, y1) = comparison.diff_bbox.unwrap();
                assert!((x0..x1).contains(&x) && (y0..y1).contains(&y));
                assert_eq!(diff.data[offset + 3], 255);
            } else {
                assert_eq!(&diff.data[offset..offset + 3], &a[offset..offset + 3]);
                assert_eq!(diff.data[offset + 3], 255);
            }
        }
    }
    let mut png = Vec::new();
    write_png(&diff, &mut png).unwrap();
    let (width, height, pixels) = decode_png(&png);
    assert_eq!((width, height), (3, 2));
    assert_eq!(pixels, diff.data);
}

#[test]
fn identical_diff_keeps_source_rgb_with_opaque_alpha() {
    let a = [4, 5, 6, 7];
    let diff = diff_image(
        Image {
            width: 1,
            height: 1,
            pitch: 4,
            data: &a,
        },
        Image {
            width: 1,
            height: 1,
            pitch: 4,
            data: &a,
        },
    )
    .unwrap();
    assert_eq!(diff.data, [4, 5, 6, 255]);
    let mut png = Vec::new();
    write_png(&diff, &mut png).unwrap();
    assert_eq!(decode_png(&png), (1, 1, vec![4, 5, 6, 255]));
}

#[test]
fn diff_image_highlights_alpha_only_changes_on_black_pixels() {
    let a = [0, 0, 0, 0];
    let b = [0, 0, 0, 1];
    let diff = diff_image(
        Image {
            width: 1,
            height: 1,
            pitch: 4,
            data: &a,
        },
        Image {
            width: 1,
            height: 1,
            pitch: 4,
            data: &b,
        },
    )
    .unwrap();
    assert_eq!(diff.data, [4, 4, 4, 255]);
}

#[test]
fn diff_image_distinguishes_alpha_only_changes_from_identical_source_rgb() {
    for (gray, alpha) in [(4, 1), (255, 64)] {
        let a = [gray, gray, gray, 0, gray, gray, gray, 0];
        let mut b = a;
        b[7] = alpha;
        let image = |data| Image {
            width: 2,
            height: 1,
            pitch: 8,
            data,
        };

        let diff = diff_image(image(&a), image(&b)).unwrap();
        assert_eq!(&diff.data[..4], &[gray, gray, gray, 255]);
        assert_eq!(diff.data[7], 255);
        assert_ne!(
            &diff.data[..3],
            &diff.data[4..7],
            "alpha-only change must stand out from unchanged gray {gray}"
        );
    }
}

#[test]
fn wide_png_uses_multiple_stored_blocks_and_round_trips() {
    let width = 200;
    let height = 100;
    let data: Vec<u8> = (0..width * height * 4).map(|n| (n % 251) as u8).collect();
    let image = riptide_render::compare::RgbaImage {
        width,
        height,
        data: data.clone(),
    };
    let mut png = Vec::new();
    write_png(&image, &mut png).unwrap();
    assert_eq!(decode_png(&png), (width, height, data));
}

fn decode_png(png: &[u8]) -> (usize, usize, Vec<u8>) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let mut offset = 8;
    let mut header = None;
    let mut idat = Vec::new();
    let mut saw_end = false;
    while offset < png.len() {
        let len = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
        let kind = &png[offset + 4..offset + 8];
        let data = &png[offset + 8..offset + 8 + len];
        let crc = u32::from_be_bytes(png[offset + 8 + len..offset + 12 + len].try_into().unwrap());
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(data);
        assert_eq!(test_crc32(&crc_input), crc, "bad CRC in {kind:?}");
        match kind {
            b"IHDR" => {
                assert_eq!(len, 13);
                let width = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
                let height = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
                assert_eq!(&data[8..13], &[8, 6, 0, 0, 0]);
                header = Some((width, height));
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => {
                assert!(data.is_empty());
                saw_end = true;
                offset += len + 12;
                break;
            }
            _ => {}
        }
        offset += len + 12;
    }
    assert!(saw_end);
    assert_eq!(offset, png.len());
    let (width, height) = header.expect("missing IHDR");
    assert!(idat.len() >= 6);
    assert_eq!(idat[0] & 0x0f, 8);
    assert_eq!(idat[1] & 0x20, 0);
    assert_eq!(u16::from_be_bytes([idat[0], idat[1]]) % 31, 0);
    let expected_adler = u32::from_be_bytes(idat[idat.len() - 4..].try_into().unwrap());
    let deflate = &idat[2..idat.len() - 4];
    let mut raw = Vec::new();
    let mut at = 0;
    loop {
        let control = deflate[at];
        at += 1;
        assert_eq!(control & 0b110, 0, "block must be stored");
        let final_block = control & 1 != 0;
        let len = u16::from_le_bytes(deflate[at..at + 2].try_into().unwrap());
        let nlen = u16::from_le_bytes(deflate[at + 2..at + 4].try_into().unwrap());
        at += 4;
        assert_eq!(len, !nlen);
        raw.extend_from_slice(&deflate[at..at + usize::from(len)]);
        at += usize::from(len);
        if final_block {
            break;
        }
    }
    assert_eq!(at, deflate.len());
    assert_eq!(test_adler32(&raw), expected_adler);
    let row_bytes = width * 4;
    let mut pixels = Vec::with_capacity(row_bytes * height);
    for row in raw.chunks_exact(row_bytes + 1) {
        assert_eq!(row[0], 0, "filter must be None");
        pixels.extend_from_slice(&row[1..]);
    }
    assert_eq!(raw.len(), height * (row_bytes + 1));
    (width, height, pixels)
}

fn test_adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for byte in bytes {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn test_crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0_u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}
