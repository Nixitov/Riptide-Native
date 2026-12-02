//! Emit one fixture row using synthetic timestamps only.

use std::{collections::BTreeMap, env, process::ExitCode};

use riptide_render::present_stats::{
    PresentStats,
    n5::{Profile, RecordType, Row, Source},
};

const USAGE: &str = "\
cargo run -p riptide-render --example n5_row -- [--measured]
    --run-id ID --git-sha SHA --worktree-dirty BOOL
    --toolchain-rustc TEXT --toolchain-cargo TEXT --build-profile PROFILE
    --renderer-path-id ID --route-id ID --scene-id ID --time-of-day-note TEXT
    --internal-resolution TEXT --ray-tracing-enabled BOOL --present-interval-source TEXT
    --accepted-present-count COUNT --native-present-probe-line TEXT
    --translator-host-d3d12-calls COUNT --translator-path-probe-line TEXT

The timestamps are always synthetic. Use --measured only to test checker rules.";

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    if args.peek().is_some_and(|arg| arg == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match emit(args) {
        Ok(line) => {
            print!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn emit(mut args: impl Iterator<Item = String>) -> Result<String, String> {
    let mut record_type = RecordType::Synthetic;
    let mut flags = BTreeMap::new();
    while let Some(flag) = args.next() {
        if flag == "--measured" {
            if record_type == RecordType::Measurement {
                return Err(format!("duplicate flag: {flag}"));
            }
            record_type = RecordType::Measurement;
            continue;
        }
        if !flag.starts_with("--") {
            return Err(format!("expected a flag, got {flag:?}"));
        }
        let value = args
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("missing value for {flag}"))?;
        if flags.insert(flag.clone(), value).is_some() {
            return Err(format!("duplicate flag: {flag}"));
        }
    }

    let mut used = 0;
    let mut flag = |name| {
        let value = flags
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("missing required flag: {name}"))?;
        used += 1;
        Ok::<_, String>(value)
    };
    macro_rules! parse {
        ($name:literal) => {
            flag($name)?
                .parse()
                .map_err(|error| format!("{}: {error}", $name))?
        };
    }
    let profile = Profile {
        run_id: flag("--run-id")?,
        git_sha: flag("--git-sha")?,
        worktree_dirty: parse!("--worktree-dirty"),
        toolchain_rustc: flag("--toolchain-rustc")?,
        toolchain_cargo: flag("--toolchain-cargo")?,
        build_profile: flag("--build-profile")?,
        renderer_path_id: Source::Value(flag("--renderer-path-id")?),
        route_id: Source::Value(flag("--route-id")?),
        scene_id: Source::Value(flag("--scene-id")?),
        time_of_day_note: Source::Value(flag("--time-of-day-note")?),
        internal_resolution: Source::Value(flag("--internal-resolution")?),
        ray_tracing_enabled: Source::Value(parse!("--ray-tracing-enabled")),
        present_interval_source: Source::Value(flag("--present-interval-source")?),
        accepted_present_count: Source::Value(parse!("--accepted-present-count")),
        native_present_probe_line: Source::Value(flag("--native-present-probe-line")?),
        translator_host_d3d12_calls: Source::Value(parse!("--translator-host-d3d12-calls")),
        translator_path_probe_line: Source::Value(flag("--translator-path-probe-line")?),
    };
    if used != flags.len() {
        return Err("unexpected flag; see the supported flags below".into());
    }

    let mut stats = PresentStats::default();
    for timestamp_ns in [0, 8_000_000, 9_000_000, 12_000_000] {
        stats.record(timestamp_ns).map_err(|err| err.to_string())?;
    }
    Row::from_stats(profile, Source::Value(&stats), record_type)
        .map(|row| row.to_jsonl())
        .map_err(|err| err.to_string())
}
