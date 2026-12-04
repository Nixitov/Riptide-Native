use riptide_render::present_stats::{
    PresentStats,
    n5::{Profile, RecordType, Row, RowError, Source},
};

fn profile() -> Profile<'static> {
    Profile {
        run_id: "fixed-run",
        git_sha: "test-sha",
        worktree_dirty: false,
        toolchain_rustc: "test rustc",
        toolchain_cargo: "test cargo",
        build_profile: "release",
        renderer_path_id: Source::Value("test-path"),
        route_id: Source::Value("route \"A\""),
        scene_id: Source::Value("test-scene"),
        time_of_day_note: Source::Value("dawn\\rain\t雪"),
        internal_resolution: Source::Value("1440p"),
        ray_tracing_enabled: Source::Value(true),
        present_interval_source: Source::Value("PresentFrame.submitted_at"),
        accepted_present_count: Source::Value(4),
        native_present_probe_line: Source::Value("accepted=4\n\r\u{8}\u{c}\0"),
        translator_host_d3d12_calls: Source::Value(0),
        translator_path_probe_line: Source::Value("calls=0"),
    }
}

#[test]
fn row_uses_plan_order_and_summary_with_json_escaping() {
    let mut stats = PresentStats::default();
    for timestamp in [0, 8_000_000, 9_000_000, 12_000_000] {
        stats.record(timestamp).unwrap();
    }
    let row = Row::from_stats(profile(), Source::Value(&stats), RecordType::Synthetic).unwrap();
    assert_eq!(
        row.to_jsonl(),
        concat!(
            r#"{"schema_version":1,"record_type":"SYNTHETIC - NOT A MEASUREMENT","run_id":"fixed-run","#,
            r#""git_sha":"test-sha","worktree_dirty":false,"toolchain_rustc":"test rustc","toolchain_cargo":"test cargo","#,
            r#""build_profile":"release","renderer_path_id":"test-path","route_id":"route \"A\"","scene_id":"test-scene","#,
            r#""time_of_day_note":"dawn\\rain\t雪","internal_resolution":"1440p","ray_tracing_enabled":true,"#,
            r#""present_interval_source":"PresentFrame.submitted_at","sample_count":3,"p10_interval_ns":1000000,"#,
            r#""p50_interval_ns":3000000,"p90_interval_ns":8000000,"max_interval_ns":8000000,"#,
            r#""interval_samples_ns":[8000000,1000000,3000000],"#,
            r#""present_stats_line":"present_stats intervals=3 min_ns=1000000 p10_ns=1000000 p50_ns=3000000 "#,
            r#"p90_ns=8000000 max_ns=8000000 mean_ns=4000000 histogram=[2,1,0,0,0,0]","#,
            r#""accepted_present_count":4,"native_present_probe_line":"accepted=4\n\r\u0008\u000c\u0000","#,
            r#""translator_host_d3d12_calls":0,"translator_path_probe_line":"calls=0"}"#,
            "\n",
        )
    );
}

#[test]
fn synthetic_row_can_name_missing_producers() {
    let profile = Profile {
        ray_tracing_enabled: Source::NotProduced("renderer config"),
        accepted_present_count: Source::NotProduced("present \"probe\""),
        ..profile()
    };
    let row = Row::from_stats(
        profile,
        Source::NotProduced("present timestamps"),
        RecordType::Synthetic,
    )
    .unwrap()
    .to_jsonl();
    for field in [
        "sample_count",
        "p10_interval_ns",
        "p50_interval_ns",
        "p90_interval_ns",
        "max_interval_ns",
        "present_stats_line",
    ] {
        assert!(row.contains(&format!(
            r#""{field}":"not produced: needs present timestamps""#
        )));
    }
    assert!(row.contains(r#""ray_tracing_enabled":"not produced: needs renderer config""#));
    assert!(row.contains(r#""accepted_present_count":"not produced: needs present \"probe\"""#));
    assert!(!row.contains("\"interval_samples_ns\""));
}

#[test]
fn measurement_requires_one_more_present_than_intervals() {
    let mut stats = PresentStats::default();
    for timestamp in [0, 8_000_000] {
        stats.record(timestamp).unwrap();
    }
    let row = |count, record_type| {
        let profile = Profile {
            accepted_present_count: Source::Value(count),
            native_present_probe_line: Source::Value("accepted=2"),
            ..profile()
        };
        Row::from_stats(profile, Source::Value(&stats), record_type)
    };
    assert!(row(2, RecordType::Measurement).is_ok());
    for count in [0, 1, 3] {
        assert!(
            matches!(
                row(count, RecordType::Measurement),
                Err(RowError::PresentCountMismatch {
                    accepted_present_count,
                    sample_count: 1,
                }) if accepted_present_count == count
            ),
            "accepted {count} presents for one interval"
        );
    }
    assert!(row(0, RecordType::Synthetic).is_ok());
}

#[test]
fn rejects_sentinels_in_measurements_and_fields_that_require_values() {
    let missing_stats = Source::NotProduced("present timestamps");
    assert!(matches!(
        Row::from_stats(profile(), missing_stats, RecordType::Measurement),
        Err(RowError::MeasurementSentinel("sample_count"))
    ));
    let profile = Profile {
        git_sha: "not produced: needs git",
        ..profile()
    };
    assert!(matches!(
        Row::from_stats(profile, missing_stats, RecordType::Synthetic),
        Err(RowError::InvalidText("git_sha"))
    ));
}
