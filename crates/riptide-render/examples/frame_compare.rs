//! Compare two raw RGBA8 files. Exit 0 for a match, 1 for a difference below
//! the threshold (or any difference without a threshold), and 2 on error.

use std::error::Error;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use riptide_render::compare::{Image, compare};

const USAGE: &str = "usage: frame_compare <a.raw> <b.raw> --width W --height H --pitch P \
                     [--pitch-b P2] [--threshold-db T]";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let a = PathBuf::from(args.next().ok_or(USAGE)?);
    let b = PathBuf::from(args.next().ok_or(USAGE)?);
    let (mut width, mut height, mut pitch, mut pitch_b) = (None, None, None, None);
    let mut threshold_db: Option<f64> = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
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
    let data_a = read(&a)?;
    let data_b = read(&b)?;
    let image = |data, pitch| Image {
        width,
        height,
        pitch,
        data,
    };
    let result = compare(
        image(&data_a, pitch),
        image(&data_b, pitch_b.unwrap_or(pitch)),
    )?;
    let bbox = match result.diff_bbox {
        Some((x0, y0, x1, y1)) => format!("{x0},{y0},{x1},{y1}"),
        None => "none".to_owned(),
    };
    writeln!(
        io::stdout().lock(),
        "exact={} hash_a={} hash_b={} psnr_db={:.6} differing_pixels={} diff_bbox={bbox}",
        result.exact,
        result.hash_a,
        result.hash_b,
        result.psnr_db,
        result.differing_pixels,
    )?;
    Ok(
        if result.exact || threshold_db.is_some_and(|threshold| result.psnr_db >= threshold) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        },
    )
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}
