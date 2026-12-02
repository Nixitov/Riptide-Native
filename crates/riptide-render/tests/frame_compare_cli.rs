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
