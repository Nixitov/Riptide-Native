//! Offline: translate one native console container and write a one-entry pack.
//!
//! Usage: `native_pack <container> <out.hsh> [node_mask] [flags]`
//!
//! This is the only place the front end translates a native container. The
//! runtime looks the entry up by the same key (`native_pack_key`) and decodes
//! the `HostShader`; it never translates.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use riptide_pack::{PackBuilder, PackError};
use riptide_render::roots::{native_pack_flags, native_pack_key, native_pack_stage};
use riptide_shader::emit::{HostShader, encode_host_shader, translate};

const HELP: &str = "\
usage: native_pack <container> <out.hsh> [node_mask] [flags]
       native_pack --merge <out.hsh> <existing.hsh> <container>...
       native_pack --merge-manifest [--allow-partial] <out.hsh> <existing.hsh> <manifest.tsv>

--merge-manifest rows are tab-separated: <container> <node_mask> <flags>
[<expected-key>]. By default a row that cannot be read, translated or verified,
or whose key does not match the expected column, makes the merge exit nonzero
and no pack is written. --allow-partial writes the pack and exits 0 so a
historical partial merge can be reproduced.
";

fn number(text: &str) -> Option<u32> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

fn parse_key_args(args: &[String]) -> Result<(u32, u32), &'static str> {
    if args.len() > 2 {
        return Err("NATIVE-PACK too many key arguments");
    }
    let parse = |index: usize| match args.get(index) {
        None => Ok(0),
        Some(value) => number(value).ok_or("NATIVE-PACK invalid key argument"),
    };
    Ok((parse(0)?, parse(1)?))
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Single {
        input: PathBuf,
        output: PathBuf,
        node_mask: u32,
        pso_flags: u32,
    },
    Merge {
        output: PathBuf,
        existing: PathBuf,
        containers: Vec<String>,
    },
    MergeManifest {
        output: PathBuf,
        existing: PathBuf,
        manifest: PathBuf,
        allow_partial: bool,
    },
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, &'static str> {
    let mut args = args.peekable();
    if args.next_if(|arg| arg == "--merge").is_some() {
        let (Some(output), Some(existing)) = (args.next(), args.next()) else {
            return Err("usage: native_pack --merge <out.hsh> <existing.hsh> <container>...");
        };
        return Ok(Command::Merge {
            output: output.into(),
            existing: existing.into(),
            containers: args.collect(),
        });
    }
    if args.next_if(|arg| arg == "--merge-manifest").is_some() {
        let rest: Vec<String> = args.collect();
        let allow_partial = rest.iter().any(|arg| arg == "--allow-partial");
        let positional: Vec<&String> = rest
            .iter()
            .filter(|arg| *arg != "--allow-partial")
            .collect();
        if positional.len() != 3 {
            return Err(
                "usage: native_pack --merge-manifest [--allow-partial] <out.hsh> <existing.hsh> <manifest.tsv>",
            );
        }
        return Ok(Command::MergeManifest {
            output: positional[0].into(),
            existing: positional[1].into(),
            manifest: positional[2].into(),
            allow_partial,
        });
    }

    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        return Err("usage: native_pack <container> <out.hsh> [node_mask] [flags]");
    };
    let key_args: Vec<_> = args.collect();
    let (node_mask, pso_flags) = parse_key_args(&key_args)?;
    Ok(Command::Single {
        input: input.into(),
        output: output.into(),
        node_mask,
        pso_flags,
    })
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("NATIVE-PACK resolve {}: {error}", path.display()))
}

fn canonical_output(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return canonical(path);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = canonical(parent)?;
    path.file_name()
        .map(|name| parent.join(name))
        .ok_or_else(|| format!("NATIVE-PACK output has no file name: {}", path.display()))
}

