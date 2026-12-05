//! `xgameruntime.dll`: the dynamically loaded console game runtime.
//!
//! The title does not import this DLL; a stub inside the image loads it with
//! `LoadLibraryExW` and resolves six exports with `GetProcAddress`:
//! `QueryApiImpl`, `InitializeApiImpl`, `InitializeApiImplEx`,
//! `InitializeApiImplEx2`, `XErrorReport` and `UninitializeApiImpl`. Live run 3
//! showed the stub resolves the whole set before it uses any of them, so all six
//! must exist for initialisation to pass.
//!
//! This file implements the initialisation surface only. Runtime areas (users,
//! async, storage, …) are reached through `QueryApiImpl`; until an area exists it
//! returns `NOT_SUPPORTED` and logs the provider/interface pair once, with the
//! caller. That names the next area to implement without pretending it exists.
//!
//! Behavioural reference: `victory-hle/src/modules/xgameruntime.rs:193-286`.

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::{HleExport, HleModule};

pub type HRESULT = i32;
pub const S_OK: HRESULT = 0;
/// `HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED)`.
pub const NOT_SUPPORTED: HRESULT = 0x8007_0032_u32 as i32;

/// A runtime interface/provider id. The title passes these by pointer.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
        Guid {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

impl std::fmt::Display for Guid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = self.data4;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1, self.data2, self.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
        )
    }
}

/// A runtime object as title code calls it: its first word points at the
/// method table. Ours are static, so reference counting is a no-op.
#[repr(C)]
pub struct Object {
    vtable: *const *const (),
    /// Named in the log when a title calls a method we lack.
    area: &'static str,
}

// SAFETY: the table is a static array of function addresses.
unsafe impl Sync for Object {}

impl Object {
    pub const fn new<const N: usize>(area: &'static str, methods: &'static Methods<N>) -> Object {
        Object {
            vtable: methods.0.as_ptr(),
            area,
        }
    }
}

/// An object's method table, by slot (`QueryInterface`, `AddRef`,
/// `Release`, then the area's methods from offset 0x18).
pub struct Methods<const N: usize>(pub [*const (); N]);

// SAFETY: function addresses only.
unsafe impl<const N: usize> Sync for Methods<N> {}

/// A (provider, interface id) pair a title may ask for, and our object.
pub type Interface = (Guid, Guid, &'static Object);

/// `AddRef` and `Release`.
pub extern "system" fn add_ref(_: *const Object) -> u32 {
    1
}

/// A slot nobody has needed yet; logged with its area.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "system" fn missing<const SLOT: usize>(this: *const Object) -> HRESULT {
    // SAFETY: title code calls methods on objects we handed out.
    let area = unsafe { (*this).area };
    tracing::warn!(
        area,
        slot = format_args!("{:#x}", SLOT * 8),
        "runtime method not implemented"
    );
    super::xasync::E_NOTIMPL
}

/// Calls method `slot` (byte offset) of `object` as title code would.
#[cfg(test)]
pub(crate) fn method<F: Copy>(object: &Object, slot: usize) -> F {
    // SAFETY: the caller names the slot's signature; tables cover the slots
    // tests use.
    unsafe { std::mem::transmute_copy(&*object.vtable.add(slot / 8)) }
}

extern "system" fn initialize_api_impl(version: u64, build: u64) -> i32 {
    tracing::info!(version, build, "InitializeApiImpl");
    S_OK
}

extern "system" fn initialize_api_impl_ex(version: u64, build: u64, flags: u64) -> i32 {
    tracing::info!(version, build, flags, "InitializeApiImplEx");
    S_OK
}

extern "system" fn initialize_api_impl_ex2(
    version: u64,
    build: u64,
    flags: u64,
    options: *const c_void,
) -> i32 {
    tracing::info!(version, build, flags, ?options, "InitializeApiImplEx2");
    S_OK
}

extern "system" fn uninitialize_api_impl() {
    tracing::info!("UninitializeApiImpl");
}

/// A short name for the per-provider census (late-window QAPI share).
type ProviderTable = &'static [(Guid, Guid, &'static Object)];

