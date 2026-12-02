use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use riptide_pack::{
    Census,
    cache::source_hash,
    report::{PipelineOutcome, build_pack},
};

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("shader-census-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn fixture(kind: u32, xdat: bool) -> Vec<u8> {
    let prefix = if xdat { 12 } else { 0 };
    let program_size = 32 + prefix;
    let size = 44 + program_size;
    let mut bytes = vec![0; size];
    bytes[..4].copy_from_slice(b"DXBC");
    word(&mut bytes, 20, 1);
    word(&mut bytes, 24, size as u32);
    word(&mut bytes, 28, 1);
    word(&mut bytes, 32, 36);
    bytes[36..40].copy_from_slice(b"DXIL");
    word(&mut bytes, 40, program_size as u32);
    word(&mut bytes, 44, (kind << 16) | 0x65);
    word(&mut bytes, 48, (program_size / 4) as u32);
    bytes[52..56].copy_from_slice(b"DXIL");
    word(&mut bytes, 56, 0x105);
    word(&mut bytes, 60, (16 + prefix) as u32);
    word(&mut bytes, 64, 8);
    if xdat {
        bytes[68..72].copy_from_slice(b"XDAT");
    }
    bytes[size - 8..].copy_from_slice(b"BC\xc0\xdeTEST");
    bytes
}

fn scan(path: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_shader-census"))
        .args(options)
        .arg(path)
        .output()
        .unwrap()
}

fn stdout(output: Output) -> String {
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap()
}

fn hash_name(bytes: &[u8]) -> blake3::Hash {
    blake3::Hash::from_bytes(source_hash(bytes))
}

#[test]
fn scans_embedded_containers_and_builds_a_pack() {
    let dir = TestDir::new("pack");
    let module = dir.0.join("shader module%.dll");
    let ps = fixture(0, false);
    let ms = fixture(13, true);
    let unknown = fixture(0x1234, false);
    let mut bytes = Vec::new();
    let mut rng = 42u32;
    for _ in 0..0x1_0100 {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        bytes.push(rng as u8);
    }
    bytes[0x10..0x30].fill(0);
    bytes[0x10..0x14].copy_from_slice(b"DXBC"); // Declared size of zero.
    bytes[0x100..0x100 + ps.len()].copy_from_slice(&ps);
    bytes[0x800..0x800 + unknown.len()].copy_from_slice(&unknown);
    // Two bytes of the magic fall on each side of the 64 KiB chunk boundary.
    bytes[0xfffe..0xfffe + ms.len()].copy_from_slice(&ms);
    fs::write(&module, bytes).unwrap();

    let text = stdout(scan(&module, &[]));
    let ps_hash = hash_name(&ps);
    let ms_hash = hash_name(&ms);
    assert_eq!(
        text,
        format!(
            "\
# skip-malformed module=shader%20module%25.dll offset=0x10 error=ContainerSize at byte 0x18
pipeline shader%20module%25.dll+0x100 graphics
stage PS {ps_hash} -
# unknown-stage module=shader%20module%25.dll offset=0x800 kind=0x1234
pipeline shader%20module%25.dll+0xfffe mesh
stage MS {ms_hash} -
"
        )
    );
    let census = Census::parse(&text).unwrap();
    let blobs = dir.0.join("blobs");
    fs::create_dir(&blobs).unwrap();
    fs::write(blobs.join(ps_hash.to_hex().as_str()), b"translated ps").unwrap();
    fs::write(blobs.join(ms_hash.to_hex().as_str()), b"translated ms").unwrap();
    let report = build_pack(&census, &blobs, &dir.0.join("out.hsh")).unwrap();
    assert_eq!(report.pipelines.len(), 2);
    assert!(
        report
            .pipelines
            .iter()
            .all(|row| row.outcome == PipelineOutcome::Hit)
    );
    print!("{text}");
}

#[test]
fn names_limits_and_rejects_directories() {
    let dir = TestDir::new("limits");
    let module = dir.0.join("bounded.dll");
    fs::write(&module, fixture(5, false)).unwrap();

    for (options, expected) in [
        (
            ["--max-file-bytes", "75"],
            "# skip-file-cap module=bounded.dll size=76 limit=75\n",
        ),
        (
            ["--max-container-bytes", "75"],
            "# skip-container-cap module=bounded.dll offset=0x0 size=76 limit=75\n",
        ),
        (
            ["--timeout-secs", "0"],
            "# timeout module=bounded.dll offset=0x0\n",
        ),
    ] {
        let text = stdout(scan(&module, &options));
        assert_eq!(text, expected);
        assert!(Census::parse(&text).unwrap().pipelines().is_empty());
    }
    assert!(
        stdout(scan(
            &module,
            &["--max-file-bytes", "76", "--max-container-bytes", "76"]
        ))
        .starts_with("pipeline bounded.dll+0x0 compute\nstage CS ")
    );

    let result = scan(&dir.0, &[]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("not-a-file")
    );
}
