//! JSONL rows for the N6 memory report.

use std::io;

use crate::{AddressSpace, Directory, MAX_PAGE_INDEX, MemoryUsage};

/// A value that is either measured or unavailable for a named reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value<T> {
    Measured(T),
    NotProduced(String),
}

/// Run metadata supplied by the caller, including unavailable hardware counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub run_id: String,
    pub git_sha: String,
    pub worktree_dirty: bool,
    pub toolchain_rustc: String,
    pub toolchain_cargo: String,
    pub hardware_status: Value<String>,
    pub peak_rss_bytes: Value<u64>,
    pub gpu_local_bytes: Value<u64>,
}

pub trait JsonValue {
    fn json_value(&self) -> String;
}

impl JsonValue for u64 {
    fn json_value(&self) -> String {
        self.to_string()
    }
}

impl JsonValue for String {
    fn json_value(&self) -> String {
        quote(self)
    }
}

impl<T: JsonValue> Value<T> {
    fn json(&self) -> String {
        match self {
            Self::Measured(value) => value.json_value(),
            Self::NotProduced(producer) => quote(&format!("not produced: needs {producer}")),
        }
    }
}

/// One N6 report row. Values use the units defined in `N6-memory-report.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub record_type: String,
    pub run_id: String,
    pub git_sha: String,
    pub worktree_dirty: bool,
    pub toolchain_rustc: String,
    pub toolchain_cargo: String,
    pub profile: Value<String>,
    pub hardware_status: Value<String>,
    pub peak_rss_bytes: Value<u64>,
    pub gpu_local_bytes: Value<u64>,
    pub physical_pages_budget: Value<u64>,
    pub physical_pages_measured: Value<u64>,
    pub alias_pages_budget: Value<u64>,
    pub alias_pages_measured: Value<u64>,
    pub staging_bytes_budget: Value<u64>,
    pub staging_bytes_measured: Value<u64>,
    pub shader_directory_entries_budget: Value<u64>,
    pub shader_directory_entries_measured: Value<u64>,
    pub directory_entries_total: Value<u64>,
    pub directory_mapped_pages: Value<u64>,
    pub directory_holes: Value<u64>,
    pub directory_aliases: Value<u64>,
    pub directory_write_to_status: String,
}

impl Row {
    /// Capture address-space usage, directory counts, and an actual directory write.
    pub fn synthetic(space: &AddressSpace, directory: &Directory, metadata: Metadata) -> Self {
        Self::from_usage(
            space.usage(),
            directory.report(),
            write_status(|| directory.write_to(&mut io::sink())),
            metadata,
        )
    }

    /// Construct a row from snapshot values and an already-observed writer result.
    fn from_usage(
        usage: MemoryUsage,
        report: crate::BuildReport,
        write_status: &'static str,
        metadata: Metadata,
    ) -> Self {
        let measured = |n| Value::Measured(n);
        Self {
            record_type: "SYNTHETIC - NOT A MEASUREMENT".into(),
            run_id: metadata.run_id,
            git_sha: metadata.git_sha,
            worktree_dirty: metadata.worktree_dirty,
            toolchain_rustc: metadata.toolchain_rustc,
            toolchain_cargo: metadata.toolchain_cargo,
            profile: Value::Measured(usage.profile.name().into()),
            hardware_status: metadata.hardware_status,
            peak_rss_bytes: metadata.peak_rss_bytes,
            gpu_local_bytes: metadata.gpu_local_bytes,
            physical_pages_budget: measured(usage.physical_pages.cap),
            physical_pages_measured: measured(usage.physical_pages.in_use),
            alias_pages_budget: measured(usage.alias_pages.cap),
            alias_pages_measured: measured(usage.alias_pages.in_use),
            staging_bytes_budget: measured(usage.staging_bytes.cap),
            staging_bytes_measured: measured(usage.staging_bytes.in_use),
            shader_directory_entries_budget: measured(usage.shader_directory_entries.cap),
            shader_directory_entries_measured: measured(usage.shader_directory_entries.in_use),
            directory_entries_total: measured(MAX_PAGE_INDEX),
            directory_mapped_pages: measured(report.mapped_pages),
            directory_holes: measured(report.holes),
            directory_aliases: measured(report.aliases),
            directory_write_to_status: write_status.into(),
        }
    }

    /// Serialize in the plan's fixed field order.
    pub fn to_jsonl(&self) -> String {
        let fields = [
            "\"schema_version\":1".into(),
            format!("\"record_type\":{}", quote(&self.record_type)),
            format!("\"run_id\":{}", quote(&self.run_id)),
            format!("\"git_sha\":{}", quote(&self.git_sha)),
            format!("\"worktree_dirty\":{}", self.worktree_dirty),
            format!("\"toolchain_rustc\":{}", quote(&self.toolchain_rustc)),
            format!("\"toolchain_cargo\":{}", quote(&self.toolchain_cargo)),
            format!("\"profile\":{}", self.profile.json()),
            format!("\"hardware_status\":{}", self.hardware_status.json()),
            format!("\"peak_rss_bytes\":{}", self.peak_rss_bytes.json()),
            format!("\"gpu_local_bytes\":{}", self.gpu_local_bytes.json()),
            format!("\"physical_pages_budget\":{}", self.physical_pages_budget.json()),
            format!("\"physical_pages_measured\":{}", self.physical_pages_measured.json()),
            format!("\"alias_pages_budget\":{}", self.alias_pages_budget.json()),
            format!("\"alias_pages_measured\":{}", self.alias_pages_measured.json()),
            format!("\"staging_bytes_budget\":{}", self.staging_bytes_budget.json()),
            format!("\"staging_bytes_measured\":{}", self.staging_bytes_measured.json()),
            format!("\"shader_directory_entries_budget\":{}", self.shader_directory_entries_budget.json()),
            format!("\"shader_directory_entries_measured\":{}", self.shader_directory_entries_measured.json()),
            format!("\"directory_entries_total\":{}", self.directory_entries_total.json()),
            format!("\"directory_mapped_pages\":{}", self.directory_mapped_pages.json()),
            format!("\"directory_holes\":{}", self.directory_holes.json()),
            format!("\"directory_aliases\":{}", self.directory_aliases.json()),
            format!("\"directory_write_to_status\":{}", quote(&self.directory_write_to_status)),
            "\"memory_usage_fields_charged\":[\"physical_pages\",\"alias_pages\",\"staging_bytes\",\"shader_directory_entries\"]".into(),
        ];
        format!("{{{}}}", fields.join(","))
    }
}

fn write_status(write: impl FnOnce() -> io::Result<()>) -> &'static str {
    if write().is_ok() { "ok" } else { "error" }
}

fn quote(value: &str) -> String {
    let mut output = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            ch if ch <= '\u{1f}' => output.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => output.push(ch),
        }
    }
    output.push('"');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_failure_is_reported_as_error() {
        let result = write_status(|| Err(io::Error::other("named test writer failure")));
        assert_eq!(result, "error");
    }
}