fn reject_aliases(command: &Command) -> Result<(), String> {
    match command {
        Command::Single { input, output, .. } => {
            let input = canonical(input)?;
            if input == canonical_output(output)? {
                return Err(format!(
                    "NATIVE-PACK input {} resolves to the output",
                    input.display()
                ));
            }
        }
        Command::Merge {
            output,
            existing,
            containers,
        } => {
            let output_path = canonical_output(output)?;
            let existing_path = canonical(existing)?;
            if output_path == existing_path {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the existing pack",
                    output_path.display()
                ));
            }
            for container in containers {
                if output_path == canonical(Path::new(container))? {
                    return Err(format!(
                        "NATIVE-PACK output {} resolves to input {container}",
                        output_path.display()
                    ));
                }
            }
        }
        Command::MergeManifest {
            output,
            existing,
            manifest,
            ..
        } => {
            let output_path = canonical_output(output)?;
            let existing_path = canonical(existing)?;
            if output_path == existing_path {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the existing pack",
                    output_path.display()
                ));
            }
            if output_path == canonical(manifest)? {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the manifest",
                    output_path.display()
                ));
            }
        }
    }
    Ok(())
}

fn log_key(stage: riptide_pack::Stage, key: riptide_pack::PipelineKey, flags: &[u8]) {
    let fingerprint = riptide_shader::emit::translation_fingerprint();
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let fp_hex: String = fingerprint
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let flags_hex: String = flags
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    eprintln!(
        "NATIVE-PACK key stage={stage:?} key={key_hex} debug_assertions={} fp={fp_hex} fp_len={} flags={flags_hex} flags_len={}",
        cfg!(debug_assertions),
        fingerprint.len(),
        flags.len()
    );
}

fn main() -> ExitCode {
    run(std::env::args().skip(1))
}

fn run(args: impl Iterator<Item = String>) -> ExitCode {
    let args: Vec<String> = args.collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let command = match parse_args(args.into_iter()) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Err(error) = reject_aliases(&command) {
        eprintln!("{error}");
        return ExitCode::from(2);
    }
    match command {
        Command::Single {
            input,
            output,
            node_mask,
            pso_flags,
        } => single_pack(input, output, node_mask, pso_flags),
        Command::Merge {
            output,
            existing,
            containers,
        } => merge_packs(output, existing, containers),
        Command::MergeManifest {
            output,
            existing,
            manifest,
            allow_partial,
        } => return merge_manifest(output, existing, manifest, allow_partial),
    }
    ExitCode::SUCCESS
}

fn merge_packs(output: PathBuf, existing: PathBuf, containers: Vec<String>) {
    // The translated entries join the pack key with the host's wave limit, and
    // the runtime derives the same limit from its adapter, so the offline pack
    // must be built for the host it will run on.
    if riptide_render::host::configure_default().is_none() {
        eprintln!("NATIVE-PACK host unknown; translator keeps no host wave limit");
    }
    let mut builder = PackBuilder::default();
    let bytes = match std::fs::read(&existing) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let mut reader = match riptide_pack::PackReader::open(bytes) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("NATIVE-PACK open {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let entries: Vec<_> = reader.entries().collect();
    for entry in entries {
        let blob = match reader.lookup(&entry.key) {
            Ok(blob) => blob.to_vec(),
            Err(error) => {
                eprintln!("NATIVE-PACK lookup {}: {error}", existing.display());
                std::process::exit(1);
            }
        };
        if let Err(error) = builder.insert(entry.key.hash, entry.key.stage, blob) {
            eprintln!("NATIVE-PACK insert: {error}");
            std::process::exit(1);
        }
    }
    let mut merged = 0;
    for input in containers {
        let input = PathBuf::from(input);
        let container = match std::fs::read(&input) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("NATIVE-PACK read {}: {error}", input.display());
                std::process::exit(2);
            }
        };
        let host = match translate(&container) {
            Ok(host) => host,
            Err(error) => {
                eprintln!("NATIVE-PACK translate {}: {error}", input.display());
                std::process::exit(1);
            }
        };
        if let Err(diagnostics) = riptide_verify::verify_with_psv0(&host.dxil) {
            for diagnostic in diagnostics {
                eprintln!("NATIVE-PACK verify {diagnostic}");
            }
            std::process::exit(1);
        }
        let Some(stage) = native_pack_stage(host.stage) else {
            eprintln!("NATIVE-PACK unsupported stage {:?}", host.stage);
            std::process::exit(1);
        };
        let flags = native_pack_flags(0, 0);
        let blob = encode_host_shader(&host);
        let key = match builder.add(stage, &container, &flags, blob) {
            Ok(key) => key,
            Err(PackError::DuplicateKey) => {
                println!(
                    "NATIVE-PACK merged stage={:?} duplicate skipped",
                    host.stage
                );
                continue;
            }
            Err(error) => {
                eprintln!("NATIVE-PACK add {}: {error}", input.display());
                std::process::exit(1);
            }
        };
        let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
        log_key(stage, key, &flags);
        println!("NATIVE-PACK merged stage={:?} key={key_hex}", host.stage);
        merged += 1;
    }
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK build: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    println!(
        "NATIVE-PACK merged entries={merged} pack={} path={}",
        bytes.len(),
        output.display()
    );
}

