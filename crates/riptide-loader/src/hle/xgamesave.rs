//! The `XGameSave` provider, served offline only when `RIPTIDE_XGAMESAVE` is
//! set: saves are files under a temp store (no network, nothing in the repo).
//!
//! The title opens a save provider during boot (`XGameSaveInitializeProvider`)
//! and reads/writes containers of named blobs. Slot order follows the reference
//! `runtime/shims/xgameruntime_gamesave.cpp` (`kSaveVtable`, 33 slots). This
//! serves the safe spine (init, close, quota, container info/enumerate/create/
//! close, blob enumerate, create-update/write/delete/submit); the read and
//! async read/submit slots write caller buffers and are left to `missing` so a
//! capture names the first one the title actually needs.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::xasync::{
    AsyncBlock, E_INVALIDARG, OP_BEGIN, OP_CLEANUP, OP_DO_WORK, OP_GET_RESULT, ProviderData,
    XAsyncBegin, XAsyncComplete, XAsyncGetResult, XAsyncSchedule,
};
use super::xgameruntime::{Guid, Methods, Object, add_ref, missing};

type HResult = i32;
const S_OK: HResult = 0;
const E_FAIL: HResult = 0x8000_4005_u32 as i32;
const E_POINTER: HResult = 0x8000_4003_u32 as i32;
const E_NOINTERFACE: HResult = 0x8000_4002_u32 as i32;
const E_INVALIDARG_HR: HResult = E_INVALIDARG;

const XGAMESAVE_CLASS: Guid = Guid::new(
    0x704c_3f58,
    0xe629,
    0x4cc2,
    [0xb1, 0x97, 0x30, 0x51, 0x1b, 0x99, 0x6f, 0xe2],
);
const XGAMESAVE_IID: Guid = Guid::new(
    0x1bff_f3af,
    0xf14a,
    0x40a3,
    [0x8e, 0x35, 0x9a, 0xda, 0x90, 0x65, 0x93, 0xf9],
);
const IID_IUNKNOWN: Guid = Guid::new(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// Quota reported offline (1 GiB), matching the reference's assumption.
const QUOTA_BYTES: u64 = 1 << 30;

#[repr(C)]
struct ContainerInfo {
    name: *const c_char,
    display_name: *const c_char,
    blob_count: u32,
    total_size: u64,
    last_modified_time: i64,
    needs_sync: u8,
}

#[repr(C)]
struct BlobInfo {
    name: *const c_char,
    size: u32,
}

type ContainerInfoCallback = extern "system" fn(*const ContainerInfo, *mut c_void) -> u8;
type BlobInfoCallback = extern "system" fn(*const BlobInfo, *mut c_void) -> u8;

enum Handle {
    Provider,
    Container {
        dir: PathBuf,
    },
    Update {
        dir: PathBuf,
        display: Option<Vec<u8>>,
        writes: Vec<(String, Vec<u8>)>,
        deletes: Vec<String>,
    },
}

fn handles() -> &'static Mutex<HashMap<usize, Handle>> {
    static HANDLES: OnceLock<Mutex<HashMap<usize, Handle>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}
fn next_handle() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0x1000);
    NEXT.fetch_add(0x10, Ordering::Relaxed)
}
fn register(handle: Handle) -> usize {
    let value = next_handle();
    handles()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(value, handle);
    value
}
fn with_handle<R>(value: usize, f: impl FnOnce(&mut Handle) -> R) -> Option<R> {
    let mut map = handles().lock().unwrap_or_else(|error| error.into_inner());
    map.get_mut(&value).map(f)
}
fn take_handle(value: usize) -> Option<Handle> {
    handles()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&value)
}

