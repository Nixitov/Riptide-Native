//! Command-line interface for comparing two raw RGBA8 frame files.
//!
//! # Exit codes
//! - `0` – frames match (or PSNR ≥ threshold)
//! - `1` – frames differ (and PSNR < threshold, or no threshold given)
//! - `2` – usage or I/O error

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{fmt, fs};

use super::{Image, compare, diff_image, write_png};

const USAGE: &str = "usage: frame_compare <a.raw> <b.raw> --width W --height H --pitch P \
                     [--pitch-b P2] [--threshold-db T]";

/// Run the `frame_compare` CLI with the supplied arguments, writing the
/// one-line summary to `out` and any error message to `err`.
///
/// Returns `0` on a match (or PSNR ≥ threshold), `1` on a difference, and
/// `2` on a usage or I/O error.  The output format is identical to what the
/// `frame_compare` example binary produces.
pub fn run_cli<I>(args: I, out: &mut impl Write, err: &mut impl Write) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    match run_inner(args, out) {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            2
        }
    }
}

// ── internals ────────────────────────────────────────────────────────────────

#[derive(Debug)]
struct CliError(String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CliError {}

impl From<&str> for CliError {
    fn from(s: &str) -> Self {
        CliError(s.to_owned())
    }
}

impl From<String> for CliError {
    fn from(s: String) -> Self {
        CliError(s)
    }
}

fn run_inner<I>(args: I, out: &mut impl Write) -> Result<i32, CliError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut iter = args.into_iter();
    let a = PathBuf::from(iter.next().ok_or(USAGE)?);
    let b = PathBuf::from(iter.next().ok_or(USAGE)?);
    let (mut width, mut height, mut pitch, mut pitch_b) = (None, None, None, None);
    let mut threshold_db: Option<f64> = None;
    let mut diff_path: Option<PathBuf> = None;
    while let Some(flag) = iter.next() {
        let value = iter.next().ok_or(USAGE)?;
        if flag == "--diff" && diff_path.is_none() {
            diff_path = Some(PathBuf::from(value));
            continue;
        }
        let value = value.to_str().ok_or(USAGE)?;
        match flag.to_str() {
            Some("--width") if width.is_none() => width = Some(value.parse().map_err(|_| USAGE)?),
            Some("--height") if height.is_none() => {
                height = Some(value.parse().map_err(|_| USAGE)?)
            }
            Some("--pitch") if pitch.is_none() => pitch = Some(value.parse().map_err(|_| USAGE)?),
            Some("--pitch-b") if pitch_b.is_none() => {
                pitch_b = Some(value.parse().map_err(|_| USAGE)?);
            }
            Some("--threshold-db") if threshold_db.is_none() => {
                let threshold: f64 = value.parse().map_err(|_| USAGE)?;
                if !threshold.is_finite() {
                    return Err(USAGE.into());
                }
                threshold_db = Some(threshold);
            }
            _ => return Err(USAGE.into()),
        }
    }
    let (width, height, pitch) = (
        width.ok_or(USAGE)?,
        height.ok_or(USAGE)?,
        pitch.ok_or(USAGE)?,
    );
    let data_a = read_file(&a)?;
    let data_b = read_file(&b)?;
    let image = |data, pitch| Image {
        width,
        height,
        pitch,
        data,
    };
    let result = compare(
        image(&data_a, pitch),
        image(&data_b, pitch_b.unwrap_or(pitch)),
    )
    .map_err(|e| e.to_string())?;
    let bbox = match result.diff_bbox {
        Some((x0, y0, x1, y1)) => format!("{x0},{y0},{x1},{y1}"),
        None => "none".to_owned(),
    };
    writeln!(
        out,
        "exact={} hash_a={} hash_b={} psnr_db={:.6} differing_pixels={} diff_bbox={bbox}",
        result.exact, result.hash_a, result.hash_b, result.psnr_db, result.differing_pixels,
    )
    .map_err(|e| e.to_string())?;
    let code = if result.exact || threshold_db.is_some_and(|t| result.psnr_db >= t) {
        0
    } else {
        1
    };
    if code == 1
        && let Some(path) = diff_path
    {
        let image = diff_image(
            image(&data_a, pitch),
            image(&data_b, pitch_b.unwrap_or(pitch)),
        )
        .map_err(|e| e.to_string())?;
        let file = fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        write_png(&image, file).map_err(|e| e.to_string())?;
    }
    Ok(code)
}

fn read_file(path: &Path) -> Result<Vec<u8>, CliError> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()).into())
}
