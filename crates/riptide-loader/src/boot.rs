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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::ImportResolver;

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