fn root() -> PathBuf {
    let base = std::env::var_os("RIPTIDE_XGAMESAVE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("riptide-xgamesave").join("local-user");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn encode(name: &[u8]) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, &byte) in name.iter().enumerate() {
        let keep = byte.is_ascii_alphanumeric()
            || byte == b'_'
            || byte == b'-'
            || (byte == b'.' && index != 0);
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
fn decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(value) = u8::from_str_radix(&text[index + 1..index + 3], 16)
        {
            out.push(value);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

fn cstr(text: &[u8]) -> CString {
    CString::new(
        text.iter()
            .copied()
            .filter(|&b| b != 0)
            .collect::<Vec<u8>>(),
    )
    .unwrap_or_default()
}

fn container_dirs(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let name = entry.file_name().to_string_lossy().into_owned();
                out.push((entry.path(), decode(&name)));
            }
        }
    }
    out
}

fn blob_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>, u64)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".display" || name.ends_with('~') {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((entry.path(), decode(&name), size));
        }
    }
    out
}

// ---- init (sync + async) ----

fn make_provider() -> usize {
    register(Handle::Provider)
}

static INIT_IDENTITY: u8 = 0;
fn init_identity() -> *const c_void {
    &INIT_IDENTITY as *const u8 as *const c_void
}

extern "system" fn init_provider(op: u32, data: *const ProviderData) -> HResult {
    // SAFETY: the runtime passes valid provider data.
    let data = unsafe { &*data };
    let block = data.block;
    match op {
        OP_BEGIN => {
            let hr = XAsyncSchedule(block, 0);
            // SAFETY: a block in flight is valid.
            let (queue, callback) = unsafe { ((*block).queue, (*block).callback.is_some()) };
            eprintln!(
                "XGAMESAVE init-provider BEGIN queue={queue:p} callback={callback} schedule_hr={hr:#x}"
            );
            hr
        }
        OP_DO_WORK => {
            XAsyncComplete(block, S_OK, std::mem::size_of::<usize>());
            eprintln!("XGAMESAVE init-provider DO-WORK complete");
            S_OK
        }
        OP_GET_RESULT => {
            if data.buffer.is_null() || data.buffer_size < std::mem::size_of::<usize>() {
                return E_INVALIDARG;
            }
            let handle = make_provider();
            // SAFETY: checked the buffer holds one handle.
            unsafe { *(data.buffer as *mut usize) = handle };
            eprintln!("XGAMESAVE init-provider GET-RESULT handle={handle:#x}");
            S_OK
        }
        OP_CLEANUP => {
            eprintln!("XGAMESAVE init-provider CLEANUP");
            S_OK
        }
        other => {
            eprintln!("XGAMESAVE init-provider op={other}");
            S_OK
        }
    }
}

extern "system" fn save_init(
    _: *const Object,
    _user: *mut c_void,
    _config: *const c_char,
    _sync: u8,
    out: *mut usize,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a handle.
    unsafe { *out = make_provider() };
    eprintln!("XGAMESAVE init (sync) ok");
    S_OK
}

extern "system" fn save_init_async(
    _: *const Object,
    _user: *mut c_void,
    _config: *const c_char,
    _sync: u8,
    block: *mut AsyncBlock,
) -> HResult {
    if block.is_null() {
        return E_POINTER;
    }
    eprintln!("XGAMESAVE init (async)");
    let hr = XAsyncBegin(
        block,
        std::ptr::null_mut(),
        init_identity(),
        c"XGameSaveInitializeProviderAsync".as_ptr().cast(),
        Some(init_provider),
    );
    // SAFETY: a block in flight is valid.
    let (queue, callback) = unsafe { ((*block).queue, (*block).callback.is_some()) };
    eprintln!("XGAMESAVE init-async queue={queue:p} callback={callback} begin_hr={hr:#x}");
    hr
}

extern "system" fn save_init_result(
    _: *const Object,
    block: *mut AsyncBlock,
    out: *mut usize,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a handle.
    unsafe { *out = 0 };
    let hr = XAsyncGetResult(
        block,
        init_identity(),
        std::mem::size_of::<usize>(),
        out.cast(),
        std::ptr::null_mut(),
    );
    // SAFETY: checked non-null.
    let handle = unsafe { *out };
    eprintln!("XGAMESAVE init-result hr={hr:#x} handle={handle:#x}");
    hr
}

extern "system" fn save_close_provider(_: *const Object, provider: usize) {
    let _ = take_handle(provider);
}

