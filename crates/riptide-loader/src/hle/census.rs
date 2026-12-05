//! Bounded per-name call census for the late-window question.
//!
//! `RIPTIDE_CENSUS=1` (off by default): counts calls per name, snapshots the
//! counts at t=60/70/110/120 s, and logs the first call at least 500 ms after
//! the last content read (DStorage enqueue or plain `ReadFile`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RIPTIDE_CENSUS").is_some())
}

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    start().elapsed().as_millis() as u64
}

fn counts() -> &'static Mutex<HashMap<&'static str, u64>> {
    static COUNTS: OnceLock<Mutex<HashMap<&'static str, u64>>> = OnceLock::new();
    COUNTS.get_or_init(|| Mutex::new(HashMap::new()))
}

static LAST_READ_MS: AtomicU64 = AtomicU64::new(0);
static POST_LOGGED: AtomicBool = AtomicBool::new(false);

fn snapshot(t: u64) {
    let counters = counts().lock().unwrap_or_else(|error| error.into_inner());
    let mut entries: Vec<(&'static str, u64)> = counters
        .iter()
        .map(|(name, value)| (*name, *value))
        .collect();
    entries.sort_by_key(|(name, _)| *name);
    drop(counters);
    let text: Vec<String> = entries
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    eprintln!("CENSUS t={t} {}", text.join(" "));
    super::d3d12_xs::pipe_census::tick(&format!("t={t}"));
}

fn tick() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        if !enabled() {
            return;
        }
        std::thread::spawn(|| {
            for target in [60u64, 70, 110, 118] {
                loop {
                    if now_ms() >= target.saturating_mul(1000) {
                        snapshot(target);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            snapshot(now_ms() / 1000);
        });
    });
}

pub fn note(name: &'static str) {
    if !enabled() {
        return;
    }
    tick();
    *counts()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entry(name)
        .or_insert(0) += 1;
}

pub fn note_last_read() {
    if !enabled() {
        return;
    }
    tick();
    LAST_READ_MS.store(now_ms(), Ordering::Relaxed);
}

/// Log the first call at least 500 ms after the last content read, once.
pub fn first_after_read(name: &'static str, args: &str, ret: &str) {
    if !enabled() {
        return;
    }
    tick();
    let last = LAST_READ_MS.load(Ordering::Relaxed);
    if last == 0 {
        return;
    }
    let now = now_ms();
    if now >= last.saturating_add(500) && !POST_LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "POST-READ first={name} args={args} ret={ret} after_ms={} last_read_ms={last}",
            now - last
        );
    }
}
