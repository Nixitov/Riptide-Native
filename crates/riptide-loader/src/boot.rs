//! The first live resolver: host and title exports from Windows, our HLE
//! surfaces as loud stubs.
//!
//! The console modules (`xmem`, `d3d12_xs`, `xg_xs`, …) are not implemented in
//! this loader yet. Binding them to a stub makes the first call name itself in
//! the report instead of failing at load time; that is the first live result,
//! not a boot.

use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::sync::{Mutex, OnceLock};

use riptide_pe::ImportSymbol;
use windows_sys::Win32::Foundation::SetLastError;
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::resolve::{ImportResolver, Provenance, Resolution};
use crate::win::LoadedImage;

const WSAENETUNREACH: u32 = 10051;

static MODULES: OnceLock<Vec<(String, usize, usize)>> = OnceLock::new();

/// Names the module and RVA for an address, for the `accept` stub and the
/// entry-fault filter. Set once, before title code runs.
pub fn set_modules(modules: Vec<(String, usize, usize)>) {
    let _ = MODULES.set(modules);
}

/// The file name reduced to `name.dll`, as the Windows loader compares it.
fn module_file(name: &str) -> Option<String> {
    let file = name.rsplit(['\\', '/']).next()?.trim();
    if file.is_empty() {
        return None;
    }
    let file = if file.contains('.') {
        file.to_owned()
    } else {
        format!("{file}.dll")
    };
    Some(file)
}

/// The base of an image we mapped (main or title DLL), by file name.
pub fn module_base(name: &str) -> Option<usize> {
    let file = module_file(name)?;
    MODULES.get()?.iter().find_map(|(module, base, _)| {
        module_file(module)
            .is_some_and(|module| module.eq_ignore_ascii_case(&file))
            .then_some(*base)
    })
}

/// Whether `base` is one of the images we mapped and must keep loaded.
pub fn is_loaded_module(base: usize) -> bool {
    MODULES
        .get()
        .is_some_and(|modules| modules.iter().any(|(_, start, _)| *start == base))
}

/// The main image's base, for resolving a title RVA in diagnostics.
pub fn main_base() -> Option<usize> {
    MODULES.get()?.first().map(|(_, base, _)| *base)
}

pub fn describe(address: usize) -> String {
    MODULES
        .get()
        .and_then(|modules| {
            modules
                .iter()
                .find(|(_, base, size)| address >= *base && address < *base + *size)
                .map(|(name, base, _)| format!("{name}+0x{:x}", address - base))
        })
        .unwrap_or_else(|| format!("{address:#x}"))
}

/// The one host entry we refuse: `accept` would create a connected socket on a
/// handle whose family we do not own. It names its caller and returns
/// `INVALID_SOCKET` / `WSAENETUNREACH`.
extern "system" fn accept_stub(_socket: usize, _address: *mut c_void, _length: *mut i32) -> usize {
    let mut frames = [std::ptr::null_mut(); 1];
    // SAFETY: one frame into our own stack; the array has room for it.
    let captured =
        unsafe { RtlCaptureStackBackTrace(1, 1, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let caller = if captured == 0 { 0 } else { frames[0] as usize };
    eprintln!(
        "accept called by {} -> INVALID_SOCKET; WSAENETUNREACH",
        describe(caller)
    );
    // SAFETY: plain thread-local error write.
    unsafe { SetLastError(WSAENETUNREACH) };
    usize::MAX
}

/// The console/GDK surfaces this loader does not implement yet.
const OURS: &[&str] = &[
    "xmem.dll",
    "d3d12_xs.dll",
    "xg_xs.dll",
    "xapu.dll",
    "acphal.dll",
    "chad.dll",
    "xcrdapi.dll",
    "gameinput.dll",
];

pub struct BootResolver {
    /// Host module base addresses, kept alive for the process.
    host: Mutex<HashMap<String, usize>>,
    title: Vec<(String, LoadedImage)>,
}

impl BootResolver {
    pub fn new(title: Vec<(String, LoadedImage)>) -> Self {
        Self {
            host: Mutex::new(HashMap::new()),
            title,
        }
    }

    fn host_module(&self, dll: &str) -> Option<usize> {
        let key = dll.to_ascii_lowercase();
        if let Some(&module) = self
            .host
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return Some(module);
        }
        let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: NUL-terminated name; only the host DLL is loaded.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return None;
        }
        let module = module as usize;
        self.host
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(key, module);
        Some(module)
    }

    fn title_export(&self, dll: &str, symbol: &ImportSymbol) -> Option<usize> {
        self.title
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(dll))
            .and_then(|(_, image)| image.export_symbol(symbol))
    }
}

