//! Offline: translate one native console container and write a one-entry pack.
//!
//! Usage: `native_pack <container> <out.hsh> [node_mask] [flags]`
//!
//! This is the only place the front end translates a native container. The
//! runtime looks the entry up by the same key (`native_pack_key`) and decodes
//! the `HostShader`; it never translates.

use std::path::PathBuf;

use riptide_pack::PackBuilder;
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
        return Err("too many key arguments");
    }
    let parse = |index: usize| match args.get(index) {
        None => Ok(0),
        Some(value) => number(value).ok_or("invalid key argument"),
    };
    Ok((parse(0)?, parse(1)?))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        eprintln!("usage: native_pack <container> <out.hsh> [node_mask] [flags]");
        std::process::exit(2);
    };
    let key_args: Vec<_> = args.collect();
    let (node_mask, pso_flags) = match parse_key_args(&key_args) {
        Ok(values) => values,
        Err(error) => {
            eprintln!("NATIVE-PACK {error}");
            std::process::exit(2);
        }
    };
    let input = PathBuf::from(input);
    let output = PathBuf::from(output);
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
    use super::parse_key_args;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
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
