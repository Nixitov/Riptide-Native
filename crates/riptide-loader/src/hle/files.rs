//! Path-taking file APIs, logged and forwarded to the host.
//!
//! G: and T: are per-process DOS devices (ADR 0011), so the host resolves them; this
//! layer does not rewrite paths. It logs the first use of each `(api, path)` with the
//! caller's module+RVA, which is how the failing `appdata0.rpf` root is traced.
//!
//! Only the path-taking calls the title imports are wrapped. Non-path calls
//! (`ReadFile`, `WriteFile`, …) stay on the host.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW as HostCreateDirectoryW, CreateFileW as HostCreateFileW,
    DeleteFileW as HostDeleteFileW, FindFirstFileW as HostFindFirstFileW,
    GetFileAttributesExW as HostGetFileAttributesExW, GetFileAttributesW as HostGetFileAttributesW,
    GetFileExInfoStandard, MoveFileExW as HostMoveFileExW, ReadFile as HostReadFile,
    WIN32_FILE_ATTRIBUTE_DATA, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

use super::text::{MAX_TEXT_UNITS, wide_text};
use super::{HleExport, HleModule};

/// Logs a path once per API and string, with the caller.
fn note(api: &'static str, path: &str) {
    static SEEN: OnceLock<Mutex<HashSet<(&'static str, String)>>> = OnceLock::new();
    let first = SEEN
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert((api, path.to_owned()));
    if first {
        let caller = crate::thunks::caller();
        let from = if crate::boot::describe(caller).starts_with("0x") {
            "unknown".to_string()
        } else {
            crate::boot::describe(caller)
        };
        eprintln!("TITLE-PATH {api} {path:?} from {from}");
        tracing::info!(api, path, from = %from, "TITLE-PATH");
    }
}

/// A crash dump opens once, right after the title catches a fatal throw. The
/// stack under it names the catch handler, which the throw alone cannot.
fn dump_backtrace(tag: &str) {
    let mut frames = [std::ptr::null_mut(); 20];
    // SAFETY: twenty frames into our own stack; the array has room.
    let captured = unsafe {
        RtlCaptureStackBackTrace(
            0,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    for (index, frame) in frames.iter().take(captured as usize).enumerate() {
        let address = *frame as usize;
        let text = crate::eh::module_of(address)
            .map(|module| module.describe())
            .unwrap_or_else(|| format!("{address:#x}"));
        eprintln!("{tag} frame {index} {text}");
    }
}

extern "system" fn create_file_w(
    name: *const u16,
    access: u32,
    share: u32,
    security: *const c_void,
    disposition: u32,
    flags: u32,
    template: *mut c_void,
) -> *mut c_void {
    let path = if name.is_null() {
        None
    } else {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return std::ptr::null_mut();
        };
        if path.to_ascii_lowercase().ends_with(".dmp") {
            dump_backtrace("DUMP-WRITE");
        }
        note("CreateFileW", &path);
        Some(path)
    };
    // SAFETY: the title's own arguments, forwarded unchanged.
    let handle = unsafe {
        HostCreateFileW(
            name,
            access,
            share,
            security.cast(),
            disposition,
            flags,
            template,
        )
    };
    if let Some(path) = path
        && !handle.is_null()
        && handle != INVALID_HANDLE_VALUE
    {
        open_paths()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(handle as usize, path);
    }
    handle
}

fn open_paths() -> &'static Mutex<HashMap<usize, String>> {
    static PATHS: OnceLock<Mutex<HashMap<usize, String>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `RIPTIDE_CONTENT_TRACE=1`: log the title's plain `ReadFile` bytes per path,
/// so a world load that bypasses DStorage is visible.
fn plain_trace() -> bool {
    std::env::var_os("RIPTIDE_CONTENT_TRACE").is_some()
}

extern "system" fn read_file(
    handle: *mut c_void,
    buffer: *mut c_void,
    count: u32,
    read_out: *mut u32,
    overlapped: *mut c_void,
) -> i32 {
    // The kernel writes the data, the byte count and the OVERLAPPED fields
    // without a user-mode fault, so a lazily reserved page would fail inside
    // the call. Commit each title buffer before forwarding.
    super::xmem::host_write_buffer("ReadFile.buffer", buffer as u64, u64::from(count));
    super::xmem::host_write_buffer("ReadFile.bytes", read_out as u64, 4);
    super::xmem::host_write_buffer(
        "ReadFile.overlapped",
        overlapped as u64,
        std::mem::size_of::<windows_sys::Win32::System::IO::OVERLAPPED>() as u64,
    );
    // SAFETY: the title's own arguments, forwarded unchanged.
    let result = unsafe { HostReadFile(handle, buffer.cast(), count, read_out, overlapped.cast()) };
    if result != 0 && plain_trace() && !read_out.is_null() {
        // SAFETY: a successful ReadFile wrote the byte count.
        let bytes = unsafe { *read_out } as u64;
        if bytes > 0 {
            let path = open_paths()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&(handle as usize))
                .cloned()
                .unwrap_or_else(|| "<unknown>".to_owned());
            eprintln!("PLAIN-READ path={path:?} bytes={bytes}");
            crate::hle::census::note_last_read();
        }
    }
    result
}

extern "system" fn get_file_attributes_w(name: *const u16) -> u32 {
    if !name.is_null() {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return u32::MAX;
        };
        note("GetFileAttributesW", &path);
    }
    // SAFETY: the title's own argument, forwarded unchanged.
    unsafe { HostGetFileAttributesW(name) }
}