impl ImportResolver for BootResolver {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let lower = dll.to_ascii_lowercase();

        // The socket handle family is host handles; `accept` is the one
        // deliberate loud failure (ADR 0006). It names its caller and returns
        // INVALID_SOCKET / WSAENETUNREACH.
        if lower == "ws2_32.dll" && matches!(symbol, ImportSymbol::Ordinal(1)) {
            return Resolution::Found {
                address: accept_stub as *const () as usize,
                provenance: Provenance::Hle,
            };
        }

        // `GameInput.dll #1` is `GameInputCreate` (ADR 0006). It is exported by
        // name from our module, so the ordinal needs one explicit mapping.
        if lower == "gameinput.dll"
            && matches!(symbol, ImportSymbol::Ordinal(1))
            && let Some(address) = crate::hle::resolve_name("gameinput.dll", "GameInputCreate")
        {
            return Resolution::Found {
                address,
                provenance: Provenance::Hle,
            };
        }

        // The console model comes from one registry value
        // (`...\CurrentVersion\OEM` -> `ConsoleMode`). The shim answers that key
        // and forwards every other registry call to the host's advapi32.
        if std::env::var_os("RIPTIDE_CONSOLE_REG").is_some()
            && (lower == "advapi32.dll"
                || lower == "kernelbase.dll"
                || lower == "api-ms-win-core-registry-l1-1-0.dll")
            && let ImportSymbol::Name { name, .. } = symbol
        {
            let function = if name.eq_ignore_ascii_case("RegOpenKeyW") {
                Some(crate::hle::registry::RegOpenKeyW as *const ())
            } else if name.eq_ignore_ascii_case("RegOpenKeyExW") {
                Some(crate::hle::registry::RegOpenKeyExW as *const ())
            } else if name.eq_ignore_ascii_case("RegQueryValueExW") {
                Some(crate::hle::registry::RegQueryValueExW as *const ())
            } else if name.eq_ignore_ascii_case("RegCloseKey") {
                Some(crate::hle::registry::RegCloseKey as *const ())
            } else {
                None
            };
            if let Some(function) = function {
                return Resolution::Found {
                    address: function as usize,
                    provenance: Provenance::Hle,
                };
            }
        }

        // The crash upload is refused by exact host name; every other WinHTTP
        // call and host stays the host's own. This is a single import override,
        // not an HLE module, so `LoadLibraryW("winhttp.dll")` still returns the
        // real DLL.
        if lower == "winhttp.dll"
            && let ImportSymbol::Name { name, .. } = symbol
            && name.eq_ignore_ascii_case("WinHttpConnect")
        {
            return Resolution::Found {
                address: crate::hle::winhttp::connect as *const () as usize,
                provenance: Provenance::Hle,
            };
        }

        // The title's CPU mirror uses large-page VirtualAlloc; a host process
        // without the privilege or a size that is not a large-page multiple
        // gets a null back and terminates. Retry normal pages.
        if (lower == "kernel32.dll"
            || lower == "kernelbase.dll"
            || lower == "api-ms-win-core-memory-l1-1-0.dll")
            && let ImportSymbol::Name { name, .. } = symbol
            && name.eq_ignore_ascii_case("VirtualAlloc")
        {
            return Resolution::Found {
                address: crate::hle::memory::virtual_alloc as *const () as usize,
                provenance: Provenance::Hle,
            };
        }

        if let Some(address) = crate::hle::resolve(&lower, symbol) {
            return Resolution::Found {
                address,
                provenance: Provenance::Hle,
            };
        }

        if OURS.contains(&lower.as_str()) {
            return Resolution::Missing;
        }

        if let Some(address) = self.title_export(&lower, symbol) {
            return Resolution::Found {
                address,
                provenance: Provenance::Title,
            };
        }

