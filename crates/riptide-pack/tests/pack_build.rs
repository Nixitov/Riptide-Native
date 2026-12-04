use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use riptide_pack::{
    Census, CensusError, Pack, PipelineKey, Stage,
    report::{MissReason, PipelineOutcome, StageMiss, build_pack},
};

const FIXTURE: &str = include_str!("fixtures/pack-build.census");
const SCANNER_CENSUS: &str = include_str!("fixtures/shader-census-notes.census");
const VERTEX_HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("pack-build-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn blobs(&self) -> PathBuf {
        let path = self.0.join("blobs");
        fs::create_dir(&path).unwrap();
        for (digit, blob) in [
            ("1", b"DXIL-vs".as_slice()),
            ("2", b"DXIL-cs".as_slice()),
            ("4", b"DXIL-ms".as_slice()),
            ("5", b"".as_slice()),
        ] {
            fs::write(path.join(digit.repeat(64)), blob).unwrap();
        }
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn census_parses_the_fixture_and_names_invalid_lines() {
    Census::parse(FIXTURE).unwrap();

    let valid = format!("pipeline draw graphics\r\nstage VS {VERTEX_HASH} -\r\n");
    for (input, expected) in [
        (
            "pipeline draw".to_owned(),
            CensusError::MalformedLine { line: 1 },
        ),
        (
            format!("pipeline draw graphics\nstage FS {VERTEX_HASH} -"),
            CensusError::UnknownStage {
                line: 2,
                stage: "FS".to_owned(),
            },
        ),
        (
            format!("{valid}pipeline draw compute"),
            CensusError::DuplicatePipelineId {
                line: 3,
                id: "draw".to_owned(),
            },
        ),
        (
            "pipeline draw graphics\nstage VS 123 -".to_owned(),
            CensusError::BadHash { line: 2 },
        ),
        (
            format!("{valid}stage VS {VERTEX_HASH} -"),
            CensusError::DuplicateStage {
                line: 3,
                stage: Stage::Vs,
            },
        ),
        (
            format!("pipeline draw graphics\nstage VS {VERTEX_HASH} az"),
            CensusError::BadFlags { line: 2 },
        ),
        (
            "pipeline draw graphics\n# no stage rows".to_owned(),
            CensusError::EmptyPipeline {
                line: 1,
                id: "draw".to_owned(),
            },
        ),
    ] {
        assert_eq!(Census::parse(&input).unwrap_err(), expected, "{input}");
    }
    let incompatible = Census::parse(&format!(
        "pipeline dispatch compute\nstage VS {VERTEX_HASH} -"
    ))
    .unwrap_err();
    assert_eq!(
        incompatible.to_string(),
        "line 2: pipeline \"dispatch\" kind compute cannot declare stage VS"
    );

    let mesh_pixel = Census::parse(&format!(
        "pipeline mesh_pair mesh\nstage MS {VERTEX_HASH} -\nstage PS {VERTEX_HASH} -"
    ))
    .unwrap();
    assert_eq!(
        mesh_pixel.pipelines()[0]
            .stages
            .iter()
            .map(|input| input.stage)
            .collect::<Vec<_>>(),
        [Stage::Ps, Stage::Ms]
    );
}

#[test]
fn census_rejects_input_without_pipelines() {
    for input in [
        "",
        "\n\n",
        "# notes only\n",
        "# timeout module=partial.bin offset=0x0\n",
    ] {
        let error = Census::parse(input).expect_err("a census without pipelines must fail");
        assert_eq!(error, CensusError::NoPipelines, "{input:?}");
        assert_eq!(error.to_string(), "no pipelines", "{input:?}");
    }
}

#[test]
fn cli_rejects_a_census_without_pipelines_and_writes_no_pack() {
    let dir = TestDir::new("no-pipelines");
    let blobs = dir.blobs();
    let census = dir.0.join("input.census");
    for (index, text) in ["", "# notes only\n"].into_iter().enumerate() {
        fs::write(&census, text).unwrap();
        let pack_path = dir.0.join(format!("output-{index}.hsh"));
        let report_path = dir.0.join(format!("report-{index}.txt"));
        let manifest_path = dir.0.join(format!("manifest-{index}.json"));
        let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
            .arg("--census")
            .arg(&census)
            .arg("--blobs")
            .arg(&blobs)
            .arg("--out")
            .arg(&pack_path)
            .arg("--report")
            .arg(&report_path)
            .arg("--manifest")
            .arg(&manifest_path)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{text:?}");
        assert!(
            String::from_utf8(result.stderr)
                .unwrap()
                .contains("pack-build: no pipelines"),
            "{text:?}"
        );
        assert!(!pack_path.exists(), "{text:?}");
        assert!(!report_path.exists(), "{text:?}");
        assert!(!manifest_path.exists(), "{text:?}");
    }
}

#[test]
fn pack_build_is_deterministic_and_reports_each_pipeline_and_stage() {
    let dir = TestDir::new("library");
    let blobs = dir.blobs();
    let first_path = dir.0.join("first.hsh");
    let second_path = dir.0.join("second.hsh");
    let first = build_pack(&Census::parse(FIXTURE).unwrap(), &blobs, &first_path).unwrap();
    let second = build_pack(&Census::parse(FIXTURE).unwrap(), &blobs, &second_path).unwrap();
    let bytes = fs::read(first_path).unwrap();
    assert_eq!(bytes, fs::read(second_path).unwrap());
    assert_eq!(first.root_hash, second.root_hash);
    assert_eq!(
        first.render_without_timing(),
        second.render_without_timing()
    );
    assert_eq!(first.pack_size_bytes, bytes.len());
    let mut pack = Pack::parse(&bytes).unwrap();
    assert_eq!(first.root_hash, pack.root_hash());
    let vertex = PipelineKey::derive(Stage::Vs, &[0x11; 32], &[0xaa, 0x00]);
    assert_eq!(pack.resolve(vertex).unwrap(), b"DXIL-vs");

    let miss = |stage, reason| PipelineOutcome::Miss {
        reasons: vec![StageMiss { stage, reason }],
    };
    let expected = [
        ("dispatch", PipelineOutcome::Hit),
        ("dispatch_alias", PipelineOutcome::Hit),
        ("draw", miss(Stage::Ps, MissReason::BlobMissing)),
        ("empty", miss(Stage::Cs, MissReason::EmptyBlob)),
        ("hull", miss(Stage::Hs, MissReason::UnsupportedStage)),
        ("mesh", miss(Stage::As, MissReason::UnsupportedStage)),
    ];
    assert_eq!(
        first
            .pipelines
            .iter()
            .map(|row| (row.id.as_str(), &row.outcome))
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|(id, outcome)| (*id, outcome))
            .collect::<Vec<_>>()
    );
    for pipeline in &first.pipelines {
        for &key in &pipeline.keys {
            let missed = match &pipeline.outcome {
                PipelineOutcome::Hit => false,
                PipelineOutcome::Miss { reasons } => {
                    reasons.iter().any(|miss| miss.stage == key.stage)
                }
            };
            assert_eq!(
                pack.resolve(key).is_err(),
                missed,
                "{} {key:?}",
                pipeline.id
            );
        }
    }
    for stage in Stage::ALL {
        let row = first.coverage.get(stage);
        let expected = match stage {
            Stage::Vs => (1, 2, 0),
            Stage::Ps | Stage::Hs | Stage::As => (0, 0, 1),
            Stage::Cs => (1, 2, 1),
            Stage::Ms => (1, 1, 0),
            Stage::Gs | Stage::Ds => (0, 0, 0),
        };
        assert_eq!((row.entries, row.hits, row.misses), expected, "{stage:?}");
    }
    let report = first.render_without_timing();
    assert_eq!(report, include_str!("fixtures/pack-build-report.txt"));
    assert!(!first.incomplete);
    assert!(report.contains("GS 0 0 0 no entries"));
    assert!(report.contains("DS 0 0 0 no entries"));
    assert!(report.contains("HS 0 0 1 no entries"));
    assert!(report.contains("draw graphics Miss PS:BlobMissing"));
}

