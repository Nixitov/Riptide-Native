use riptide_render::present_stats::{PresentStats, PresentStatsError};

#[test]
fn summarizes_even_intervals_and_assigns_each_histogram_boundary() {
    let gaps = [
        8_000_000, 16_000_000, 7_999_999, 20_000_000, 33_999_999, 34_000_000, 49_999_999,
        50_000_000, 0, 15_999_999, 19_999_999, 70_000_000,
    ];
    let mut stats = PresentStats::default();
    let mut timestamp = 100;
    stats.record(timestamp).unwrap();
    for gap in gaps {
        timestamp += gap;
        stats.record(timestamp).unwrap();
    }

    let summary = stats.summary().unwrap();
    assert_eq!(stats.intervals_ns(), gaps);
    assert_eq!(summary.interval_count, 12);
    assert_eq!(summary.min_ns, 0);
    assert_eq!(summary.p10_ns, 7_999_999);
    assert_eq!(summary.p50_ns, 19_999_999);
    assert_eq!(summary.p90_ns, 50_000_000);
    assert_eq!(summary.max_ns, 70_000_000);
    assert_eq!(summary.mean_ns, 27_166_666);
    assert_eq!(summary.histogram, [2, 2, 2, 2, 2, 2]);
}

#[test]
fn prints_an_exact_summary_for_odd_intervals_and_duplicate_timestamps() {
    let timestamps = [5, 30_000_005, 30_000_005, 32_000_005];
    let mut stats = PresentStats::default();
    for timestamp in timestamps {
        stats.record(timestamp).unwrap();
    }

    assert_eq!(stats.timestamps_ns(), timestamps);
    assert_eq!(stats.intervals_ns(), [30_000_000, 0, 2_000_000]);
    assert_eq!(
        stats.summary().unwrap().to_string(),
        "present_stats intervals=3 min_ns=0 p10_ns=0 p50_ns=2000000 p90_ns=30000000 \
         max_ns=30000000 mean_ns=10666666 histogram=[2,0,0,1,0,0]"
    );
}

#[test]
fn names_both_cases_without_an_interval() {
    let mut stats = PresentStats::default();
    assert_eq!(stats.summary(), Err(PresentStatsError::Empty));

    stats.record(42).unwrap();
    assert!(stats.intervals_ns().is_empty());
    assert_eq!(stats.summary(), Err(PresentStatsError::SingleSample));
}

#[test]
fn rejects_an_earlier_timestamp_without_changing_the_record() {
    let mut stats = PresentStats::default();
    stats.record(100).unwrap();
    assert_eq!(
        stats.record(99),
        Err(PresentStatsError::NonMonotonic {
            previous_ns: 100,
            timestamp_ns: 99,
        })
    );
    assert_eq!(stats.summary(), Err(PresentStatsError::SingleSample));

    stats.record(102).unwrap();
    assert_eq!(stats.timestamps_ns(), [100, 102]);
    assert_eq!(stats.intervals_ns(), [2]);
}