fn manifest_row(line: &str) -> Option<(PathBuf, u32, u32, Option<String>)> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() || line.starts_with('#') || line.starts_with("container\t") {
        return None;
    }
    let mut fields = line.split('\t');
    let container = fields.next()?;
    let node_mask = number(fields.next()?)?;
    let pso_flags = number(fields.next()?)?;
    let expected = fields
        .next()
        .map(str::to_owned)
        .filter(|value| !value.is_empty());
    Some((PathBuf::from(container), node_mask, pso_flags, expected))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct MergeCounts {
    merged: u64,
    failed: u64,
    mismatch: u64,
    duplicate: u64,
}

impl MergeCounts {
    /// A failed or mismatched row makes the whole merge untrustworthy. A
    /// duplicate is the normal result of re-running a manifest over a pack
    /// that already holds the entry, so it does not close the merge.
    fn fail_closed(&self) -> bool {
        self.failed > 0 || self.mismatch > 0
    }

    fn record(&mut self, result: RowResult) {
        match result {
            RowResult::Merged => self.merged += 1,
            RowResult::Failed => self.failed += 1,
            RowResult::Mismatch => self.mismatch += 1,
            RowResult::Duplicate => self.duplicate += 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowResult {
    Merged,
    Failed,
    Mismatch,
    Duplicate,
}

fn merge_exit(counts: &MergeCounts, allow_partial: bool) -> ExitCode {
    if counts.fail_closed() && !allow_partial {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

type TranslateRow<'a> = &'a mut dyn FnMut(&[u8]) -> Result<HostShader, String>;
type VerifyRow<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), Vec<String>>;

#[allow(clippy::too_many_arguments)]
fn manifest_row_outcome(
    builder: &mut PackBuilder,
    input: &Path,
    node_mask: u32,
    pso_flags: u32,
    expected: Option<&str>,
    line: usize,
    translate_row: TranslateRow<'_>,
    verify_row: VerifyRow<'_>,
) -> RowResult {
    let container = match std::fs::read(input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "NATIVE-PACK manifest read {} line {}: {error}",
                input.display(),
                line
            );
            return RowResult::Failed;
        }
    };
    let host = match translate_row(&container) {
        Ok(host) => host,
        Err(error) => {
            eprintln!(
                "NATIVE-PACK manifest translate {} line {}: {error}",
                input.display(),
                line
            );
            return RowResult::Failed;
        }
    };
    if let Err(diagnostics) = verify_row(&host.dxil) {
        for diagnostic in diagnostics {
            eprintln!(
                "NATIVE-PACK manifest verify {} line {}: {diagnostic}",
                input.display(),
                line
            );
        }
        return RowResult::Failed;
    }
    let Some(stage) = native_pack_stage(host.stage) else {
        eprintln!("NATIVE-PACK manifest unsupported stage {:?}", host.stage);
        return RowResult::Failed;
    };
    let Some(key) = native_pack_key(host.stage, &container, node_mask, pso_flags) else {
        eprintln!("NATIVE-PACK manifest unsupported stage {:?}", host.stage);
        return RowResult::Failed;
    };
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    if let Some(expected) = expected
        && expected != key_hex
    {
        eprintln!(
            "NATIVE-PACK manifest key mismatch {} line {} expected={expected} computed={key_hex}",
            input.display(),
            line
        );
        return RowResult::Mismatch;
    }
    let flags = native_pack_flags(node_mask, pso_flags);
    let blob = encode_host_shader(&host);
    match builder.add(stage, &container, &flags, blob) {
        Ok(_) => RowResult::Merged,
        Err(PackError::DuplicateKey) => RowResult::Duplicate,
        Err(error) => {
            eprintln!(
                "NATIVE-PACK manifest add {} line {}: {error}",
                input.display(),
                line
            );
            RowResult::Failed
        }
    }
}

/// Merge a per-container manifest. Each row carries its own node mask and PSO
/// flags, because the pack key includes both; a single (0, 0) default would
/// miss the node-mask-1 compute PSOs. The expected key column is checked
/// before insertion, so a mismatched translation is counted, not packed.
///
/// A failed or mismatched row closes the merge by default: the summary still
/// names the counters, but the output pack is not written and the exit status
/// is nonzero. `--allow-partial` writes it and exits 0 for historical
/// reproduction.
fn merge_manifest(
    output: PathBuf,
    existing: PathBuf,
    manifest: PathBuf,
    allow_partial: bool,
) -> ExitCode {
    // The translated entries join the pack key with the host's wave limit, and
    // the runtime derives the same limit from its adapter, so the offline pack
    // must be built for the host it will run on (as `merge_packs` and
    // `single_pack` already do).
    if riptide_render::host::configure_default().is_none() {
        eprintln!("NATIVE-PACK host unknown; translator keeps no host wave limit");
    }
    let mut builder = PackBuilder::default();
    let existing_bytes = match std::fs::read(&existing) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let mut reader = match riptide_pack::PackReader::open(existing_bytes) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("NATIVE-PACK open {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let entries: Vec<_> = reader.entries().collect();
    for entry in entries {
        let blob = match reader.lookup(&entry.key) {
            Ok(blob) => blob.to_vec(),
            Err(error) => {
                eprintln!("NATIVE-PACK lookup {}: {error}", existing.display());
                std::process::exit(1);
            }
        };
        if let Err(error) = builder.insert(entry.key.hash, entry.key.stage, blob) {
            eprintln!("NATIVE-PACK insert: {error}");
            std::process::exit(1);
        }
    }
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("NATIVE-PACK read manifest {}: {error}", manifest.display());
            std::process::exit(2);
        }
    };
    let mut counts = MergeCounts::default();
    let mut translate_row =
        |container: &[u8]| translate(container).map_err(|error| error.to_string());
    let mut verify_row = |dxil: &[u8]| -> Result<(), Vec<String>> {
        riptide_verify::verify_with_psv0(dxil)
            .map(|_| ())
            .map_err(|diagnostics| {
                diagnostics
                    .into_iter()
                    .map(|diagnostic| diagnostic.to_string())
                    .collect()
            })
    };
    for (index, line) in text.lines().enumerate() {
        let Some((input, node_mask, pso_flags, expected)) = manifest_row(line) else {
            continue;
        };
        counts.record(manifest_row_outcome(
            &mut builder,
            &input,
            node_mask,
            pso_flags,
            expected.as_deref(),
            index + 1,
            &mut translate_row,
            &mut verify_row,
        ));
    }
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK manifest build: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "NATIVE-PACK manifest merged={} failed={} mismatch={} duplicate={} pack={} path={}",
        counts.merged,
        counts.failed,
        counts.mismatch,
        counts.duplicate,
        bytes.len(),
        output.display()
    );
    let exit = merge_exit(&counts, allow_partial);
    if exit != ExitCode::SUCCESS {
        eprintln!(
            "NATIVE-PACK manifest not written: failed={} mismatch={}; pass --allow-partial to reproduce the partial pack",
            counts.failed, counts.mismatch
        );
        return exit;
    }
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    ExitCode::SUCCESS
}

