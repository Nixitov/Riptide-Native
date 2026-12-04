//! JSONL rows for `docs/plans/N5-measurement-log.md`. Use the measurement-log
//! checker to validate the run and its proof lines.

use std::fmt::{self, Write};

use thiserror::Error;

use super::{PresentStats, PresentStatsError, PresentSummary};

/// The row's evidence status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordType {
    Synthetic,
    Measurement,
}

/// A source value or the name of the missing producer in a synthetic row.
#[derive(Clone, Copy, Debug)]
pub enum Source<'a, T> {
    Value(T),
    NotProduced(&'a str),
}

/// Run metadata and probe results supplied by the caller.
#[derive(Debug)]
pub struct Profile<'a> {
    pub run_id: &'a str,
    pub git_sha: &'a str,
    pub worktree_dirty: bool,
    pub toolchain_rustc: &'a str,
    pub toolchain_cargo: &'a str,
    pub build_profile: &'a str,
    pub renderer_path_id: Source<'a, &'a str>,
    pub route_id: Source<'a, &'a str>,
    pub scene_id: Source<'a, &'a str>,
    pub time_of_day_note: Source<'a, &'a str>,
    pub internal_resolution: Source<'a, &'a str>,
    pub ray_tracing_enabled: Source<'a, bool>,
    pub present_interval_source: Source<'a, &'a str>,
    pub accepted_present_count: Source<'a, u64>,
    pub native_present_probe_line: Source<'a, &'a str>,
    pub translator_host_d3d12_calls: Source<'a, u64>,
    pub translator_path_probe_line: Source<'a, &'a str>,
}

#[derive(Debug, Error)]
pub enum RowError {
    #[error("{0}: expected a non-blank string that is not a sentinel")]
    InvalidText(&'static str),
    #[error("{0}: a sentinel must name the missing producer")]
    MissingProducer(&'static str),
    #[error("{0}: a measurement cannot use a sentinel")]
    MeasurementSentinel(&'static str),
    #[error(
        "accepted_present_count {accepted_present_count} must equal sample_count {sample_count} + 1"
    )]
    PresentCountMismatch {
        accepted_present_count: u64,
        sample_count: usize,
    },
    #[error(transparent)]
    PresentStats(#[from] PresentStatsError),
}

/// One N5 row with interval values computed from the same present history.
#[derive(Debug)]
pub struct Row<'a> {
    profile: Profile<'a>,
    record_type: RecordType,
    summary: Source<'a, PresentSummary>,
    interval_samples_ns: Option<&'a [u64]>,
}

impl<'a> Row<'a> {
    /// Summarizes recorded presents and includes all adjacent intervals in recording order.
    /// A measurement must report one more accepted present than intervals.
    /// If the stats producer is unavailable, a synthetic row can use its name
    /// as a sentinel for the summary fields and omit the interval samples.
    pub fn from_stats(
        profile: Profile<'a>,
        stats: Source<'a, &'a PresentStats>,
        record_type: RecordType,
    ) -> Result<Self, RowError> {
        let validate_text = |field, text: &str| {
            if text.trim().is_empty() || text.starts_with("not produced") {
                Err(RowError::InvalidText(field))
            } else {
                Ok(())
            }
        };
        let validate_producer = |field, producer: &str| {
            if record_type == RecordType::Measurement {
                Err(RowError::MeasurementSentinel(field))
            } else if producer.trim().is_empty() {
                Err(RowError::MissingProducer(field))
            } else {
                Ok(())
            }
        };
        for (field, text) in [
            ("run_id", profile.run_id),
            ("git_sha", profile.git_sha),
            ("toolchain_rustc", profile.toolchain_rustc),
            ("toolchain_cargo", profile.toolchain_cargo),
            ("build_profile", profile.build_profile),
        ] {
            validate_text(field, text)?;
        }
        for (field, source) in [
            ("renderer_path_id", profile.renderer_path_id),
            ("route_id", profile.route_id),
            ("scene_id", profile.scene_id),
            ("time_of_day_note", profile.time_of_day_note),
            ("internal_resolution", profile.internal_resolution),
            ("present_interval_source", profile.present_interval_source),
            (
                "native_present_probe_line",
                profile.native_present_probe_line,
            ),
            (
                "translator_path_probe_line",
                profile.translator_path_probe_line,
            ),
        ] {
            match source {
                Source::Value(text) => validate_text(field, text)?,
                Source::NotProduced(producer) => validate_producer(field, producer)?,
            }
        }
        for (field, producer) in [
            (
                "ray_tracing_enabled",
                profile.ray_tracing_enabled.producer(),
            ),
            (
                "accepted_present_count",
                profile.accepted_present_count.producer(),
            ),
            (
                "translator_host_d3d12_calls",
                profile.translator_host_d3d12_calls.producer(),
            ),
        ] {
            if let Some(producer) = producer {
                validate_producer(field, producer)?;
            }
        }
        let (summary, interval_samples_ns) = match stats {
            Source::Value(stats) => {
                let summary = stats.summary()?;
                if record_type == RecordType::Measurement
                    && let Source::Value(accepted_present_count) = profile.accepted_present_count
                    && usize::try_from(accepted_present_count) != Ok(summary.interval_count + 1)
                {
                    return Err(RowError::PresentCountMismatch {
                        accepted_present_count,
                        sample_count: summary.interval_count,
                    });
                }
                (Source::Value(summary), Some(stats.intervals_ns()))
            }
            Source::NotProduced(producer) => {
                validate_producer("sample_count", producer)?;
                (Source::NotProduced(producer), None)
            }
        };
        Ok(Self {
            profile,
            record_type,
            summary,
            interval_samples_ns,
        })
    }

