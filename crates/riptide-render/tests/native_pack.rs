use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{fs, process};

use riptide_shader::HwStage;

// A synthetic compute container (DXBC + DXIL/XDAT/XBCH/FSSM, `s_nop; s_endpgm`)
// that the native front end translates and the verifier accepts. It is not
// game data: the test builds it so the merge can run offline.
const CONTAINER_A: &[u8] = &[
    0x44, 0x58, 0x42, 0x43, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xdf, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x24, 0x00, 0x00, 0x00, 0x44, 0x58, 0x49, 0x4c, 0xb3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x58, 0x44, 0x41, 0x54, 0x01, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00,
    0x0d, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00, 0x00, 0x83, 0x00, 0x00, 0x00, 0x58, 0x42, 0x43, 0x48,
    0x03, 0x00, 0x00, 0x00, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x0e, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x78, 0x9c, 0x73, 0x0b, 0x0e, 0xf6, 0x65, 0x64, 0x64, 0x60, 0xd8, 0xc0,
    0xc7, 0x00, 0x06, 0x6c, 0x10, 0x8a, 0xe1, 0xfd, 0xbe, 0xb5, 0xf7, 0x48, 0xc1, 0x0c, 0x68, 0x00,
    0x97, 0x78, 0x06, 0x94, 0x5e, 0x01, 0xb5, 0x8f, 0x83, 0x81, 0x3a, 0x40, 0x86, 0xe1, 0x03, 0x23,
    0x95, 0x8c, 0x1a, 0x05, 0x0c, 0x0c, 0x0c, 0xff, 0xff, 0xff, 0xff, 0x3f, 0xd0, 0x6e, 0x18, 0x05,
    0xa8, 0x60, 0x34, 0x4e, 0x06, 0x1f, 0x18, 0x8d, 0x93, 0xc1, 0x07, 0x46, 0xe3, 0x64, 0xf0, 0x81,
    0xd1, 0x38, 0x19, 0x7c, 0x60, 0x34, 0x4e, 0x06, 0x1f, 0x18, 0x8d, 0x93, 0xc1, 0x07, 0x46, 0xe3,
    0x84, 0x61, 0x10, 0x82, 0x86, 0xfd, 0x0c, 0x0c, 0x8d, 0xfb, 0x01, 0x2e, 0xe1, 0x53, 0xa2,
];

// A second synthetic compute container (`s_nop; s_nop; s_endpgm`) so a merge
// adds an entry instead of hitting the existing pack's duplicate.
const CONTAINER_B: &[u8] = &[
    0x44, 0x58, 0x42, 0x43, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xdf, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x24, 0x00, 0x00, 0x00, 0x44, 0x58, 0x49, 0x4c, 0xb3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x58, 0x44, 0x41, 0x54, 0x01, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00,
    0x0d, 0x00, 0x00, 0x00, 0x30, 0x00, 0x00, 0x00, 0x83, 0x00, 0x00, 0x00, 0x58, 0x42, 0x43, 0x48,
    0x03, 0x00, 0x00, 0x00, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc4, 0x0e, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x78, 0x9c, 0x73, 0x0b, 0x0e, 0xf6, 0x65, 0x64, 0x64, 0x60, 0xd8, 0xc2,
    0xc7, 0x00, 0x06, 0x6c, 0x10, 0x8a, 0xe1, 0xfd, 0xbe, 0xb5, 0xf7, 0x48, 0xc1, 0x0c, 0x68, 0x00,
    0x97, 0x78, 0x06, 0x94, 0x5e, 0x01, 0xb5, 0x8f, 0x87, 0x81, 0x3a, 0x40, 0x86, 0xe1, 0x03, 0x23,
    0x95, 0x8c, 0x1a, 0x05, 0x0c, 0x0c, 0x0c, 0xff, 0xff, 0xff, 0xff, 0x3f, 0xd0, 0x6e, 0x18, 0x05,
    0xa8, 0x60, 0x34, 0x4e, 0x06, 0x1f, 0x18, 0x8d, 0x93, 0xc1, 0x07, 0x46, 0xe3, 0x64, 0xf0, 0x81,
    0xd1, 0x38, 0x19, 0x7c, 0x60, 0x34, 0x4e, 0x06, 0x1f, 0x18, 0x8d, 0x93, 0xc1, 0x07, 0x46, 0xe3,
    0x84, 0x61, 0x10, 0x82, 0x86, 0xfd, 0x10, 0xdc, 0xb8, 0x1f, 0x00, 0xf3, 0x33, 0x54, 0xe9,
];