        let Some(module) = self.host_module(&lower) else {
            return Resolution::Missing;
        };
        let address = match symbol {
            ImportSymbol::Name { name, .. } => CString::new(name.as_str()).ok().and_then(|name| {
                // SAFETY: valid module and NUL-terminated name.
                unsafe { GetProcAddress(module as _, name.as_ptr().cast()) }
            }),
            // SAFETY: MAKEINTRESOURCE-style ordinal lookup on a valid module.
            ImportSymbol::Ordinal(ordinal) => unsafe {
                GetProcAddress(module as _, *ordinal as usize as _)
            },
        };
        address.map_or(Resolution::Missing, |address| Resolution::Found {
            address: address as *const () as usize,
            provenance: Provenance::Host,
        })
    }
}

/// `RIPTIDE_TIMER_RES=0` keeps the host's default timer; anything else (or
/// unset) asks for a 1 ms timer.
fn timer_resolution_wanted(setting: Option<&str>) -> bool {
    setting.is_none_or(|value| value.trim() != "0")
}

/// Ask the host for a 1 ms timer for this process.
///
/// The title paces its front end and its pools with `Sleep(n)` polls written
/// for a console timer. At the host default (15.6 ms, and Windows 11 may
/// coarsen a process's timer further unless it opts out of timer-resolution
/// throttling), each `Sleep(1)` costs a whole tick and `Sleep(33)` up to 47 ms,
/// so a 30 fps loop presents at a fraction of that. Call once, before the
/// title's entry point.
pub fn raise_timer_resolution() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    };
    if !timer_resolution_wanted(std::env::var("RIPTIDE_TIMER_RES").ok().as_deref()) {
        eprintln!("TIMER resolution left at the host default (RIPTIDE_TIMER_RES=0)");
        return;
    }
    // Keep the requested resolution even when the window is hidden or occluded:
    // control the flag and leave it clear.
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: our own process handle and a correctly sized state struct.
    let throttling = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    let wide: Vec<u16> = "winmm.dll".encode_utf16().chain([0]).collect();
    // SAFETY: NUL-terminated module name; the module stays loaded.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    let result = if module.is_null() {
        None
    } else {
        // SAFETY: valid module and NUL-terminated export name.
        unsafe { GetProcAddress(module, c"timeBeginPeriod".as_ptr().cast()) }.map(|proc| {
            // SAFETY: `timeBeginPeriod(UINT) -> MMRESULT`.
            let begin: extern "system" fn(u32) -> u32 = unsafe { std::mem::transmute(proc) };
            begin(1)
        })
    };
    eprintln!(
        "TIMER resolution 1 ms: timeBeginPeriod={} ignore-throttling={}",
        result.map_or_else(|| "unavailable".to_string(), |code| format!("{code}")),
        throttling != 0
    );
}

/// Copy everything from `reader` to `writer` until the reader ends, writing
/// each read in full. The stderr pump's body, kept apart to be testable.
/// `RIPTIDE_MEMORY_FLOOR_MB` (default 2048, `0` off): the free physical memory
/// below which the process ends itself. Run story-9 reached 99 % load with
/// 311 MB free before the title's creates failed; a machine that low starts
/// thrashing, and the user's desktop goes with it.
fn memory_floor_bytes(setting: Option<&str>) -> u64 {
    const DEFAULT_MB: u64 = 2048;
    let mb = setting
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_MB);
    mb.saturating_mul(1024 * 1024)
}

fn memory_guard_trips(available: u64, floor: u64) -> bool {
    floor != 0 && available < floor
}

/// Poll free physical memory once a second; below the floor, log and end the
/// process (after giving the stderr pump time to reach the disk).
pub fn spawn_memory_guard() {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let floor = memory_floor_bytes(std::env::var("RIPTIDE_MEMORY_FLOOR_MB").ok().as_deref());
    if floor == 0 {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("riptide-memory-guard".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                // SAFETY: a zeroed MEMORYSTATUSEX with its length set.
                let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
                status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
                // SAFETY: a valid out structure.
                if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
                    continue;
                }
                if memory_guard_trips(status.ullAvailPhys, floor) {
                    eprintln!(
                        "MEMORY-GUARD available={} MB floor={} MB load={} %: ending the process before the machine thrashes (RIPTIDE_MEMORY_FLOOR_MB=0 turns this off)",
                        status.ullAvailPhys >> 20,
                        floor >> 20,
                        status.dwMemoryLoad
                    );
                    std::thread::sleep(std::time::Duration::from_millis(750));
                    std::process::exit(71);
                }
            }
        });
}