fn single_pack(input: PathBuf, output: PathBuf, node_mask: u32, pso_flags: u32) {
    if riptide_render::host::configure_default().is_none() {
        eprintln!("NATIVE-PACK host unknown; translator keeps no host wave limit");
    }
    let container = match std::fs::read(&input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", input.display());
            std::process::exit(2);
        }
    };
    let host = match translate(&container) {
        Ok(host) => host,
        Err(error) => {
            eprintln!("NATIVE-PACK translate {}: {error}", input.display());
            std::process::exit(1);
        }
    };
    if let Err(diagnostics) = riptide_verify::verify_with_psv0(&host.dxil) {
        for diagnostic in diagnostics {
            eprintln!("NATIVE-PACK verify {diagnostic}");
        }
        std::process::exit(1);
    }
    let Some(stage) = native_pack_stage(host.stage) else {
        eprintln!("NATIVE-PACK unsupported stage {:?}", host.stage);
        std::process::exit(1);
    };
    let flags = native_pack_flags(node_mask, pso_flags);
    let blob = encode_host_shader(&host);
    let mut builder = PackBuilder::default();
    let key = match builder.add(stage, &container, &flags, blob) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("NATIVE-PACK add: {error}");
            std::process::exit(1);
        }
    };
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK build: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    log_key(stage, key, &flags);
    println!(
        "NATIVE-PACK ok stage={:?} entries=1 key={key_hex} dxil={} pack={} path={}",
        host.stage,
        host.dxil.len(),
        bytes.len(),
        output.display()
    );
}

