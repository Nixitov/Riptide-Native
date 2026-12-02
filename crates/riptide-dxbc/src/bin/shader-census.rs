use std::{env, io, path::PathBuf, process::ExitCode, time::Duration};

use riptide_dxbc::scan::{ScanLimits, write_census};

const USAGE: &str = "\
Usage: shader-census [--max-file-bytes <n>] [--max-container-bytes <n>] [--timeout-secs <n>] <module>
Defaults: 536870912 file bytes (512 MiB), 16777216 container bytes (16 MiB), 30 seconds.
Pass one regular file. Directories are not scanned.";

fn parse_args() -> Result<(PathBuf, ScanLimits), String> {
    let mut args = env::args_os().skip(1);
    let mut limits = ScanLimits::default();
    let mut module = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some(option @ ("--max-file-bytes" | "--max-container-bytes" | "--timeout-secs")) => {
                let value = args
                    .next()
                    .and_then(|value| value.to_str()?.parse::<u64>().ok())
                    .ok_or_else(|| format!("{option} requires a nonnegative integer"))?;
                match option {
                    "--max-file-bytes" => limits.max_file_bytes = value,
                    "--max-container-bytes" => limits.max_container_bytes = value,
                    _ => limits.timeout = Duration::from_secs(value),
                }
            }
            _ if arg.as_encoded_bytes().starts_with(b"-") => {
                return Err(format!("unknown option {arg:?}"));
            }
            _ if module.is_none() => module = Some(PathBuf::from(arg)),
            _ => return Err("expected one module path".to_owned()),
        }
    }
    let module = module.ok_or("missing module path")?;
    Ok((module, limits))
}

fn main() -> ExitCode {
    if env::args_os().skip(1).eq(["--help"]) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (module, limits) = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("shader-census: {error}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match write_census(&module, limits, io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("shader-census: {module:?}: {error}");
            ExitCode::FAILURE
        }
    }
}
