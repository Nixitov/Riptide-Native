//! `RIPTIDE_CPU_PROFILE=1`: one CPU cost line per 60 presented frames.
//!
//! The menu frame cost (~190 ms with 2-8 ms of GPU wait) needs the CPU
//! attribution on the same run as the symptom. Every counter is a monotonic
//! total sampled at the report; every hook costs one relaxed load when the
//! switch is off.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

const UNINITIALISED: u8 = 0;
const ENABLED: u8 = 1;
const DISABLED: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNINITIALISED);

/// True when `RIPTIDE_CPU_PROFILE=1`. Off costs one relaxed load per hook.
pub(crate) fn enabled() -> bool {
    match STATE.load(Ordering::Relaxed) {
        ENABLED => true,
        DISABLED => false,
        _ => {
            let on = std::env::var_os("RIPTIDE_CPU_PROFILE").is_some_and(|value| value == "1");
            STATE.store(if on { ENABLED } else { DISABLED }, Ordering::Relaxed);
            on
        }
    }
}

/// Monotonic totals sampled at the report.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) vq_calls: u64,
    pub(crate) vq_ns: u64,
    pub(crate) refresh_ns: u64,
    pub(crate) resolve_ns: u64,
    pub(crate) create_cbv_ns: u64,
    pub(crate) execute_ns: u64,
    pub(crate) stderr_bytes: u64,
    pub(crate) stderr_write_ns: u64,
}

impl Counts {
    pub(crate) const ZERO: Self = Self {
        vq_calls: 0,
        vq_ns: 0,
        refresh_ns: 0,
        resolve_ns: 0,
        create_cbv_ns: 0,
        execute_ns: 0,
        stderr_bytes: 0,
        stderr_write_ns: 0,
    };

    /// The difference from an earlier sample: the window between two reports.
    pub(crate) fn window(self, earlier: Self) -> Self {
        Self {
            vq_calls: self.vq_calls.saturating_sub(earlier.vq_calls),
            vq_ns: self.vq_ns.saturating_sub(earlier.vq_ns),
            refresh_ns: self.refresh_ns.saturating_sub(earlier.refresh_ns),
            resolve_ns: self.resolve_ns.saturating_sub(earlier.resolve_ns),
            create_cbv_ns: self.create_cbv_ns.saturating_sub(earlier.create_cbv_ns),
            execute_ns: self.execute_ns.saturating_sub(earlier.execute_ns),
            stderr_bytes: self.stderr_bytes.saturating_sub(earlier.stderr_bytes),
            stderr_write_ns: self.stderr_write_ns.saturating_sub(earlier.stderr_write_ns),
        }
    }
}

macro_rules! counter {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        pub(crate) static $name: AtomicU64 = AtomicU64::new(0);
    };
}

counter!(VQ_CALLS, "VirtualQuery calls made from the D3D12 layer.");
counter!(VQ_NS, "Nanoseconds inside those VirtualQuery calls.");
counter!(REFRESH_NS, "Nanoseconds in refresh_constant_uploads.");
counter!(RESOLVE_NS, "Nanoseconds in resolve_ia_buffer_address.");
counter!(CREATE_CBV_NS, "Nanoseconds in create_constant_buffer_view.");
counter!(EXECUTE_NS, "Nanoseconds in execute_lists.");
counter!(
    STDERR_BYTES,
    "Bytes the stderr pump copied to the real stderr."
);
counter!(
    STDERR_WRITE_NS,
    "Nanoseconds the stderr pump spent writing."
);

/// Times one call inside a named counter; nothing is created when off.
pub(crate) struct Timer {
    counter: &'static AtomicU64,
    start: Option<Instant>,
}

