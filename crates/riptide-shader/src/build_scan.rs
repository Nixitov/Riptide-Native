//! Source-file scan shared by `build.rs` and its regression tests.
//!
//! `build.rs` mounts this module with `#[path = "src/build_scan.rs"]`; `lib.rs`
//! compiles it only under `cfg(test)`, so the scan's failure path is testable.
//! The fingerprint itself stays in `build.rs`.

use std::io;
use std::path::{Path, PathBuf};

/// The build script's named message for a source it cannot read.
pub(crate) fn read_error(path: &Path, error: &io::Error) -> String {
    format!("SHADER-SOURCES: cannot read {}: {error}", path.display())
}

/// Collects every `.rs` file under `dir`, failing when the tree is unreadable
/// or holds no Rust source at all.
pub(crate) fn sources(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    collect(dir, &mut out)?;
    if out.is_empty() {
        return Err(format!(
            "SHADER-SOURCES: no Rust sources under {}",
            dir.display()
        ));
    }
    Ok(out)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| read_error(dir, &e))?;
    for entry in entries {
        let entry = entry.map_err(|e| read_error(dir, &e))?;
        let path = entry.path();
        let meta = std::fs::metadata(&path).map_err(|e| read_error(&path, &e))?;
        if meta.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Normalize line endings so a CRLF checkout and an LF checkout of the same
/// commit hash the same. `\r\n` and a lone `\r` become `\n`; every other byte
/// is unchanged.
pub(crate) fn normalize_line_endings(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push(b'\n');
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 1;
            }
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn line_endings_do_not_change_the_fingerprint_bytes() {
        let crlf = b"a\r\nb\r\n";
        let lf = b"a\nb\n";
        assert_eq!(normalize_line_endings(crlf), lf);
        assert_eq!(normalize_line_endings(lf), lf);
        // A lone CR is also a line ending.
        assert_eq!(normalize_line_endings(b"a\rb"), b"a\nb");
        // Every other byte, including NUL and non-UTF-8, is unchanged.
        assert_eq!(normalize_line_endings(b"a\r\nb\x00\xff"), b"a\nb\x00\xff");
    }

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "riptide-shader-build-scan-{}-{}-{label}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn an_absent_source_directory_is_a_named_error() {
        let root = temp_dir("absent");
        let missing = root.join("missing");
        let error = sources(&missing).unwrap_err();
        assert!(error.starts_with("SHADER-SOURCES: cannot read "), "{error}");
        assert!(error.contains(&missing.display().to_string()), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_empty_source_directory_is_a_named_error() {
        let root = temp_dir("empty");
        let error = sources(&root).unwrap_err();
        assert_eq!(
            error,
            format!("SHADER-SOURCES: no Rust sources under {}", root.display())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_read_error_names_the_path_and_the_os_error() {
        let error = read_error(
            Path::new("missing.rs"),
            &std::io::Error::from_raw_os_error(2),
        );
        assert!(
            error.starts_with("SHADER-SOURCES: cannot read missing.rs: "),
            "{error}"
        );
        assert!(error.ends_with("(os error 2)"), "{error}");
    }

    #[test]
    fn finds_nested_rust_sources_and_ignores_other_files() {
        let root = temp_dir("nested");
        std::fs::create_dir_all(root.join("emit")).unwrap();
        std::fs::write(root.join("lib.rs"), "// lib\n").unwrap();
        std::fs::write(root.join("emit/mod.rs"), "// emit\n").unwrap();
        std::fs::write(root.join("README.md"), "// not a source\n").unwrap();
        let mut out = sources(&root).unwrap();
        out.sort();
        assert_eq!(out, vec![root.join("emit/mod.rs"), root.join("lib.rs")]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
