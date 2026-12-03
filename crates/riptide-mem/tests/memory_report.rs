use riptide_mem::{AddressSpace, Directory, MemoryBudget, Metadata, PAGE_SIZE, Row, Value};

fn sample() -> Row {
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    let directory = Directory::build(&mut space).unwrap();
    Row::synthetic(
        &space,
        &directory,
        Metadata {
            run_id: "r1".into(),
            git_sha: "abc".into(),
            worktree_dirty: false,
            toolchain_rustc: "rustc test".into(),
            toolchain_cargo: "cargo test".into(),
            hardware_status: Value::NotProduced("hardware identification".into()),
            peak_rss_bytes: Value::NotProduced("peak RSS sampler".into()),
            gpu_local_bytes: Value::NotProduced("GPU usage telemetry".into()),
        },
    )
}

#[test]
fn serializes_fixed_row_in_plan_order() {
    let row = sample();
    let json = row.to_jsonl();
    assert_eq!(
        json,
        concat!(
            "{\"schema_version\":1,\"record_type\":\"SYNTHETIC - NOT A MEASUREMENT\",",
            "\"run_id\":\"r1\",\"git_sha\":\"abc\",\"worktree_dirty\":false,",
            "\"toolchain_rustc\":\"rustc test\",\"toolchain_cargo\":\"cargo test\",",
            "\"profile\":\"Default\",\"hardware_status\":\"not produced: needs hardware identification\",",
            "\"peak_rss_bytes\":\"not produced: needs peak RSS sampler\",",
            "\"gpu_local_bytes\":\"not produced: needs GPU usage telemetry\",",
            "\"physical_pages_budget\":18446744073709551615,\"physical_pages_measured\":0,",
            "\"alias_pages_budget\":18446744073709551615,\"alias_pages_measured\":0,",
            "\"staging_bytes_budget\":18446744073709551615,\"staging_bytes_measured\":0,",
            "\"shader_directory_entries_budget\":18446744073709551615,",
            "\"shader_directory_entries_measured\":2097152,\"directory_entries_total\":2097152,",
            "\"directory_mapped_pages\":1,\"directory_holes\":2097151,\"directory_aliases\":0,",
            "\"directory_write_to_status\":\"ok\",",
            "\"memory_usage_fields_charged\":[\"physical_pages\",\"alias_pages\",",
            "\"staging_bytes\",\"shader_directory_entries\"]}"
        )
    );
}

#[test]
fn escapes_quoted_metadata() {
    let mut row = sample();
    row.run_id = "quoted \"run\"\n".into();
    assert!(
        row.to_jsonl()
            .contains("\"run_id\":\"quoted \\\"run\\\"\\n\"")
    );
}

#[test]
fn directory_counts_include_every_entry_and_one_mapping() {
    let row = sample();
    assert_eq!(row.directory_entries_total, Value::Measured(1 << 21));
    assert_eq!(row.directory_mapped_pages, Value::Measured(1));
    assert_eq!(row.directory_holes, Value::Measured((1 << 21) - 1));
}

#[test]
fn empty_space_has_zero_counts() {
    let mut space = AddressSpace::new();
    let directory = Directory::build(&mut space).unwrap();
    let row = Row::synthetic(
        &space,
        &directory,
        Metadata {
            run_id: "empty".into(),
            git_sha: "abc".into(),
            worktree_dirty: false,
            toolchain_rustc: "rustc test".into(),
            toolchain_cargo: "cargo test".into(),
            hardware_status: Value::NotProduced("hardware identification".into()),
            peak_rss_bytes: Value::NotProduced("peak RSS sampler".into()),
            gpu_local_bytes: Value::NotProduced("GPU usage telemetry".into()),
        },
    );
    assert_eq!(row.physical_pages_measured, Value::Measured(0));
    assert_eq!(row.directory_mapped_pages, Value::Measured(0));
    assert_eq!(row.directory_holes, Value::Measured(1 << 21));
}

#[test]
fn low_memory_cap_is_reported_at_the_directory_entry_limit() {
    let mut space = AddressSpace::with_budget(MemoryBudget::low_memory());
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    let directory = Directory::build(&mut space).unwrap();
    let row = Row::synthetic(
        &space,
        &directory,
        Metadata {
            run_id: "low-memory".into(),
            git_sha: "abc".into(),
            worktree_dirty: false,
            toolchain_rustc: "rustc test".into(),
            toolchain_cargo: "cargo test".into(),
            hardware_status: Value::NotProduced("hardware identification".into()),
            peak_rss_bytes: Value::NotProduced("peak RSS sampler".into()),
            gpu_local_bytes: Value::NotProduced("GPU usage telemetry".into()),
        },
    );
    assert_eq!(row.profile, Value::Measured("LowMemory".into()));
    assert_eq!(
        row.shader_directory_entries_budget,
        Value::Measured(1 << 21)
    );
    assert_eq!(
        row.shader_directory_entries_measured,
        Value::Measured(1 << 21)
    );
}
