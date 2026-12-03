//! Report native pack key coverage for existing slot-86 graphics dumps.
//!
//! Usage: `native_pack_coverage <dump-dir|<id>-stream.txt> <pack.hsh>`
//! Use the same translator revision, build profile, features, and settings as
//! the loader. The audit checks pack entries, not shader or PSO validity.

use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use riptide_pack::{PackLookupError, PackReader};
use riptide_render::roots::native_pack_key;
use riptide_shader::HwStage;

fn dump_id(path: &Path) -> Option<&str> {
    let id = path.file_name()?.to_str()?.strip_suffix("-stream.txt")?;
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

fn streams(dump: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let metadata = fs::metadata(dump).map_err(|error| format!("{}: {error}", dump.display()))?;
    if !metadata.is_dir() {
        if dump_id(dump).is_none() {
            return Err(format!("expected an <id>-stream.txt file: {}", dump.display()).into());
        }
        return Ok(vec![dump.to_owned()]);
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(dump)? {
        let path = entry?.path();
        if dump_id(&path).is_some() {
            paths.push(path);
        }
    }
    if paths.is_empty() {
        return Err(format!("no <id>-stream.txt files in {}", dump.display()).into());
    }
    paths.sort_unstable();
    Ok(paths)
}

fn dump_layout(text: &str) -> String {
    let mut count = None;
    let mut elements = Vec::new();
    for row in text.lines().map(str::trim) {
        if let Some(value) = row.strip_prefix("input elements=") {
            count = value
                .split_ascii_whitespace()
                .next()
                .and_then(|count| count.parse::<usize>().ok());
        } else if row.starts_with('[') {
            elements.push(row);
        }
    }
    match count {
        None => "not recorded".to_owned(),
        Some(0) => "empty".to_owned(),
        Some(count) if count == elements.len() => elements.join("; "),
        Some(count) => format!("unavailable ({count} elements declared)"),
    }
}

fn audit(dump: &Path, pack_path: &Path, mut out: impl Write) -> Result<(), Box<dyn Error>> {
    let streams = streams(dump)?;
    let bytes =
        fs::read(pack_path).map_err(|error| format!("read {}: {error}", pack_path.display()))?;
    let mut pack = PackReader::open(bytes)
        .map_err(|error| format!("open {}: {error}", pack_path.display()))?;
    writeln!(out, "Coverage is limited to the supplied slot-86 dumps.")?;
    writeln!(
        out,
        "Keys use this build and its translation settings (node mask=0, flags=0)."
    )?;
    let (mut present, mut missing, mut missing_input) = (0, 0, 0);
    for stream in &streams {
        let id = dump_id(stream).expect("selected slot-86 stream path");
        let text = fs::read_to_string(stream)
            .map_err(|error| format!("read {}: {error}", stream.display()))?;
        let layout = dump_layout(&text);
        let stages: Vec<_> = text
            .lines()
            .map(str::trim_start)
            .filter(|row| row.starts_with("at="))
            .filter_map(|row| {
                let fields = row.split_ascii_whitespace();
                if !fields.clone().any(|field| {
                    field
                        .strip_prefix("bytes=")
                        .is_some_and(|bytes| bytes.parse::<usize>().is_ok_and(|bytes| bytes > 0))
                }) {
                    return None;
                }
                fields
                    .into_iter()
                    .find_map(|field| field.strip_prefix("stage="))
            })
            .collect();
        for (stage, label, suffix) in [(HwStage::Vs, "VS", "vertex"), (HwStage::Ps, "PS", "pixel")]
        {
            if !stages.contains(&suffix) {
                continue;
            }
            let file = format!("{id}-{suffix}.bin");
            let path = stream.with_file_name(&file);
            let context =
                format!("stream={id}-stream.txt layout={layout:?} stage={label} file={file}");
            let container = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    writeln!(out, "missing-input {context}")?;
                    missing_input += 1;
                    continue;
                }
                Err(error) => return Err(format!("read {}: {error}", path.display()).into()),
            };
            let key = native_pack_key(stage, &container, 0, 0).expect("VS and PS have pack keys");
            let hex = blake3::Hash::from_bytes(key.hash).to_hex();
            let status = match pack.lookup(&key) {
                Ok(_) => {
                    present += 1;
                    "present"
                }
                Err(PackLookupError::Miss(_)) => {
                    missing += 1;
                    "missing"
                }
                Err(error) => return Err(format!("{context} key={hex}: {error}").into()),
            };
            writeln!(out, "{status} {context} key={hex}")?;
        }
    }
    writeln!(
        out,
        "totals streams={} present={present} missing={missing} missing-input={missing_input}",
        streams.len()
    )?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [dump, pack] = args.as_slice() else {
        eprintln!("usage: native_pack_coverage <dump-dir|<id>-stream.txt> <pack.hsh>");
        return ExitCode::from(2);
    };
    match audit(Path::new(dump), Path::new(pack), io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("native_pack_coverage: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use riptide_pack::{PackBuilder, PipelineKey, Stage};
    use riptide_render::roots::native_pack_flags;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let path = std::env::temp_dir().join(format!(
                "native-pack-coverage-{}-{}",
                std::process::id(),
                time.as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reports_pack_hits_misses_and_absent_files_for_the_selected_streams() {
        let scratch = Scratch::new();
        let dir = &scratch.0;
        let first = dir.join("01-stream.txt");
        fs::write(
            &first,
            "\
call=1 size=72 stream=0x1000
  at=0x0 kind=1 size=24 stage=vertex code=0x2000 bytes=2
  at=0x18 kind=2 size=24 stage=pixel code=0x3000 bytes=2
  at=0x30 kind=12 size=24
    input elements=1 at=0x4000
    [0] POSITION index=0 format=6 slot=0 offset=0 class=0 step=0
",
        )
        .unwrap();
        fs::write(
            dir.join("02-stream.txt"),
            "\
call=2 size=72 stream=0x5000
  at=0x0 kind=6 size=24 stage=compute code=0x6000 bytes=2
  at=0x18 kind=2 size=24 stage=pixel code=0x7000 bytes=2
  at=0x30 kind=12 size=24
    input elements=1 at=0x8000
    [0] POSITION index=1 format=6 slot=0 offset=0 class=0 step=0
",
        )
        .unwrap();
        fs::write(dir.join("01-vertex.bin"), b"vs").unwrap();
        fs::write(dir.join("01-pixel.bin"), b"ps").unwrap();
        fs::write(dir.join("unrelated.txt"), "not a dump").unwrap();
        let pack = dir.join("fixture.hsh");
        let flags = native_pack_flags(0, 0);
        let mut builder = PackBuilder::default();
        let hit = builder.add(Stage::Vs, b"vs", &flags, vec![42]).unwrap();
        builder
            .add(Stage::Ps, b"ps", &native_pack_flags(0, 1), vec![43])
            .unwrap();
        let miss = PipelineKey::derive(Stage::Ps, b"ps", &flags);
        fs::write(&pack, builder.build().unwrap().0).unwrap();

        let mut output = Vec::new();
        audit(dir, &pack, &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        let hit = blake3::Hash::from_bytes(hit.hash).to_hex();
        let miss = blake3::Hash::from_bytes(miss.hash).to_hex();
        assert!(output.contains("Coverage is limited to the supplied slot-86 dumps."));
        assert!(output.contains(&format!(
            "present stream=01-stream.txt layout=\"[0] POSITION index=0 format=6 slot=0 offset=0 class=0 step=0\" stage=VS file=01-vertex.bin key={hit}"
        )));
        assert!(output.contains(&format!(
            "missing stream=01-stream.txt layout=\"[0] POSITION index=0 format=6 slot=0 offset=0 class=0 step=0\" stage=PS file=01-pixel.bin key={miss}"
        )));
        assert!(output.contains(
            "missing-input stream=02-stream.txt layout=\"[0] POSITION index=1 format=6 slot=0 offset=0 class=0 step=0\" stage=PS file=02-pixel.bin\n"
        ));
        assert!(!output.contains("02-compute.bin"));
        assert!(output.contains("totals streams=2 present=1 missing=1 missing-input=1"));

        let mut output = Vec::new();
        audit(&first, &pack, &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains("02-stream.txt"));
        assert!(output.contains("totals streams=1 present=1 missing=1 missing-input=0"));
    }
}