/// Whether the pump should push the log to disk after a read of `read` bytes
/// into a `capacity`-byte buffer, `since` the last sync. A GPU hang can take
/// the whole machine down (run story-7: four firmware resets, then a frozen
/// desktop and an empty log), so a drained pipe syncs at once and a burst
/// syncs at most every 250 ms.
fn stderr_sync_due(read: usize, capacity: usize, since: std::time::Duration) -> bool {
    read < capacity || since >= std::time::Duration::from_millis(250)
}

fn pump_bytes<W: std::io::Write>(
    mut reader: impl std::io::Read,
    mut writer: W,
    mut sync: impl FnMut(&mut W),
) {
    let mut buffer = vec![0u8; 1 << 16];
    let mut last_sync = std::time::Instant::now();
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let profile = crate::hle::cpu_profile::enabled();
                let start = profile.then(std::time::Instant::now);
                let written = writer.write_all(&buffer[..count]);
                if let Some(start) = start {
                    crate::hle::cpu_profile::note_stderr(count, start.elapsed());
                }
                if written.is_err() {
                    break;
                }
                if stderr_sync_due(count, buffer.len(), last_sync.elapsed()) {
                    sync(&mut writer);
                    last_sync = std::time::Instant::now();
                }
            }
        }
    }
    let _ = writer.flush();
    sync(&mut writer);
}

