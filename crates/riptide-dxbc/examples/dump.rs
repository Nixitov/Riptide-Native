//! List the parts and known flag words in a DXBC container.
//!
//! ```text
//! cargo run -p riptide-dxbc --example dump -- <container>
//! ```

use std::{env, fs, path::Path, process::ExitCode};

use riptide_dxbc::{Container, Part, psv0::Psv0};

fn dump_part(part: &Part, payload: &[u8]) {
    print!(
        "{} offset={:#x} size={}",
        part.fourcc.escape_ascii(),
        part.header_offset,
        payload.len()
    );
    match (&part.fourcc, payload.as_chunks::<4>().0) {
        (b"SFI0", [low, high, ..]) => print!(
            " flags={:#010x},{:#010x}",
            u32::from_le_bytes(*low),
            u32::from_le_bytes(*high)
        ),
        (b"HASH", [flags, ..]) => print!(" flags={:#010x}", u32::from_le_bytes(*flags)),
        (b"PSV0", _) => {
            if let Ok(psv0) = Psv0::parse(payload)
                && let Some(info) = &psv0.runtime().v4
            {
                print!(" flags={:#010x}", info.flags);
            }
        }
        _ => {}
    }
    println!();
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        eprintln!("usage: dump <container>");
        return ExitCode::from(2);
    };
    let path = Path::new(&path);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let container = match Container::parse(&bytes) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("parse {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    for part in &container.parts {
        dump_part(part, &bytes[part.data_range.clone()]);
    }
    println!(
        "total parts={} size={}",
        container.parts.len(),
        container.size
    );
    ExitCode::SUCCESS
}
