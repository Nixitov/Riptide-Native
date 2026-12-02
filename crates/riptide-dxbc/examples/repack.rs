//! Package bare DXIL bitcode in a PC DXBC template.

use std::{
    env,
    error::Error,
    ffi::OsString,
    fs,
    io::{self, ErrorKind},
    process::ExitCode,
};

use riptide_dxbc::{Container, ReplaceError};

const USAGE: &str = "Usage: repack --template <in> --dxil <bitcode> -o <out>";

fn repack(template: &[u8], bitcode: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let container = Container::parse(template)?;
    if container.xdat.is_some() {
        return Err(
            io::Error::new(ErrorKind::InvalidInput, "XDAT templates are not supported").into(),
        );
    }
    container.verify_checksum()?;
    let part = container
        .parts
        .iter()
        .find(|part| part.fourcc == *b"DXIL")
        .ok_or(ReplaceError::UnknownPart(*b"DXIL"))?;
    let start = part.data_range.start;
    let prefix = &template[start..container.bitcode_range.start];
    // The size in words is for the program, not the entire part payload.
    let old_words = u32::from_le_bytes(prefix[4..8].try_into()?);
    let old_padding_end = container.bitcode_range.end - start;
    let old_padding_end = old_padding_end.next_multiple_of(4);
    let suffix = &template[start + old_padding_end..part.data_range.end];
    let bitcode_size = u32::try_from(bitcode.len())?;
    let padded_bitcode = u32::try_from(bitcode.len().div_ceil(4))?;
    let size_words = old_words - (container.bitcode_range.len().div_ceil(4) as u32);
    let size_words = size_words
        .checked_add(padded_bitcode)
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "DXIL program size does not fit"))?;
    let mut program = prefix.to_vec();
    program[4..8].copy_from_slice(&size_words.to_le_bytes());
    program[20..24].copy_from_slice(&bitcode_size.to_le_bytes());
    program.extend_from_slice(bitcode);
    program.resize(program.len().next_multiple_of(4), 0);
    program.extend_from_slice(suffix);
    Ok(container.replace_part(*b"DXIL", &program)?)
}

fn paths(mut args: impl Iterator<Item = OsString>) -> Option<(OsString, OsString, OsString)> {
    let (mut template, mut bitcode, mut output) = (None, None, None);
    while let Some(option) = args.next() {
        let path = match option.to_str()? {
            "--template" => &mut template,
            "--dxil" => &mut bitcode,
            "-o" => &mut output,
            _ => return None,
        };
        if path.replace(args.next()?).is_some() {
            return None;
        }
    }
    Some((template?, bitcode?, output?))
}

fn run(template: OsString, bitcode: OsString, output: OsString) -> Result<(), Box<dyn Error>> {
    let bytes = repack(&fs::read(template)?, &fs::read(bitcode)?)?;
    fs::write(output, bytes)?;
    Ok(())
}

fn main() -> ExitCode {
    let Some((template, bitcode, output)) = paths(env::args_os().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if let Err(error) = run(template, bitcode, output) {
        eprintln!("repack: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::repack;
    use riptide_dxbc::Container;

    #[test]
    fn replaces_bare_bitcode_and_updates_both_program_sizes() {
        let template = include_bytes!("../tests/fixtures/cs_6_0.dxbc");
        let before = Container::parse(template).unwrap();
        let bitcode = b"BC\xc0\xdeLOCAL";
        let bytes = repack(template, bitcode).unwrap();
        let after = Container::parse(&bytes).unwrap();
        let part = after
            .parts
            .iter()
            .find(|part| part.fourcc == *b"DXIL")
            .unwrap();
        let program = &bytes[part.data_range.clone()];

        assert_eq!(after.program_version, before.program_version);
        assert_eq!(after.dxil_version, before.dxil_version);
        assert_eq!(&program[4..8], &9u32.to_le_bytes());
        assert_eq!(&program[16..20], &16u32.to_le_bytes());
        assert_eq!(&program[20..24], &9u32.to_le_bytes());
        assert_eq!(&bytes[after.bitcode_range.clone()], bitcode);
        assert_eq!(&program[33..], &[0; 3]);
        assert_eq!(after.verify_checksum(), Ok(()));
    }
}
