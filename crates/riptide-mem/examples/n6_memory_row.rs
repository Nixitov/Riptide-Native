use riptide_mem::{AddressSpace, Directory, Metadata, PAGE_SIZE, Row, Value};
use std::io::{self, Write};

fn flag(args: &[String], name: &str) -> Result<String, String> {
    let key = format!("--{name}");
    let index = args
        .iter()
        .position(|arg| arg == &key)
        .ok_or_else(|| format!("missing {key}"))?;
    args.get(index + 1)
        .cloned()
        .ok_or_else(|| format!("missing value for {key}"))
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
        run_id: flag(args, "run-id")?,
        git_sha: flag(args, "git-sha")?,
        worktree_dirty: flag(args, "worktree-dirty")?
            .parse()
            .map_err(|_| "invalid value for --worktree-dirty: expected true or false")?,
        toolchain_rustc: flag(args, "toolchain-rustc")?,
        toolchain_cargo: flag(args, "toolchain-cargo")?,
        hardware_status: Value::NotProduced(flag(args, "hardware-status-needs")?),
        peak_rss_bytes: Value::NotProduced(flag(args, "peak-rss-needs")?),
        gpu_local_bytes: Value::NotProduced(flag(args, "gpu-local-needs")?),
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
    fn rejects_worktree_dirty_typo_without_writing_row() {
        let mut output = Vec::new();
        let result = write_row(&args("fasle"), &mut output);

        assert!(output.is_empty(), "a typo must not emit a report row");
        let error = result.expect_err("a typo must return an error");
        assert!(error.to_string().contains("--worktree-dirty"));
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