fn provider_label(provider: &Guid) -> &'static str {
    let tables: &[(&'static str, ProviderTable)] = &[
        ("QAPI.XUser", super::xuser::INTERFACES),
        ("QAPI.XGameSave", super::xgamesave::INTERFACES),
        ("QAPI.XNetworking", super::xnetwork::INTERFACES),
    ];
    for (name, interfaces) in tables {
        if interfaces.iter().any(|(p, _, _)| p == provider) {
            return name;
        }
    }
    if provider == &XSYSTEM_PROVIDER {
        "QAPI.XSystem"
    } else if provider == &ANALYTICS_PROVIDER {
        "QAPI.Analytics"
    } else {
        "QAPI.Other"
    }
}

/// A runtime area nobody implements yet. Logs the pair once, then fails with a
/// non-success HRESULT; the object out pointer is cleared so a caller cannot
/// mistake it for one.
extern "system" fn query_api_impl(
    provider: *const Guid,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    crate::hle::census::note("QAPI.Query");
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    // SAFETY: the title passes pointers to GUIDs; null is tolerated.
    let (Some(&provider), Some(&iid)) = (unsafe { provider.as_ref() }, unsafe { iid.as_ref() })
    else {
        return NOT_SUPPORTED;
    };
    crate::hle::census::note(provider_label(&provider));
    // Uncached per-query trace (`RIPTIDE_QAPI_TRACE`): every QueryApiImpl in
    // order, including repeats, so the first query after a marker is visible.
    if std::env::var_os("RIPTIDE_QAPI_TRACE").is_some() {
        static QAPI_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = QAPI_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        eprintln!("QAPI n={n} provider={provider} iid={iid}");
    }
    if let Some((_, _, object)) = super::xasync::INTERFACES
        .iter()
        .chain(IDENTITY_INTERFACES.iter())
        .find(|(p, i, _)| *p == provider && *i == iid)
    {
        if out.is_null() {
            return super::xasync::E_INVALIDARG;
        }
        // SAFETY: checked non-null; the object is a static with our table.
        unsafe { out.write(*object as *const Object as *mut c_void) };
        return S_OK;
    }
    // The XUser provider is served only on request (`RIPTIDE_XUSER`), so the
    // default boot path is unchanged.
    if std::env::var_os("RIPTIDE_XUSER").is_some()
        && let Some((_, _, object)) = super::xuser::INTERFACES
            .iter()
            .find(|(p, i, _)| *p == provider && *i == iid)
    {
        static QUERY_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(true);
        if QUERY_LOGGED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("XUSER query iid={iid}");
        }
        if out.is_null() {
            return super::xasync::E_INVALIDARG;
        }
        // SAFETY: checked non-null; the object is a static with our table.
        unsafe { out.write(*object as *const Object as *mut c_void) };
        return S_OK;
    }
    // The XGameSave provider is served only on request (`RIPTIDE_XGAMESAVE`).
    if std::env::var_os("RIPTIDE_XGAMESAVE").is_some()
        && let Some((_, _, object)) = super::xgamesave::INTERFACES
            .iter()
            .find(|(p, i, _)| *p == provider && *i == iid)
    {
        if out.is_null() {
            return super::xasync::E_INVALIDARG;
        }
        // SAFETY: checked non-null; the object is a static with our table.
        unsafe { out.write(*object as *const Object as *mut c_void) };
        return S_OK;
    }
    // The XNetworking provider is served only on request (`RIPTIDE_XNETWORKING`).
    if std::env::var_os("RIPTIDE_XNETWORKING").is_some()
        && let Some((_, _, object)) = super::xnetwork::INTERFACES
            .iter()
            .find(|(p, i, _)| *p == provider && *i == iid)
    {
        if out.is_null() {
            return super::xasync::E_INVALIDARG;
        }
        // SAFETY: checked non-null; the object is a static with our table.
        unsafe { out.write(*object as *const Object as *mut c_void) };
        return S_OK;
    }
    static QUERIED: OnceLock<Mutex<Vec<(Guid, Guid)>>> = OnceLock::new();
    let mut queried = QUERIED
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if !queried.iter().any(|&(p, i)| p == provider && i == iid) {
        queried.push((provider, iid));
        let caller = crate::thunks::caller();
        let from = if crate::boot::describe(caller).starts_with("0x") {
            "unknown".to_string()
        } else {
            crate::boot::describe(caller)
        };
        eprintln!("MISSING-QAPI provider={provider} iid={iid} from {from} -> NOT_SUPPORTED");
        tracing::error!(%provider, %iid, from = %from, "MISSING-QAPI");
    }
    NOT_SUPPORTED
}