extern "system" fn save_quota(_: *const Object, provider: usize, out: *mut u64) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !matches!(with_handle(provider, |_| ()), Some(())) {
        return E_FAIL;
    }
    // SAFETY: caller passes room for the quota.
    unsafe { *out = QUOTA_BYTES };
    S_OK
}

extern "system" fn save_delete_container(
    _: *const Object,
    provider: usize,
    name: *const c_char,
) -> HResult {
    if name.is_null() {
        return E_POINTER;
    }
    let _ = provider;
    // SAFETY: the caller passes a NUL-terminated name.
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes();
    let dir = root().join(encode(name));
    let hr = std::fs::remove_dir_all(&dir)
        .map(|_| S_OK)
        .unwrap_or(E_FAIL);
    eprintln!("XGAMESAVE delete-container -> {hr:#x}");
    hr
}

extern "system" fn save_container_info(
    _: *const Object,
    _provider: usize,
    name: *const c_char,
    context: *mut c_void,
    callback: Option<ContainerInfoCallback>,
) -> HResult {
    let Some(callback) = callback else {
        return E_POINTER;
    };
    if name.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller passes a NUL-terminated name.
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes();
    let dir = root().join(encode(name));
    if !dir.is_dir() {
        return S_OK;
    }
    emit_container(&dir, name, context, callback);
    S_OK
}

fn emit_container(dir: &Path, name: &[u8], context: *mut c_void, callback: ContainerInfoCallback) {
    let blobs = blob_files(dir);
    let total = blobs.iter().map(|(_, _, size)| *size).sum::<u64>();
    let display = std::fs::read(dir.join(".display")).unwrap_or_else(|_| name.to_vec());
    let cname = cstr(name);
    let cdisplay = cstr(&display);
    let info = ContainerInfo {
        name: cname.as_ptr(),
        display_name: cdisplay.as_ptr(),
        blob_count: blobs.len() as u32,
        total_size: total,
        last_modified_time: 0,
        needs_sync: 0,
    };
    // The callback is the title's and the pointers live for the call.
    let _ = callback(&info, context);
}

extern "system" fn save_enum_containers(
    _: *const Object,
    _provider: usize,
    context: *mut c_void,
    callback: Option<ContainerInfoCallback>,
) -> HResult {
    let Some(callback) = callback else {
        return E_POINTER;
    };
    for (dir, name) in container_dirs(&root()) {
        emit_container(&dir, &name, context, callback);
    }
    S_OK
}

extern "system" fn save_create_container(
    _: *const Object,
    _provider: usize,
    name: *const c_char,
    out: *mut usize,
) -> HResult {
    if name.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller passes a NUL-terminated name and room for a handle.
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes();
    if name.is_empty() || name.len() > 256 {
        return E_INVALIDARG_HR;
    }
    let dir = root().join(encode(name));
    if std::fs::create_dir_all(&dir).is_err() {
        return E_FAIL;
    }
    let handle = register(Handle::Container { dir });
    // SAFETY: checked non-null.
    unsafe { *out = handle };
    S_OK
}

extern "system" fn save_close_container(_: *const Object, container: usize) {
    let _ = take_handle(container);
}

extern "system" fn save_enum_blobs(
    _: *const Object,
    container: usize,
    context: *mut c_void,
    callback: Option<BlobInfoCallback>,
) -> HResult {
    let Some(callback) = callback else {
        return E_POINTER;
    };
    let Some(dir) = with_handle(container, |handle| match handle {
        Handle::Container { dir } => Some(dir.clone()),
        _ => None,
    }) else {
        return E_FAIL;
    };
    let Some(dir) = dir else {
        return E_FAIL;
    };
    for (_, name, size) in blob_files(&dir) {
        let cname = cstr(&name);
        let info = BlobInfo {
            name: cname.as_ptr(),
            size: size as u32,
        };
        // The callback is the title's and the pointer lives for the call.
        let _ = callback(&info, context);
    }
    S_OK
}

