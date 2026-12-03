//! Statistics for accepted host presents recorded by the swapchain, not scanout.

pub mod n5;

use std::fmt;

use thiserror::Error;

const HISTOGRAM_EDGES_NS: [u64; 5] = [8_000_000, 16_000_000, 20_000_000, 34_000_000, 50_000_000];

#[derive(Debug, PartialEq, Eq, Error)]
pub enum PresentStatsError {
    #[error("no present timestamps")]
    Empty,
    #[error("one present timestamp has no interval")]
    SingleSample,
    #[error("present timestamp {timestamp_ns} ns precedes {previous_ns} ns")]
    NonMonotonic { previous_ns: u64, timestamp_ns: u64 },
}

/// Timestamps of accepted presents and their adjacent intervals.
#[derive(Debug, Default)]
pub struct PresentStats {
    timestamps_ns: Vec<u64>,
    intervals_ns: Vec<u64>,
}

/// Statistics in nanoseconds, except for counts.
/// `Display` emits a stable, single line with counts in bucket order.
#[derive(Debug, PartialEq, Eq)]
pub struct PresentSummary {
    pub interval_count: usize,
    pub min_ns: u64,
    pub p10_ns: u64,
    pub p50_ns: u64,
    pub p90_ns: u64,
    pub max_ns: u64,
    /// The arithmetic mean, rounded down to a whole nanosecond.
    pub mean_ns: u64,
    /// Counts in `[0, 8)`, `[8, 16)`, `[16, 20)`, `[20, 34)`, `[34, 50)`,
    /// and `[50, infinity)`, in milliseconds.
    pub histogram: [usize; 6],
}

impl fmt::Display for PresentSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [b0, b1, b2, b3, b4, b5] = self.histogram;
        write!(
            f,
            "present_stats intervals={} min_ns={} p10_ns={} p50_ns={} p90_ns={} \
             max_ns={} mean_ns={} histogram=[{b0},{b1},{b2},{b3},{b4},{b5}]",
            self.interval_count,
            self.min_ns,
            self.p10_ns,
            self.p50_ns,
            self.p90_ns,
            self.max_ns,
            self.mean_ns,
        )
    }
}

impl PresentStats {
    /// Records an accepted host present in nanoseconds from a common monotonic
    /// origin. Equal timestamps give a zero interval. An earlier timestamp
    /// returns `NonMonotonic` and does not change the record.
    pub fn record(&mut self, timestamp_ns: u64) -> Result<(), PresentStatsError> {
        if let Some(&previous_ns) = self.timestamps_ns.last() {
            let interval =
                timestamp_ns
                    .checked_sub(previous_ns)
                    .ok_or(PresentStatsError::NonMonotonic {
                        previous_ns,
                        timestamp_ns,
                    })?;
            self.intervals_ns.push(interval);
        }
        self.timestamps_ns.push(timestamp_ns);
        Ok(())
    }

    /// Returns accepted timestamps in recording order.
    pub fn timestamps_ns(&self) -> &[u64] {
        &self.timestamps_ns
    }

    /// Returns adjacent intervals in recording order.
    pub fn intervals_ns(&self) -> &[u64] {
        &self.intervals_ns
    }

    /// Uses the nearest-rank rule: sort `n` intervals shortest first and take
    /// the value at one-based rank `ceil(p * n / 100)` for percentile `p`.
    /// The p90 is on the slow side. These are interval percentiles, not FPS
    /// percentiles. Returns `Empty` or `SingleSample` if no interval exists.
    pub fn summary(&self) -> Result<PresentSummary, PresentStatsError> {
        let [first_ns, middle @ .., last_ns] = self.timestamps_ns.as_slice() else {
            return Err(if self.timestamps_ns.is_empty() {
                PresentStatsError::Empty
            } else {
                PresentStatsError::SingleSample
            });
        };
        let count = middle.len() + 1;
        let mut sorted = self.intervals_ns.clone();
        sorted.sort_unstable();
        let percentile = |p: u128| {
            let rank = (p * count as u128).div_ceil(100);
            sorted[rank as usize - 1]
        };

        let mut histogram = [0; 6];
        for &interval in &sorted {
            let bucket = HISTOGRAM_EDGES_NS.partition_point(|&edge| interval >= edge);
            histogram[bucket] += 1;
        }

        Ok(PresentSummary {
            interval_count: count,
            min_ns: sorted[0],
            p10_ns: percentile(10),
            p50_ns: percentile(50),
            p90_ns: percentile(90),
            max_ns: sorted[count - 1],
            // The adjacent intervals sum to the difference of the endpoints.
            mean_ns: (last_ns - first_ns) / count as u64,
            histogram,
        })
    }
}
