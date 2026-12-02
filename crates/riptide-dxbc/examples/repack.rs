//! Package bare DXIL bitcode in a PC DXBC template.

use std::{
    env,
    error::Error,
    ffi::OsString,
    fs,
    io::{self, ErrorKind},
    process::ExitCode,
};

use riptide_dxbc::{
    Container, ReplaceError,
    psv0::{Psv0, RuntimeVersion},
};

const USAGE: &str = "\
Usage: repack --template <in> --dxil <bitcode> -o <out>
       [--psv0 <payload> | --build-psv0 x,y,z [--valver major.minor] [--entry-name name]]
Builds compute PSV0 only. Set --valver and --entry-name from the replacement module
(defaults: 1.0 and main, as in the writer control).";

fn repack(template: &[u8], bitcode: &[u8], psv0: Option<&[u8]>) -> Result<Vec<u8>, Box<dyn Error>> {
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
    let output = container.replace_part(*b"DXIL", &program)?;
    match psv0 {
        Some(payload) => Ok(Container::parse(&output)?.replace_part(*b"PSV0", payload)?),
        None => Ok(output),
    }
}

struct Args {
    template: OsString,
    bitcode: OsString,
    output: OsString,
    psv0: Option<Psv0Input>,
}

enum Psv0Input {
    File(OsString),
    Compute {
        threads: [u32; 3],
        version: RuntimeVersion,
        entry_name: String,
    },
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Option<Args> {
    let (mut template, mut bitcode, mut output, mut file) = (None, None, None, None);
    let (mut build, mut valver, mut entry_name) = (None, None, None);
    while let Some(option) = args.next() {
        let path = match option.to_str()? {
            "--template" => &mut template,
            "--dxil" => &mut bitcode,
            "-o" => &mut output,
            "--psv0" => &mut file,
            "--build-psv0" => &mut build,
            "--valver" => &mut valver,
            "--entry-name" => &mut entry_name,
            _ => return None,
        };
        if path.replace(args.next()?).is_some() {
            return None;
        }
    }
    let psv0 = match (file, build) {
        (None, Some(build)) => {
            let mut values = build.to_str()?.split(',');
            let mut threads = [0; 3];
            for dimension in &mut threads {
                *dimension = values.next()?.parse().ok()?;
            }
            if values.next().is_some() {
                return None;
            }
            let version = match valver {
                Some(value) => {
                    let (major, minor) = value.to_str()?.split_once('.')?;
                    RuntimeVersion::for_validator(major.parse().ok()?, minor.parse().ok()?)
                }
                None => RuntimeVersion::V0,
            };
            let entry_name = match entry_name {
                Some(name) => name.into_string().ok()?,
                None => "main".to_owned(),
            };
            Some(Psv0Input::Compute {
                threads,
                version,
                entry_name,
            })
        }
        (file, None) if valver.is_none() && entry_name.is_none() => file.map(Psv0Input::File),
        _ => return None,
    };
    Some(Args {
        template: template?,
        bitcode: bitcode?,
        output: output?,
        psv0,
    })
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let psv0 = match args.psv0 {
        Some(Psv0Input::File(path)) => {
            let payload = fs::read(path)?;
            Psv0::parse(&payload)?;
            Some(payload)
        }
        Some(Psv0Input::Compute {
            threads,
            version,
            entry_name,
        }) => Some(Psv0::build_compute(threads, version, &entry_name)?.to_bytes()),
        None => None,
    };
    let bytes = repack(
        &fs::read(args.template)?,
        &fs::read(args.bitcode)?,
        psv0.as_deref(),
    )?;
    fs::write(args.output, bytes)?;
    Ok(())
}

fn main() -> ExitCode {
    let Some(args) = parse_args(env::args_os().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if let Err(error) = run(args) {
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
        let bytes = repack(template, bitcode, None).unwrap();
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

    #[test]
    fn also_replaces_psv0_with_the_control_layout() {
        let template = include_bytes!("../tests/fixtures/cs_6_0.dxbc");
        let replacement = riptide_dxbc::psv0::Psv0::build_compute(
            [1, 1, 1],
            riptide_dxbc::psv0::RuntimeVersion::V0,
            "main",
        )
        .unwrap()
        .to_bytes();
        let bitcode = b"BC\xc0\xdeLOCAL";
        let bytes = repack(template, bitcode, Some(&replacement)).unwrap();
        let after = Container::parse(&bytes).unwrap();
        let part = after.parts.iter().find(|p| p.fourcc == *b"PSV0").unwrap();
        assert_eq!(&bytes[part.data_range.clone()], replacement);
        assert_eq!(&bytes[after.bitcode_range.clone()], bitcode);
        assert_eq!(after.verify_checksum(), Ok(()));
    }
}
