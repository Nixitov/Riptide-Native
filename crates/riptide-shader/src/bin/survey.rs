//! Aggregate translation survey over a directory or a list of containers.
//!
//! Usage: `riptide-shader-survey <dir> [--reason <text>] [--threads <n>] [--list]`
//!
//! Walks `dir` recursively for `*.bin` containers (or reads container paths from
//! a file when `--list` is given), translates each, and prints the number that
//! translated, the number that failed, and the failures grouped by the
//! translator's reason. `--detail` also prints one line per container:
//! `<path>\t<offset>\t<reason>`, so a failing reason's population can be kept
//! for a before/after comparison. Reads files; opens no device.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use riptide_shader::ShaderError;
use riptide_shader::emit;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(source) = args.next() else {
        eprintln!(
            "usage: riptide-shader-survey <dir-or-list> [--list] [--reason <text>] [--detail] [--threads <n>]"
        );
        std::process::exit(2);
    };
    let source = PathBuf::from(source);
    let mut from_list = false;
    let mut reason: Option<String> = None;
    let mut detail = false;
    let mut threads = std::thread::available_parallelism().map_or(1, |t| t.get());
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--list") => from_list = true,
            Some("--detail") => detail = true,
            Some("--reason") => {
                reason = args.next().map(|r| r.to_string_lossy().into_owned());
            }
            Some("--threads") => {
                if let Some(n) = args.next().and_then(|n| n.to_str()?.parse::<usize>().ok()) {
                    threads = n.max(1);
                }
            }
            _ => {
                eprintln!("SURVEY unknown argument {arg:?}");
                std::process::exit(2);
            }
        }
    }
    // The pack merge translates for the host it names; 32 is the NVIDIA wave.
    emit::set_host_max_wave(32);
    let files = if from_list {
        match std::fs::read_to_string(&source) {
            Ok(text) => text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect::<Vec<_>>(),
            Err(error) => {
                eprintln!("SURVEY-READ {}: {error}", source.display());
                std::process::exit(2);
            }
        }
    } else {
        let mut files = Vec::new();
        walk(&source, &mut files);
        files.sort();
        files
    };
    if files.is_empty() {
        eprintln!("SURVEY no containers under {}", source.display());
        std::process::exit(2);
    }

    let next = AtomicUsize::new(0);
    let ok = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let mut failures: BTreeMap<String, Vec<(PathBuf, usize)>> = BTreeMap::new();
    let collected = Mutex::new(&mut failures);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(files.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let bytes = match std::fs::read(path) {
                        Ok(bytes) => bytes,
                        Err(_) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                            let mut map = collected.lock().unwrap();
                            map.entry("a container that could not be read".to_owned())
                                .or_default()
                                .push((path.clone(), 0));
                            continue;
                        }
                    };
                    match emit::translate(&bytes) {
                        Ok(_) => {
                            ok.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(error) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                            let (at, why) = split(&error);
                            let mut map = collected.lock().unwrap();
                            map.entry(why).or_default().push((path.clone(), at));
                        }
                    }
                }
            });
        }
    });

    let total = files.len();
    let ok = ok.load(Ordering::Relaxed);
    let failed = failed.load(Ordering::Relaxed);
    println!("SURVEY total={total} translated={ok} failed={failed}");
    let mut rows: Vec<(usize, String)> = failures
        .iter()
        .map(|(why, at)| (at.len(), why.clone()))
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (count, why) in &rows {
        if let Some(filter) = &reason
            && !why.contains(filter.as_str())
        {
            continue;
        }
        println!("{count:6}\t{why}");
    }
    if detail {
        for (why, at) in failures.iter() {
            if let Some(filter) = &reason
                && !why.contains(filter.as_str())
            {
                continue;
            }
            for (path, offset) in at {
                println!("{DETAIL}{}\t{offset:#x}\t{why}", path.display());
            }
        }
    }
}

const DETAIL: &str = "SURVEY-ROW ";

/// Whether the container is one for a translated failure: the reason and the
/// console offset it names.
fn split(error: &ShaderError) -> (usize, String) {
    match error {
        ShaderError::Unsupported { offset, what } => (*offset, format!("{what} is not supported")),
        ShaderError::Isa { offset, reason } => (*offset, (*reason).to_owned()),
        other => (0, other.to_string()),
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|e| e == "bin") {
            out.push(path);
        }
    }
}
