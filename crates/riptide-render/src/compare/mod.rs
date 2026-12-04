//! Compare two RGBA8 frames without a GPU.

pub mod cli;

use blake3::{Hash, Hasher};
use std::io::Write;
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
    #[error("image is too large for PNG")]
    PngTooLarge,
    #[error("PNG write failed: {0}")]
    PngWrite(String),
}

/// Owned row-major RGBA8 pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Build a visual difference mask. Changed pixels use the absolute RGB difference
/// amplified by four (saturating); alpha-only changes use an amplified grayscale
/// highlight, or contrasting black or white if it matches the source RGB.
/// Unchanged pixels retain their source RGB. Every output pixel has alpha 255.
pub fn diff_image(a: Image<'_>, b: Image<'_>) -> Result<RgbaImage, CompareError> {
    compare(a, b)?;
    let row = a
        .width
        .checked_mul(CHANNELS)
        .ok_or(CompareError::Overflow)?;
    let size = row.checked_mul(a.height).ok_or(CompareError::Overflow)?;
    let mut data = Vec::with_capacity(size);
    let aa = rows(a, row)?;
    let bb = rows(b, row)?;
    for (ra, rb) in aa.zip(bb) {
        let (pixels_a, _) = ra.as_chunks::<4>();
        let (pixels_b, _) = rb.as_chunks::<4>();
        for (pa, pb) in pixels_a.iter().zip(pixels_b) {
            if pa == pb {
                data.extend_from_slice(&[pa[0], pa[1], pa[2], 255]);
            } else if pa[..3] == pb[..3] {
                let mut highlight = pa[3].abs_diff(pb[3]).saturating_mul(4);
                if pa[..3] == [highlight; 3] {
                    highlight = if highlight < 128 { 255 } else { 0 };
                }
                data.extend_from_slice(&[highlight, highlight, highlight, 255]);
            } else {
                data.extend(
                    pa[..3]
                        .iter()
                        .zip(&pb[..3])
                        .map(|(x, y)| x.abs_diff(*y).saturating_mul(4)),
                );
                data.push(255);
            }
        }
    }
    Ok(RgbaImage {
        width: a.width,
        height: a.height,
        data,
    })
}

/// Write a minimal RGBA8 PNG using stored DEFLATE blocks.
pub fn write_png(image: &RgbaImage, mut writer: impl Write) -> Result<(), CompareError> {
    if image.width == 0 || image.height == 0 {
        return Err(CompareError::ZeroSize);
    }
    let w = u32::try_from(image.width).map_err(|_| CompareError::PngTooLarge)?;
    let h = u32::try_from(image.height).map_err(|_| CompareError::PngTooLarge)?;
    let row = image
        .width
        .checked_mul(4)
        .ok_or(CompareError::PngTooLarge)?;
    let expected = row
        .checked_mul(image.height)
        .ok_or(CompareError::PngTooLarge)?;
    if image.data.len() != expected {
        return Err(CompareError::ShortBuffer {
            len: image.data.len(),
            min: expected,
        });
    }
    let raw_len = expected
        .checked_add(image.height)
        .ok_or(CompareError::PngTooLarge)?;
    let mut raw = Vec::with_capacity(raw_len);
    for pixels in image.data.chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(pixels);
    }
    let mut z = vec![0x78, 0x01];
    let mut offset = 0;
    while offset < raw.len() {
        let n = (raw.len() - offset).min(65535);
        z.push(if offset + n == raw.len() { 1 } else { 0 });
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[offset..offset + n]);
        offset += n;
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    writer
        .write_all(b"\x89PNG\r\n\x1a\n")
        .map_err(|e| CompareError::PngWrite(e.to_string()))?;
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut writer, b"IHDR", &ihdr)?;
    png_chunk(&mut writer, b"IDAT", &z)?;
    png_chunk(&mut writer, b"IEND", &[])?;
    Ok(())
}

fn png_chunk(w: &mut impl Write, kind: &[u8; 4], data: &[u8]) -> Result<(), CompareError> {
    let len = u32::try_from(data.len()).map_err(|_| CompareError::PngTooLarge)?;
    w.write_all(&len.to_be_bytes())
        .and_then(|_| w.write_all(kind))
        .and_then(|_| w.write_all(data))
        .map_err(|e| CompareError::PngWrite(e.to_string()))?;
    let mut crc_data = Vec::with_capacity(4 + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    w.write_all(&crc32(&crc_data).to_be_bytes())
        .map_err(|e| CompareError::PngWrite(e.to_string()))?;
    Ok(())
}
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for chunk in data.chunks(5552) {
        for byte in chunk {
            a += u32::from(*byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0_u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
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