    /// Returns one JSON object, in plan field order, followed by a newline.
    pub fn to_jsonl(&self) -> String {
        let mut out = String::from(r#"{"schema_version":1"#);
        let profile = &self.profile;
        let summary = self.summary.as_ref();
        macro_rules! field {
            ($name:ident, $value:expr) => {
                write!(out, concat!(",\"", stringify!($name), "\":{}"), $value).unwrap()
            };
        }
        field!(
            record_type,
            JsonString(match self.record_type {
                RecordType::Synthetic => "SYNTHETIC - NOT A MEASUREMENT",
                RecordType::Measurement => "measurement",
            })
        );
        field!(run_id, JsonString(profile.run_id));
        field!(git_sha, JsonString(profile.git_sha));
        field!(worktree_dirty, profile.worktree_dirty);
        field!(toolchain_rustc, JsonString(profile.toolchain_rustc));
        field!(toolchain_cargo, JsonString(profile.toolchain_cargo));
        field!(build_profile, JsonString(profile.build_profile));
        field!(renderer_path_id, profile.renderer_path_id.map(JsonString));
        field!(route_id, profile.route_id.map(JsonString));
        field!(scene_id, profile.scene_id.map(JsonString));
        field!(time_of_day_note, profile.time_of_day_note.map(JsonString));
        field!(
            internal_resolution,
            profile.internal_resolution.map(JsonString)
        );
        field!(ray_tracing_enabled, profile.ray_tracing_enabled);
        field!(
            present_interval_source,
            profile.present_interval_source.map(JsonString)
        );
        field!(sample_count, summary.map(|s| s.interval_count));
        field!(p10_interval_ns, summary.map(|s| s.p10_ns));
        field!(p50_interval_ns, summary.map(|s| s.p50_ns));
        field!(p90_interval_ns, summary.map(|s| s.p90_ns));
        field!(max_interval_ns, summary.map(|s| s.max_ns));
        if let Some(samples) = self.interval_samples_ns {
            out.push_str(",\"interval_samples_ns\":[");
            for (index, sample) in samples.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                write!(out, "{sample}").unwrap();
            }
            out.push(']');
        }
        field!(
            present_stats_line,
            summary.map(|s| JsonString(s.to_string()))
        );
        field!(accepted_present_count, profile.accepted_present_count);
        field!(
            native_present_probe_line,
            profile.native_present_probe_line.map(JsonString)
        );
        field!(
            translator_host_d3d12_calls,
            profile.translator_host_d3d12_calls
        );
        field!(
            translator_path_probe_line,
            profile.translator_path_probe_line.map(JsonString)
        );
        out.push_str("}\n");
        out
    }
}

impl<'a, T> Source<'a, T> {
    fn as_ref(&self) -> Source<'a, &T> {
        match self {
            Self::Value(value) => Source::Value(value),
            Self::NotProduced(producer) => Source::NotProduced(producer),
        }
    }

    fn producer(&self) -> Option<&'a str> {
        match self {
            Self::Value(_) => None,
            Self::NotProduced(producer) => Some(producer),
        }
    }

    fn map<U>(self, f: impl FnOnce(T) -> U) -> Source<'a, U> {
        match self {
            Self::Value(value) => Source::Value(f(value)),
            Self::NotProduced(producer) => Source::NotProduced(producer),
        }
    }
}

impl<T: fmt::Display> fmt::Display for Source<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(value) => value.fmt(f),
            Self::NotProduced(producer) => {
                JsonString(&format!("not produced: needs {producer}")).fmt(f)
            }
        }
    }
}

struct JsonString<T>(T);

impl<T: AsRef<str>> fmt::Display for JsonString<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for c in self.0.as_ref().chars() {
            match c {
                '"' => f.write_str("\\\"")?,
                '\\' => f.write_str("\\\\")?,
                '\n' => f.write_str("\\n")?,
                '\r' => f.write_str("\\r")?,
                '\t' => f.write_str("\\t")?,
                '\0'..='\u{1f}' => write!(f, "\\u{:04x}", u32::from(c))?,
                _ => f.write_char(c)?,
            }
        }
        f.write_char('"')
    }
}
