use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[test]
fn raw_frames_report_one_line_and_use_the_requested_exit_codes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("frame-compare-cli-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.raw");
    let b = dir.join("b.raw");
    fs::write(&a, [0, 0, 0, 0, 100, 0, 0, 0, 0]).unwrap();
    fs::write(&b, [0, 0, 0, 0, 200, 210, 0, 0, 0, 0]).unwrap();

    let run = |options: &[&str]| {
        Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--locked",
                "--quiet",
                "--example",
                "frame_compare",
                "--",
            ])
            .arg(&a)
            .arg(&b)
            .args(options)
            .output()
            .unwrap()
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

    fs::write(&b, [255, 255, 255, 255, 200, 210, 255, 255, 255, 255]).unwrap();
    let hash_b = blake3::hash(&[255; 8]);
    let summary = format!(
        "exact=false hash_a={hash} hash_b={hash_b} psnr_db=0.000000 differing_pixels=2 diff_bbox=0,0,1,2\n"
    );
    assert_summary(run(&options), 1, &summary);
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

fn assert_summary(output: Output, code: i32, summary: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), summary);
    assert!(output.stderr.is_empty());
}

fn assert_error(output: Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "stderr: {stderr}");
    assert!(stderr.contains(message), "stderr: {stderr}");
    assert!(output.stdout.is_empty());
}
