//! The `XGameSave` provider, served offline only when `RIPTIDE_XGAMESAVE` is
//! set: saves are files under a temp store (no network, nothing in the repo).
//!
//! The title opens a save provider during boot (`XGameSaveInitializeProvider`)
//! and reads/writes containers of named blobs. Slot order follows the reference
//! `runtime/shims/xgameruntime_gamesave.cpp` (`kSaveVtable`, 33 slots). This
//! serves the safe spine (init, close, quota, container info/enumerate/create/
//! close, blob enumerate, create-update/write/delete/submit, async submit,
//! blob read); the async read slots write caller buffers and are left to
//! `missing` so a capture names the first one the title actually needs.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use super::xasync::{
    AsyncBlock, E_INVALIDARG, OP_BEGIN, OP_CLEANUP, OP_DO_WORK, OP_GET_RESULT, ProviderData,
    XAsyncBegin, XAsyncComplete, XAsyncGetResult, XAsyncSchedule, finished, finished_with,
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

fn modified_seconds(metadata: &std::fs::Metadata) -> Option<i64> {
    let modified = metadata.modified().ok()?;
    Some(match modified.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    })
}

fn blob_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>, u64, Option<i64>)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".display" || name.ends_with('~') {
                continue;
            }
            let metadata = entry.metadata().ok();
            let size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = metadata.as_ref().and_then(modified_seconds);
            out.push((entry.path(), decode(&name), size, modified));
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
    crate::hle::census::note("XGameSave.InitResult");
    crate::hle::census::sample("XGameSave.InitResult", hr as u32 as u64);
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
    crate::hle::census::note("XGameSave.Quota");
    crate::hle::census::sample("XGameSave.Quota", QUOTA_BYTES);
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
    let total = blobs.iter().map(|(_, _, size, _)| *size).sum::<u64>();
    let last_modified_time = blobs
        .iter()
        .filter_map(|(_, _, _, modified)| *modified)
        .max()
        .unwrap_or(0);
    let display = std::fs::read(dir.join(".display")).unwrap_or_else(|_| name.to_vec());
    let cname = cstr(name);
    let cdisplay = cstr(&display);
    let info = ContainerInfo {
        name: cname.as_ptr(),
        display_name: cdisplay.as_ptr(),
        blob_count: blobs.len() as u32,
        total_size: total,
        last_modified_time,
        needs_sync: 0,
    };
    // The callback is the title's and the pointers live for the call.
    let keep = callback(&info, context);
    eprintln!(
        "XGAMESAVE container-info name={} blobs={} bytes={total} mtime={last_modified_time} keep={keep}",
        String::from_utf8_lossy(name),
        blobs.len()
    );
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
    let existed = dir.is_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return E_FAIL;
    }
    eprintln!(
        "XGAMESAVE open-container name={} existed={existed}",
        String::from_utf8_lossy(name)
    );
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
    for (_, name, size, _) in blob_files(&dir) {
        let cname = cstr(&name);
        let info = BlobInfo {
            name: cname.as_ptr(),
            size: size as u32,
        };
        // The callback is the title's and the pointer lives for the call.
        let keep = callback(&info, context);
        eprintln!(
            "XGAMESAVE enum-blob container={} name={} size={size} keep={keep}",
            dir.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            String::from_utf8_lossy(&name)
        );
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

/// Identity of the submit's result. The commit carries no result data, so the
/// result has a size of zero.
static SUBMIT_ID: u8 = 0;
fn submit_identity() -> *const c_void {
    &SUBMIT_ID as *const u8 as *const c_void
}

extern "system" fn save_submit_async(
    _: *const Object,
    update: usize,
    block: *mut AsyncBlock,
) -> HResult {
    if block.is_null() {
        return E_POINTER;
    }
    // The same commit as slot 27: the update handle is consumed once and its
    // writes land on disk before the call completes with no result data.
    let hr = save_submit(std::ptr::null(), update);
    if hr < 0 {
        return hr;
    }
    finished(block, submit_identity(), S_OK)
}

extern "system" fn save_submit_result(_: *const Object, block: *mut AsyncBlock) -> HResult {
    // The submit has no result data; `XAsyncGetResult` returns the call's
    // status before it checks the identity, so this names the begin's identity.
    XAsyncGetResult(
        block,
        submit_identity(),
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )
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

// The async read slots write caller buffers; they are left to `missing` so a
// capture names the first one the title needs.
static VTABLE: Methods<33> = Methods([
    query_interface as *const (),         // 0  QueryInterface
    add_ref as *const (),                 // 1  AddRef
    add_ref as *const (),                 // 2  Release
    save_init as *const (),               // 3  XGameSaveInitializeProvider
    save_init_async as *const (),         // 4  ...Async
    save_init_result as *const (),        // 5  ...Result
    save_close_provider as *const (),     // 6  XGameSaveCloseProvider
    save_quota as *const (),              // 7  XGameSaveGetRemainingQuota
    missing::<8> as *const (),            // 8  ...Async
    missing::<9> as *const (),            // 9  ...Result
    save_delete_container as *const (),   // 10 XGameSaveDeleteContainer
    missing::<11> as *const (),           // 11 ...Async
    missing::<12> as *const (),           // 12 ...Result
    save_container_info as *const (),     // 13 XGameSaveGetContainerInfo
    save_enum_containers as *const (),    // 14 XGameSaveEnumerateContainerInfo
    missing::<15> as *const (),           // 15 ...ByName
    save_create_container as *const (),   // 16 XGameSaveCreateContainer
    save_close_container as *const (),    // 17 XGameSaveCloseContainer
    save_enum_blobs as *const (),         // 18 XGameSaveEnumerateBlobInfo
    save_enum_blobs_by_name as *const (), // 19 ...ByName
    save_read_blobs as *const (),         // 20 XGameSaveReadBlobData
    save_read_blobs_async as *const (),   // 21 ...Async
    save_read_blobs_result as *const (),  // 22 ...Result
    save_create_update as *const (),      // 23 XGameSaveCreateUpdate
    save_close_update as *const (),       // 24 XGameSaveCloseUpdate
    save_write as *const (),              // 25 XGameSaveSubmitBlobWrite
    save_delete_blob as *const (),        // 26 XGameSaveSubmitBlobDelete
    save_submit as *const (),             // 27 XGameSaveSubmitUpdate
    save_submit_async as *const (),       // 28 ...Async
    save_submit_result as *const (),      // 29 ...Result
    missing::<30> as *const (),           // 30 XGameSaveFilesGetFolderWithUiAsync (2)
    missing::<31> as *const (),           // 31 ...Result (2)
    missing::<32> as *const (),           // 32 XGameSaveFilesGetRemainingQuota (2)
]);

// ---- slot 20: reading stored blobs ----

const E_GS_PROVIDED_BUFFER_TOO_SMALL: HResult = 0x8083_0007_u32 as i32;
const E_GS_BLOB_NOT_FOUND: HResult = 0x8083_0008_u32 as i32;

/// `XGameSaveBlob`: the info record the header defines, then the bytes.
#[repr(C)]
struct Blob {
    info: BlobInfo,
    data: *const u8,
}
const _: () = assert!(std::mem::size_of::<Blob>() == 24);

/// A requested blob, read before the caller buffer is touched.
struct ReadBlob {
    name: Vec<u8>,
    bytes: Vec<u8>,
}

extern "system" fn save_read_blobs(
    _: *const Object,
    container: usize,
    names: *const *const c_char,
    count: *mut u32,
    size: usize,
    out: *mut u8,
) -> HResult {
    if count.is_null() {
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

    let requested = if names.is_null() {
        None
    } else {
        // SAFETY: the caller passes an array of `*count` NUL-terminated names.
        match unsafe { caller_names(names, *count) } {
            Ok(names) => Some(names),
            Err(hr) => return hr,
        }
    };
    let requested_names = requested.as_ref().map(|names| {
        names
            .iter()
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect::<Vec<_>>()
    });
    let blobs = match read_blob_list(&dir, requested) {
        Ok(blobs) => blobs,
        Err(hr) => {
            eprintln!(
                "XGAMESAVE read-sync container={} names={requested_names:?} -> hr={hr:#x}",
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            return hr;
        }
    };
    let packed = pack_blobs(&blobs, out as usize);
    eprintln!(
        "XGAMESAVE read-sync container={} names={requested_names:?} need={} size={size}",
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        packed.len()
    );
    if out.is_null() || size < packed.len() {
        return E_GS_PROVIDED_BUFFER_TOO_SMALL;
    }
    // SAFETY: `out` is the caller's writable buffer of at least `size` bytes.
    unsafe { std::ptr::copy_nonoverlapping(packed.as_ptr(), out, packed.len()) };
    // SAFETY: checked non-null.
    unsafe { *count = blobs.len() as u32 };
    S_OK
}

/// Copies the caller's `count` names out of its array.
///
/// # Safety
/// `names` points to `count` pointers, each null or NUL-terminated.
unsafe fn caller_names(names: *const *const c_char, count: u32) -> Result<Vec<Vec<u8>>, HResult> {
    // SAFETY: per the contract.
    let names = unsafe { std::slice::from_raw_parts(names, count as usize) };
    names
        .iter()
        .map(|&name| {
            if name.is_null() {
                return Err(E_POINTER);
            }
            // SAFETY: checked non-null; NUL-terminated per the contract.
            Ok(unsafe { std::ffi::CStr::from_ptr(name) }
                .to_bytes()
                .to_vec())
        })
        .collect()
}

/// The named blobs, or every blob in name order for `None`. A missing or
/// unreadable file both read as "not stored": the offline store has no
/// separate transient-I/O answer for the title.
fn read_blob_list(dir: &Path, names: Option<Vec<Vec<u8>>>) -> Result<Vec<ReadBlob>, HResult> {
    let mut blobs = Vec::new();
    match names {
        None => {
            let mut files = blob_files(dir);
            files.sort_by(|a, b| a.1.cmp(&b.1));
            for (path, name, _, _) in files {
                let bytes = std::fs::read(path).map_err(|_| E_GS_BLOB_NOT_FOUND)?;
                blobs.push(ReadBlob { name, bytes });
            }
        }
        Some(names) => {
            for name in names {
                let bytes =
                    std::fs::read(dir.join(encode(&name))).map_err(|_| E_GS_BLOB_NOT_FOUND)?;
                blobs.push(ReadBlob { name, bytes });
            }
        }
    }
    Ok(blobs)
}

/// The GDK buffer: the entry array, then each name with its NUL and each
/// payload, packed with no padding. Entry pointers are `base` plus the offset.
fn pack_blobs(blobs: &[ReadBlob], base: usize) -> Vec<u8> {
    let entries = blobs.len() * std::mem::size_of::<Blob>();
    let payload = blobs
        .iter()
        .map(|blob| blob.name.len() + 1 + blob.bytes.len())
        .sum::<usize>();
    let mut out = vec![0u8; entries + payload];
    let mut at = entries;
    for (index, blob) in blobs.iter().enumerate() {
        let name_at = at;
        out[at..at + blob.name.len()].copy_from_slice(&blob.name);
        at += blob.name.len() + 1;
        let data_at = at;
        out[at..at + blob.bytes.len()].copy_from_slice(&blob.bytes);
        at += blob.bytes.len();
        let entry = &mut out[index * 24..index * 24 + 24];
        entry[0..8].copy_from_slice(&(base.wrapping_add(name_at) as u64).to_le_bytes());
        entry[8..12].copy_from_slice(&(blob.bytes.len() as u32).to_le_bytes());
        entry[16..24].copy_from_slice(&(base.wrapping_add(data_at) as u64).to_le_bytes());
    }
    out
}

/// Rebases a buffer packed at base 0 onto `base`; returns the entry count
/// (the first name sits right after the entry array).
fn relocate_blobs(buffer: &mut [u8], base: usize) -> u32 {
    if buffer.len() < 24 {
        return 0;
    }
    let first_name = u64::from_le_bytes(buffer[0..8].try_into().unwrap_or_default()) as usize;
    let count = first_name / 24;
    for index in 0..count {
        for field in [0usize, 16] {
            let at = index * 24 + field;
            let offset = u64::from_le_bytes(buffer[at..at + 8].try_into().unwrap_or_default());
            buffer[at..at + 8].copy_from_slice(&(base as u64).wrapping_add(offset).to_le_bytes());
        }
    }
    count as u32
}

// ---- slots 19, 21, 22: by-name enumeration and the async read ----

/// `XGameSaveEnumerateBlobInfoByName`: the blobs whose name starts with the
/// prefix (a null prefix matches every blob).
extern "system" fn save_enum_blobs_by_name(
    _: *const Object,
    container: usize,
    prefix: *const c_char,
    context: *mut c_void,
    callback: Option<BlobInfoCallback>,
) -> HResult {
    let Some(callback) = callback else {
        return E_POINTER;
    };
    let Some(Some(dir)) = with_handle(container, |handle| match handle {
        Handle::Container { dir } => Some(dir.clone()),
        _ => None,
    }) else {
        return E_FAIL;
    };
    let prefix = if prefix.is_null() {
        Vec::new()
    } else {
        // SAFETY: the caller passes a NUL-terminated prefix.
        unsafe { std::ffi::CStr::from_ptr(prefix) }
            .to_bytes()
            .to_vec()
    };
    for (_, name, size, _) in blob_files(&dir) {
        if !name.starts_with(&prefix) {
            continue;
        }
        let cname = cstr(&name);
        let info = BlobInfo {
            name: cname.as_ptr(),
            size: size as u32,
        };
        // The callback is the title's and the pointer lives for the call;
        // a false return stops the enumeration.
        let keep = callback(&info, context);
        eprintln!(
            "XGAMESAVE enum-blob-by-name prefix={} name={} size={size} keep={keep}",
            String::from_utf8_lossy(&prefix),
            String::from_utf8_lossy(&name)
        );
        if keep == 0 {
            break;
        }
    }
    S_OK
}

/// Identity of the async read's result.
static READ_ID: u8 = 0;
fn read_identity() -> *const c_void {
    &READ_ID as *const u8 as *const c_void
}

/// `XGameSaveReadBlobDataAsync`: the blobs are read now (the names are the
/// caller's and need not outlive the call) and packed at base 0; the result
/// call rebases them onto the caller's buffer.
extern "system" fn save_read_blobs_async(
    _: *const Object,
    container: usize,
    names: *const *const c_char,
    count: u32,
    block: *mut AsyncBlock,
) -> HResult {
    if block.is_null() {
        return E_POINTER;
    }
    let Some(Some(dir)) = with_handle(container, |handle| match handle {
        Handle::Container { dir } => Some(dir.clone()),
        _ => None,
    }) else {
        return E_FAIL;
    };
    let requested = if names.is_null() || count == 0 {
        None
    } else {
        // SAFETY: the caller passes an array of `count` NUL-terminated names.
        match unsafe { caller_names(names, count) } {
            Ok(names) => Some(names),
            Err(hr) => return hr,
        }
    };
    let result = read_blob_list(&dir, requested).map(|blobs| pack_blobs(&blobs, 0));
    eprintln!(
        "XGAMESAVE read-async container={} names={count} -> {}",
        dir.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        match &result {
            Ok(bytes) => format!("ok bytes={}", bytes.len()),
            Err(hr) => format!("hr={hr:#x}"),
        }
    );
    finished_with(block, read_identity(), result)
}

/// `XGameSaveReadBlobDataResult(async, blobsSize, XGameSaveBlob* blobData,
/// uint32_t* countOfBlobs)`: the caller's buffer is the blob array, followed
/// by the names and payloads its entries point at.
extern "system" fn save_read_blobs_result(
    _: *const Object,
    block: *mut AsyncBlock,
    size: usize,
    buffer: *mut Blob,
    count: *mut u32,
) -> HResult {
    if count.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null.
    unsafe { *count = 0 };
    let mut used = 0usize;
    let hr = XAsyncGetResult(block, read_identity(), size, buffer.cast(), &mut used);
    if hr < 0 || used == 0 || buffer.is_null() {
        return hr;
    }
    // SAFETY: the result call wrote `used` bytes into the caller's buffer.
    let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<u8>(), used) };
    let found = relocate_blobs(bytes, buffer as usize);
    eprintln!("XGAMESAVE read-result count={found} bytes={used} hr={hr:#x}");
    // SAFETY: checked non-null; the caller's count is a u32.
    unsafe { *count = found };
    hr
}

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

    fn with_store<R>(name: &str, run: impl FnOnce(&Path) -> R) -> R {
        static TEST_LOCK: Mutex<()> = Mutex::new(());
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let root =
            std::env::temp_dir().join(format!("riptide-xgamesave-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // SAFETY: TEST_LOCK serialises the tests that read this variable through `root()`.
        unsafe { std::env::set_var("RIPTIDE_XGAMESAVE_DIR", &root) };
        let result = run(&root);
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    fn open_container(provider: usize, name: &[u8]) -> usize {
        let name = cstr(name);
        let mut container = 0usize;
        assert_eq!(
            save_create_container(std::ptr::null(), provider, name.as_ptr(), &mut container),
            S_OK
        );
        container
    }

    fn write_blobs(container: usize, blobs: &[(&[u8], &[u8])]) {
        let mut update = 0usize;
        assert_eq!(
            save_create_update(std::ptr::null(), container, std::ptr::null(), &mut update),
            S_OK
        );
        for (name, bytes) in blobs {
            let name = cstr(name);
            assert_eq!(
                save_write(
                    std::ptr::null(),
                    update,
                    name.as_ptr(),
                    bytes.as_ptr(),
                    bytes.len()
                ),
                S_OK
            );
        }
        assert_eq!(save_submit(std::ptr::null(), update), S_OK);
    }

    type ReadBlobData = unsafe extern "system" fn(
        *const Object,
        usize,
        *const *const c_char,
        *mut u32,
        usize,
        *mut u8,
    ) -> HResult;

    fn slot_20() -> ReadBlobData {
        crate::hle::xgameruntime::method(&OBJECT, 20 * 8)
    }

    fn packed_entries(base: *const u8, count: u32) -> Vec<(Vec<u8>, Vec<u8>)> {
        (0..count as usize)
            .map(|index| {
                // SAFETY: the entry array has `count` 24-byte records and the pointers
                // inside the buffer are the ones slot 20 just wrote.
                unsafe {
                    let entry = base.add(index * 24);
                    let name = std::ffi::CStr::from_ptr(std::ptr::read_unaligned(
                        entry.cast::<*const c_char>(),
                    ));
                    let size = std::ptr::read_unaligned(entry.add(8).cast::<u32>()) as usize;
                    let data = std::ptr::read_unaligned(entry.add(16).cast::<*const u8>());
                    (
                        name.to_bytes().to_vec(),
                        std::slice::from_raw_parts(data, size).to_vec(),
                    )
                }
            })
            .collect()
    }

    type ReadAsync = extern "system" fn(
        *const Object,
        usize,
        *const *const c_char,
        u32,
        *mut AsyncBlock,
    ) -> HResult;
    /// `XGameSaveReadBlobDataResult(async, blobsSize, XGameSaveBlob* blobData,
    /// uint32_t* countOfBlobs)`: the caller's buffer is the blob array itself.
    type ReadResult =
        extern "system" fn(*const Object, *mut AsyncBlock, usize, *mut Blob, *mut u32) -> HResult;
    type EnumByName = extern "system" fn(
        *const Object,
        usize,
        *const c_char,
        *mut c_void,
        Option<BlobInfoCallback>,
    ) -> HResult;

    fn new_provider() -> usize {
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
        provider
    }

    #[test]
    fn read_blob_data_async_hands_back_named_blobs_in_the_callers_buffer() {
        with_store("read-async", |_| {
            let provider = new_provider();
            let container = open_container(provider, b"Player");
            write_blobs(
                container,
                &[
                    (b"Save Game Data", b"data-bytes"),
                    (b"Save Game Header", b"hdr"),
                ],
            );
            let names = [cstr(b"Save Game Header"), cstr(b"Save Game Data")];
            let pointers: Vec<*const c_char> = names.iter().map(|name| name.as_ptr()).collect();
            let read_async: ReadAsync = crate::hle::xgameruntime::method(&OBJECT, 21 * 8);
            let read_result: ReadResult = crate::hle::xgameruntime::method(&OBJECT, 22 * 8);
            // SAFETY: an all-zero block is what the title passes for a new call.
            let mut block: AsyncBlock = unsafe { std::mem::zeroed() };
            assert_eq!(
                read_async(&OBJECT, container, pointers.as_ptr(), 2, &mut block),
                S_OK
            );
            assert_eq!(crate::hle::xasync::XAsyncGetStatus(&mut block, true), S_OK);
            let mut size = 0usize;
            assert_eq!(
                crate::hle::xasync::XAsyncGetResultSize(&mut block, &mut size),
                S_OK
            );
            assert_eq!(size, 2 * 24 + (17 + 3) + (15 + 10));
            // Guard words around the count: the result must write exactly a u32.
            let mut buffer = vec![0u8; size];
            let mut count = [0xAAAA_AAAAu32, 0, 0xBBBB_BBBB];
            assert_eq!(
                read_result(
                    &OBJECT,
                    &mut block,
                    size,
                    buffer.as_mut_ptr().cast(),
                    &mut count[1]
                ),
                S_OK
            );
            assert_eq!(count, [0xAAAA_AAAA, 2, 0xBBBB_BBBB]);
            assert_eq!(
                packed_entries(buffer.as_ptr(), count[1]),
                vec![
                    (b"Save Game Header".to_vec(), b"hdr".to_vec()),
                    (b"Save Game Data".to_vec(), b"data-bytes".to_vec()),
                ]
            );
        });
    }

    #[test]
    fn read_blob_data_async_reports_a_missing_blob_through_the_block() {
        with_store("read-async-missing", |_| {
            let provider = new_provider();
            let container = open_container(provider, b"Player");
            let name = cstr(b"absent");
            let pointers = [name.as_ptr()];
            let read_async: ReadAsync = crate::hle::xgameruntime::method(&OBJECT, 21 * 8);
            // SAFETY: an all-zero block is what the title passes for a new call.
            let mut block: AsyncBlock = unsafe { std::mem::zeroed() };
            assert_eq!(
                read_async(&OBJECT, container, pointers.as_ptr(), 1, &mut block),
                S_OK
            );
            assert_eq!(
                crate::hle::xasync::XAsyncGetStatus(&mut block, true),
                E_GS_BLOB_NOT_FOUND
            );
        });
    }

    #[test]
    fn enumerate_blob_info_by_name_keeps_only_the_prefix() {
        extern "system" fn collect(info: *const BlobInfo, context: *mut c_void) -> u8 {
            // SAFETY: the test passes a Vec as context; the info lives for the call.
            unsafe {
                let names = &mut *context.cast::<Vec<Vec<u8>>>();
                names.push(std::ffi::CStr::from_ptr((*info).name).to_bytes().to_vec());
            }
            1
        }
        with_store("enum-by-name", |_| {
            let provider = new_provider();
            let container = open_container(provider, b"Player");
            write_blobs(
                container,
                &[
                    (b"Save Game Data", b"a"),
                    (b"Save Game Header", b"b"),
                    (b"Other", b"c"),
                ],
            );
            let by_name: EnumByName = crate::hle::xgameruntime::method(&OBJECT, 19 * 8);
            let prefix = cstr(b"Save Game");
            let mut names: Vec<Vec<u8>> = Vec::new();
            assert_eq!(
                by_name(
                    &OBJECT,
                    container,
                    prefix.as_ptr(),
                    (&mut names as *mut Vec<Vec<u8>>).cast(),
                    Some(collect)
                ),
                S_OK
            );
            names.sort();
            assert_eq!(
                names,
                vec![b"Save Game Data".to_vec(), b"Save Game Header".to_vec()]
            );
        });
    }

    #[test]
    fn init_write_submit_read_back_through_the_files() {
        with_store("submit", |root| {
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

            let container = open_container(provider, b"slot1");

            write_blobs(container, &[(b"save.bin", b"hello")]);

            let dir = root
                .join("riptide-xgamesave")
                .join("local-user")
                .join("slot1");
            let written = std::fs::read(dir.join("save.bin")).expect("blob written");
            assert_eq!(written, b"hello");

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    type SubmitAsync = extern "system" fn(*const Object, usize, *mut AsyncBlock) -> HResult;
    type SubmitResult = extern "system" fn(*const Object, *mut AsyncBlock) -> HResult;

    fn slot_28() -> SubmitAsync {
        crate::hle::xgameruntime::method(&OBJECT, 28 * 8)
    }

    fn slot_29() -> SubmitResult {
        crate::hle::xgameruntime::method(&OBJECT, 29 * 8)
    }

    #[test]
    fn submit_update_async_commits_once_and_its_result_takes_it() {
        with_store("submit-async", |root| {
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
            let container = open_container(provider, b"slot-async");
            let mut update = 0usize;
            assert_eq!(
                save_create_update(std::ptr::null(), container, std::ptr::null(), &mut update),
                S_OK
            );
            let name = cstr(b"save.bin");
            assert_eq!(
                save_write(
                    std::ptr::null(),
                    update,
                    name.as_ptr(),
                    b"async".as_ptr(),
                    b"async".len()
                ),
                S_OK
            );

            // SAFETY: an all-zero block is what the title passes for a new call.
            let mut block: AsyncBlock = unsafe { std::mem::zeroed() };
            assert_eq!(slot_28()(&OBJECT, update, &mut block), S_OK);
            assert_eq!(
                crate::hle::xasync::XAsyncGetStatus(&mut block, true),
                S_OK,
                "the submit is already over before the title waits"
            );
            let mut size = usize::MAX;
            assert_eq!(
                crate::hle::xasync::XAsyncGetResultSize(&mut block, &mut size),
                S_OK
            );
            assert_eq!(size, 0, "the submit carries no result data");
            assert_eq!(slot_29()(&OBJECT, &mut block), S_OK);

            let dir = root
                .join("riptide-xgamesave")
                .join("local-user")
                .join("slot-async");
            let written = std::fs::read(dir.join("save.bin")).expect("blob written");
            assert_eq!(written, b"async");

            // The handle was consumed by the submit above.
            let mut second: AsyncBlock = unsafe { std::mem::zeroed() };
            assert_eq!(slot_28()(&OBJECT, update, &mut second), E_FAIL);
            assert_eq!(
                slot_28()(&OBJECT, update, std::ptr::null_mut()),
                E_POINTER,
                "a null block is refused before the update is touched"
            );
            assert_eq!(
                slot_29()(&OBJECT, std::ptr::null_mut()),
                crate::hle::xasync::E_INVALIDARG
            );

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    #[derive(Default)]
    struct ContainerStats {
        calls: u32,
        blob_count: u32,
        total_size: u64,
        last_modified_time: i64,
        needs_sync: u8,
    }

    extern "system" fn record_container(info: *const ContainerInfo, context: *mut c_void) -> u8 {
        // SAFETY: the provider passes a valid record for the call and the test
        // passes its own `ContainerStats` as the context.
        unsafe {
            let info = &*info;
            let stats = &mut *(context as *mut ContainerStats);
            stats.calls += 1;
            stats.blob_count = info.blob_count;
            stats.total_size = info.total_size;
            stats.last_modified_time = info.last_modified_time;
            stats.needs_sync = info.needs_sync;
        }
        1
    }

    fn set_blob_mtime(path: &Path, seconds: u64) {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("blob file opens for a timestamp change");
        file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .expect("blob file timestamp changes");
    }

    #[test]
    fn container_info_reports_two_blobs_and_the_newest_mtime() {
        with_store("container-info", |root| {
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
            let container = open_container(provider, b"slot-info");
            write_blobs(container, &[(b"alpha", b"first"), (b"beta", b"second!")]);

            // Distinct timestamps so the `max` selection is exercised: alpha is
            // older and beta is newer whatever order the directory yields.
            const OLDER_MTIME: u64 = 1_700_000_000;
            const NEWER_MTIME: u64 = 1_700_000_100;
            let dir = root
                .join("riptide-xgamesave")
                .join("local-user")
                .join("slot-info");
            set_blob_mtime(&dir.join("alpha"), OLDER_MTIME);
            set_blob_mtime(&dir.join("beta"), NEWER_MTIME);

            let mut stats = ContainerStats::default();
            assert_eq!(
                save_enum_containers(
                    std::ptr::null(),
                    provider,
                    (&mut stats as *mut ContainerStats).cast(),
                    Some(record_container),
                ),
                S_OK
            );
            assert_eq!(stats.calls, 1);
            assert_eq!(stats.blob_count, 2);
            assert_eq!(stats.total_size, (b"first".len() + b"second!".len()) as u64);
            assert_eq!(stats.last_modified_time, NEWER_MTIME as i64);
            assert_eq!(stats.needs_sync, 0);
            eprintln!(
                "container-info last_modified_time={}",
                stats.last_modified_time
            );

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    #[test]
    fn container_info_reports_zero_for_an_empty_container() {
        with_store("container-info-empty", |_root| {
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
            let container = open_container(provider, b"slot-info-empty");
            let name = cstr(b"slot-info-empty");
            let mut stats = ContainerStats::default();
            assert_eq!(
                save_container_info(
                    std::ptr::null(),
                    provider,
                    name.as_ptr(),
                    (&mut stats as *mut ContainerStats).cast(),
                    Some(record_container),
                ),
                S_OK
            );
            assert_eq!(stats.calls, 1);
            assert_eq!(stats.blob_count, 0);
            assert_eq!(stats.total_size, 0);
            assert_eq!(stats.last_modified_time, 0);
            assert_eq!(stats.needs_sync, 0);

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    const GUARD: u8 = 0xa5;

    fn guarded_storage(size: usize) -> (Vec<u8>, *mut u8) {
        let mut storage = vec![GUARD; size + 16];
        let base = unsafe { storage.as_mut_ptr().add(8) };
        (storage, base)
    }

    fn assert_guards(storage: &[u8], size: usize) {
        assert!(storage[..8].iter().all(|&byte| byte == GUARD));
        assert!(storage[8 + size..].iter().all(|&byte| byte == GUARD));
    }

    #[test]
    fn read_blob_data_round_trips_named_and_all_blobs() {
        with_store("read-round-trip", |_root| {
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
            let container = open_container(provider, b"slot20");
            // "Beta" sorts before "alpha" by byte, while NTFS enumerates
            // "alpha" first. Two named calls request both orders, so neither
            // the directory order nor the bytewise sort can satisfy both.
            write_blobs(
                container,
                &[(b"Beta", b"second"), (b"alpha", b"first-payload")],
            );

            let alpha = cstr(b"alpha");
            let beta = cstr(b"Beta");
            let names = [alpha.as_ptr(), beta.as_ptr()];
            let need = 2 * 24
                + (alpha.as_bytes().len() + 1)
                + b"first-payload".len()
                + (beta.as_bytes().len() + 1)
                + b"second".len();
            let (storage, base) = guarded_storage(need);
            let mut count = 2u32;
            let hr =
                unsafe { slot_20()(&OBJECT, container, names.as_ptr(), &mut count, need, base) };
            assert_eq!(hr, S_OK);
            assert_eq!(count, 2);
            assert_eq!(
                packed_entries(base, count),
                vec![
                    (b"alpha".to_vec(), b"first-payload".to_vec()),
                    (b"Beta".to_vec(), b"second".to_vec()),
                ]
            );
            assert_guards(&storage, need);

            let (reversed_storage, reversed_base) = guarded_storage(need);
            let reversed_names = [beta.as_ptr(), alpha.as_ptr()];
            let mut reversed_count = 2u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    reversed_names.as_ptr(),
                    &mut reversed_count,
                    need,
                    reversed_base,
                )
            };
            assert_eq!(hr, S_OK);
            assert_eq!(reversed_count, 2);
            assert_eq!(
                packed_entries(reversed_base, reversed_count),
                vec![
                    (b"Beta".to_vec(), b"second".to_vec()),
                    (b"alpha".to_vec(), b"first-payload".to_vec()),
                ]
            );
            assert_guards(&reversed_storage, need);

            let (all_storage, all_base) = guarded_storage(need);
            let mut all_count = 0u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    std::ptr::null(),
                    &mut all_count,
                    need,
                    all_base,
                )
            };
            assert_eq!(hr, S_OK);
            assert_eq!(all_count, 2);
            assert_eq!(
                packed_entries(all_base, all_count),
                vec![
                    (b"Beta".to_vec(), b"second".to_vec()),
                    (b"alpha".to_vec(), b"first-payload".to_vec()),
                ]
            );
            assert_guards(&all_storage, need);

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    #[test]
    fn read_blob_data_rejects_a_short_or_null_buffer() {
        with_store("read-short-buffer", |_root| {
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
            let container = open_container(provider, b"slot20");
            write_blobs(container, &[(b"alpha", b"first-payload")]);

            let alpha = cstr(b"alpha");
            let names = [alpha.as_ptr()];
            let need = 24 + (alpha.as_bytes().len() + 1) + b"first-payload".len();
            let (one_storage, one_base) = guarded_storage(1);
            let mut count = 1u32;
            let hr =
                unsafe { slot_20()(&OBJECT, container, names.as_ptr(), &mut count, 1, one_base) };
            assert_eq!(hr, 0x8083_0007_u32 as i32);
            assert_eq!(count, 1);
            assert_eq!(one_storage[8], GUARD);
            assert_guards(&one_storage, 1);

            let (storage, base) = guarded_storage(need - 1);
            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    names.as_ptr(),
                    &mut count,
                    need - 1,
                    base,
                )
            };
            assert_eq!(hr, 0x8083_0007_u32 as i32);
            assert_eq!(count, 1);
            assert_guards(&storage, need - 1);
            assert!(storage.iter().all(|&byte| byte == GUARD));

            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    names.as_ptr(),
                    &mut count,
                    need,
                    std::ptr::null_mut(),
                )
            };
            assert_eq!(hr, 0x8083_0007_u32 as i32);
            assert_eq!(count, 1);

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    #[test]
    fn read_blob_data_handles_empty_and_malformed_requests() {
        with_store("read-edge-cases", |_root| {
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
            let container = open_container(provider, b"slot20");
            write_blobs(container, &[(b"empty", b"")]);

            let empty = cstr(b"empty");
            let names = [empty.as_ptr()];
            let need = 24 + (empty.as_bytes().len() + 1);
            let (storage, base) = guarded_storage(need);
            let mut count = 1u32;
            let hr =
                unsafe { slot_20()(&OBJECT, container, names.as_ptr(), &mut count, need, base) };
            assert_eq!(hr, S_OK);
            assert_eq!(count, 1);
            assert_eq!(
                packed_entries(base, count),
                vec![(b"empty".to_vec(), Vec::new())]
            );
            assert_guards(&storage, need);
            // SAFETY: the entry and its pointers were written inside `base[..need]`.
            unsafe {
                let name_ptr = std::ptr::read_unaligned(base.cast::<*const c_char>());
                let size = std::ptr::read_unaligned(base.add(8).cast::<u32>());
                let data_ptr = std::ptr::read_unaligned(base.add(16).cast::<*const u8>());
                assert_eq!(size, 0);
                assert!(!name_ptr.is_null());
                assert!(name_ptr as usize >= base as usize);
                assert!((name_ptr as usize) < base as usize + need);
                assert_eq!(data_ptr as usize, base as usize + need);
            }

            let empty_container = open_container(provider, b"empty-container");
            let (empty_storage, empty_base) = guarded_storage(0);
            let mut count = 9u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    empty_container,
                    std::ptr::null(),
                    &mut count,
                    0,
                    empty_base,
                )
            };
            assert_eq!(hr, S_OK);
            assert_eq!(count, 0);
            assert!(empty_storage.iter().all(|&byte| byte == GUARD));

            let (error_storage, error_base) = guarded_storage(need);
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    names.as_ptr(),
                    std::ptr::null_mut(),
                    need,
                    error_base,
                )
            };
            assert_eq!(hr, E_POINTER);

            let null_names = [std::ptr::null()];
            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    null_names.as_ptr(),
                    &mut count,
                    need,
                    error_base,
                )
            };
            assert_eq!(hr, E_POINTER);
            assert_eq!(count, 1);

            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    provider,
                    names.as_ptr(),
                    &mut count,
                    need,
                    error_base,
                )
            };
            assert_eq!(hr, E_FAIL);
            assert_eq!(count, 1);
            assert!(error_storage.iter().all(|&byte| byte == GUARD));

            save_close_container(std::ptr::null(), empty_container);
            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }

    #[test]
    fn read_blob_data_reports_an_unknown_blob() {
        with_store("read-unknown", |_root| {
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
            let container = open_container(provider, b"slot20");
            write_blobs(container, &[(b"alpha", b"first-payload")]);

            let missing = cstr(b"missing");
            let names = [missing.as_ptr()];
            let mut storage = vec![0u64; 64];
            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    names.as_ptr(),
                    &mut count,
                    storage.len() * 8,
                    storage.as_mut_ptr().cast::<u8>(),
                )
            };
            assert_eq!(hr, 0x8083_0008_u32 as i32);
            assert_eq!(count, 1);

            let (short_storage, short_base) = guarded_storage(1);
            let mut count = 1u32;
            let hr = unsafe {
                slot_20()(
                    &OBJECT,
                    container,
                    names.as_ptr(),
                    &mut count,
                    1,
                    short_base,
                )
            };
            assert_eq!(hr, 0x8083_0008_u32 as i32);
            assert_eq!(count, 1);
            assert!(short_storage.iter().all(|&byte| byte == GUARD));

            save_close_container(std::ptr::null(), container);
            save_close_provider(std::ptr::null(), provider);
        });
    }
}