#[cfg(test)]
mod tests {
    use super::{
        Command, ExitCode, HostShader, MergeCounts, PackBuilder, RowResult, manifest_row_outcome,
        merge_exit, parse_args, parse_key_args, run,
    };

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn fake_host() -> HostShader {
        HostShader {
            stage: riptide_shader::HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
        }
    }

    #[test]
    fn single_entry_keeps_both_paths() {
        assert_eq!(
            parse_args(args(&["input.xsc", "output.hsh"]).into_iter()),
            Ok(Command::Single {
                input: "input.xsc".into(),
                output: "output.hsh".into(),
                node_mask: 0,
                pso_flags: 0,
            })
        );
    }

    #[test]
    fn single_entry_keeps_paths_with_optional_key_arguments() {
        for (tail, pso_flags) in [(&["0x7"][..], 0), (&["0x7", "19"][..], 19)] {
            let values = ["input.xsc", "output.hsh"]
                .into_iter()
                .chain(tail.iter().copied());
            assert_eq!(
                parse_args(values.map(str::to_owned)),
                Ok(Command::Single {
                    input: "input.xsc".into(),
                    output: "output.hsh".into(),
                    node_mask: 7,
                    pso_flags,
                })
            );
        }
    }

    #[test]
    fn merge_flag_selects_merge() {
        assert_eq!(
            parse_args(args(&["--merge", "output.hsh", "existing.hsh", "input.xsc"]).into_iter()),
            Ok(Command::Merge {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                containers: args(&["input.xsc"]),
            })
        );
    }

    #[test]
    fn merge_manifest_flag_selects_manifest() {
        assert_eq!(
            parse_args(
                args(&[
                    "--merge-manifest",
                    "output.hsh",
                    "existing.hsh",
                    "manifest.tsv"
                ])
                .into_iter()
            ),
            Ok(Command::MergeManifest {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                manifest: "manifest.tsv".into(),
                allow_partial: false,
            })
        );
    }