impl Timer {
    pub(crate) fn new(counter: &'static AtomicU64) -> Self {
        Self {
            counter,
            start: enabled().then(Instant::now),
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(start) = self.start {
            self.counter
                .fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
        }
    }
}

/// `VirtualQuery` with the D3D12 layer's call count and time. Off is a direct
/// call with one relaxed load; on adds two atomics.
///
/// # Safety
/// `address`, `info` and `length` follow `VirtualQuery`'s contract.
pub(crate) unsafe fn timed_virtual_query(
    address: *const c_void,
    info: *mut MEMORY_BASIC_INFORMATION,
    length: usize,
) -> usize {
    if !enabled() {
        // SAFETY: the caller upholds VirtualQuery's contract.
        return unsafe { VirtualQuery(address, info, length) };
    }
    let start = Instant::now();
    // SAFETY: the caller upholds VirtualQuery's contract.
    let read = unsafe { VirtualQuery(address, info, length) };
    VQ_CALLS.fetch_add(1, Ordering::Relaxed);
    VQ_NS.fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
    read
}

/// The stderr pump's one write: its bytes and its time.
pub(crate) fn note_stderr(bytes: usize, elapsed: std::time::Duration) {
    STDERR_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    STDERR_WRITE_NS.fetch_add(nanos(elapsed), Ordering::Relaxed);
}

fn nanos(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
}

/// The live totals. Read once per report.
pub(crate) fn snapshot() -> Counts {
    Counts {
        vq_calls: VQ_CALLS.load(Ordering::Relaxed),
        vq_ns: VQ_NS.load(Ordering::Relaxed),
        refresh_ns: REFRESH_NS.load(Ordering::Relaxed),
        resolve_ns: RESOLVE_NS.load(Ordering::Relaxed),
        create_cbv_ns: CREATE_CBV_NS.load(Ordering::Relaxed),
        execute_ns: EXECUTE_NS.load(Ordering::Relaxed),
        stderr_bytes: STDERR_BYTES.load(Ordering::Relaxed),
        stderr_write_ns: STDERR_WRITE_NS.load(Ordering::Relaxed),
    }
}

/// The one `CPU-PROFILE` line, integers only, microseconds from nanoseconds.
pub(crate) fn render(frame: u64, window: Counts) -> String {
    format!(
        "CPU-PROFILE frame={frame} vq_calls={} vq_us={} refresh_us={} resolve_us={} cbv_us={} execute_us={} stderr_bytes={} stderr_write_us={}",
        window.vq_calls,
        window.vq_ns / 1_000,
        window.refresh_ns / 1_000,
        window.resolve_ns / 1_000,
        window.create_cbv_ns / 1_000,
        window.execute_ns / 1_000,
        window.stderr_bytes,
        window.stderr_write_ns / 1_000
    )
}

/// Print the window since the previous report, every 60 presented frames.
pub(crate) fn report(frame: u64) {
    if !enabled() || !frame.is_multiple_of(60) {
        return;
    }
    static PREVIOUS: std::sync::Mutex<Counts> = std::sync::Mutex::new(Counts::ZERO);
    let now = snapshot();
    let mut earlier = PREVIOUS.lock().unwrap_or_else(|error| error.into_inner());
    let window = now.window(*earlier);
    *earlier = now;
    eprintln!("{}", render(frame, window));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(vq_calls: u64, vq_ns: u64) -> Counts {
        Counts {
            vq_calls,
            vq_ns,
            refresh_ns: 10_000,
            resolve_ns: 20_000,
            create_cbv_ns: 30_000,
            execute_ns: 40_000,
            stderr_bytes: 1_000,
            stderr_write_ns: 500,
        }
    }

    #[test]
    fn a_window_is_the_difference_between_two_totals() {
        let earlier = counts(100, 1_000);
        let now = counts(175, 4_000);
        let window = now.window(earlier);
        assert_eq!(window.vq_calls, 75);
        assert_eq!(window.vq_ns, 3_000);
        assert_eq!(window.refresh_ns, 0);
        assert_eq!(window.stderr_bytes, 0);
    }

    #[test]
    fn a_window_saturates_when_a_counter_goes_backwards() {
        let earlier = counts(200, 9_000);
        let now = counts(50, 2_000);
        let window = now.window(earlier);
        assert_eq!(window.vq_calls, 0);
        assert_eq!(window.vq_ns, 0);
    }

    #[test]
    fn the_profile_line_names_every_counter_in_microseconds() {
        let window = Counts {
            vq_calls: 12_345,
            vq_ns: 2_345_678,
            refresh_ns: 12_000_999,
            resolve_ns: 8_000_000,
            create_cbv_ns: 3_000_000,
            execute_ns: 5_000_500,
            stderr_bytes: 1_234_567,
            stderr_write_ns: 400_000,
        };
        assert_eq!(
            render(120, window),
            "CPU-PROFILE frame=120 vq_calls=12345 vq_us=2345 refresh_us=12000 resolve_us=8000 cbv_us=3000 execute_us=5000 stderr_bytes=1234567 stderr_write_us=400"
        );
    }

    #[test]
    fn a_render_of_zero_counters_still_names_the_frame() {
        assert_eq!(
            render(60, Counts::ZERO),
            "CPU-PROFILE frame=60 vq_calls=0 vq_us=0 refresh_us=0 resolve_us=0 cbv_us=0 execute_us=0 stderr_bytes=0 stderr_write_us=0"
        );
    }
}
