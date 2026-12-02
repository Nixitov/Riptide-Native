use riptide_render::present_stats::{PresentStats, PresentStatsError};

// ---------------------------------------------------------------------------
// Independent one-line nearest-rank helper used only by the new tests below.
// Rule: sort n intervals shortest-first; take the value at 1-based index
// ceil(p * n / 100).  Computed separately from the source implementation.
// ---------------------------------------------------------------------------
fn nearest_rank(sorted: &[u64], p: u64) -> u64 {
    let n = sorted.len() as u64;
    let rank = (p * n).div_ceil(100); // ceil(p*n/100), 1-based
    sorted[(rank - 1) as usize]
}

// Build a PresentStats whose n intervals are exactly 1 ns, 2 ns, … n ns.
// The timestamps start at 0 and increment by the interval value each step.
fn stats_with_ascending_ns(n: usize) -> PresentStats {
    let mut stats = PresentStats::default();
    let mut ts: u64 = 0;
    stats.record(ts).unwrap();
    for i in 1..=(n as u64) {
        ts += i;
        stats.record(ts).unwrap();
    }
    stats
}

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

// ---------------------------------------------------------------------------
// Nearest-rank percentiles for n = 1..20
// ---------------------------------------------------------------------------

// n = 1: every percentile is the single interval (rank = ceil(p/100) = 1).
#[test]
fn nearest_rank_n1_every_percentile_is_the_single_interval() {
    let stats = stats_with_ascending_ns(1);
    let summary = stats.summary().unwrap();
    let sorted: Vec<u64> = {
        let mut v = stats.intervals_ns().to_vec();
        v.sort_unstable();
        v
    };
    // sorted = [1]
    assert_eq!(nearest_rank(&sorted, 10), 1);
    assert_eq!(nearest_rank(&sorted, 50), 1);
    assert_eq!(nearest_rank(&sorted, 90), 1);
    assert_eq!(summary.p10_ns, 1);
    assert_eq!(summary.p50_ns, 1);
    assert_eq!(summary.p90_ns, 1);
    assert_eq!(summary.min_ns, 1);
    assert_eq!(summary.max_ns, 1);
}

// n = 2..20: check that summary percentiles match the independent rank formula.
#[test]
fn nearest_rank_n2_to_n20_matches_independent_formula() {
    for n in 2..=20_usize {
        let stats = stats_with_ascending_ns(n);
        let summary = stats.summary().unwrap();
        let sorted: Vec<u64> = {
            let mut v = stats.intervals_ns().to_vec();
            v.sort_unstable();
            v
        };
        assert_eq!(
            summary.p10_ns,
            nearest_rank(&sorted, 10),
            "p10 mismatch at n={n}"
        );
        assert_eq!(
            summary.p50_ns,
            nearest_rank(&sorted, 50),
            "p50 mismatch at n={n}"
        );
        assert_eq!(
            summary.p90_ns,
            nearest_rank(&sorted, 90),
            "p90 mismatch at n={n}"
        );
    }
}

// Spot-check the specific rank values the formula produces for n = 10 and n = 20.
// n = 10: intervals [1..10]; ceil(10*10/100)=1 => p10=1, ceil(50*10/100)=5 => p50=5,
//                           ceil(90*10/100)=9 => p90=9.
// n = 20: intervals [1..20]; ceil(10*20/100)=2 => p10=2, ceil(50*20/100)=10 => p50=10,
//                            ceil(90*20/100)=18 => p90=18.
#[test]
fn nearest_rank_n10_and_n20_spot_check() {
    let stats10 = stats_with_ascending_ns(10);
    let s10 = stats10.summary().unwrap();
    assert_eq!(s10.p10_ns, 1);
    assert_eq!(s10.p50_ns, 5);
    assert_eq!(s10.p90_ns, 9);
    assert_eq!(s10.min_ns, 1);
    assert_eq!(s10.max_ns, 10);
    // mean_ns = floor(sum(1..=10) / 10) = floor(55/10) = 5
    assert_eq!(s10.mean_ns, 5);

    let stats20 = stats_with_ascending_ns(20);
    let s20 = stats20.summary().unwrap();
    assert_eq!(s20.p10_ns, 2);
    assert_eq!(s20.p50_ns, 10);
    assert_eq!(s20.p90_ns, 18);
    assert_eq!(s20.min_ns, 1);
    assert_eq!(s20.max_ns, 20);
    // mean_ns = floor(sum(1..=20) / 20) = floor(210/20) = 10
    assert_eq!(s20.mean_ns, 10);
}

// ---------------------------------------------------------------------------
// Histogram bucket edges: exact edge values land on the upper (right) bucket.
// Buckets (ms): [0,8) [8,16) [16,20) [20,34) [34,50) [50,inf)
// Rule: partition_point(|&edge| interval >= edge) counts edges <= interval,
// so an interval exactly equal to an edge increments the upper bucket.
// ---------------------------------------------------------------------------

#[test]
fn histogram_edge_8ms_exactly_lands_in_upper_bucket_8_to_16ms() {
    // 8_000_000 ns == 8 ms: should be in bucket 1 = [8,16ms), not bucket 0 = [0,8ms).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(8_000_000).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [0, 1, 0, 0, 0, 0]);
}

#[test]
fn histogram_just_below_edge_8ms_lands_in_lower_bucket_0_to_8ms() {
    // 7_999_999 ns is just below 8 ms: should be in bucket 0 = [0,8ms).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(7_999_999).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [1, 0, 0, 0, 0, 0]);
}