fn temp_dir(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("native-pack-{name}-{}", process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_native_pack"))
        .args(args)
        .output()
        .expect("run native_pack")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The manifest key the builder derives for a container. The binary applies
/// the host profile before translating (`merge_manifest`); the test does the
/// same so the expected key matches the child process.
fn key_hex(container: &[u8], node_mask: u32, flags: u32) -> String {
    let _ = riptide_render::host::configure_default();
    let key = riptide_render::roots::native_pack_key(HwStage::Cs, container, node_mask, flags)
        .expect("compute stage has a pack key");
    key.hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn manifest_row(container: &Path, node_mask: u32, flags: u32, expected: Option<&str>) -> String {
    match expected {
        Some(key) => format!("{}\t{node_mask}\t{flags}\t{key}\n", container.display()),
        None => format!("{}\t{node_mask}\t{flags}\n", container.display()),
    }
}

fn merge_manifest(output: &Path, existing: &Path, manifest: &Path, allow_partial: bool) -> Output {
    let mut args: Vec<&OsStr> = vec!["--merge-manifest".as_ref()];
    if allow_partial {
        args.push("--allow-partial".as_ref());
    }
    args.extend([
        output.as_os_str(),
        existing.as_os_str(),
        manifest.as_os_str(),
    ]);
    run(&args)
}

fn one_entry_pack(dir: &Path, container: &Path) -> PathBuf {
    let existing = dir.join("existing.hsh");
    let output = run(&[container.as_os_str(), existing.as_os_str()]);
    assert_eq!(output.status.code(), Some(0), "stderr={}", stderr(&output));
    existing
}

#[test]
fn single_input_output_alias_is_refused_before_reading() {
    let dir = temp_dir("single");
    let input = dir.join("input.xsc");
    fs::write(&input, b"original-container").unwrap();
    let output = run(&[input.as_os_str(), input.as_os_str()]);
    assert_eq!(output.status.code(), Some(2), "{:?}", output.stderr);
    assert_eq!(fs::read(&input).unwrap(), b"original-container");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_output_aliasing_existing_or_container_is_refused() {
    let dir = temp_dir("merge");
    let existing = dir.join("existing.hsh");
    let container = dir.join("input.xsc");
    fs::write(&existing, b"existing-pack").unwrap();
    fs::write(&container, b"container").unwrap();

    let output = run(&[
        "--merge".as_ref(),
        existing.as_os_str(),
        existing.as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(2), "{:?}", output.stderr);
    assert_eq!(fs::read(&existing).unwrap(), b"existing-pack");

    let output = run(&[
        "--merge".as_ref(),
        container.as_os_str(),
        existing.as_os_str(),
        container.as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(2), "{:?}", output.stderr);
    assert_eq!(fs::read(&container).unwrap(), b"container");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_manifest_missing_container_fails_closed() {
    let dir = temp_dir("manifest-missing");
    let container = dir.join("a.xsc");
    fs::write(&container, CONTAINER_A).unwrap();
    let existing = one_entry_pack(&dir, &container);

    let manifest = dir.join("manifest.tsv");
    fs::write(
        &manifest,
        manifest_row(&dir.join("missing.xsc"), 0, 0, None),
    )
    .unwrap();

    let output_path = dir.join("merged.hsh");
    let output = merge_manifest(&output_path, &existing, &manifest, false);
    assert_ne!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    assert!(stdout(&output).contains("failed=1"), "{}", stdout(&output));
    assert!(!output_path.exists(), "a failed merge wrote the pack");

    let partial = dir.join("partial.hsh");
    let output = merge_manifest(&partial, &existing, &manifest, true);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(fs::read(&partial).unwrap(), fs::read(&existing).unwrap());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_manifest_key_mismatch_fails_closed() {
    let dir = temp_dir("manifest-mismatch");
    let container = dir.join("a.xsc");
    let merge_input = dir.join("b.xsc");
    fs::write(&container, CONTAINER_A).unwrap();
    fs::write(&merge_input, CONTAINER_B).unwrap();
    let existing = one_entry_pack(&dir, &container);

    let manifest = dir.join("manifest.tsv");
    fs::write(
        &manifest,
        manifest_row(&merge_input, 0, 0, Some("deadbeef")),
    )
    .unwrap();

    let output_path = dir.join("merged.hsh");
    let output = merge_manifest(&output_path, &existing, &manifest, false);
    assert_ne!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    let text = stdout(&output);
    assert!(text.contains("failed=0"), "{text}");
    assert!(text.contains("mismatch=1"), "{text}");
    assert!(!output_path.exists(), "a mismatched merge wrote the pack");

    let partial = dir.join("partial.hsh");
    let output = merge_manifest(&partial, &existing, &manifest, true);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(fs::read(&partial).unwrap(), fs::read(&existing).unwrap());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_manifest_success_keeps_the_pack_bytes_and_exits_zero() {
    let dir = temp_dir("manifest-success");
    let container = dir.join("a.xsc");
    let merge_input = dir.join("b.xsc");
    fs::write(&container, CONTAINER_A).unwrap();
    fs::write(&merge_input, CONTAINER_B).unwrap();
    let existing = one_entry_pack(&dir, &container);

    let baseline = dir.join("baseline.hsh");
    let output = run(&[
        "--merge".as_ref(),
        baseline.as_os_str(),
        existing.as_os_str(),
        merge_input.as_os_str(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );

    let manifest = dir.join("manifest.tsv");
    fs::write(
        &manifest,
        manifest_row(&merge_input, 0, 0, Some(&key_hex(CONTAINER_B, 0, 0))),
    )
    .unwrap();

    let merged = dir.join("merged.hsh");
    let output = merge_manifest(&merged, &existing, &manifest, false);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(fs::read(&merged).unwrap(), fs::read(&baseline).unwrap());

    let partial = dir.join("partial.hsh");
    let output = merge_manifest(&partial, &existing, &manifest, true);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(fs::read(&partial).unwrap(), fs::read(&baseline).unwrap());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn help_documents_the_partial_opt_out() {
    let output = run(&["--help".as_ref()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        stdout(&output),
        stderr(&output)
    );
    let text = stdout(&output);
    assert!(text.contains("--merge-manifest"), "{text}");
    assert!(text.contains("--allow-partial"), "{text}");
    assert!(text.contains("nonzero"), "{text}");
    assert!(text.contains("no pack is written"), "{text}");
}