#[test]
fn cli_writes_the_pack_and_report_on_misses_but_fails_on_invalid_input() {
    let dir = TestDir::new("cli");
    let blobs = dir.blobs();
    let census = dir.0.join("input.census");
    let pack_path = dir.0.join("output.hsh");
    let report_path = dir.0.join("report.txt");
    fs::write(&census, FIXTURE).unwrap();
    let build = |out: &Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pack-build"));
        cmd.arg("--census")
            .arg(&census)
            .arg("--blobs")
            .arg(&blobs)
            .arg("--out")
            .arg(out);
        cmd
    };
    let result = build(&pack_path)
        .arg("--report")
        .arg(&report_path)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(result.stdout.is_empty());
    let report = fs::read_to_string(report_path).unwrap();
    assert!(report.contains("dispatch compute Hit"));
    assert!(report.contains("mesh mesh Miss AS:UnsupportedStage"));
    assert!(report.contains("load time ns: "));
    let bytes = fs::read(&pack_path).unwrap();
    let pack = Pack::parse(&bytes).unwrap();
    assert!(report.contains(blake3::Hash::from_bytes(pack.root_hash()).to_hex().as_str()));

    let stdout_path = dir.0.join("stdout.hsh");
    let result = build(&stdout_path).output().unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains("PS:BlobMissing")
    );
    assert_eq!(bytes, fs::read(stdout_path).unwrap());

    fs::write(&census, "pipeline broken compute\nstage CS bad -").unwrap();
    let bad_hash_path = dir.0.join("bad-hash.hsh");
    let result = build(&bad_hash_path).output().unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("line 2: bad source hash")
    );
    assert!(!bad_hash_path.exists());

    fs::write(
        &census,
        format!("pipeline broken compute\nstage VS {VERTEX_HASH} -"),
    )
    .unwrap();
    let invalid_path = dir.0.join("invalid.hsh");
    let result = build(&invalid_path).output().unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("line 2: pipeline \"broken\" kind compute cannot declare stage VS")
    );
    assert!(!invalid_path.exists());
}

