use std::ffi::OsString;
use std::fs;
use std::path::Path;

use riptide_render::compare::cli::run_cli;

#[test]
fn raw_frames_report_one_line_and_use_the_requested_exit_codes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("frame-compare-cli-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.raw");
    let b = dir.join("b.raw");
    let diff = dir.join("diff.png");
    let json = dir.join("compare.json");
    fs::write(&a, [0, 0, 0, 0, 100, 0, 0, 0, 0]).unwrap();
    fs::write(&b, [0, 0, 0, 0, 200, 210, 0, 0, 0, 0]).unwrap();

    let run = |extra: &[&str]| {
        let mut args: Vec<OsString> = vec![a.as_os_str().into(), b.as_os_str().into()];
        args.extend(extra.iter().map(|s| OsString::from(*s)));
        let mut stdout = Vec::<u8>::new();
        let mut stderr = Vec::<u8>::new();
        let code = run_cli(args, &mut stdout, &mut stderr);
        (code, stdout, stderr)
    };

    let options = [
        "--width",
        "1",
        "--height",
        "2",
        "--pitch",
        "5",
        "--pitch-b",
        "6",
    ];
    let hash = blake3::hash(&[0; 8]);
    assert_summary(
        run(&options),
        0,
        &format!(
            "exact=true hash_a={hash} hash_b={hash} psnr_db=inf differing_pixels=0 diff_bbox=none\n"
        ),
    );
    assert_summary(
        run(&[options.as_slice(), &["--diff", diff.to_str().unwrap()]].concat()),
        0,
        &format!(
            "exact=true hash_a={hash} hash_b={hash} psnr_db=inf differing_pixels=0 diff_bbox=none\n"
        ),
    );
    assert!(!diff.exists(), "an exact match must not create a diff file");

    let (code, stdout, stderr) = run(&[
        options.as_slice(),
        &["--json", json.to_str().unwrap(), "--id", "shadow"],
    ]
    .concat());
    assert_summary(
        (code, stdout, stderr),
        0,
        &format!(
            "exact=true hash_a={hash} hash_b={hash} psnr_db=inf differing_pixels=0 diff_bbox=none\n"
        ),
    );
    assert_eq!(
        fs::read_to_string(&json).unwrap(),
        "{\"id\":\"shadow\",\"width\":1,\"height\":2,\"exact\":true,\
         \"psnr_db\":null,\"differing_pixels\":0,\"bbox\":null,\
         \"threshold_db\":null,\"pass\":true}\n"
    );

    fs::write(&b, [255, 255, 255, 255, 200, 210, 255, 255, 255, 255]).unwrap();
    let hash_b = blake3::hash(&[255; 8]);
    let summary = format!(
        "exact=false hash_a={hash} hash_b={hash_b} psnr_db=0.000000 differing_pixels=2 diff_bbox=0,0,1,2\n"
    );
    assert_summary(run(&options), 1, &summary);
    assert_summary(
        run(&[options.as_slice(), &["--diff", diff.to_str().unwrap()]].concat()),
        1,
        &summary,
    );
    assert_eq!(&fs::read(&diff).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
    assert_summary(
        run(&[options.as_slice(), &["--threshold-db", "0"]].concat()),
        0,
        &summary,
    );
    assert_summary(
        run(&[options.as_slice(), &["--threshold-db", "0.01"]].concat()),
        1,
        &summary,
    );

    let (code, stdout, stderr) = run(&[
        options.as_slice(),
        &["--json", json.to_str().unwrap(), "--id", "shadow"],
    ]
    .concat());
    assert_summary((code, stdout, stderr), 1, &summary);
    assert_eq!(
        fs::read_to_string(&json).unwrap(),
        "{\"id\":\"shadow\",\"width\":1,\"height\":2,\"exact\":false,\
         \"psnr_db\":0.000000,\"differing_pixels\":2,\"bbox\":[0,0,1,2],\
         \"threshold_db\":null,\"pass\":false}\n"
    );

    let (code, stdout, stderr) = run(&[
        options.as_slice(),
        &[
            "--json",
            json.to_str().unwrap(),
            "--id",
            "shadow\"x",
            "--threshold-db",
            "0.01",
        ],
    ]
    .concat());
    assert_summary((code, stdout, stderr), 1, &summary);
    assert_eq!(
        fs::read_to_string(&json).unwrap(),
        "{\"id\":\"shadow\\\"x\",\"width\":1,\"height\":2,\"exact\":false,\
         \"psnr_db\":0.000000,\"differing_pixels\":2,\"bbox\":[0,0,1,2],\
         \"threshold_db\":0.010000,\"pass\":false}\n"
    );

    assert_error(run(&[]), "usage: frame_compare");
    assert_error(
        run(&[options.as_slice(), &["--threshold-db", "NaN"]].concat()),
        "usage:",
    );
    fs::write(&b, [0; 8]).unwrap();
    assert_error(run(&options[..6]), "image buffer");
    fs::remove_file(&b).unwrap();
    assert_error(run(&options), "b.raw");
    fs::remove_dir_all(dir).unwrap();
}

