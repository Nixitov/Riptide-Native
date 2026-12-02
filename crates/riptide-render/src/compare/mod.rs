//! Compare two RGBA8 frames without a GPU.

pub mod cli;

use blake3::{Hash, Hasher};
use thiserror::Error;

const CHANNELS: usize = 4;

/// A row-major RGBA8 image. Only the first `width * 4` bytes of each row
/// contain pixels. The last row does not need trailing padding.
#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    pub width: usize,
    pub height: usize,
    /// Byte distance between the starts of consecutive rows.
    pub pitch: usize,
    pub data: &'a [u8],
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CompareError {
    #[error("image width and height must be nonzero")]
    ZeroSize,
    #[error("image pitch {pitch} is smaller than the {min}-byte pixel row")]
    PitchTooSmall { pitch: usize, min: usize },
    #[error("image buffer has {len} bytes but needs at least {min}")]
    ShortBuffer { len: usize, min: usize },
    #[error("image size overflows usize")]
    Overflow,
    #[error("image dimensions differ: {a:?} vs {b:?}")]
    DimensionMismatch {
        a: (usize, usize),
        b: (usize, usize),
    },
}

#[derive(Debug, PartialEq)]
pub struct Comparison {
    /// All active pixel bytes are equal.
    pub exact: bool,
    /// BLAKE3 of the active bytes in row order, without padding.
    pub hash_a: Hash,
    /// BLAKE3 of the active bytes in row order, without padding.
    pub hash_b: Hash,
    /// `10 * log10(255^2 / MSE)`, where MSE is the mean squared error of
    /// all active samples, including alpha. An exact match gives positive infinity.
    pub psnr_db: f64,
    /// Number of pixels that differ in one or more channels.
    pub differing_pixels: usize,
    /// Zero-based `(x0, y0, x1, y1)` bounds, with exclusive `x1` and `y1`.
    pub diff_bbox: Option<(usize, usize, usize, usize)>,
}

/// Compare images of the same dimensions, ignoring padding.
pub fn compare(a: Image<'_>, b: Image<'_>) -> Result<Comparison, CompareError> {
    let shape_a = (a.width, a.height);
    let shape_b = (b.width, b.height);
    if shape_a != shape_b {
        return Err(CompareError::DimensionMismatch {
            a: shape_a,
            b: shape_b,
        });
    }
    if a.width == 0 || a.height == 0 {
        return Err(CompareError::ZeroSize);
    }
    let row_bytes = a
        .width
        .checked_mul(CHANNELS)
        .ok_or(CompareError::Overflow)?;
    let rows_a = rows(a, row_bytes)?;
    let rows_b = rows(b, row_bytes)?;

    let mut hash_a = Hasher::new();
    let mut hash_b = Hasher::new();
    let mut squared_error = 0_u128;
    let mut differing_pixels = 0;
    let mut diff_bbox: Option<(usize, usize, usize, usize)> = None;
    for (y, (row_a, row_b)) in rows_a.zip(rows_b).enumerate() {
        hash_a.update(row_a);
        hash_b.update(row_b);
        if row_a == row_b {
            continue;
        }
        let (pixels_a, _) = row_a.as_chunks::<CHANNELS>();
        let (pixels_b, _) = row_b.as_chunks::<CHANNELS>();
        for (x, (pixel_a, pixel_b)) in pixels_a.iter().zip(pixels_b).enumerate() {
            if pixel_a == pixel_b {
                continue;
            }
            differing_pixels += 1;
            diff_bbox = Some(match diff_bbox {
                None => (x, y, x + 1, y + 1),
                Some((x0, y0, x1, _)) => (x0.min(x), y0, x1.max(x + 1), y + 1),
            });
            for (&sample_a, &sample_b) in pixel_a.iter().zip(pixel_b) {
                let delta = u32::from(sample_a.abs_diff(sample_b));
                squared_error += u128::from(delta * delta);
            }
        }
    }

    let exact = differing_pixels == 0;
    // The validated buffer span bounds the number of active samples.
    let psnr_db = if exact {
        f64::INFINITY
    } else {
        let mse = squared_error as f64 / (row_bytes * a.height) as f64;
        10.0 * (255.0_f64.powi(2) / mse).log10()
    };
    Ok(Comparison {
        exact,
        hash_a: hash_a.finalize(),
        hash_b: hash_b.finalize(),
        psnr_db,
        differing_pixels,
        diff_bbox,
    })
}

fn rows(image: Image<'_>, row_bytes: usize) -> Result<impl Iterator<Item = &[u8]>, CompareError> {
    if image.pitch < row_bytes {
        return Err(CompareError::PitchTooSmall {
            pitch: image.pitch,
            min: row_bytes,
        });
    }
    let min = (image.height - 1)
        .checked_mul(image.pitch)
        .and_then(|offset| offset.checked_add(row_bytes))
        .ok_or(CompareError::Overflow)?;
    let data = image.data.get(..min).ok_or(CompareError::ShortBuffer {
        len: image.data.len(),
        min,
    })?;
    Ok(data.chunks(image.pitch).map(move |row| &row[..row_bytes]))
}