extern "system" fn get_file_attributes_ex_w(
    name: *const u16,
    level: i32,
    information: *mut c_void,
) -> i32 {
    if !name.is_null() {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return 0;
        };
        note("GetFileAttributesExW", &path);
    }
    if level == GetFileExInfoStandard {
        super::xmem::host_write_buffer(
            "GetFileAttributesExW",
            information as u64,
            std::mem::size_of::<WIN32_FILE_ATTRIBUTE_DATA>() as u64,
        );
    }
    // SAFETY: the title's own arguments, forwarded unchanged.
    unsafe { HostGetFileAttributesExW(name, level, information) }
}

extern "system" fn find_first_file_w(name: *const u16, data: *mut c_void) -> *mut c_void {
    if !name.is_null() {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return std::ptr::null_mut();
        };
        note("FindFirstFileW", &path);
    }
    super::xmem::host_write_buffer(
        "FindFirstFileW",
        data as u64,
        std::mem::size_of::<WIN32_FIND_DATAW>() as u64,
    );
    // SAFETY: the title's own arguments, forwarded unchanged.
    unsafe { HostFindFirstFileW(name, data.cast()) }
}

extern "system" fn create_directory_w(name: *const u16, security: *const c_void) -> i32 {
    if !name.is_null() {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return 0;
        };
        note("CreateDirectoryW", &path);
    }
    // SAFETY: the title's own arguments, forwarded unchanged.
    unsafe { HostCreateDirectoryW(name, security.cast()) }
}

extern "system" fn delete_file_w(name: *const u16) -> i32 {
    if !name.is_null() {
        // SAFETY: checked non-null; the helper caps the NUL walk.
        let Some(path) = (unsafe { wide_text(name, MAX_TEXT_UNITS) }) else {
            return 0;
        };
        note("DeleteFileW", &path);
    }
    // SAFETY: the title's own argument, forwarded unchanged.
    unsafe { HostDeleteFileW(name) }
}

extern "system" fn move_file_ex_w(from: *const u16, to: *const u16, flags: u32) -> i32 {
    if !from.is_null() {
        // SAFETY: checked non-null; the helper caps each NUL walk.
        let Some(from_text) = (unsafe { wide_text(from, MAX_TEXT_UNITS) }) else {
            return 0;
        };
        let to_text = if to.is_null() {
            String::new()
        } else {
            let Some(text) = (unsafe { wide_text(to, MAX_TEXT_UNITS) }) else {
                return 0;
            };
            text
        };
        note("MoveFileExW", &format!("{from_text} -> {to_text}"));
    }
    // SAFETY: the title's own arguments, forwarded unchanged.
    unsafe { HostMoveFileExW(from, to, flags) }
}

