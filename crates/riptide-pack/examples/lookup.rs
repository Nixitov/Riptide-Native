use std::{env, ffi::OsString, fs, io::Write, process::ExitCode};

use riptide_pack::{PackReader, PipelineKey, Stage};

const USAGE: &str = "usage: lookup <pack.hsh> <stage> <key-hex>";

fn main() -> ExitCode {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    run(
        env::args_os().skip(1),
        &mut stdout.lock(),
        &mut stderr.lock(),
    )
}

fn run(
    mut args: impl Iterator<Item = OsString>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> ExitCode {
    let (Some(path), Some(stage), Some(key)) = (args.next(), args.next(), args.next()) else {
        let _ = writeln!(stderr, "{USAGE}");
        return ExitCode::FAILURE;
    };
    let stage = stage.to_string_lossy();
    let Some(stage) = Stage::from_name(&stage) else {
        let _ = writeln!(stderr, "unknown stage {stage:?}");
        return ExitCode::FAILURE;
    };
    let key = key.to_string_lossy();
    let Some(hash) = decode_key(&key) else {
        let _ = writeln!(stderr, "key must be 64 hexadecimal characters");
        return ExitCode::FAILURE;
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = writeln!(stderr, "cannot read {path:?}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut reader = match PackReader::open(bytes) {
        Ok(reader) => reader,
        Err(error) => {
            let _ = writeln!(stderr, "cannot open pack: {error}");
            return ExitCode::FAILURE;
        }
    };
    match reader.lookup(&PipelineKey { hash, stage }) {
        Ok(blob) => {
            let _ = writeln!(stdout, "length={} hash={}", blob.len(), hash_hex(blob));
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(stderr, "{error}");
            ExitCode::FAILURE
        }
    }
}

fn decode_key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(key)
}

fn hash_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::{decode_key, run};
    use std::ffi::OsString;

    #[test]
    fn accepts_exactly_64_hex_characters() {
        let key = "aB".repeat(32);
        assert_eq!(decode_key(&key), Some([0xab; 32]));
    }

    #[test]
    fn rejects_wrong_lengths_and_non_hex() {
        assert_eq!(decode_key(&"a".repeat(63)), None);
        assert_eq!(decode_key(&"a".repeat(65)), None);
        assert_eq!(decode_key(&"g".repeat(64)), None);
    }

    #[test]
    fn rejects_a_non_ascii_byte_string_with_the_right_length() {
        let key = format!("aé{}", "a".repeat(61));
        assert_eq!(key.len(), 64);
        assert_eq!(decode_key(&key), None);
    }

    #[cfg(unix)]
    #[test]
    fn looks_up_a_pack_from_non_utf8_native_arguments() {
        use riptide_pack::{PackBuilder, Stage};
        use std::{fs, os::unix::ffi::OsStringExt, path::PathBuf};

        let blob = b"lookup result";
        let mut builder = PackBuilder::default();
        let key = builder
            .add(Stage::Cs, b"compute", b"mode=default", blob.to_vec())
            .expect("add pipeline");
        let (pack, _) = builder.build().expect("build pack");
        let mut name = format!("lookup-{}-", std::process::id()).into_bytes();
        name.extend_from_slice(b"\xff.hsh");
        let path = std::env::temp_dir().join(PathBuf::from(OsString::from_vec(name)));
        fs::write(&path, pack).expect("write pack");

        let key_hex = key
            .hash
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let args = [
            path.as_os_str().to_owned(),
            OsString::from("CS"),
            OsString::from(key_hex),
        ];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status = run(args.into_iter(), &mut stdout, &mut stderr);
        assert_eq!(status, std::process::ExitCode::SUCCESS);
        assert_eq!(
            String::from_utf8(stdout).expect("text output"),
            format!(
                "length={} hash={}\n",
                blob.len(),
                "b1f1a424375eeb32d5850ecba16b41610363c258c9aa26d53d90ee1c93cf14c6"
            )
        );
        assert!(stderr.is_empty());
        fs::remove_file(path).expect("remove pack");
    }

    #[test]
    fn keeps_text_argument_diagnostics() {
        let key = OsString::from("00".repeat(32));
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();

        let status = run(
            [
                OsString::from("pack.hsh"),
                OsString::from("unknown"),
                key.clone(),
            ]
            .into_iter(),
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(status, std::process::ExitCode::FAILURE);
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            "unknown stage \"unknown\"\n"
        );

        let mut stderr = Vec::new();
        let status = run(
            [
                OsString::from("pack.hsh"),
                OsString::from("CS"),
                OsString::from("z".repeat(64)),
            ]
            .into_iter(),
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(status, std::process::ExitCode::FAILURE);
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            "key must be 64 hexadecimal characters\n"
        );
    }
}
