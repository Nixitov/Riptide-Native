//! Run the offline replay on an event file. It does not open the raw trace.

use std::env;
use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use riptide_mem::MemoryBudget;
use riptide_mem::replay::{Mode, Replay, Window};

const USAGE: &str = "usage: replay_xmem [--continue-on-error] [--budget low-memory] \
                     [--window name=a..=b]... [--transcript] <events-file>";
const WINDOW_FORMAT: &str = "--window requires name=a..=b with unsigned decimal frame numbers";

fn parse_window(value: &str) -> Result<Window, &'static str> {
    let (name, range) = value.split_once('=').ok_or(WINDOW_FORMAT)?;
    let (start, end) = range.split_once("..=").ok_or(WINDOW_FORMAT)?;
    if name.is_empty() {
        return Err(WINDOW_FORMAT);
    }
    Ok(Window {
        name: name.into(),
        frames: start.parse().map_err(|_| WINDOW_FORMAT)?
            ..=end.parse().map_err(|_| WINDOW_FORMAT)?,
    })
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let mut path = None;
    let mut mode = Mode::Strict;
    let mut budget = MemoryBudget::default_profile();
    let mut windows = Vec::new();
    let mut transcript = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--continue-on-error") => mode = Mode::Continue,
            Some("--transcript") => transcript = true,
            Some("--budget") => match args.next().as_deref().and_then(|value| value.to_str()) {
                Some("low-memory") => budget = MemoryBudget::low_memory(),
                _ => return Err(USAGE.into()),
            },
            Some("--window") => {
                let value = args.next().ok_or(WINDOW_FORMAT)?;
                windows.push(parse_window(value.to_str().ok_or(WINDOW_FORMAT)?)?);
            }
            Some(option) if option.starts_with('-') => return Err(USAGE.into()),
            _ if path.is_none() => path = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }

    let path = path.ok_or(USAGE)?;
    let mut replay = Replay::with_windows(budget, windows)?;
    if transcript {
        replay = replay.with_transcript();
    }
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
    for (name, window) in &report.windows {
        let counts = &window.counts;
        println!(
            "\nwindow {name:?} ({}..={}):",
            window.frames.start(),
            window.frames.end()
        );
        println!("{:<39} {:>5}", "counter", "count");
        for (field, count) in [
            ("single_page_maps", counts.single_page_maps),
            ("first_mapped_pages", counts.first_mapped_pages),
            ("pages_allocated", counts.pages_allocated),
            ("aliases_created", counts.aliases_created),
            ("scatter_calls", counts.scatter_calls),
            ("scatter_aliases", counts.scatter_aliases),
            ("scatter_nonzero_entries", counts.scatter_nonzero_entries),
            ("scatter_zero_entries", counts.scatter_zero_entries),
            ("failures", counts.failures),
        ] {
            println!("{field:<39} {count:>5}");
        }
        for (function, count) in &counts.calls {
            println!("{:<39} {count:>5}", format!("calls.{function}"));
        }
    }
    if transcript {
        println!("applied one-page map transcript (seq frame VA trace-page):");
        for map in replay.transcript() {
            println!(
                "{} {} {:#x} {}",
                map.seq, map.frame, map.address, map.trace_page
            );
        }
        println!("applied scatter map transcript (seq frame [VA trace-page]...):");
        for call in replay.scatter_transcript() {
            println!("{call}");
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_named_inclusive_window() {
        let window = parse_window("ring=5..=6").unwrap();
        assert_eq!(window.name, "ring");
        assert_eq!(window.frames, 5..=6);
        assert!(parse_window("ring=5..6").is_err());
        assert!(parse_window("=5..=6").is_err());
        assert!(parse_window("ring=5..=invalid").is_err());
    }
}
