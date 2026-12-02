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
    let a = [1, 2, 3, 255, 10, 20, 30, 255];
    let b = [1, 2, 3, 255, 15, 10, 30, 255];
    let image = |data| Image {
        width: 2,
        height: 1,
        pitch: 8,
        data,
    };
    let diff = diff_image(image(&a), image(&b)).unwrap();
    assert_eq!(&diff.data[..4], &a[..4]);
    assert_eq!(&diff.data[4..], &[20, 40, 0, 255]);
    let mut png = Vec::new();
    write_png(&diff, &mut png).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.windows(4).any(|w| w == b"IHDR"));
}

#[test]
fn identical_diff_keeps_source_pixels() {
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
    assert_eq!(diff.data, a);
}
