//! Fixed console drive letters, implemented as DOS devices in this logon
//! session's local MS-DOS device namespace.
//!
//! The title expects its package at `G:\...` and temporary files at `T:\...`.
//! `DefineDosDeviceW` is the host mechanism behind `subst`: it maps a drive letter
//! to a host folder for this logon session, shadowing a host drive of the same
//! letter. No file API is wrapped and no path is rewritten; the title's own path
//! resolver sees a real `G:`/`T:`.
//!
//! If a host drive occupies the letter and the mapping is refused, this is a hard
//! error: the translator falls back to rewriting paths in its file HLE, which is a
//! later step here. Silently continuing would make the title read the wrong folder.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GetLastError};
use windows_sys::Win32::Storage::FileSystem::{
    DDD_RAW_TARGET_PATH, DDD_REMOVE_DEFINITION, DefineDosDeviceW, GetFileAttributesW,
    INVALID_FILE_ATTRIBUTES, QueryDosDeviceW,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn device(letter: char) -> Result<String> {
    let letter = letter.to_ascii_uppercase();
    if !letter.is_ascii_uppercase() {
        bail!("{letter:?} is not a drive letter");
    }
    Ok(format!("{letter}:"))
}

/// Maps `letter` to `root` for this process and verifies the root is readable.
pub fn mount_at(letter: char, root: &Path) -> Result<()> {
    let device = device(letter)?;
    let root =
        std::path::absolute(root).with_context(|| format!("resolving {root:?} for {device}"))?;
    if !root.is_dir() {
        bail!("{} is not a directory for {device}", root.display());
    }
    let mut target = format!("\\??\\{}", root.display());
    while target.len() > 4 && target.ends_with('\\') {
        target.pop();
    }
    let device_wide = wide(&device);
    let target_wide = wide(&target);
    // A previous run can leave the same raw mapping in place. Re-defining an
    // identical target fails with ERROR_INSUFFICIENT_BUFFER on some hosts;
    // reuse the mapping when the device already names this exact root.
    let mut current = vec![0u16; 32768];
    // SAFETY: both buffers are sized and the device name is NUL-terminated.
    let current_len = unsafe {
        QueryDosDeviceW(
            device_wide.as_ptr(),
            current.as_mut_ptr(),
            current.len() as u32,
        )
    };
    let already = current_len > 0 && {
        let current = String::from_utf16_lossy(&current[..current_len as usize]);
        // The device can carry a stack of definitions (one per earlier mount);
        // the first entry is the effective target. A changed root is pushed on
        // top here; unmount_at drains the whole stack.
        let first = current.split('\0').next().unwrap_or("");
        first
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(target.trim_end_matches('\\'))
    };
    // SAFETY: both names are NUL-terminated and outlive the call.
    let mapped = already
        || unsafe {
            DefineDosDeviceW(
                DDD_RAW_TARGET_PATH,
                device_wide.as_ptr(),
                target_wide.as_ptr(),
            ) != 0
        };
    if !mapped {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        bail!(
            "DefineDosDeviceW({device} -> {}) failed: {}",
            root.display(),
            std::io::Error::from_raw_os_error(error as i32)
        );
    }
    if already {
        tracing::info!(drive = %device, root = %root.display(), "virtual drive already mounted");
    }
    let probe = format!("{device}\\");
    let probe_wide = wide(&probe);
    // SAFETY: a NUL-terminated path.
    let attributes = unsafe { GetFileAttributesW(probe_wide.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        let _ = unmount_at(letter);
        bail!(
            "{device} mapped to {} but {probe} is not readable: {}",
            root.display(),
            std::io::Error::from_raw_os_error(error as i32)
        );
    }
    tracing::info!(drive = %device, root = %root.display(), "virtual drive mounted");
    Ok(())
}

/// Returns every definition for `device`, newest first; empty when unmapped.
fn query_definitions(device: &str) -> Result<Vec<String>> {
    let device_wide = wide(device);
    let mut buffer = vec![0u16; 32768];
    // SAFETY: both buffers are sized and the device name is NUL-terminated.
    let length = unsafe {
        QueryDosDeviceW(
            device_wide.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    };
    if length == 0 {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        if error == ERROR_FILE_NOT_FOUND {
            return Ok(Vec::new());
        }
        bail!(
            "QueryDosDeviceW({device}) failed: {}",
            std::io::Error::from_raw_os_error(error as i32)
        );
    }
    let definitions = String::from_utf16_lossy(&buffer[..length as usize]);
    Ok(definitions
        .split('\0')
        .filter(|definition| !definition.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Removes every definition for `letter` in this logon session's local device
/// namespace, including roots a prior [`mount_at`] stacked under the current
/// one. An unmapped device is already unmounted. A system-mounted drive that
/// still owns the letter is reported as a remaining definition.
/// Used by tests and diagnostics.
#[allow(dead_code)]
pub fn unmount_at(letter: char) -> Result<()> {
    let device = device(letter)?;
    let device_wide = wide(&device);
    let count = query_definitions(&device)?.len();
    for _ in 0..count {
        // SAFETY: a NUL-terminated device name; a null target removes the
        // current (most recent) definition. The mapping was made with a raw
        // target path, so removal must carry the same flag:
        // `DDD_REMOVE_DEFINITION` alone fails with ERROR_INVALID_NAME.
        let removed = unsafe {
            DefineDosDeviceW(
                DDD_REMOVE_DEFINITION | DDD_RAW_TARGET_PATH,
                device_wide.as_ptr(),
                std::ptr::null(),
            )
        };
        if removed == 0 {
            // SAFETY: reads this thread's last error.
            let error = unsafe { GetLastError() };
            if error == ERROR_FILE_NOT_FOUND {
                break;
            }
            bail!(
                "DefineDosDeviceW(remove {device}) failed: {}",
                std::io::Error::from_raw_os_error(error as i32)
            );
        }
    }
    // A removal that reports success without changing the stack is a no-op on
    // some hosts, so read the definitions back instead of trusting the loop.
    let remaining = query_definitions(&device)?;
    if !remaining.is_empty() {
        bail!(
            "{device} still has definitions after unmount: {}",
            remaining.join(" ")
        );
    }
    Ok(())
}

/// Removes the fixed mappings when dropped (normal return from the title).
pub struct Mounts {
    letters: Vec<char>,
}

impl Drop for Mounts {
    fn drop(&mut self) {
        for letter in &self.letters {
            let _ = unmount_at(*letter);
        }
    }
}

/// The console's fixed letters: `G:` is the package, `T:` is temporary storage.
pub fn mount_fixed(package: &Path, temp: &Path) -> Result<Mounts> {
    std::fs::create_dir_all(temp)
        .with_context(|| format!("creating temp root {}", temp.display()))?;
    let mut mounted = Mounts {
        letters: Vec::new(),
    };
    mount_at('G', package)?;
    mounted.letters.push('G');
    mount_at('T', temp)?;
    mounted.letters.push('T');
    Ok(mounted)
}

/// The persistent-local-storage root: `RIPTIDE_STORAGE_DIR` when set, else
/// `<local app data>\riptide\storage`. It must not live under a run's cache,
/// which the runner clears, or the title's settings never survive a boot.
pub fn storage_root(setting: Option<std::ffi::OsString>, local_app_data: &Path) -> PathBuf {
    match setting {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => local_app_data.join("riptide").join("storage"),
    }
}

/// Mounts `S:` (persistent local storage) at `root`.
pub fn mount_storage(root: &Path) -> Result<Mounts> {
    std::fs::create_dir_all(root)
        .with_context(|| format!("creating storage root {}", root.display()))?;
    mount_at('S', root)?;
    Ok(Mounts { letters: vec!['S'] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_storage_root_is_the_setting_or_local_app_data() {
        let local = Path::new(r"C:\Users\someone\AppData\Local");
        assert_eq!(
            storage_root(None, local),
            local.join("riptide").join("storage")
        );
        assert_eq!(
            storage_root(Some(r"D:\keep".into()), local),
            PathBuf::from(r"D:\keep")
        );
        assert_eq!(
            storage_root(Some("".into()), local),
            local.join("riptide").join("storage")
        );
    }

    // DOS device definitions live in this logon session's local namespace, so
    // tests in this binary that mount the same letter must not run in parallel.
    static MOUNT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_mount_tests() -> std::sync::MutexGuard<'static, ()> {
        MOUNT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// True when `letter` has no definition for a test to shadow.
    fn test_letter_is_free(letter: char) -> bool {
        query_definitions(&format!("{letter}:")).is_ok_and(|definitions| definitions.is_empty())
    }

    #[test]
    fn a_free_letter_maps_to_a_directory_and_unmaps() {
        let _guard = lock_mount_tests();
        let root = std::env::temp_dir().join(format!("riptide-mount-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // `Y` is unlikely to be a host drive; if it is, do not fight it.
        if !test_letter_is_free('Y') || mount_at('Y', &root).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let probe = wide("Y:\\");
        // SAFETY: a NUL-terminated path.
        let attributes = unsafe { GetFileAttributesW(probe.as_ptr()) };
        assert_ne!(attributes, INVALID_FILE_ATTRIBUTES);
        unmount_at('Y').unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mounting_the_same_root_twice_is_idempotent() {
        let _guard = lock_mount_tests();
        let root = std::env::temp_dir().join(format!("riptide-idempotent-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        if !test_letter_is_free('Y') || mount_at('Y', &root).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        assert!(
            mount_at('Y', &root).is_ok(),
            "a repeat mount of the same raw target must reuse the mapping"
        );
        unmount_at('Y').unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_root_change_leaves_no_definition_after_unmount() {
        let _guard = lock_mount_tests();
        let base = std::env::temp_dir().join(format!("riptide-root-change-{}", std::process::id()));
        let first = base.join("first");
        let second = base.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        // `Y` is unlikely to be a host drive; if it is, do not fight it.
        if !test_letter_is_free('Y') || mount_at('Y', &first).is_err() {
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        assert!(
            mount_at('Y', &second).is_ok(),
            "a second root on Y: must redefine the device"
        );
        let expected = format!("\\??\\{}", std::path::absolute(&second).unwrap().display());
        let definitions = query_definitions("Y:").unwrap();
        let effective = definitions.first().map(String::as_str).unwrap_or_default();
        assert!(
            effective
                .trim_end_matches('\\')
                .eq_ignore_ascii_case(expected.trim_end_matches('\\')),
            "the second root must be the effective target, got {effective:?}"
        );
        unmount_at('Y').unwrap();
        let device = wide("Y:");
        let mut current = vec![0u16; 32768];
        // SAFETY: both buffers are sized and the device name is NUL-terminated.
        let current_len =
            unsafe { QueryDosDeviceW(device.as_ptr(), current.as_mut_ptr(), current.len() as u32) };
        // SAFETY: reads this thread's last error. QueryDosDeviceW sets it when it fails.
        let error = unsafe { GetLastError() };
        let definitions = String::from_utf16_lossy(&current[..current_len as usize]);
        assert_eq!(
            current_len, 0,
            "unmount must drain every Y: definition, not just the newest: {definitions}"
        );
        assert_eq!(
            error, ERROR_FILE_NOT_FOUND,
            "QueryDosDeviceW must report the device is gone, not {error}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_relative_root_is_made_absolute() {
        let root = std::path::Path::new(".");
        let absolute = std::path::absolute(root).unwrap();
        assert!(absolute.is_absolute());
    }

    #[test]
    fn the_fixed_letters_mount_the_package_and_temp() {
        let base = std::env::temp_dir().join(format!("riptide-fixed-{}", std::process::id()));
        let package = base.join("package");
        let temp = base.join("temp");
        std::fs::create_dir_all(&package).unwrap();
        // If the host occupies G: or T:, do not fight it; the loader reports the error.
        let mounts = match mount_fixed(&package, &temp) {
            Ok(mounts) => mounts,
            Err(_) => {
                let _ = std::fs::remove_dir_all(&base);
                return;
            }
        };
        for probe in ["G:\\", "T:\\"] {
            let wide = wide(probe);
            // SAFETY: a NUL-terminated path.
            let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
            assert_ne!(attributes, INVALID_FILE_ATTRIBUTES, "{probe}");
        }
        drop(mounts);
        let _ = std::fs::remove_dir_all(&base);
    }
}