/// Take stderr off the title's threads.
///
/// Every diagnostic line is an `eprintln!`, a synchronous `WriteFile` on the
/// caller's thread. The title's render thread spent half its samples in that
/// write (run samp-2: 49 of 99 in `NtWriteFile` under `eprintln!`), so the
/// logging itself paced the frame. This points the process's stderr at a
/// large pipe and copies it to the original handle on one background thread:
/// every line is still written, in order, but a title thread only copies
/// into the pipe. `RIPTIDE_SYNC_STDERR=1` keeps the direct writes (for a run
/// whose last lines before a hard kill matter more than its frame rate).
pub fn offload_stderr() {
    use std::os::windows::io::FromRawHandle;
    if std::env::var_os("RIPTIDE_SYNC_STDERR").is_some_and(|value| value == "1") {
        return;
    }
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    let wide: Vec<u16> = "kernel32.dll".encode_utf16().chain([0]).collect();
    // SAFETY: NUL-terminated module name; kernel32 is always loaded.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        return;
    }
    // SAFETY: valid module and NUL-terminated export names.
    let (Some(get), Some(set), Some(create)) = (unsafe {
        (
            GetProcAddress(module, c"GetStdHandle".as_ptr().cast()),
            GetProcAddress(module, c"SetStdHandle".as_ptr().cast()),
            GetProcAddress(module, c"CreatePipe".as_ptr().cast()),
        )
    }) else {
        return;
    };
    // SAFETY: the documented kernel32 signatures.
    let get: extern "system" fn(u32) -> *mut c_void = unsafe { std::mem::transmute(get) };
    let set: extern "system" fn(u32, *mut c_void) -> i32 = unsafe { std::mem::transmute(set) };
    let create: extern "system" fn(*mut *mut c_void, *mut *mut c_void, *const c_void, u32) -> i32 =
        unsafe { std::mem::transmute(create) };
    let original = get(STD_ERROR_HANDLE);
    if original.is_null() || original as isize == -1 {
        return;
    }
    let mut read: *mut c_void = std::ptr::null_mut();
    let mut write: *mut c_void = std::ptr::null_mut();
    // 16 MiB: a burst of draw logging never blocks a title thread on the pump.
    if create(&mut read, &mut write, std::ptr::null(), 16 << 20) == 0 {
        return;
    }
    // SAFETY: both handles are ours: the pipe's read end and the original
    // stderr, which nothing else writes once stderr points at the pipe.
    let (reader, writer) = unsafe {
        (
            std::fs::File::from_raw_handle(read),
            std::fs::File::from_raw_handle(original),
        )
    };
    if std::thread::Builder::new()
        .name("riptide-stderr".into())
        .spawn(move || {
            pump_bytes(reader, writer, |file: &mut std::fs::File| {
                let _ = file.sync_data();
            })
        })
        .is_err()
    {
        return;
    }
    if set(STD_ERROR_HANDLE, write) == 0 {
        return;
    }
    eprintln!("STDERR offloaded to a 16 MiB pipe (RIPTIDE_SYNC_STDERR=1 to write directly)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::ImportResolver;

    #[test]
    fn the_stderr_pump_copies_every_byte_in_order() {
        let input: Vec<u8> = (0..200_000u32).map(|value| (value % 251) as u8).collect();
        let mut output = Vec::new();
        pump_bytes(input.as_slice(), &mut output, |_| {});
        assert_eq!(output, input);
    }

    #[test]
    fn the_memory_guard_trips_below_its_floor_and_can_be_switched_off() {
        const MB: u64 = 1024 * 1024;
        assert_eq!(memory_floor_bytes(None), 2048 * MB);
        assert_eq!(memory_floor_bytes(Some("512")), 512 * MB);
        assert_eq!(memory_floor_bytes(Some("0")), 0);
        assert_eq!(memory_floor_bytes(Some("junk")), 2048 * MB);
        // Run story-9: 311 MB free at 99 % load.
        assert!(memory_guard_trips(311 * MB, 2048 * MB));
        assert!(!memory_guard_trips(4096 * MB, 2048 * MB));
        assert!(!memory_guard_trips(0, 0));
    }

    #[test]
    fn the_stderr_pump_syncs_when_it_catches_up_or_every_quarter_second() {
        use std::time::Duration;
        // A short read means the pipe is drained: the title went quiet (or
        // hung), so what was written must reach the disk now.
        assert!(stderr_sync_due(100, 65536, Duration::ZERO));
        // A full read during a burst syncs at most every 250 ms.
        assert!(!stderr_sync_due(65536, 65536, Duration::from_millis(249)));
        assert!(stderr_sync_due(65536, 65536, Duration::from_millis(250)));
    }

    #[test]
    fn the_stderr_pump_syncs_after_a_short_read() {
        let input = vec![7u8; 1000];
        let mut output = Vec::new();
        let mut syncs = 0;
        pump_bytes(input.as_slice(), &mut output, |_| syncs += 1);
        assert_eq!(output, input);
        assert!(syncs >= 1);
    }

    #[test]
    fn the_timer_resolution_is_raised_unless_turned_off() {
        assert!(timer_resolution_wanted(None));
        assert!(timer_resolution_wanted(Some("1")));
        assert!(!timer_resolution_wanted(Some("0")));
        assert!(!timer_resolution_wanted(Some(" 0 ")));
    }

    fn name(name: &str) -> ImportSymbol {
        ImportSymbol::Name {
            hint: 0,
            name: name.to_owned(),
        }
    }

    #[test]
    fn winhttp_connect_is_replaced_but_other_winhttp_calls_are_not() {
        let resolver = BootResolver::new(Vec::new());
        assert!(matches!(
            resolver.resolve("WINHTTP.dll", &name("WinHttpConnect")),
            Resolution::Found {
                provenance: Provenance::Hle,
                ..
            }
        ));
        assert!(!matches!(
            resolver.resolve("WINHTTP.dll", &name("WinHttpOpen")),
            Resolution::Found {
                provenance: Provenance::Hle,
                ..
            }
        ));
    }

    #[test]
    fn virtual_alloc_is_replaced_for_kernel32_kernelbase_and_the_api_set() {
        let resolver = BootResolver::new(Vec::new());
        for dll in [
            "KERNEL32.dll",
            "kernelbase.dll",
            "api-ms-win-core-memory-l1-1-0.dll",
        ] {
            assert!(
                matches!(
                    resolver.resolve(dll, &name("VirtualAlloc")),
                    Resolution::Found {
                        provenance: Provenance::Hle,
                        ..
                    }
                ),
                "{dll}"
            );
        }
        assert!(!matches!(
            resolver.resolve("KERNEL32.dll", &name("VirtualFree")),
            Resolution::Found {
                provenance: Provenance::Hle,
                ..
            }
        ));
    }
}
