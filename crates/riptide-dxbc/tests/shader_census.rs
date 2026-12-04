use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use riptide_dxbc::{Container, ErrorKind};
use riptide_pack::{
    Census, CensusError,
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

fn console_112_fixture() -> Vec<u8> {
    let bitcode = b"BC\xc0\xdeTEST";
    let mut bytes = vec![0; 220];
    bytes[0..4].copy_from_slice(b"DXBC");
    bytes[4..20].fill(0x5a);
    word(&mut bytes, 20, 1);
    word(&mut bytes, 24, 220);
    word(&mut bytes, 28, 2);
    word(&mut bytes, 32, 40);
    word(&mut bytes, 36, 52);
    bytes[40..44].copy_from_slice(b"SFI0");
    word(&mut bytes, 44, 4);
    bytes[48..52].copy_from_slice(b"demo");
    bytes[52..56].copy_from_slice(b"DXIL");
    word(&mut bytes, 56, 160);
    let base = 60;
    word(&mut bytes, base, 0x0005_0065);
    word(&mut bytes, base + 4, 40);
    bytes[base + 8..base + 12].copy_from_slice(b"DXIL");
    word(&mut bytes, base + 12, 0x105);
    word(&mut bytes, base + 16, 0x70);
    word(&mut bytes, base + 20, bitcode.len() as u32);
    bytes[base + 24..base + 28].copy_from_slice(b"XDAT");
    word(&mut bytes, base + 28, 5);
    word(&mut bytes, base + 32, 0x24);
    for (i, (kind, offset, size)) in [
        (0x07u32, 96u32, 32u32),
        (0x0a, 128, 8),
        (0x0d, 136, 8),
        (0x0d, 144, 8),
        (0x0d, 152, 8),
    ]
    .into_iter()
    .enumerate()
    {
        let at = base + 36 + i * 12;
        word(&mut bytes, at, kind);
        word(&mut bytes, at + 4, offset);
        word(&mut bytes, at + 8, size);
    }
    word(&mut bytes, base + 112, 0x10);
    word(&mut bytes, base + 116, bitcode.len() as u32);
    bytes[base + 120..base + 128].copy_from_slice(bitcode);
    bytes[base + 128..base + 136].copy_from_slice(b"xbopdemo");
    bytes[base + 136..base + 144].copy_from_slice(b"tail0001");
    bytes[base + 144..base + 152].copy_from_slice(b"tail0002");
    bytes[base + 152..base + 160].copy_from_slice(b"tail0003");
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
fn scans_console_xdat_and_builds_a_pack_by_source_hash() {
    let dir = TestDir::new("console-xdat");
    let module = dir.0.join("console.dll");
    let bytes = console_112_fixture();
    fs::write(&module, &bytes).unwrap();
    let hash = hash_name(&bytes);
    let text = stdout(scan(&module, &[]));
    assert_eq!(
        text,
        format!("pipeline console.dll+0x0 compute\nstage CS {hash} -\n")
    );
    let census = Census::parse(&text).unwrap();
    let blobs = dir.0.join("blobs");
    fs::create_dir(&blobs).unwrap();
    fs::write(blobs.join(hash.to_hex().as_str()), b"translated console").unwrap();
    let report = build_pack(&census, &blobs, &dir.0.join("out.hsh")).unwrap();
    assert_eq!(report.pipelines.len(), 1);
    assert_eq!(report.pipelines[0].outcome, PipelineOutcome::Hit);
}

#[test]
fn malformed_console_xdat_reports_named_error() {
    let dir = TestDir::new("bad-console-xdat");
    let module = dir.0.join("bad.dll");
    let mut bytes = console_112_fixture();
    word(&mut bytes, 60 + 36 + 4, 0xffff);
    let error = Container::parse_console(&bytes).unwrap_err();
    assert_eq!(error.kind, ErrorKind::XdatEntryOffset);
    fs::write(&module, bytes).unwrap();
    let mut output = Vec::new();
    riptide_dxbc::scan::write_census(
        &module,
        riptide_dxbc::scan::ScanLimits::default(),
        &mut output,
    )
    .unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("skip-malformed module=bad.dll offset=0x0 error=XdatEntryOffset"));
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
        assert_eq!(Census::parse(&text).unwrap_err(), CensusError::NoPipelines);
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
