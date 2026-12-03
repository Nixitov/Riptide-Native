//! Check the blob hashes and declared shader stages in a completed pack.

use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use riptide_pack::{PackLookupError, PackReader};
use riptide_shader::HwStage;
use riptide_shader::emit::decode_host_shader;
use riptide_verify::verify;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        eprintln!("Usage: verify_pack <pack.hsh>");
        return ExitCode::from(2);
    };
    match run(Path::new(&path)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("verify_pack: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &Path) -> Result<bool, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let pack = PackReader::open(bytes)
        .map_err(|error| format!("Cannot open pack {}: {error}", path.display()))?;
    audit(pack, io::stdout().lock())
        .map_err(|error| format!("Cannot write the audit table: {error}"))
}

fn audit(mut pack: PackReader, mut out: impl Write) -> io::Result<bool> {
    writeln!(
        out,
        "{:64}  {:8}  {:6}  {:8}  RESULT",
        "KEY", "EXPECTED", "ACTUAL", "HASH"
    )?;
    // Keep the directory order. A lazy lookup checks each hash without
    // preventing the next entry from being audited if that check fails.
    let keys: Vec<_> = pack.entries().map(|entry| entry.key).collect();
    let mut passed = true;
    for key in keys {
        for byte in key.hash {
            write!(out, "{byte:02x}")?;
        }
        let expected = key.stage.name();
        let (actual, hash, failure) = match pack.lookup(&key) {
            Ok(blob) => match entry_stage(blob) {
                Ok(actual) if actual == expected => (actual, "ok", None),
                Ok(actual) => (actual, "ok", Some("stage mismatch".to_owned())),
                Err(error) => (
                    "-".to_owned(),
                    "ok",
                    Some(format!("decode failed: {}", error.escape_debug())),
                ),
            },
            Err(error) => {
                let hash = if matches!(error, PackLookupError::BlobHashMismatch { .. }) {
                    "mismatch"
                } else {
                    "unknown"
                };
                ("-".to_owned(), hash, Some(error.to_string()))
            }
        };
        passed &= failure.is_none();
        let result = failure.as_deref().unwrap_or("ok");
        writeln!(out, "  {expected:8}  {actual:6}  {hash:8}  {result}")?;
    }
    Ok(passed)
}

fn entry_stage(blob: &[u8]) -> Result<String, String> {
    if !blob.starts_with(b"RTHS") {
        return module_stage(blob);
    }
    let version = blob
        .get(4..8)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or("truncated RTHS header")?;
    if version != 1 {
        return Err(format!("unsupported RTHS version {version}"));
    }
    let host = decode_host_shader(blob).map_err(|error| format!("RTHS: {error}"))?;
    let wrapped = match host.stage {
        HwStage::Vs => "VS",
        HwStage::Ps => "PS",
        HwStage::Cs => "CS",
        HwStage::Gs => "GS",
        HwStage::Hs => "HS",
        HwStage::Es => "ES",
        HwStage::Ls => "LS",
        HwStage::Ms => "MS",
    };
    let actual = module_stage(&host.dxil)?;
    if wrapped != actual {
        return Err(format!(
            "RTHS stage {wrapped} does not match inner stage {actual}"
        ));
    }
    Ok(actual)
}

fn module_stage(blob: &[u8]) -> Result<String, String> {
    let report = verify(blob).map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    report
        .module
        .shader_model
        .map(|model| model.stage.to_ascii_uppercase())
        .ok_or_else(|| "The DXIL module has no shader model.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use riptide_pack::{PackBuilder, PipelineKey, Stage};
    use riptide_shader::emit::{HostShader, encode_host_shader};

    const VS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/vs_6_0.dxbc");

    fn pack(stage: Stage, blob: &[u8]) -> (Vec<u8>, PipelineKey) {
        let mut builder = PackBuilder::default();
        let key = builder
            .add(stage, b"vertex source", b"", blob.to_vec())
            .expect("add the shader");
        (builder.build().expect("build the pack").0, key)
    }

    fn wrapped_vs(stage: HwStage) -> Vec<u8> {
        encode_host_shader(&HostShader {
            stage,
            dxil: VS.to_vec(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
        })
    }

    fn report(bytes: Vec<u8>) -> (bool, String) {
        let reader = PackReader::open(bytes).expect("open the synthetic pack");
        let mut output = Vec::new();
        let passed = audit(reader, &mut output).expect("write the audit table");
        (passed, String::from_utf8(output).expect("UTF-8 table"))
    }

    fn hex(key: PipelineKey) -> String {
        key.hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn reports_the_key_and_matching_stages_for_a_valid_shader() {
        let (bytes, key) = pack(Stage::Vs, VS);
        let (passed, output) = report(bytes);
        assert!(passed);
        let (heading, row) = output.split_once('\n').expect("heading and row");
        assert_eq!(
            heading.split_whitespace().collect::<Vec<_>>(),
            ["KEY", "EXPECTED", "ACTUAL", "HASH", "RESULT"]
        );
        let columns: Vec<_> = row.split_whitespace().collect();
        assert_eq!(columns[0], hex(key));
        assert_eq!(&columns[1..], ["VS", "VS", "ok", "ok"]);
    }

    #[test]
    fn reports_the_same_result_for_raw_and_wrapped_shaders() {
        let (raw, _) = pack(Stage::Vs, VS);
        let (wrapped, _) = pack(Stage::Vs, &wrapped_vs(HwStage::Vs));
        let raw = report(raw);
        assert!(raw.0);
        assert_eq!(report(wrapped), raw);
    }

    #[test]
    fn names_the_key_when_the_wrapper_disagrees_with_the_inner_stage() {
        let (bytes, key) = pack(Stage::Vs, &wrapped_vs(HwStage::Cs));
        let (passed, output) = report(bytes);
        assert!(!passed);
        let row = output.lines().nth(1).expect("shader row");
        assert_eq!(row.split_whitespace().next(), Some(hex(key).as_str()));
        assert!(row.ends_with("RTHS stage CS does not match inner stage VS"));
    }

    #[test]
    fn names_the_key_for_an_invalid_wrapper() {
        let mut wrong_version = wrapped_vs(HwStage::Vs);
        wrong_version[4..8].copy_from_slice(&2u32.to_le_bytes());
        let mut truncated = wrapped_vs(HwStage::Vs);
        truncated.pop();
        for (blob, diagnostic) in [
            (wrong_version, "unsupported RTHS version 2"),
            (truncated, "RTHS: truncated translated-shader entry"),
        ] {
            let (bytes, key) = pack(Stage::Vs, &blob);
            let (passed, output) = report(bytes);
            assert!(!passed);
            let row = output.lines().nth(1).expect("shader row");
            assert_eq!(row.split_whitespace().next(), Some(hex(key).as_str()));
            assert!(row.ends_with(diagnostic), "{row}");
        }
    }

    #[test]
    fn names_a_mislabelled_shader_with_a_valid_hash() {
        let (bytes, key) = pack(Stage::Cs, VS);
        let (passed, output) = report(bytes);
        assert!(!passed);
        let row = output.lines().nth(1).expect("shader row");
        assert_eq!(
            row.split_whitespace().collect::<Vec<_>>(),
            [&hex(key), "CS", "VS", "ok", "stage", "mismatch"]
        );
    }

    #[test]
    fn names_the_corrupted_blob_and_checks_the_next_entry() {
        let mut builder = PackBuilder::default();
        for source in [b"first".as_slice(), b"second"] {
            builder
                .add(Stage::Vs, source, b"", VS.to_vec())
                .expect("add a vertex shader");
        }
        let (mut bytes, _) = builder.build().expect("build the two-entry pack");
        let reader = PackReader::open(bytes.clone()).expect("open the unmodified pack");
        let entries: Vec<_> = reader.entries().collect();
        bytes[entries[0].blob_range.start] ^= 1;

        let (passed, output) = report(bytes);
        assert!(!passed);
        let rows: Vec<_> = output.lines().skip(1).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].split_whitespace().take(4).collect::<Vec<_>>(),
            [&hex(entries[0].key), "VS", "-", "mismatch"]
        );
        assert!(rows[0].ends_with("blob hash does not match the bytes at entry 0"));
        assert_eq!(
            rows[1].split_whitespace().collect::<Vec<_>>(),
            [&hex(entries[1].key), "VS", "VS", "ok", "ok"]
        );
    }

    #[test]
    fn names_an_undecodable_container_with_a_valid_hash() {
        let (bytes, key) = pack(Stage::Vs, b"not a DXBC container");
        let (passed, output) = report(bytes);
        assert!(!passed);
        let row = output.lines().nth(1).expect("shader row");
        assert_eq!(
            row.split_whitespace().take(4).collect::<Vec<_>>(),
            [&hex(key), "VS", "-", "ok"]
        );
        assert!(row.contains("decode failed: ContainerMagic:"));
    }
}