#[test]
fn cli_writes_a_stable_manifest() {
    let dir = TestDir::new("manifest");
    let blobs = dir.blobs();
    let census = dir.0.join("input.census");
    let pack_path = dir.0.join("output.hsh");
    let manifest_path = dir.0.join("manifest.json");
    fs::write(&census, FIXTURE).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
        .arg("--census")
        .arg(&census)
        .arg("--blobs")
        .arg(&blobs)
        .arg("--out")
        .arg(&pack_path)
        .arg("--manifest")
        .arg(&manifest_path)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    let manifest = fs::read_to_string(manifest_path).unwrap();
    assert!(manifest.starts_with("{\n  \"version\": 1,"));
    assert!(manifest.contains("\"root_hash\": \""));
    assert!(manifest.contains("\"stage\": \"VS\""));
    assert!(manifest.contains("\"length\": 7"));
    assert!(manifest.contains("\"hash\": \""));
}

#[test]
fn cli_reports_scanner_notes_without_changing_the_pack() {
    let dir = TestDir::new("scan-notes");
    let blobs = dir.blobs();
    let input = dir.0.join("input.census");
    let build = |text: &str, pack_name: &str| {
        fs::write(&input, text).unwrap();
        let pack_path = dir.0.join(pack_name);
        let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
            .arg("--census")
            .arg(&input)
            .arg("--blobs")
            .arg(&blobs)
            .arg("--out")
            .arg(&pack_path)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        (
            String::from_utf8(result.stdout).unwrap(),
            fs::read(pack_path).unwrap(),
        )
    };
    for (hash, bytes) in [
        (
            "45a5aeab78b924eab99072273e9135f41655c9ae139a6975475a8c692ac4b2a1",
            b"DXIL-ps",
        ),
        (
            "8ad96b4efbd34df29cbe03dbcb04dc9ba468b568dd5221481675e4a072e7bd08",
            b"DXIL-ms",
        ),
    ] {
        fs::write(blobs.join(hash), bytes).unwrap();
    }
    let (noted, noted_pack) = build(SCANNER_CENSUS, "noted.hsh");
    let clean_input = SCANNER_CENSUS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let (clean, clean_pack) = build(&clean_input, "clean.hsh");
    assert_eq!(noted_pack, clean_pack);
    assert_eq!(noted.lines().next(), clean.lines().next());
    assert!(noted.contains("shader%20module%25.dll+0x100 graphics Hit"));
    assert!(noted.contains("shader%20module%25.dll+0xfffe mesh Hit"));
    assert!(noted.contains(
        "\ncoverage: INCOMPLETE (timeout, skip-file-cap, skip-container-cap, skip-malformed, unknown-stage)\n"
    ));
    assert!(noted.contains(concat!(
        "\nscan notes\n",
        "timeout: 1\n",
        "skip-file-cap: 1\n",
        "skip-container-cap: 1\n",
        "skip-malformed: 2\n",
        "unknown-stage: 1\n",
        "  skip-malformed module=shader%20module%25.dll offset=0x10 error=ContainerSize at byte 0x18\n",
        "  unknown-stage module=shader%20module%25.dll offset=0x800 kind=0x1234\n",
        "  skip-container-cap module=capped.bin offset=0x40 size=512 limit=256\n",
        "  skip-file-cap module=large.bin size=1024 limit=512\n",
        "  timeout module=partial.bin offset=0x0\n",
        "  skip-malformed module=another.bin offset=0x30 error=ContainerSize at byte 0x18\n",
    )));
    assert!(clean.contains("\ncoverage: complete\n"));
    assert!(!clean.contains("scan notes"));
}

