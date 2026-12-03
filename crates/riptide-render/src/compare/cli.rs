//! Command-line interface for comparing raw RGBA8 or PNG frame files.
//!
//! # Exit codes
//! - `0` – frames match (or PSNR ≥ threshold)
//! - `1` – frames differ (and PSNR < threshold, or no threshold given)
//! - `2` – usage or I/O error

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::{fmt, fs, io::Cursor};

use super::{Comparison, Image, compare, diff_image, write_png};

const USAGE: &str = "usage: frame_compare <a> <b> [--png | --width W --height H --pitch P] \
                     [--pitch-b P2] [--threshold-db T] [--diff OUT.png] \
                     [--json OUT.json] [--id ID]";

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
    let mut json_path: Option<PathBuf> = None;
    let mut id: Option<String> = None;
    let mut png_input = false;
    while let Some(flag) = iter.next() {
        if flag == "--png" && !png_input {
            png_input = true;
            continue;
        }
        let value = iter.next().ok_or(USAGE)?;
        if flag == "--diff" && diff_path.is_none() {
            diff_path = Some(PathBuf::from(value));
            continue;
        }
        if flag == "--json" && json_path.is_none() {
            json_path = Some(PathBuf::from(value));
            continue;
        }
        if flag == "--id" && id.is_none() {
            id = Some(value.to_str().ok_or(USAGE)?.to_owned());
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
    validate_output_paths(&a, &b, json_path.as_deref(), diff_path.as_deref())?;
    let (width, height, data_a, data_b, pitch_a, pitch_b) = if png_input {
        if width.is_some() || height.is_some() || pitch.is_some() || pitch_b.is_some() {
            return Err(USAGE.into());
        }
        let (width_a, height_a, data_a) = read_png(&a)?;
        let (width_b, height_b, data_b) = read_png(&b)?;
        if (width_a, height_a) != (width_b, height_b) {
            return Err(format!(
                "PNG dimensions differ: {}x{} vs {}x{}",
                width_a, height_a, width_b, height_b
            )
            .into());
        }
        (width_a, height_a, data_a, data_b, width_a * 4, width_b * 4)
    } else {
        let (width, height, pitch) = (
            width.ok_or(USAGE)?,
            height.ok_or(USAGE)?,
            pitch.ok_or(USAGE)?,
        );
        (
            width,
            height,
            read_file(&a)?,
            read_file(&b)?,
            pitch,
            pitch_b.unwrap_or(pitch),
        )
    };
    let image = |data, pitch| Image {
        width,
        height,
        pitch,
        data,
    };
    let result =
        compare(image(&data_a, pitch_a), image(&data_b, pitch_b)).map_err(|e| e.to_string())?;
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
    if let Some(path) = json_path {
        write_json(
            &path,
            width,
            height,
            &result,
            threshold_db,
            id.as_deref(),
            code == 0,
        )?;
    }
    if code == 1
        && let Some(path) = diff_path
    {
        let image = diff_image(image(&data_a, pitch_a), image(&data_b, pitch_b))
            .map_err(|e| e.to_string())?;
        let file = fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        write_png(&image, file).map_err(|e| e.to_string())?;
    }
    Ok(code)
}

fn validate_output_paths(
    input_a: &Path,
    input_b: &Path,
    json_path: Option<&Path>,
    diff_path: Option<&Path>,
) -> Result<(), CliError> {
    let inputs = [
        canonical_output_path(input_a)?,
        canonical_output_path(input_b)?,
    ];
    for output in [json_path, diff_path].into_iter().flatten() {
        let canonical_output = canonical_output_path(output)?;
        if inputs.contains(&canonical_output) {
            return Err(format!(
                "output path {} collides with an input path",
                output.display()
            )
            .into());
        }
    }
    if let (Some(json), Some(diff)) = (json_path, diff_path)
        && canonical_output_path(json)? == canonical_output_path(diff)?
    {
        return Err(format!(
            "output paths {} and {} collide",
            json.display(),
            diff.display()
        )
        .into());
    }
    Ok(())
}

fn canonical_output_path(path: &Path) -> Result<PathBuf, CliError> {
    let path: PathBuf = path.components().collect();
    match fs::canonicalize(&path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let file_name = path
                .file_name()
                .ok_or_else(|| format!("{}: output path has no file name", path.display()))?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let parent =
                fs::canonicalize(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            Ok(parent.join(file_name))
        }
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

fn write_json(
    path: &Path,
    width: usize,
    height: usize,
    result: &Comparison,
    threshold_db: Option<f64>,
    id: Option<&str>,
    pass: bool,
) -> Result<(), CliError> {
    let bbox = match result.diff_bbox {
        Some((x0, y0, x1, y1)) => format!("[{x0},{y0},{x1},{y1}]"),
        None => "null".to_owned(),
    };
    // Use round-trip float notation, including for whole values and signed zero.
    let psnr = if result.psnr_db.is_finite() {
        format!("{:?}", result.psnr_db)
    } else {
        "null".to_owned()
    };
    let threshold = threshold_db
        .map(|value| format!("{value:?}"))
        .unwrap_or_else(|| "null".to_owned());
    let id_field = id
        .map(|value| format!("\"id\":{},", json_string(value)))
        .unwrap_or_default();
    let json = format!(
        "{{{id_field}\"width\":{width},\"height\":{height},\"exact\":{},\"psnr_db\":{psnr},\
         \"differing_pixels\":{},\"bbox\":{bbox},\"threshold_db\":{threshold},\"pass\":{pass}}}\n",
        result.exact, result.differing_pixels,
    );
    let file = fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    writer
        .write_all(json.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writer
        .flush()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(())
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch < ' ' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn read_file(path: &Path) -> Result<Vec<u8>, CliError> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

const MAX_PNG_BYTES: u64 = 256 * 1024 * 1024;

fn read_png(path: &Path) -> Result<(usize, usize, Vec<u8>), CliError> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len()
        > MAX_PNG_BYTES
    {
        return Err(format!("{}: PNG input exceeds 256 MiB", path.display()).into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_PNG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_PNG_BYTES {
        return Err(format!("{}: PNG input exceeds 256 MiB", path.display()).into());
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits {
        bytes: MAX_PNG_BYTES as usize,
    });
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("{}: PNG decode: {e}", path.display()))?;
    let info = reader.info();
    let width = usize::try_from(info.width)
        .map_err(|_| format!("{}: invalid PNG width", path.display()))?;
    let height = usize::try_from(info.height)
        .map_err(|_| format!("{}: invalid PNG height", path.display()))?;
    if width == 0 || height == 0 {
        return Err(format!("{}: PNG dimensions must be nonzero", path.display()).into());
    }
    let samples = reader.output_buffer_size();
    if samples > MAX_PNG_BYTES as usize {
        return Err(format!("{}: decoded PNG exceeds 256 MiB", path.display()).into());
    }
    let mut decoded = vec![0; samples];
    let frame = reader
        .next_frame(&mut decoded)
        .map_err(|e| format!("{}: PNG decode: {e}", path.display()))?;
    let color = frame.color_type;
    decoded.truncate(frame.buffer_size());
    let pixel_count = width
        .checked_mul(height)
        .ok_or_else(|| format!("{}: PNG dimensions overflow", path.display()))?;
    let channels = match color {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => {
            return Err(format!(
                "{}: PNG decoder did not expand indexed pixels",
                path.display()
            )
            .into());
        }
    };
    if decoded.len() != pixel_count.saturating_mul(channels) {
        return Err(format!("{}: PNG decoded pixel length mismatch", path.display()).into());
    }
    let mut rgba = Vec::with_capacity(
        pixel_count
            .checked_mul(4)
            .ok_or_else(|| format!("{}: PNG dimensions overflow", path.display()))?,
    );
    match color {
        png::ColorType::Rgba => rgba.extend_from_slice(&decoded),
        png::ColorType::Rgb => {
            let (pixels, _) = decoded.as_chunks::<3>();
            for pixel in pixels {
                rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            let (pixels, _) = decoded.as_chunks::<2>();
            for pixel in pixels {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &value in &decoded {
                rgba.extend_from_slice(&[value, value, value, 255]);
            }
        }
        png::ColorType::Indexed => unreachable!("indexed pixels handled above"),
    }
    Ok((width, height, rgba))
}