extern "system" fn x_error_report(hr: i32, message: *const c_char) {
    let message = if message.is_null() {
        String::new()
    } else {
        // SAFETY: a non-null message is a NUL-terminated string.
        unsafe { CStr::from_ptr(message) }
            .to_string_lossy()
            .into_owned()
    };
    eprintln!("XErrorReport hr={hr:#010x} message={message}");
    tracing::warn!(hr = format_args!("{hr:#010x}"), %message, "XErrorReport");
}

/// The title's identity objects. The title id, family and OS come from the
/// title's own `MicrosoftGame.Config` and `appxmanifest.xml`; the console and
/// app-specific device ids are the reference's offline retail console values
/// (the package does not carry a per-console id). The sandbox id is the GDK's
/// documented retail default.
static TITLE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Tells the identity objects where the title's config lives (the executable's
/// folder). The runner calls this before the title starts.
pub fn set_title_dir(path: &Path) {
    let _ = TITLE_DIR.set(path.to_path_buf());
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub build: u16,
    pub revision: u16,
}

#[derive(Debug, Clone)]
struct Identity {
    title_id: Option<u32>,
    family: String,
    os: Version,
}

fn element(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(text[start..end].trim().to_string())
}

fn attribute(text: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_string())
}

fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|part| part.parse::<u16>().ok());
    Some(Version {
        major: parts.next()??,
        minor: parts.next()??,
        build: parts.next()??,
        revision: parts.next().unwrap_or(Some(0))?,
    })
}

fn parse_title_id(text: &str) -> Option<u32> {
    u32::from_str_radix(element(text, "TitleId")?.as_str(), 16).ok()
}

fn parse_family(text: &str) -> Option<String> {
    attribute(text, "TargetDeviceFamily")
}

fn parse_game_os(text: &str) -> Option<Version> {
    let at = text.find("Microsoft.GameOs")?;
    let version = attribute(&text[at..], "Version")?;
    parse_version(&version)
}

