use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use riptide_pack::{Census, report::build_pack};

const USAGE: &str =
    "Usage: pack-build --census <file> --blobs <dir> --out <pack.hsh> [--report <file>]";

struct Args {
    census: PathBuf,
    blobs: PathBuf,
    out: PathBuf,
    report: Option<PathBuf>,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut census = None;
        let mut blobs = None;
        let mut out = None;
        let mut report = None;
        let mut args = env::args_os().skip(1);
        while let Some(option) = args.next() {
            let slot = match option.to_str() {
                Some("--census") => &mut census,
                Some("--blobs") => &mut blobs,
                Some("--out") => &mut out,
                Some("--report") => &mut report,
                _ => return Err(format!("unknown option {option:?}")),
            };
            if slot.is_some() {
                return Err(format!("duplicate option {option:?}"));
            }
            let value = args
                .next()
                .filter(|arg| !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"--"))
                .ok_or_else(|| format!("missing path for {option:?}"))?;
            *slot = Some(PathBuf::from(value));
        }
        let census = census.ok_or("missing --census")?;
        let blobs = blobs.ok_or("missing --blobs")?;
        let out = out.ok_or("missing --out")?;
        if out == census
            || report
                .as_ref()
                .is_some_and(|path| *path == out || *path == census)
        {
            return Err("the census, pack, and report paths must be distinct".to_owned());
        }
        Ok(Self {
            census,
            blobs,
            out,
            report,
        })
    }
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let text = fs::read_to_string(&args.census)
        .map_err(|error| format!("cannot read census {:?}: {error}", args.census))?;
    let census = Census::parse(&text)?;
    let report = build_pack(&census, &args.blobs, &args.out)?.render();
    if let Some(path) = args.report {
        fs::write(&path, report)
            .map_err(|error| format!("cannot write report {path:?}: {error}"))?;
    } else {
        io::stdout().lock().write_all(report.as_bytes())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    if env::args_os().skip(1).eq(["--help"]) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let args = match Args::parse() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("pack-build: {error}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pack-build: {error}");
            ExitCode::FAILURE
        }
    }
}
