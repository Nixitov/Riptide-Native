use riptide_mem::{AddressSpace, Directory, Metadata, PAGE_SIZE, Row, Value};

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
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE)?;
    space.commit(0..PAGE_SIZE)?;
    let directory = Directory::build(&mut space).map_err(|error| error.to_string())?;
    let metadata = Metadata {
        run_id: flag(&args, "run-id")?,
        git_sha: flag(&args, "git-sha")?,
        worktree_dirty: flag(&args, "worktree-dirty")? == "true",
        toolchain_rustc: flag(&args, "toolchain-rustc")?,
        toolchain_cargo: flag(&args, "toolchain-cargo")?,
        hardware_status: Value::NotProduced(flag(&args, "hardware-status-needs")?),
        peak_rss_bytes: Value::NotProduced(flag(&args, "peak-rss-needs")?),
        gpu_local_bytes: Value::NotProduced(flag(&args, "gpu-local-needs")?),
    };
    let row = Row::synthetic(&space, &directory, metadata);
    println!("{}", row.to_jsonl());
    Ok(())
}