fn identity() -> &'static Identity {
    static ID: OnceLock<Identity> = OnceLock::new();
    ID.get_or_init(|| {
        let (config, manifest) = TITLE_DIR
            .get()
            .map(|dir| {
                (
                    std::fs::read_to_string(dir.join("MicrosoftGame.Config")).unwrap_or_default(),
                    std::fs::read_to_string(dir.join("appxmanifest.xml")).unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        Identity {
            title_id: parse_title_id(&config),
            family: parse_family(&config).unwrap_or_else(|| "Xbox".to_string()),
            os: parse_game_os(&manifest).unwrap_or(Version {
                major: 10,
                minor: 0,
                build: 22000,
                revision: 0,
            }),
        }
    })
}

/// A NUL-terminated string copied into the caller's buffer.
fn put_text(text: &[u8], size: usize, buffer: *mut c_char, used: *mut usize) -> HRESULT {
    if buffer.is_null() || size < text.len() {
        return super::xasync::E_NOT_SUFFICIENT_BUFFER;
    }
    // SAFETY: the buffer holds `size` bytes, checked above.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr().cast::<c_char>(), buffer, text.len());
        if !used.is_null() {
            used.write(text.len());
        }
    }
    S_OK
}

/// The `XSystem` provider and the interface ids the title asks for
/// (`IXSystemImpl2` and `IXSystemImpl5`, the same class).
pub const XSYSTEM_PROVIDER: Guid = Guid::new(
    0xe349_bd1a,
    0xfc20,
    0x4e40,
    [0xb9, 0x9c, 0x41, 0x78, 0xcc, 0x6b, 0x40, 0x9f],
);
pub const XSYSTEM_SANDBOX_IID: Guid = Guid::new(
    0x1861_cf2e,
    0xe18b,
    0x4834,
    [0xa9, 0xf5, 0xb4, 0xa4, 0xe6, 0xef, 0xb4, 0xcf],
);
pub const XSYSTEM_IID_2: Guid = Guid::new(
    0x6fd7_1f09,
    0x7513,
    0x49f0,
    [0x89, 0xbc, 0xbf, 0xaf, 0x5d, 0xf6, 0xf8, 0x52],
);
pub const ANALYTICS_PROVIDER: Guid = Guid::new(
    0xb884_675d,
    0xb738,
    0x4a9c,
    [0x81, 0x5d, 0x9a, 0x9a, 0x1e, 0x0c, 0x6c, 0x9b],
);
pub const XGAME_PROVIDER: Guid = Guid::new(
    0x973a_344e,
    0x24bf,
    0x4d0f,
    [0x84, 0x57, 0x56, 0xc5, 0x34, 0x89, 0x2b, 0x29],
);
pub const XGAME_TITLE_IID: Guid = Guid::new(
    0x2549_f142,
    0x6419,
    0x4a06,
    [0x97, 0xb5, 0x93, 0x1a, 0xab, 0x7c, 0x2f, 0x34],
);

/// The retail sandbox id. The GDK documents that a missing or inaccessible
/// sandbox id defaults to `RETAIL`, which is also what a retail console
/// reports. The title's tag check accepts it.
const RETAIL_SANDBOX_ID: &[u8] = b"RETAIL\0";
/// The reference's offline retail console id (38 characters).
const CONSOLE_ID: &[u8] = b"00000000000000000000000000000000000001\0";
/// The reference's app-specific device id (base64 of 32 bytes).
const DEVICE_ID: &[u8] = b"VkljdG9yeSBvZmZsaW5lIGRldmljZSBpZGVudGl0eSE=\0";
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

extern "system" fn xsystem_get_console_id(
    _: *const Object,
    size: usize,
    buffer: *mut c_char,
    used: *mut usize,
) -> HRESULT {
    put_text(CONSOLE_ID, size, buffer, used)
}

extern "system" fn xsystem_get_xbox_live_sandbox_id(
    _: *const Object,
    size: usize,
    buffer: *mut c_char,
    used: *mut usize,
) -> HRESULT {
    put_text(RETAIL_SANDBOX_ID, size, buffer, used)
}

extern "system" fn xsystem_get_app_specific_device_id(
    _: *const Object,
    size: usize,
    buffer: *mut c_char,
    used: *mut usize,
) -> HRESULT {
    put_text(DEVICE_ID, size, buffer, used)
}

pub static XSYSTEM_OBJECT: Object = Object::new("system", &XSYSTEM_VTABLE);

/// `IXSystemImpl5`'s base layout: `XSystemGetConsoleId`,
/// `XSystemGetXboxLiveSandboxId` and `XSystemGetAppSpecificDeviceId` at slots
/// 3, 4 and 5.
static XSYSTEM_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),                       // QueryInterface
    add_ref as *const (),                            // AddRef
    add_ref as *const (),                            // Release: the object is static
    xsystem_get_console_id as *const (),             // XSystemGetConsoleId
    xsystem_get_xbox_live_sandbox_id as *const (),   // XSystemGetXboxLiveSandboxId
    xsystem_get_app_specific_device_id as *const (), // XSystemGetAppSpecificDeviceId
]);

/// `XSystemAnalytics`: the OS/family the crash reporter uploads as
/// `xbox.os.version` and `xbox.family`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AnalyticsInfo {
    pub os: Version,
    pub hosting_os: Version,
    /// NUL-terminated.
    pub family: [u8; 64],
    /// NUL-terminated.
    pub form: [u8; 64],
}

fn text64(text: &str) -> [u8; 64] {
    let mut out = [0; 64];
    let len = text.len().min(63);
    out[..len].copy_from_slice(&text.as_bytes()[..len]);
    out
}

extern "system" fn xsystem_analytics_info(
    _: *const Object,
    out: *mut AnalyticsInfo,
) -> *mut AnalyticsInfo {
    let identity = identity();
    let info = AnalyticsInfo {
        os: identity.os,
        hosting_os: identity.os,
        family: text64(&identity.family),
        form: text64("Xbox Series X"),
    };
    if !out.is_null() {
        // SAFETY: the caller passes room for the struct.
        unsafe { out.write(info) };
    }
    out
}

pub static ANALYTICS_OBJECT: Object = Object::new("analytics", &ANALYTICS_VTABLE);