pub fn module() -> HleModule {
    HleModule {
        dlls: &[
            "api-ms-win-core-file-l1-1-0.dll",
            "api-ms-win-core-file-l2-1-0.dll",
            "kernel32.dll",
        ],
        exports: vec![
            HleExport {
                name: "CreateFileW",
                address: create_file_w as *const () as usize,
            },
            HleExport {
                name: "ReadFile",
                address: read_file as *const () as usize,
            },
            HleExport {
                name: "GetFileAttributesW",
                address: get_file_attributes_w as *const () as usize,
            },
            HleExport {
                name: "GetFileAttributesExW",
                address: get_file_attributes_ex_w as *const () as usize,
            },
            HleExport {
                name: "FindFirstFileW",
                address: find_first_file_w as *const () as usize,
            },
            HleExport {
                name: "CreateDirectoryW",
                address: create_directory_w as *const () as usize,
            },
            HleExport {
                name: "DeleteFileW",
                address: delete_file_w as *const () as usize,
            },
            HleExport {
                name: "MoveFileExW",
                address: move_file_ex_w as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
        GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileExInfoStandard, INVALID_FILE_ATTRIBUTES, WIN32_FILE_ATTRIBUTE_DATA,
        WIN32_FIND_DATAW,
    };

    static NEXT_ROOT: AtomicU32 = AtomicU32::new(0);

    /// A fresh directory under the system temp root, removed when the test ends.
    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(label: &str) -> Self {
            let serial = NEXT_ROOT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "riptide-hle-files-{}-{label}-{serial}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temp host root");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// The NUL-terminated UTF-16 form the exports take.
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn last_error() -> u32 {
        // SAFETY: reads this thread's last error.
        unsafe { GetLastError() }
    }

    fn error_text(error: u32) -> String {
        std::io::Error::from_raw_os_error(error as i32).to_string()
    }

    /// Creates `name` under `root` through the export and closes the handle.
    fn create_file(root: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        let wide_path = wide(&path);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let handle = create_file_w(
            wide_path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        assert_ne!(
            handle,
            INVALID_HANDLE_VALUE,
            "CreateFileW failed for {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        );
        // SAFETY: `handle` is a valid handle returned above.
        let _ = unsafe { CloseHandle(handle) };
        assert!(path.is_file(), "{} was not created", path.display());
        path
    }

    #[test]
    fn all_path_exports_have_claims() {
        let module = module();
        assert_eq!(module.exports.len(), 8);
        for export in &module.exports {
            assert!(
                crate::bind::claim(export.name).is_some(),
                "{} has no claim",
                export.name
            );
        }
    }

    #[test]
    fn create_file_w_creates_a_file_under_the_host_root() {
        let root = TempRoot::new("create-file");
        let path = create_file(root.path(), "created.bin");
        assert_eq!(
            std::fs::metadata(path)
                .expect("created file metadata")
                .len(),
            0
        );
    }

    #[test]
    fn get_file_attributes_w_reads_a_file_under_the_host_root() {
        let root = TempRoot::new("attributes-present");
        let path = create_file(root.path(), "present.bin");
        let wide_path = wide(&path);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let attributes = get_file_attributes_w(wide_path.as_ptr());
        assert_ne!(
            attributes,
            INVALID_FILE_ATTRIBUTES,
            "{}: {}",
            path.display(),
            error_text(last_error())
        );
    }

    #[test]
    fn get_file_attributes_w_reports_a_missing_file_as_an_error() {
        let root = TempRoot::new("attributes-missing");
        let path = root.path().join("missing.bin");
        let wide_path = wide(&path);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let attributes = get_file_attributes_w(wide_path.as_ptr());
        let error = last_error();
        assert_eq!(attributes, INVALID_FILE_ATTRIBUTES);
        assert_eq!(error, ERROR_FILE_NOT_FOUND, "{}", error_text(error));
    }

    #[test]
    fn get_file_attributes_ex_w_reads_a_file_under_the_host_root() {
        let root = TempRoot::new("attributes-ex-present");
        let path = create_file(root.path(), "present.bin");
        let wide_path = wide(&path);
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        // SAFETY: the path is NUL-terminated and `data` is writable.
        let result = get_file_attributes_ex_w(
            wide_path.as_ptr(),
            GetFileExInfoStandard,
            (&mut data as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
        );
        assert_ne!(
            result,
            0,
            "{}: {}",
            path.display(),
            error_text(last_error())
        );
        assert_ne!(data.dwFileAttributes, 0);
    }

    #[test]
    fn get_file_attributes_ex_w_reports_a_missing_file_as_an_error() {
        let root = TempRoot::new("attributes-ex-missing");
        let path = root.path().join("missing.bin");
        let wide_path = wide(&path);
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        // SAFETY: the path is NUL-terminated and `data` is writable.
        let result = get_file_attributes_ex_w(
            wide_path.as_ptr(),
            GetFileExInfoStandard,
            (&mut data as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
        );
        let error = last_error();
        assert_eq!(result, 0);
        assert_eq!(error, ERROR_FILE_NOT_FOUND, "{}", error_text(error));
    }

    #[test]
    fn find_first_file_w_reports_no_match_as_an_error() {
        let root = TempRoot::new("find-first");
        let path = root.path().join("absent-*.bin");
        let wide_path = wide(&path);
        let mut data = std::mem::MaybeUninit::<WIN32_FIND_DATAW>::uninit();
        // SAFETY: the path is NUL-terminated and `data` is writable.
        let handle = find_first_file_w(wide_path.as_ptr(), data.as_mut_ptr().cast());
        let error = last_error();
        assert_eq!(handle, INVALID_HANDLE_VALUE);
        assert_eq!(error, ERROR_FILE_NOT_FOUND, "{}", error_text(error));
    }

    #[test]
    fn create_directory_w_creates_under_the_host_root_and_is_idempotent() {
        let root = TempRoot::new("create-directory");
        let path = root.path().join("nested");
        let wide_path = wide(&path);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let first = create_directory_w(wide_path.as_ptr(), std::ptr::null());
        assert_ne!(first, 0, "{}: {}", path.display(), error_text(last_error()));
        assert!(path.is_dir());
        // SAFETY: the path is NUL-terminated and outlives the call.
        let second = create_directory_w(wide_path.as_ptr(), std::ptr::null());
        let error = last_error();
        assert_eq!(second, 0);
        assert_eq!(error, ERROR_ALREADY_EXISTS, "{}", error_text(error));
        assert!(path.is_dir());
    }

    #[test]
    fn delete_file_w_removes_a_file_under_the_host_root() {
        let root = TempRoot::new("delete-file");
        let path = create_file(root.path(), "delete.bin");
        let wide_path = wide(&path);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let result = delete_file_w(wide_path.as_ptr());
        assert_ne!(
            result,
            0,
            "{}: {}",
            path.display(),
            error_text(last_error())
        );
        assert!(!path.exists());
    }

    #[test]
    fn delete_file_w_reports_an_invalid_path_without_touching_the_file() {
        let root = TempRoot::new("delete-invalid");
        let path = create_file(root.path(), "keep.bin");
        let mut wide_path = wide(&path);
        wide_path.pop();
        wide_path.push(u16::from(b'\\'));
        wide_path.push(0);
        // SAFETY: the path is NUL-terminated and outlives the call.
        let result = delete_file_w(wide_path.as_ptr());
        let error = last_error();
        assert_eq!(result, 0);
        assert_ne!(error, 0);
        assert!(path.is_file(), "a refused delete changed the host file");
    }

    #[test]
    fn move_file_ex_w_moves_a_file_under_the_host_root() {
        let root = TempRoot::new("move-file");
        let from = create_file(root.path(), "from.bin");
        let to = root.path().join("to.bin");
        let wide_from = wide(&from);
        let wide_to = wide(&to);
        // SAFETY: both paths are NUL-terminated and outlive the call.
        let result = move_file_ex_w(wide_from.as_ptr(), wide_to.as_ptr(), 0);
        assert_ne!(
            result,
            0,
            "{}: {}",
            from.display(),
            error_text(last_error())
        );
        assert!(!from.exists());
        assert!(to.is_file());
    }

    #[test]
    fn move_file_ex_w_reports_a_missing_destination_directory_without_moving_the_file() {
        let root = TempRoot::new("move-missing");
        let from = create_file(root.path(), "from.bin");
        let to = root.path().join("missing-dir").join("to.bin");
        let wide_from = wide(&from);
        let wide_to = wide(&to);
        // SAFETY: both paths are NUL-terminated and outlive the call.
        let result = move_file_ex_w(wide_from.as_ptr(), wide_to.as_ptr(), 0);
        let error = last_error();
        assert_eq!(result, 0);
        assert_eq!(error, ERROR_PATH_NOT_FOUND, "{}", error_text(error));
        assert!(from.is_file(), "a refused move changed the source");
        assert!(!to.exists());
    }
}
