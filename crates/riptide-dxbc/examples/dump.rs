//! List the parts and known flag words in a DXBC container.
//!
//! ```text
//! cargo run -p riptide-dxbc --example dump -- <container>
//! ```

use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use riptide_dxbc::{Container, ErrorKind, ParseError, Part, psv0::Psv0};

fn dump_part(output: &mut impl Write, part: &Part, payload: &[u8]) -> io::Result<()> {
    write!(
        output,
        "{} offset={:#x} size={}",
        part.fourcc.escape_ascii(),
        part.header_offset,
        payload.len()
    )?;
    match (&part.fourcc, payload.as_chunks::<4>().0) {
        (b"SFI0", [low, high, ..]) => write!(
            output,
            " flags={:#010x},{:#010x}",
            u32::from_le_bytes(*low),
            u32::from_le_bytes(*high)
        )?,
        (b"HASH", [flags, ..]) => write!(output, " flags={:#010x}", u32::from_le_bytes(*flags))?,
        (b"PSV0", _) => {
            if let Ok(psv0) = Psv0::parse(payload)
                && let Some(info) = &psv0.runtime().v4
            {
                write!(output, " flags={:#010x}", info.flags)?;
            }
        }
        _ => {}
    }
    writeln!(output)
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
    dump(&bytes, path, io::stdout().lock()).unwrap_or_else(|error| {
        eprintln!("write inventory: {error}");
        ExitCode::FAILURE
    })
}

fn inventory(bytes: &[u8]) -> Result<(Vec<Part>, usize), ParseError> {
    match Container::parse(bytes) {
        Ok(container) => Ok((container.parts, container.size)),
        Err(error) if error.kind == ErrorKind::MissingDxil => {
            // Standalone containers have no program to parse.
            let parts = Container::parse_parts(bytes)?;
            // The layout check bounds the declared size against the input.
            let size = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
            Ok((parts, size as usize))
        }
        Err(error) => Err(error),
    }
}

fn dump(bytes: &[u8], path: &Path, mut output: impl Write) -> io::Result<ExitCode> {
    let (parts, size) = match inventory(bytes) {
        Ok(inventory) => inventory,
        Err(error) => {
            eprintln!("parse {}: {error}", path.display());
            return Ok(ExitCode::FAILURE);
        }
    };
    for part in &parts {
        dump_part(&mut output, part, &bytes[part.data_range.clone()])?;
    }
    writeln!(output, "total parts={} size={size}", parts.len())?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_parts_in_a_standalone_root_signature() {
        // Root signature 1.1 with no parameters, static samplers, or flags.
        let payload: Vec<u8> = [2u32, 0, 24, 0, 24, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let bytes = riptide_dxbc::build(&[(*b"RTS0", &payload)]);
        let mut output = Vec::new();
        let status = dump(&bytes, Path::new("root.dxbc"), &mut output).unwrap();

        assert_eq!(status, ExitCode::SUCCESS);
        assert_eq!(output, b"RTS0 offset=0x24 size=24\ntotal parts=1 size=68\n");
    }

    #[test]
    fn keeps_pinned_shader_inventory() {
        let bytes = include_bytes!("../tests/fixtures/cs_6_0.dxbc");
        let mut output = Vec::new();
        let status = dump(bytes, Path::new("cs_6_0.dxbc"), &mut output).unwrap();

        assert_eq!(status, ExitCode::SUCCESS);
        assert_eq!(
            output,
            b"\
SFI0 offset=0x3c size=8 flags=0x00000000,0x00000000
ISG1 offset=0x4c size=8
OSG1 offset=0x5c size=8
PSV0 offset=0x6c size=84 flags=0x00000000
STAT offset=0xc8 size=928
HASH offset=0x470 size=20 flags=0x00000000
DXIL offset=0x48c size=888
total parts=7 size=2060
"
        );
    }
}