#[test]
fn histogram_edge_16ms_exactly_lands_in_upper_bucket_16_to_20ms() {
    // 16_000_000 ns == 16 ms: upper bucket 2 = [16,20ms).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(16_000_000).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [0, 0, 1, 0, 0, 0]);
}

#[test]
fn histogram_edge_20ms_exactly_lands_in_upper_bucket_20_to_34ms() {
    // 20_000_000 ns == 20 ms: upper bucket 3 = [20,34ms).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(20_000_000).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [0, 0, 0, 1, 0, 0]);
}

#[test]
fn histogram_edge_34ms_exactly_lands_in_upper_bucket_34_to_50ms() {
    // 34_000_000 ns == 34 ms: upper bucket 4 = [34,50ms).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(34_000_000).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [0, 0, 0, 0, 1, 0]);
}

#[test]
fn histogram_edge_50ms_exactly_lands_in_upper_bucket_50ms_and_above() {
    // 50_000_000 ns == 50 ms: upper bucket 5 = [50ms,inf).
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(50_000_000).unwrap();
    let summary = stats.summary().unwrap();
    assert_eq!(summary.histogram, [0, 0, 0, 0, 0, 1]);
}

// ---------------------------------------------------------------------------
// NonMonotonic: leaves timestamps and intervals unchanged; offending timestamp
// is not recorded.
// ---------------------------------------------------------------------------

#[test]
fn non_monotonic_mid_stream_leaves_timestamps_and_intervals_unchanged() {
    let mut stats = PresentStats::default();
    stats.record(100).unwrap();
    stats.record(200).unwrap();
    stats.record(300).unwrap();

    // Attempt to record a timestamp that precedes the last one.
    let err = stats.record(250).unwrap_err();
    assert_eq!(
        err,
        PresentStatsError::NonMonotonic {
            previous_ns: 300,
            timestamp_ns: 250,
        }
    );

    // Timestamps and intervals are exactly as before the failed record.
    assert_eq!(stats.timestamps_ns(), [100, 200, 300]);
    assert_eq!(stats.intervals_ns(), [100, 100]);

    // Recording can continue from the last valid timestamp.
    stats.record(400).unwrap();
    assert_eq!(stats.timestamps_ns(), [100, 200, 300, 400]);
    assert_eq!(stats.intervals_ns(), [100, 100, 100]);
}

// Two consecutive NonMonotonic calls do not accumulate stale state.
#[test]
fn non_monotonic_does_not_record_either_offending_timestamp() {
    let mut stats = PresentStats::default();
    stats.record(1_000).unwrap();
    stats.record(2_000).unwrap();
    // Both attempts are earlier than 2_000.
    assert!(stats.record(1_500).is_err());
    assert!(stats.record(1_999).is_err());
    // State is unchanged from after the two valid records.
    assert_eq!(stats.timestamps_ns(), [1_000, 2_000]);
    assert_eq!(stats.intervals_ns(), [1_000]);
}

// ---------------------------------------------------------------------------
// min, max, mean (floor) on a small fixed set
// ---------------------------------------------------------------------------

// Intervals: [3, 1, 4, 1, 5, 9, 2, 6] ns (n = 8).
// sorted:    [1, 1, 2, 3, 4, 5, 6, 9]
// min = 1, max = 9
// mean_ns = floor(sum / n) = floor(31/8) = 3
// p10: ceil(10*8/100)=1 => sorted[0]=1
// p50: ceil(50*8/100)=4 => sorted[3]=3
// p90: ceil(90*8/100)=8 => sorted[7]=9
#[test]
fn min_max_mean_and_percentiles_on_fixed_set() {
    let intervals: [u64; 8] = [3, 1, 4, 1, 5, 9, 2, 6];
    let mut stats = PresentStats::default();
    let mut ts: u64 = 0;
    stats.record(ts).unwrap();
    for &iv in &intervals {
        ts += iv;
        stats.record(ts).unwrap();
    }
    let summary = stats.summary().unwrap();
    assert_eq!(summary.min_ns, 1);
    assert_eq!(summary.max_ns, 9);
    assert_eq!(summary.mean_ns, 3); // floor(31/8) = 3
    assert_eq!(summary.p10_ns, 1);
    assert_eq!(summary.p50_ns, 3);
    assert_eq!(summary.p90_ns, 9);
    assert_eq!(summary.interval_count, 8);
    // All intervals < 8 ms, so all in bucket 0.
    assert_eq!(summary.histogram, [8, 0, 0, 0, 0, 0]);
}

// ---------------------------------------------------------------------------
// Display: exact shape with one interval
// ---------------------------------------------------------------------------

// One interval of exactly 16_000_000 ns (= 16 ms, an edge value).
// 16 ms is exactly on the [16,20ms) edge, so it lands in bucket 2 = [16,20ms).
// Every percentile is the single value because n = 1.
// mean_ns = floor((16_000_000 - 0) / 1) = 16_000_000.
#[test]
fn display_exact_shape_with_one_interval_at_16ms_edge() {
    let mut stats = PresentStats::default();
    stats.record(0).unwrap();
    stats.record(16_000_000).unwrap();
    assert_eq!(
        stats.summary().unwrap().to_string(),
        "present_stats intervals=1 min_ns=16000000 p10_ns=16000000 p50_ns=16000000 \
         p90_ns=16000000 max_ns=16000000 mean_ns=16000000 histogram=[0,0,1,0,0,0]"
    );
}
