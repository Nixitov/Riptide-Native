//! Test-only fake-host call-order trace for the `d3d12_xs` split.
//!
//! The trace records the order in which the fake host callbacks run. It is
//! disabled unless `RIPTIDE_FAKE_CALL_TRACE` is set, so the normal suite keeps
//! its output unchanged.

/// Prints `FAKECALL <label>` when `RIPTIDE_FAKE_CALL_TRACE` is set.
///
/// Call this as the first statement of every fake host callback. The labels are
/// static so a moved callback does not change the trace.
pub(super) fn fake_call(label: &'static str) {
    if std::env::var_os("RIPTIDE_FAKE_CALL_TRACE").is_some() {
        eprintln!("FAKECALL {label}");
    }
}
