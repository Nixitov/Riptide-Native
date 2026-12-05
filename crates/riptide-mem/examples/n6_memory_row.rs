use riptide_mem::{AddressSpace, Directory, Metadata, PAGE_SIZE, Row, Value};
use std::io::{self, Write};

const RUN_ID: &str = "--run-id";
const GIT_SHA: &str = "--git-sha";
const WORKTREE_DIRTY: &str = "--worktree-dirty";
const TOOLCHAIN_RUSTC: &str = "--toolchain-rustc";
const TOOLCHAIN_CARGO: &str = "--toolchain-cargo";
const HARDWARE_STATUS_NEEDS: &str = "--hardware-status-needs";
const PEAK_RSS_NEEDS: &str = "--peak-rss-needs";
const GPU_LOCAL_NEEDS: &str = "--gpu-local-needs";
const OPTIONS: [&str; 8] = [
    RUN_ID,
    GIT_SHA,
    WORKTREE_DIRTY,
    TOOLCHAIN_RUSTC,
    TOOLCHAIN_CARGO,
    HARDWARE_STATUS_NEEDS,
    PEAK_RSS_NEEDS,
    GPU_LOCAL_NEEDS,
];

fn flag(args: &[String], key: &str) -> Result<String, String> {
    let mut matches = args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| (arg == key).then_some(index));
    let index = matches.next().ok_or_else(|| format!("missing {key}"))?;
    let value = args
        .get(index + 1)
        .filter(|arg| !OPTIONS.contains(&arg.as_str()))
        .cloned()
        .ok_or_else(|| format!("missing value for {key}"))?;
    if matches.next().is_some() {
        return Err(format!("duplicate option {key}"));
    }
    if key != WORKTREE_DIRTY && value.trim().is_empty() {
        return Err(format!("blank value for {key}"));
    }
    Ok(value)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    write_row(&args, io::stdout().lock())
}

fn write_row(args: &[String], mut output: impl Write) -> Result<(), Box<dyn std::error::Error>> {
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE)?;
    space.commit(0..PAGE_SIZE)?;
    let directory = Directory::build(&mut space).map_err(|error| error.to_string())?;
    let metadata = Metadata {
        run_id: flag(args, RUN_ID)?,
        git_sha: flag(args, GIT_SHA)?,
        worktree_dirty: flag(args, WORKTREE_DIRTY)?
            .parse()
            .map_err(|_| "invalid value for --worktree-dirty: expected true or false")?,
        toolchain_rustc: flag(args, TOOLCHAIN_RUSTC)?,
        toolchain_cargo: flag(args, TOOLCHAIN_CARGO)?,
        hardware_status: Value::NotProduced(flag(args, HARDWARE_STATUS_NEEDS)?),
        peak_rss_bytes: Value::NotProduced(flag(args, PEAK_RSS_NEEDS)?),
        gpu_local_bytes: Value::NotProduced(flag(args, GPU_LOCAL_NEEDS)?),
    };
    let row = Row::synthetic(&space, &directory, metadata);
    writeln!(output, "{}", row.to_jsonl())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::write_row;

    fn args(worktree_dirty: &str) -> Vec<String> {
        [
            "--run-id",
            "synthetic",
            "--git-sha",
            "synthetic",
            "--worktree-dirty",
            worktree_dirty,
            "--toolchain-rustc",
            "synthetic",
            "--toolchain-cargo",
            "synthetic",
            "--hardware-status-needs",
            "hardware identification",
            "--peak-rss-needs",
            "peak RSS sampler",
            "--gpu-local-needs",
            "GPU usage telemetry",
        ]
        .map(String::from)
        .into()
    }

    #[test]
    fn rejects_blank_text_without_writing_row() {
        let valid = args("false");
        for (index, pair) in valid.chunks_exact(2).enumerate() {
            let option = &pair[0];
            if option == "--worktree-dirty" {
                continue;
            }
            for blank in ["", " \t\n", "\u{2003}"] {
                let mut invalid = valid.clone();
                invalid[index * 2 + 1] = blank.into();
                let mut output = Vec::new();
                let result = write_row(&invalid, &mut output);

                assert!(
                    output.is_empty(),
                    "{option} with {blank:?} must not emit a row"
                );
                let error = result.expect_err("blank text must return an error");
                assert_eq!(error.to_string(), format!("blank value for {option}"));
            }
        }
    }

    #[test]
    fn preserves_spaces_in_nonblank_text_and_sentinels() {
        let mut input = args("false");
        input[1] = "  synthetic  ".into();
        input[11] = "  hardware identification  ".into();
        let mut output = Vec::new();
        write_row(&input, &mut output).expect("write report row");

        let row = String::from_utf8(output).expect("UTF-8 report row");
        assert!(row.contains("\"run_id\":\"  synthetic  \","));
        assert!(
            row.contains(
                "\"hardware_status\":\"not produced: needs   hardware identification  \","
            )
        );
    }

    #[test]
    fn rejects_missing_values_without_writing_row() {
        let valid = args("false");
        for index in (0..valid.len()).step_by(2) {
            let mut invalid = valid.clone();
            invalid.remove(index + 1);
            let mut output = Vec::new();
            let result = write_row(&invalid, &mut output);

            assert!(output.is_empty(), "{} must not emit a row", valid[index]);
            let error = result.expect_err("a missing value must return an error");
            assert_eq!(
                error.to_string(),
                format!("missing value for {}", valid[index])
            );
        }
    }

    #[test]
    fn rejects_duplicate_options_without_writing_row() {
        let valid = args("false");
        for pair in valid.chunks_exact(2) {
            let mut invalid = valid.clone();
            invalid.extend_from_slice(pair);
            let mut output = Vec::new();
            let result = write_row(&invalid, &mut output);

            assert!(output.is_empty(), "{} must not emit a row", pair[0]);
            let error = result.expect_err("a duplicate option must return an error");
            assert_eq!(error.to_string(), format!("duplicate option {}", pair[0]));
        }
    }

    #[test]
    fn rejects_invalid_worktree_dirty_without_writing_row() {
        for value in ["fasle", "", " \t", " true "] {
            let mut output = Vec::new();
            let result = write_row(&args(value), &mut output);

            assert!(output.is_empty(), "{value:?} must not emit a row");
            let error = result.expect_err("invalid Boolean must return an error");
            assert_eq!(
                error.to_string(),
                "invalid value for --worktree-dirty: expected true or false"
            );
        }
    }

    #[test]
    fn writes_worktree_dirty_as_a_json_boolean() {
        for value in ["true", "false"] {
            let mut output = Vec::new();
            write_row(&args(value), &mut output).expect("write report row");

            let row = String::from_utf8(output).expect("UTF-8 report row");
            assert!(row.contains(&format!("\"worktree_dirty\":{value},")));
        }
    }
}
