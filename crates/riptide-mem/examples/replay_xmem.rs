//! Run the offline replay on an event file. It does not open the raw trace.

use std::env;
use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use riptide_mem::MemoryBudget;
use riptide_mem::replay::{Mode, Replay};

const USAGE: &str = "usage: replay_xmem [--continue-on-error] [--budget low-memory] <events-file>";

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let mut path = None;
    let mut mode = Mode::Strict;
    let mut budget = MemoryBudget::default_profile();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--continue-on-error") => mode = Mode::Continue,
            Some("--budget") => match args.next().as_deref().and_then(|value| value.to_str()) {
                Some("low-memory") => budget = MemoryBudget::low_memory(),
                _ => return Err(USAGE.into()),
            },
            Some(option) if option.starts_with('-') => return Err(USAGE.into()),
            _ if path.is_none() => path = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }

    let path = path.ok_or(USAGE)?;
    let mut replay = Replay::new(budget);
    replay.run(BufReader::new(File::open(path)?), mode)?;
    let report = replay.report();
    println!(
        "XMem replay (local, {})",
        replay.space().usage().profile.name()
    );
    println!("calls by function:");
    for (function, count) in &report.calls {
        println!("  {function}: {count}");
    }
    println!("single-page maps: {}", report.single_page_maps);
    println!(
        "unique physical pages (single-page maps): {}",
        report.unique_physical_pages
    );
    println!("live physical pages: {}", report.live_physical_pages);
    println!("live aliases (all paths): {}", report.aliases);
    println!(
        "scatter calls: {}; nonzero entries: {}; zero/unmap entries: {}",
        report.scatter_calls, report.scatter_nonzero_entries, report.scatter_zero_entries
    );
    println!("failures: {}", report.failures.len());
    for failure in &report.failures {
        println!("  {failure}");
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