static ANALYTICS_VTABLE: Methods<4> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    xsystem_analytics_info as *const (), // 0x18
]);

/// `XGameGetXboxTitleId`: the id in `MicrosoftGame.Config`.
extern "system" fn xgame_get_xbox_title_id(_: *const Object, out: *mut u32) -> HRESULT {
    let Some(id) = identity().title_id else {
        return E_FAIL;
    };
    if out.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    // SAFETY: the caller passes room for the id.
    unsafe { out.write(id) };
    S_OK
}

pub static XGAME_OBJECT: Object = Object::new("title", &XGAME_VTABLE);

static XGAME_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    xgame_get_xbox_title_id as *const (), // 0x18
    missing::<4> as *const (),            // XLaunchNewGame
    missing::<5> as *const (),            // XLaunchRestartOnCrash
]);

pub const IDENTITY_INTERFACES: &[Interface] = &[
    (XSYSTEM_PROVIDER, XSYSTEM_SANDBOX_IID, &XSYSTEM_OBJECT),
    (XSYSTEM_PROVIDER, XSYSTEM_IID_2, &XSYSTEM_OBJECT),
    (ANALYTICS_PROVIDER, ANALYTICS_PROVIDER, &ANALYTICS_OBJECT),
    (XGAME_PROVIDER, XGAME_TITLE_IID, &XGAME_OBJECT),
];