fn assert_summary(result: (i32, Vec<u8>, Vec<u8>), code: i32, summary: &str) {
    let (got_code, stdout, stderr) = result;
    assert_eq!(
        got_code,
        code,
        "stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
    assert_eq!(String::from_utf8(stdout).unwrap(), summary);
    assert!(
        stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
}

fn assert_error(result: (i32, Vec<u8>, Vec<u8>), message: &str) {
    let (code, stdout, stderr) = result;
    let stderr_str = String::from_utf8_lossy(&stderr);
    assert_eq!(code, 2, "stderr: {stderr_str}");
    assert!(stderr_str.contains(message), "stderr: {stderr_str}");
    assert!(
        stdout.is_empty(),
        "unexpected stdout: {}",
        String::from_utf8_lossy(&stdout)
    );
}

#[test]
fn png_inputs_compare_rgba_pixels_and_reject_bad_files_with_names() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("frame-compare-png-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    let json = dir.join("sample.compare.json");
    write_test_png(&a, &[4, 5, 6, 255]);
    write_test_png(&b, &[4, 5, 6, 255]);

    let run = |extra: &[&str]| {
        let mut args: Vec<OsString> = vec![a.as_os_str().into(), b.as_os_str().into()];
        args.extend(extra.iter().map(|s| OsString::from(*s)));
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli(args, &mut stdout, &mut stderr);
        (code, stdout, stderr)
    };
    let hash = blake3::hash(&[4, 5, 6, 255]);
    assert_summary(
        run(&["--png"]),
        0,
        &format!(
            "exact=true hash_a={hash} hash_b={hash} psnr_db=inf differing_pixels=0 diff_bbox=none\n"
        ),
    );

    write_test_png(&b, &[4, 5, 6, 254]);
    let (code, stdout, stderr) = run(&[
        "--png",
        "--threshold-db",
        "60",
        "--json",
        json.to_str().unwrap(),
        "--id",
        "sample",
    ]);
    assert_eq!(code, 1);
    assert!(stderr.is_empty());
    assert!(
        String::from_utf8(stdout)
            .unwrap()
            .starts_with("exact=false ")
    );
    assert_eq!(
        fs::read_to_string(&json).unwrap(),
        "{\"id\":\"sample\",\"width\":1,\"height\":1,\"exact\":false,\
         \"psnr_db\":54.151404,\"differing_pixels\":1,\"bbox\":[0,0,1,1],\
         \"threshold_db\":60.000000,\"pass\":false}\n"
    );
    assert_eq!(
        run(&[
            "--png",
            "--threshold-db",
            "50",
            "--json",
            json.to_str().unwrap(),
            "--id",
            "sample",
        ])
        .0,
        0
    );
    let list = dir.join("visual-regressions.toml");
    fs::write(
        &list,
        "[[regression]]\nid = \"sample\"\ntitle = \"sample\"\nowner = \"test\"\n\
         status = \"open\"\nexpected = \"ref.png\"\nactual = \"run.png\"\n",
    )
    .unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let consumer = std::process::Command::new("python3")
        .arg(root.join("tools/capture-report.py"))
        .arg("--dir")
        .arg(&dir)
        .arg("--list")
        .arg(&list)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        consumer.status.success(),
        "capture-report failed: {}",
        String::from_utf8_lossy(&consumer.stderr)
    );
    // Python's text-mode stdout uses CRLF on Windows; compare the report's lines, not
    // the platform's newline convention.
    let report = String::from_utf8(consumer.stdout)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        report,
        "compared: 1\nexact: 0\nwithin threshold: 1\nover threshold: 0\nmissing: 0\n"
    );

    fs::write(&b, b"\x89PNG\r\n\x1a\nbad").unwrap();
    let (code, stdout, stderr) = run(&["--png"]);
    assert_eq!(code, 2);
    assert!(stdout.is_empty());
    let error = String::from_utf8(stderr).unwrap();
    assert!(error.contains("b.png"), "{error}");
    assert!(error.contains("PNG decode:"), "{error}");
    fs::remove_dir_all(dir).unwrap();
}

fn write_test_png(path: &Path, pixel: &[u8; 4]) {
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(pixel)
        .unwrap();
}