extern "system" fn save_create_update(
    _: *const Object,
    container: usize,
    display: *const c_char,
    out: *mut usize,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    let Some(dir) = with_handle(container, |handle| match handle {
        Handle::Container { dir } => Some(dir.clone()),
        _ => None,
    }) else {
        return E_FAIL;
    };
    let Some(dir) = dir else {
        return E_FAIL;
    };
    let display = if display.is_null() {
        None
    } else {
        // SAFETY: the caller passes a NUL-terminated display name, or null.
        Some(
            unsafe { std::ffi::CStr::from_ptr(display) }
                .to_bytes()
                .to_vec(),
        )
    };
    let handle = register(Handle::Update {
        dir,
        display,
        writes: Vec::new(),
        deletes: Vec::new(),
    });
    // SAFETY: checked non-null.
    unsafe { *out = handle };
    S_OK
}

extern "system" fn save_close_update(_: *const Object, update: usize) {
    let _ = take_handle(update);
}

extern "system" fn save_write(
    _: *const Object,
    update: usize,
    name: *const c_char,
    data: *const u8,
    size: usize,
) -> HResult {
    if name.is_null() || (data.is_null() && size != 0) {
        return E_POINTER;
    }
    // SAFETY: the caller passes a NUL-terminated name and size readable bytes.
    let name = unsafe { std::ffi::CStr::from_ptr(name) }
        .to_bytes()
        .to_vec();
    // SAFETY: the caller passes size readable bytes.
    let bytes = unsafe { std::slice::from_raw_parts(data, size) }.to_vec();
    let Some(()) = with_handle(update, |handle| {
        if let Handle::Update { writes, .. } = handle {
            writes.push((String::from_utf8_lossy(&name).into_owned(), bytes.clone()));
        }
    }) else {
        return E_FAIL;
    };
    S_OK
}