    #[test]
    fn merge_manifest_opt_out_flag_is_parsed() {
        assert_eq!(
            parse_args(
                args(&[
                    "--merge-manifest",
                    "--allow-partial",
                    "output.hsh",
                    "existing.hsh",
                    "manifest.tsv"
                ])
                .into_iter()
            ),
            Ok(Command::MergeManifest {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                manifest: "manifest.tsv".into(),
                allow_partial: true,
            })
        );
    }

    #[test]
    fn malformed_arguments_exit_with_status_two() {
        for values in [
            &["input.xsc"][..],
            &["input.xsc", "output.hsh", "nope"],
            &["input.xsc", "output.hsh", "1", "2", "3"],
            &["--merge", "output.hsh"],
            &["--merge-manifest", "output.hsh"],
            &["--merge-manifest", "--allow-partial", "output.hsh"],
            &[
                "--merge-manifest",
                "output.hsh",
                "existing.hsh",
                "manifest.tsv",
                "extra",
            ],
        ] {
            assert!(parse_args(args(values).into_iter()).is_err());
            assert_eq!(run(args(values).into_iter()), ExitCode::from(2));
        }
    }

    #[test]
    fn help_exits_zero() {
        assert_eq!(run(args(&["--help"]).into_iter()), ExitCode::SUCCESS);
        assert_eq!(run(args(&["-h"]).into_iter()), ExitCode::SUCCESS);
    }

    #[test]
    fn merge_gate_closes_on_failures_and_mismatches() {
        let failed = MergeCounts {
            failed: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&failed, false), ExitCode::from(1));
        assert_eq!(merge_exit(&failed, true), ExitCode::SUCCESS);

        let mismatch = MergeCounts {
            mismatch: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&mismatch, false), ExitCode::from(1));
        assert_eq!(merge_exit(&mismatch, true), ExitCode::SUCCESS);

        let duplicate = MergeCounts {
            duplicate: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&duplicate, false), ExitCode::SUCCESS);
        assert_eq!(
            merge_exit(
                &MergeCounts {
                    merged: 1,
                    ..MergeCounts::default()
                },
                false
            ),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn verifier_failure_row_is_counted_and_closes_the_merge() {
        let dir = std::env::temp_dir().join(format!("native-pack-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("row.xsc");
        std::fs::write(&input, b"synthetic").unwrap();

        let mut builder = PackBuilder::default();
        let mut translate_row = |_container: &[u8]| Ok::<_, String>(fake_host());
        let mut verify_row =
            |_dxil: &[u8]| -> Result<(), Vec<String>> { Err(vec!["bad record".to_owned()]) };
        let result = manifest_row_outcome(
            &mut builder,
            &input,
            0,
            0,
            None,
            1,
            &mut translate_row,
            &mut verify_row,
        );
        assert_eq!(result, RowResult::Failed);

        let mut counts = MergeCounts::default();
        counts.record(result);
        assert_eq!(counts.failed, 1);
        assert_eq!(merge_exit(&counts, false), ExitCode::from(1));
        assert_eq!(merge_exit(&counts, true), ExitCode::SUCCESS);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_arguments_default_to_zero() {
        assert_eq!(parse_key_args(&[]), Ok((0, 0)));
        assert_eq!(parse_key_args(&args(&["7"])), Ok((7, 0)));
    }

    #[test]
    fn decimal_and_hex_key_arguments_are_equal() {
        assert_eq!(parse_key_args(&args(&["19", "0x13"])), Ok((19, 19)));
    }

    #[test]
    fn malformed_key_argument_is_rejected() {
        assert!(parse_key_args(&args(&["nope"])).is_err());
        assert!(parse_key_args(&args(&["4294967296"])).is_err());
    }

    #[test]
    fn extra_key_arguments_are_rejected() {
        assert!(parse_key_args(&args(&["1", "2", "3"])).is_err());
    }
}