pub fn module() -> HleModule {
    HleModule {
        dlls: &["xgameruntime.dll", "xgameRuntime.dll"],
        exports: vec![
            HleExport {
                name: "QueryApiImpl",
                address: query_api_impl as *const () as usize,
            },
            HleExport {
                name: "InitializeApiImpl",
                address: initialize_api_impl as *const () as usize,
            },
            HleExport {
                name: "InitializeApiImplEx",
                address: initialize_api_impl_ex as *const () as usize,
            },
            HleExport {
                name: "InitializeApiImplEx2",
                address: initialize_api_impl_ex2 as *const () as usize,
            },
            HleExport {
                name: "UninitializeApiImpl",
                address: uninitialize_api_impl as *const () as usize,
            },
            HleExport {
                name: "XErrorReport",
                address: x_error_report as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_id_has_the_console_layout() {
        assert_eq!(std::mem::size_of::<Guid>(), 0x10);
    }

    #[test]
    fn initialization_succeeds() {
        assert_eq!(initialize_api_impl(1, 2), S_OK);
        assert_eq!(initialize_api_impl_ex(1, 2, 3), S_OK);
        assert_eq!(initialize_api_impl_ex2(1, 2, 3, std::ptr::null()), S_OK);
    }

    #[test]
    fn an_unimplemented_area_clears_its_out_pointer_and_fails() {
        let provider = Guid {
            data1: 1,
            data2: 2,
            data3: 3,
            data4: [4; 8],
        };
        let iid = Guid {
            data1: 5,
            data2: 6,
            data3: 7,
            data4: [8; 8],
        };
        let mut out: *mut c_void = std::ptr::dangling_mut::<c_void>();
        assert_eq!(query_api_impl(&provider, &iid, &mut out), NOT_SUPPORTED);
        assert!(out.is_null());
    }

    #[test]
    fn the_task_queue_provider_is_returned() {
        let provider = crate::hle::xasync::PROVIDER;
        let mut out: *mut c_void = std::ptr::null_mut();
        assert_eq!(query_api_impl(&provider, &provider, &mut out), S_OK);
        assert!(!out.is_null());
    }

    #[test]
    fn the_system_provider_returns_the_sandbox_object() {
        let mut out: *mut c_void = std::ptr::null_mut();
        assert_eq!(
            query_api_impl(&XSYSTEM_PROVIDER, &XSYSTEM_SANDBOX_IID, &mut out),
            S_OK
        );
        assert!(!out.is_null());
    }

    #[test]
    fn the_sandbox_id_is_the_retail_default() {
        let get: extern "system" fn(*const Object, usize, *mut c_char, *mut usize) -> HRESULT =
            method(&XSYSTEM_OBJECT, 0x20);
        let mut buffer = [0i8; 32];
        let mut used = 0usize;
        assert_eq!(
            get(
                &XSYSTEM_OBJECT,
                buffer.len(),
                buffer.as_mut_ptr(),
                &mut used
            ),
            S_OK
        );
        let written: Vec<u8> = buffer[..7].iter().map(|&byte| byte as u8).collect();
        assert_eq!(written, b"RETAIL\0");
        assert_eq!(used, 7);
    }

    #[test]
    fn a_short_sandbox_buffer_is_refused() {
        let get: extern "system" fn(*const Object, usize, *mut c_char, *mut usize) -> HRESULT =
            method(&XSYSTEM_OBJECT, 0x20);
        let mut buffer = [0i8; 4];
        assert_eq!(
            get(
                &XSYSTEM_OBJECT,
                buffer.len(),
                buffer.as_mut_ptr(),
                std::ptr::null_mut()
            ),
            crate::hle::xasync::E_NOT_SUFFICIENT_BUFFER
        );
    }

    #[test]
    fn the_package_config_gives_the_title_id_family_and_os() {
        let config = r#"<Game><TitleId>7952987A</TitleId><ExecutableList><Executable Name="game_scarlett_master.exe" TargetDeviceFamily="Scarlett" /></ExecutableList></Game>"#;
        assert_eq!(parse_title_id(config), Some(0x7952_987A));
        assert_eq!(parse_family(config).as_deref(), Some("Scarlett"));
        let manifest = r#"<Package><Dependencies><uap7:OSPackageDependency Name="Microsoft.GameOs" Version="10.0.18362.0" /></Dependencies></Package>"#;
        assert_eq!(
            parse_game_os(manifest),
            Some(Version {
                major: 10,
                minor: 0,
                build: 18362,
                revision: 0,
            })
        );
    }

    #[test]
    fn the_console_and_device_ids_are_the_reference_offline_values() {
        type Get = extern "system" fn(*const Object, usize, *mut c_char, *mut usize) -> HRESULT;
        for (slot, expected) in [(0x18, CONSOLE_ID), (0x28, DEVICE_ID)] {
            let get: Get = method(&XSYSTEM_OBJECT, slot);
            let mut buffer = [0i8; 64];
            let mut used = 0usize;
            assert_eq!(
                get(
                    &XSYSTEM_OBJECT,
                    buffer.len(),
                    buffer.as_mut_ptr(),
                    &mut used
                ),
                S_OK
            );
            let written: Vec<u8> = buffer[..used].iter().map(|&byte| byte as u8).collect();
            assert_eq!(written, expected);
        }
    }

    #[test]
    fn the_identity_providers_are_returned() {
        let mut out: *mut c_void = std::ptr::null_mut();
        assert_eq!(
            query_api_impl(&ANALYTICS_PROVIDER, &ANALYTICS_PROVIDER, &mut out),
            S_OK
        );
        assert!(!out.is_null());
        assert_eq!(
            query_api_impl(&XGAME_PROVIDER, &XGAME_TITLE_IID, &mut out),
            S_OK
        );
        assert!(!out.is_null());
        assert_eq!(
            query_api_impl(&XSYSTEM_PROVIDER, &XSYSTEM_IID_2, &mut out),
            S_OK
        );
        assert!(!out.is_null());
    }

    #[test]
    fn the_analytics_object_returns_a_ninety_byte_record() {
        type Get = extern "system" fn(*const Object, *mut AnalyticsInfo) -> *mut AnalyticsInfo;
        let get: Get = method(&ANALYTICS_OBJECT, 0x18);
        let mut info = std::mem::MaybeUninit::<AnalyticsInfo>::uninit();
        let back = get(&ANALYTICS_OBJECT, info.as_mut_ptr());
        assert_eq!(back, info.as_mut_ptr());
        // SAFETY: written by the call.
        let info = unsafe { info.assume_init() };
        assert_eq!(std::mem::size_of::<AnalyticsInfo>(), 0x90);
        assert_eq!(info.family.last(), Some(&0));
        assert_eq!(info.form.last(), Some(&0));
    }

    #[test]
    fn all_six_resolved_exports_have_claims() {
        let module = module();
        assert_eq!(module.exports.len(), 6);
        for export in &module.exports {
            assert!(
                crate::bind::claim(export.name).is_some(),
                "{} has no claim",
                export.name
            );
        }
    }
}