#[test]
fn census_retains_typed_scanner_notes_and_ignores_other_comments() {
    use riptide_pack::census::CensusNoteKind::*;

    let census = Census::parse(&format!(
        "{SCANNER_CENSUS}  # explanatory comment\n# skip-custom module=ignored\n#timeout\n\
           # timeout\n# timeout module=partial.bin offset=invalid"
    ))
    .unwrap();
    let expected = [
        (
            SkipMalformed,
            Some("shader%20module%25.dll"),
            Some(0x10),
            "error=ContainerSize at byte 0x18",
        ),
        (
            UnknownStage,
            Some("shader%20module%25.dll"),
            Some(0x800),
            "kind=0x1234",
        ),
        (
            SkipContainerCap,
            Some("capped.bin"),
            Some(0x40),
            "size=512 limit=256",
        ),
        (SkipFileCap, Some("large.bin"), None, "size=1024 limit=512"),
        (Timeout, Some("partial.bin"), Some(0), ""),
        (
            SkipMalformed,
            Some("another.bin"),
            Some(0x30),
            "error=ContainerSize at byte 0x18",
        ),
        (Timeout, None, None, ""),
        (Timeout, Some("partial.bin"), None, "offset=invalid"),
    ];
    let actual: Vec<_> = census
        .notes()
        .iter()
        .map(|note| {
            (
                note.kind,
                note.module.as_deref(),
                note.offset,
                note.detail.as_str(),
            )
        })
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn each_scan_note_kind_makes_coverage_incomplete() {
    let dir = TestDir::new("each-scan-note");
    let blobs = dir.blobs();
    let out = dir.0.join("out.hsh");
    for line in SCANNER_CENSUS.lines().filter(|line| line.starts_with('#')) {
        let text = format!("{line}\npipeline noted compute\nstage CS {VERTEX_HASH} -");
        let census = Census::parse(&text).unwrap();
        let report = build_pack(&census, &blobs, &out).unwrap();
        assert!(report.incomplete, "{line}");
        assert_eq!(report.notes, census.notes());
        let kind = line.split_whitespace().nth(1).unwrap();
        assert!(
            report
                .render_without_timing()
                .contains(&format!("\ncoverage: INCOMPLETE ({kind})\n"))
        );
    }
}

#[test]
fn cli_rejects_outputs_that_resolve_to_the_census_or_a_blob() {
    let dir = TestDir::new("path-conflicts");
    let blobs = dir.blobs();
    let census = dir.0.join("input.census");
    fs::write(&census, FIXTURE).unwrap();
    let census_before = fs::read(&census).unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
        .current_dir(&dir.0)
        .arg("--census")
        .arg("input.census")
        .arg("--blobs")
        .arg(&blobs)
        .arg("--out")
        .arg("./input.census")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("resolves to the census"));
    assert_eq!(fs::read(&census).unwrap(), census_before);

    let blob = blobs.join("1".repeat(64));
    let blob_before = fs::read(&blob).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
        .arg("--census")
        .arg(&census)
        .arg("--blobs")
        .arg(&blobs)
        .arg("--out")
        .arg(&blob)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("inside the blobs directory"));
    assert_eq!(fs::read(&blob).unwrap(), blob_before);
}

#[cfg(unix)]
#[test]
fn cli_rejects_a_symlink_to_the_census() {
    use std::os::unix::fs::symlink;

    let dir = TestDir::new("symlink-conflict");
    let blobs = dir.blobs();
    let census = dir.0.join("input.census");
    let link = dir.0.join("link.census");
    fs::write(&census, FIXTURE).unwrap();
    symlink(&census, &link).unwrap();
    let before = fs::read(&census).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pack-build"))
        .arg("--census")
        .arg(&census)
        .arg("--blobs")
        .arg(&blobs)
        .arg("--out")
        .arg(&link)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("resolves to the census"));
    assert_eq!(fs::read(&census).unwrap(), before);
}
