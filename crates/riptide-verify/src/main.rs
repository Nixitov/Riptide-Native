use std::{env, fs, path::Path, process::ExitCode};

use riptide_verify::{CallClass, verify, verify_with_calls, verify_with_psv0};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let is_flag = |arg: &std::ffi::OsStr| arg == "--calls" || arg == "--check-psv0";
    let (path, flag) = match (args.next(), args.next(), args.next()) {
        (Some(path), None, None) if !is_flag(&path) => (path, None),
        (Some(flag), Some(path), None) if is_flag(&flag) && !is_flag(&path) => (path, Some(flag)),
        (Some(path), Some(flag), None) if is_flag(&flag) && !is_flag(&path) => (path, Some(flag)),
        _ => {
            eprintln!("Usage: riptide-verify <container>");
            return ExitCode::from(2);
        }
    };
    let path = Path::new(&path);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("Cannot read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let show_calls = flag.as_deref().is_some_and(|flag| flag == "--calls");
    let result = match flag.as_deref() {
        Some(flag) if flag == "--calls" => verify_with_calls(&bytes),
        Some(_) => verify_with_psv0(&bytes).map(|report| (report, Vec::new())),
        None => verify(&bytes).map(|report| (report, Vec::new())),
    };
    match result {
        Ok((report, sites)) => {
            println!("{report}");
            if show_calls {
                println!("calls:");
                if sites.is_empty() {
                    println!("  (none)");
                }
                for site in sites {
                    let console = if site.class == CallClass::Xbox {
                        " [console]"
                    } else {
                        ""
                    };
                    let noun = if site.count == 1 { "call" } else { "calls" };
                    println!("  {}{console}: {} {noun}", site.symbol, site.count);
                    for shape in site.arguments {
                        println!("    ({}) x{}", shape.types.join(", "), shape.count);
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                eprintln!("{diagnostic}");
            }
            ExitCode::FAILURE
        }
    }
}