extern "system" fn save_delete_blob(
    _: *const Object,
    update: usize,
    name: *const c_char,
) -> HResult {
    if name.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller passes a NUL-terminated name.
    let name = unsafe { std::ffi::CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    let Some(()) = with_handle(update, |handle| {
        if let Handle::Update { deletes, .. } = handle {
            deletes.push(name.clone());
        }
    }) else {
        return E_FAIL;
    };
    S_OK
}

extern "system" fn save_submit(_: *const Object, update: usize) -> HResult {
    let Some(Handle::Update {
        dir,
        display,
        writes,
        deletes,
    }) = take_handle(update)
    else {
        return E_FAIL;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return E_FAIL;
    }
    for (name, bytes) in &writes {
        let path = dir.join(encode(name.as_bytes()));
        if std::fs::write(&path, bytes).is_err() {
            return E_FAIL;
        }
    }
    if let Some(display) = &display {
        let _ = std::fs::write(dir.join(".display"), display);
    }
    for name in &deletes {
        let _ = std::fs::remove_file(dir.join(encode(name.as_bytes())));
    }
    eprintln!(
        "XGAMESAVE submit writes={} deletes={}",
        writes.len(),
        deletes.len()
    );
    S_OK
}

extern "system" fn query_interface(
    this: *const Object,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    // SAFETY: the title passes a GUID; null is refused.
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if *iid == XGAMESAVE_IID || *iid == XGAMESAVE_CLASS || *iid == IID_IUNKNOWN {
        // SAFETY: checked non-null.
        unsafe { *out = this as *mut c_void };
        return S_OK;
    }
    E_NOINTERFACE
}

pub static OBJECT: Object = Object::new("XGameSave", &VTABLE);

/// Served by `query_api_impl` only when `RIPTIDE_XGAMESAVE` is set.
pub const INTERFACES: &[(Guid, Guid, &Object)] = &[(XGAMESAVE_CLASS, XGAMESAVE_IID, &OBJECT)];

// The read and async read/submit slots write caller buffers or schedule work;
// they are left to `missing` so a capture names the first one the title needs.
static VTABLE: Methods<33> = Methods([
    query_interface as *const (),       // 0  QueryInterface
    add_ref as *const (),               // 1  AddRef
    add_ref as *const (),               // 2  Release
    save_init as *const (),             // 3  XGameSaveInitializeProvider
    save_init_async as *const (),       // 4  ...Async
    save_init_result as *const (),      // 5  ...Result
    save_close_provider as *const (),   // 6  XGameSaveCloseProvider
    save_quota as *const (),            // 7  XGameSaveGetRemainingQuota
    missing::<8> as *const (),          // 8  ...Async
    missing::<9> as *const (),          // 9  ...Result
    save_delete_container as *const (), // 10 XGameSaveDeleteContainer
    missing::<11> as *const (),         // 11 ...Async
    missing::<12> as *const (),         // 12 ...Result
    save_container_info as *const (),   // 13 XGameSaveGetContainerInfo
    save_enum_containers as *const (),  // 14 XGameSaveEnumerateContainerInfo
    missing::<15> as *const (),         // 15 ...ByName
    save_create_container as *const (), // 16 XGameSaveCreateContainer
    save_close_container as *const (),  // 17 XGameSaveCloseContainer
    save_enum_blobs as *const (),       // 18 XGameSaveEnumerateBlobInfo
    missing::<19> as *const (),         // 19 ...ByName
    missing::<20> as *const (),         // 20 XGameSaveReadBlobData
    missing::<21> as *const (),         // 21 ...Async
    missing::<22> as *const (),         // 22 ...Result
    save_create_update as *const (),    // 23 XGameSaveCreateUpdate
    save_close_update as *const (),     // 24 XGameSaveCloseUpdate
    save_write as *const (),            // 25 XGameSaveSubmitBlobWrite
    save_delete_blob as *const (),      // 26 XGameSaveSubmitBlobDelete
    save_submit as *const (),           // 27 XGameSaveSubmitUpdate
    missing::<28> as *const (),         // 28 ...Async
    missing::<29> as *const (),         // 29 ...Result
    missing::<30> as *const (),         // 30 XGameSaveFilesGetFolderWithUiAsync (2)
    missing::<31> as *const (),         // 31 ...Result (2)
    missing::<32> as *const (),         // 32 XGameSaveFilesGetRemainingQuota (2)
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_round_trips_and_protects_the_dot() {
        assert_eq!(encode(b"abc-123"), "abc-123");
        assert_eq!(encode(b".hidden"), "%2Ehidden");
        assert_eq!(decode(&encode(b"a/b c")), b"a/b c".to_vec());
        assert_eq!(decode(&encode(b"..x")), b"..x".to_vec());
    }

    #[test]
    fn init_write_submit_read_back_through_the_files() {
        let root =
            std::env::temp_dir().join(format!("riptide-xgamesave-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // SAFETY: single-threaded test setting an env var read by `root()`.
        unsafe { std::env::set_var("RIPTIDE_XGAMESAVE_DIR", &root) };

        let mut provider = 0usize;
        assert_eq!(
            save_init(
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                &mut provider
            ),
            S_OK
        );
        let mut remaining = 0u64;
        assert_eq!(save_quota(std::ptr::null(), provider, &mut remaining), S_OK);
        assert_eq!(remaining, QUOTA_BYTES);

        let mut container = 0usize;
        let name = cstr(b"slot1");
        assert_eq!(
            save_create_container(std::ptr::null(), provider, name.as_ptr(), &mut container),
            S_OK
        );

        let mut update = 0usize;
        assert_eq!(
            save_create_update(std::ptr::null(), container, std::ptr::null(), &mut update),
            S_OK
        );
        let blob = cstr(b"save.bin");
        let data = b"hello";
        assert_eq!(
            save_write(
                std::ptr::null(),
                update,
                blob.as_ptr(),
                data.as_ptr(),
                data.len()
            ),
            S_OK
        );
        assert_eq!(save_submit(std::ptr::null(), update), S_OK);

        let dir = root
            .join("riptide-xgamesave")
            .join("local-user")
            .join("slot1");
        let written = std::fs::read(dir.join("save.bin")).expect("blob written");
        assert_eq!(written, b"hello");

        save_close_container(std::ptr::null(), container);
        let _ = std::fs::remove_dir_all(&root);
        save_close_provider(std::ptr::null(), provider);
    }
}
