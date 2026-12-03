//! Offline: translate one native console container and write a one-entry pack.
//!
//! Usage: `native_pack <container> <out.hsh> [node_mask] [flags]`
//!
//! This is the only place the front end translates a native container. The
//! runtime looks the entry up by the same key (`native_pack_key`) and decodes
//! the `HostShader`; it never translates.

use std::path::PathBuf;
use std::process::ExitCode;

use riptide_pack::{PackBuilder, PackError};
use riptide_render::roots::{native_pack_flags, native_pack_stage};
use riptide_shader::emit::{encode_host_shader, translate};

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
    match parse_args(args) {
        Ok(Command::Single {
            input,
            output,
            node_mask,
            pso_flags,
        }) => single_pack(input, output, node_mask, pso_flags),
        Ok(Command::Merge {
            output,
            existing,
            containers,
        }) => merge_packs(output, existing, containers),
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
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
    use super::{Command, ExitCode, parse_args, parse_key_args, run};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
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
    fn malformed_arguments_exit_with_status_two() {
        for values in [
            &["input.xsc"][..],
            &["input.xsc", "output.hsh", "nope"],
            &["input.xsc", "output.hsh", "1", "2", "3"],
            &["--merge", "output.hsh"],
        ] {
            assert!(parse_args(args(values).into_iter()).is_err());
            assert_eq!(run(args(values).into_iter()), ExitCode::from(2));
        }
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
