//! `RIPTIDE_THREAD_WATCH=1`: every five seconds, capture every title thread's
//! stack and print the threads whose RIP has not left one function for ten
//! seconds.
//!
//! The capture itself (`SuspendThread`, `GetThreadContext`,
//! `RtlVirtualUnwind`) stays in the runner next to the existing stall sampler;
//! this module owns the stuck rule and the title-thread filter.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

/// One captured thread: id, Win32 start address, current RIP and RSP, the
/// identity of the function the RIP is in, and the unwound frames.
pub struct CapturedThread {
    pub tid: u32,
    pub start: usize,
    pub rip: usize,
    pub rsp: usize,
    /// The `.pdata` entry of the function at `rip`, or its page for a leaf.
    pub identity: u64,
    /// Absolute frame addresses, the current RIP first.
    pub frames: Vec<usize>,
}

const POLL: Duration = Duration::from_secs(5);
/// Two samples at a five-second poll: ten seconds in one function.
const STUCK_SAMPLES: u32 = 2;
/// After the first report, repeat every six samples (thirty seconds).
const REPEAT_SAMPLES: u32 = 6;

#[derive(Default)]
struct StuckTracker {
    last: HashMap<u32, (u64, u32)>,
}

impl StuckTracker {
    /// Records one sample and returns how many consecutive samples `tid` has
    /// stayed in `identity` (1 when the function changed or is new).
    fn observe(&mut self, tid: u32, identity: u64) -> u32 {
        match self.last.get_mut(&tid) {
            Some((last, count)) if *last == identity => {
                *count += 1;
                *count
            }
            _ => {
                self.last.insert(tid, (identity, 1));
                1
            }
        }
    }

    /// Drops threads that are gone, so a reused thread id starts fresh.
    fn retain(&mut self, alive: &[u32]) {
        self.last.retain(|tid, _| alive.contains(tid));
    }
}

/// Report on the second sample, then every sixth.
fn report_due(count: u32) -> bool {
    count == STUCK_SAMPLES || (count > STUCK_SAMPLES && count.is_multiple_of(REPEAT_SAMPLES))
}

/// Starts the watcher when `RIPTIDE_THREAD_WATCH` is set. `capture` is the
/// runner's suspend/unwind loop; it must not allocate while a thread is
/// suspended.
pub fn spawn_if_enabled(capture: fn() -> Vec<CapturedThread>) {
    if std::env::var_os("RIPTIDE_THREAD_WATCH").is_none() {
        return;
    }
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("riptide-thread-watch".into())
        .spawn(move || watch(capture));
}

fn watch(capture: fn() -> Vec<CapturedThread>) {
    let mut tracker = StuckTracker::default();
    let mut seconds = 0u64;
    loop {
        std::thread::sleep(POLL);
        seconds += POLL.as_secs();
        let threads = capture();
        let Some(prefix) = title_prefix() else {
            continue;
        };
        let alive: Vec<u32> = threads.iter().map(|thread| thread.tid).collect();
        tracker.retain(&alive);
        for thread in threads {
            let count = tracker.observe(thread.tid, thread.identity);
            if !report_due(count) {
                continue;
            }
            if !thread
                .frames
                .iter()
                .any(|&frame| crate::boot::describe(frame).starts_with(&prefix))
            {
                continue;
            }
            eprintln!(
                "THREAD-STACK t={seconds}s tid={} start={} rip={} stuck={}s",
                thread.tid,
                crate::boot::describe(thread.start),
                crate::boot::describe(thread.rip),
                u64::from(count) * POLL.as_secs(),
            );
            for (index, &frame) in thread.frames.iter().take(16).enumerate() {
                eprintln!(
                    "THREAD-STACK tid={} frame={index} {}",
                    thread.tid,
                    crate::boot::describe(frame)
                );
            }
        }
    }
}

/// The title image's `name+` prefix, so a frame in any other module (the
/// runner, the loader, ntdll) does not make a thread a title thread.
fn title_prefix() -> Option<String> {
    let base = crate::boot::main_base()?;
    let text = crate::boot::describe(base);
    let (name, _) = text.split_once('+')?;
    Some(format!("{name}+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_is_reported_after_ten_seconds_in_one_function() {
        let mut tracker = StuckTracker::default();
        // First sample: new thread, not due.
        assert_eq!(tracker.observe(7, 0x1000), 1);
        assert!(!report_due(1));
        // Second sample in the same function: ten seconds, due.
        assert_eq!(tracker.observe(7, 0x1000), 2);
        assert!(report_due(2));
        // Moving to another function resets the count.
        assert_eq!(tracker.observe(7, 0x2000), 1);
        assert!(!report_due(1));
        // A long stay reports again every thirty seconds.
        let mut count = 1;
        for _ in 0..11 {
            count = tracker.observe(7, 0x2000);
        }
        assert_eq!(count, 12);
        assert!(!report_due(11));
        assert!(report_due(12));
        // A reused thread id after the old one is gone starts fresh.
        tracker.retain(&[8]);
        assert_eq!(tracker.observe(7, 0x2000), 1);
    }
}
