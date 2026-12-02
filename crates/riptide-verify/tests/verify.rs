use std::{env, fs, path::PathBuf, process::Command};

use riptide_dxbc::{
    Container, ErrorKind,
    psv0::{Psv0, RuntimeVersion},
};
use riptide_dxil_writer::{Module, Target, Term};
use riptide_verify::{ArgumentShape, CallClass, CallSite, DiagnosticKind, calls, verify};

const CS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/cs_6_0.dxbc");
const VS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/vs_6_0.dxbc");
const PS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/ps_6_0.dxbc");
const CONTROL_60: &[u8] = include_bytes!("fixtures/control-sm60.bc");
const CONTROL_65: &[u8] = include_bytes!("fixtures/control-sm65.bc");

#[test]
fn reports_exact_dxc_call_counts_and_types() {
    let load = ("dx.op.loadInput.f32", 4, ["i32", "i32", "i32", "i8", "i32"]);
    let store = (
        "dx.op.storeOutput.f32",
        4,
        ["i32", "i32", "i32", "i8", "float"],
    );
    for (bytes, expected) in [(CS, &[][..]), (VS, &[load, store][..]), (PS, &[store][..])] {
        let report = calls(bytes).unwrap();
        assert_eq!(report.len(), expected.len());
        for (site, (symbol, count, types)) in report.iter().zip(expected) {
            assert_eq!(site.symbol, *symbol);
            assert_eq!(site.class, CallClass::DxOp);
            assert_eq!(site.count, *count);
            let [arguments] = site.arguments.as_slice() else {
                panic!("expected one argument shape: {site:?}");
            };
            assert_eq!(arguments.types, types.as_slice());
            assert_eq!(arguments.count, *count);
        }
    }
}

#[test]
fn reports_no_declarations_for_the_writer_control() {
    let bytes = repack(CONTROL_60, Some(RuntimeVersion::V0));
    assert!(calls(&bytes).unwrap().is_empty());
}

#[test]
fn reports_console_calls_and_unused_declarations() {
    let mut module = Module::default();
    let void = module.void();
    let i32_ty = module.int(32);
    let main_ty = module.func_ty(void, vec![]);
    let test_ty = module.func_ty(void, vec![i32_ty, i32_ty, i32_ty]);
    module.function("unused", test_ty, None, false);
    let console = module.function("xbox.TestOp", test_ty, None, false);
    module.function("main", main_ty, None, true);
    let one = module.i32(1);
    let two = module.i32(2);
    let zero = module.i32(0);
    let block = module.new_block();
    module.call(block, console, vec![one, two, zero]);
    module.call(block, console, vec![two, zero, one]);
    module.terminate(block, Term::Ret);
    let cs = module.md_str("cs");
    let six = module.i32(6);
    let six = module.md_value(six);
    let zero = module.md_value(zero);
    let one = module.md_value(one);
    let model = module.md_node(vec![Some(cs), Some(six), Some(zero)]);
    module.named_md("dx.shaderModel", vec![model]);
    let version = module.md_node(vec![Some(one), Some(zero)]);
    module.named_md("dx.version", vec![version]);
    module.named_md("dx.valver", vec![version]);
    let bytes = repack(&module.write(Target::host()), Some(RuntimeVersion::V0));

    assert_eq!(
        calls(&bytes).unwrap(),
        [
            CallSite {
                symbol: "xbox.TestOp".into(),
                class: CallClass::Xbox,
                count: 2,
                arguments: vec![ArgumentShape {
                    types: vec!["i32".into(); 3],
                    count: 2,
                }],
            },
            CallSite {
                symbol: "unused".into(),
                class: CallClass::Other,
                count: 0,
                arguments: vec![],
            },
        ]
    );

    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("verify-calls-{}.dxbc", std::process::id()));
    fs::write(&path, &bytes).unwrap();
    let binary = env!("CARGO_BIN_EXE_riptide-verify");
    let default = Command::new(binary).arg(&path).output().unwrap();
    let with_calls = Command::new(binary)
        .arg("--calls")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(&path).unwrap();
    assert!(default.status.success());
    assert!(with_calls.status.success(), "{with_calls:?}");
    assert!(default.stderr.is_empty());
    assert!(with_calls.stderr.is_empty());
    let baseline = format!("{}\n", verify(&bytes).unwrap());
    assert_eq!(default.stdout, baseline.as_bytes());
    let extra = std::str::from_utf8(&with_calls.stdout)
        .unwrap()
        .strip_prefix(&baseline)
        .unwrap();
    assert_eq!(
        extra,
        "calls:\n  xbox.TestOp [console]: 2 calls\n    (i32, i32, i32) x2\n  unused: 0 calls\n"
    );
    print!("{extra}");
}

fn repack(bitcode: &[u8], psv_version: Option<RuntimeVersion>) -> Vec<u8> {
    let template = Container::parse(CS).unwrap();
    let mut program = Vec::new();
    program.extend_from_slice(&0x0005_0060u32.to_le_bytes());
    program.extend_from_slice(&words(bitcode.len()).to_le_bytes());
    program.extend_from_slice(b"DXIL");
    program.extend_from_slice(&0x100u32.to_le_bytes());
    program.extend_from_slice(&16u32.to_le_bytes());
    program.extend_from_slice(&(bitcode.len() as u32).to_le_bytes());
    program.extend_from_slice(bitcode);
    let bytes = template.replace_part(*b"DXIL", &program).unwrap();
    if let Some(version) = psv_version {
        let psv = Psv0::build_compute([1, 1, 1], version, "main").unwrap();
        Container::parse(&bytes)
            .unwrap()
            .replace_part(*b"PSV0", &psv.to_bytes())
            .unwrap()
    } else {
        bytes
    }
}

fn words(bitcode_len: usize) -> u32 {
    u32::try_from((24 + bitcode_len) / 4).unwrap()
}

fn part_offset(bytes: &[u8], tag: [u8; 4]) -> usize {
    Container::parse(bytes)
        .unwrap()
        .parts
        .into_iter()
        .find(|part| part.fourcc == tag)
        .unwrap()
        .header_offset
}

fn set_word(bytes: &mut [u8], offset: usize, word: u32) {
    bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
}

fn sign(bytes: &mut [u8]) {
    let checksum = Container::retail_checksum(bytes).unwrap();
    bytes[4..20].copy_from_slice(&checksum);
}

fn with_parts(bytes: &[u8], retain: impl Fn([u8; 4]) -> bool) -> Vec<u8> {
    let parts = Container::parse_parts(bytes).unwrap();
    let kept: Vec<_> = parts.iter().filter(|part| retain(part.fourcc)).collect();
    let table_end = 32 + kept.len() * 4;
    let mut output = bytes[..32].to_vec();
    output.resize(table_end, 0);
    for (index, part) in kept.iter().enumerate() {
        let offset = output.len();
        output[32 + index * 4..36 + index * 4].copy_from_slice(&(offset as u32).to_le_bytes());
        output.extend_from_slice(&part.fourcc);
        output.extend_from_slice(&(part.data_range.len() as u32).to_le_bytes());
        output.extend_from_slice(&bytes[part.data_range.clone()]);
    }
    let size = output.len() as u32;
    set_word(&mut output, 24, size);
    set_word(&mut output, 28, kept.len() as u32);
    sign(&mut output);
    output
}

fn without_psv0(bytes: &[u8]) -> Vec<u8> {
    with_parts(bytes, |fourcc| fourcc != *b"PSV0")
}

fn stale_size_too_large() -> Vec<u8> {
    // Keep the DXC template's old word after replacing it with the shorter writer bitcode.
    let mut bytes = repack(CONTROL_60, Some(RuntimeVersion::V0));
    let size = part_offset(&bytes, *b"DXIL") + 12;
    let old_len = Container::parse(CS).unwrap().bitcode_range.len();
    set_word(&mut bytes, size, words(old_len));
    sign(&mut bytes);
    bytes
}

fn stale_size_too_small() -> Vec<u8> {
    // Keep the writer control's old word after replacing it with the longer DXC bitcode.
    let mut bytes = CS.to_vec();
    let size = part_offset(&bytes, *b"DXIL") + 12;
    set_word(&mut bytes, size, words(CONTROL_60.len()));
    sign(&mut bytes);
    bytes
}

fn stale_psv0() -> Vec<u8> {
    // Repack with the template's old V4 PSV0 instead of the writer control's V0.
    repack(CONTROL_60, None)
}

fn kinds(bytes: &[u8]) -> Vec<DiagnosticKind> {
    verify(bytes)
        .unwrap_err()
        .into_iter()
        .map(|error| error.kind)
        .collect()
}

#[test]
fn names_the_program_header_and_module_versions() {
    let mismatched = repack(CONTROL_65, Some(RuntimeVersion::V1));
    let errors = verify(&mismatched).unwrap_err();
    let [error] = &errors[..] else {
        panic!("expected one diagnostic, got {errors:?}");
    };
    assert_eq!(error.kind, DiagnosticKind::ProgramVersionMismatch);
    assert_eq!(
        error.message,
        "The DXIL part header declares cs 6.0 and DXIL 1.0, but the module declares cs 6.5 and DXIL 1.5."
    );
}

#[test]
fn names_the_stale_size_word_after_a_shorter_replacement() {
    assert_eq!(
        kinds(&stale_size_too_large()),
        [DiagnosticKind::SizeInUint32Mismatch]
    );
}

#[test]
fn names_the_stale_size_word_after_a_longer_replacement() {
    assert_eq!(
        kinds(&stale_size_too_small()),
        [DiagnosticKind::SizeInUint32Mismatch]
    );
}

#[test]
fn names_the_psv0_drift() {
    assert_eq!(kinds(&stale_psv0()), [DiagnosticKind::PsvRuntimeInfoSize]);

    let mut bytes = repack(CONTROL_60, Some(RuntimeVersion::V0));
    let offset = part_offset(&bytes, *b"PSV0") + 8;
    bytes[offset] -= 1;
    sign(&mut bytes);
    assert_eq!(kinds(&bytes), [DiagnosticKind::PsvRuntimeInfoSize]);
}

#[test]
fn fixtures_and_rebuilt_control_verify_clean() {
    let rebuilt = repack(CONTROL_60, Some(RuntimeVersion::V0));
    for (bytes, stage, valver) in [
        (CS, "cs", 10),
        (VS, "vs", 10),
        (PS, "ps", 10),
        (&rebuilt, "cs", 0),
    ] {
        let report = verify(bytes).unwrap();
        assert_eq!(report.size, bytes.len());
        assert_eq!(report.parts.len(), 7);
        assert_eq!(report.module.triple.as_deref(), Some("dxil-ms-dx"));
        assert_eq!(report.module.dxil_version, Some((1, 0)));
        assert_eq!(report.module.validator_version, Some((1, valver)));
        let model = report.module.shader_model.unwrap();
        assert_eq!(
            (model.stage.as_str(), model.major, model.minor),
            (stage, 6, 0)
        );
        assert_eq!(report.module.entry_points, ["main"]);
        assert_eq!(report.module.xbox_declarations, 0);
        let bitcode: Vec<_> = report
            .parts
            .iter()
            .filter(|part| part.contains_bitcode)
            .map(|part| part.fourcc)
            .collect();
        assert_eq!(bitcode, [*b"STAT", *b"DXIL"]);
    }
}

#[test]
fn missing_psv0_is_an_error_only_for_compute_dxil() {
    for (bytes, stage) in [(CS, "cs"), (VS, "vs"), (PS, "ps")] {
        let missing = without_psv0(bytes);
        let result = verify(&missing);
        if stage == "cs" {
            let errors = result.unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].kind, DiagnosticKind::Psv0Missing);
            assert!(errors[0].message.contains("cs"));
            assert!(errors[0].message.contains("DXIL"));
            assert!(errors[0].message.contains("STAT"));
        } else {
            let report = result.unwrap();
            assert_eq!(report.module.shader_model.unwrap().stage, stage);
        }
    }
    let without_dxil = with_parts(CS, |fourcc| fourcc != *b"DXIL");
    let errors = verify(&without_dxil).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|error| { error.kind == DiagnosticKind::Container(ErrorKind::MissingDxil) })
    );
    assert!(
        errors
            .iter()
            .all(|error| error.kind != DiagnosticKind::Psv0Missing)
    );
}

#[test]
fn stat_only_and_hash_only_compute_containers_still_need_psv0() {
    for optional_part in [*b"STAT", *b"HASH"] {
        let bytes = with_parts(CS, |fourcc| fourcc == *b"DXIL" || fourcc == optional_part);
        let errors = verify(&bytes).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].kind, DiagnosticKind::Psv0Missing);
        assert!(errors[0].message.contains("DXIL"));
    }
    assert!(verify(CS).is_ok());
}

#[test]
fn reports_a_renamed_part_and_bitcode_in_an_added_part() {
    let mut bytes = CS.to_vec();
    let sfi0 = part_offset(&bytes, *b"SFI0");
    bytes[sfi0..sfi0 + 4].copy_from_slice(b"TEST");
    sign(&mut bytes);
    let report = verify(&bytes).unwrap();
    assert_eq!(
        report
            .parts
            .iter()
            .filter(|p| !p.standard_compute_part)
            .map(|p| p.fourcc)
            .collect::<Vec<_>>(),
        [*b"TEST"]
    );

    // Insert a table entry before all the existing parts and append its payload.
    let count = report.parts.len();
    let table_end = 32 + count * 4;
    let new_offset = bytes.len() + 4;
    bytes.splice(table_end..table_end, (new_offset as u32).to_le_bytes());
    bytes.extend_from_slice(b"EXTR\x08\0\0\0----BC\xc0\xde");
    let new_size = bytes.len() as u32;
    set_word(&mut bytes, 24, new_size);
    set_word(&mut bytes, 28, count as u32 + 1);
    for (i, part) in report.parts.iter().enumerate() {
        set_word(&mut bytes, 32 + i * 4, part.offset as u32 + 4);
    }
    sign(&mut bytes);
    let report = verify(&bytes).unwrap();
    let last = report.parts.last().unwrap();
    assert_eq!((last.fourcc, last.size), (*b"EXTR", 8));
    assert!(last.contains_bitcode && !last.standard_compute_part);
}

#[test]
fn reports_independent_errors_together() {
    let mut bytes = stale_psv0();
    let base = part_offset(&bytes, *b"DXIL") + 8;
    set_word(&mut bytes, base, 0x0005_0065);
    set_word(&mut bytes, base + 4, 1);
    bytes[base + 8] = b'!';
    bytes.push(0);
    assert_eq!(calls(&bytes).unwrap_err(), verify(&bytes).unwrap_err());
    assert_eq!(
        kinds(&bytes),
        [
            DiagnosticKind::ChecksumMismatch,
            DiagnosticKind::Container(ErrorKind::ContainerSize),
            DiagnosticKind::ProgramMagic,
            DiagnosticKind::SizeInUint32Mismatch,
            DiagnosticKind::ProgramVersionMismatch,
            DiagnosticKind::PsvRuntimeInfoSize,
        ],
    );
}

#[test]
fn rejects_a_bad_part_count_or_table() {
    for (count, expected) in [
        (0, DiagnosticKind::Container(ErrorKind::PartCount)),
        (u32::MAX, DiagnosticKind::PartTableBounds),
    ] {
        let mut bytes = CS.to_vec();
        set_word(&mut bytes, 28, count);
        sign(&mut bytes);
        assert_eq!(kinds(&bytes), [expected]);
    }
}

#[test]
fn rejects_out_of_part_bitcode_and_bad_magic() {
    let base = part_offset(CS, *b"DXIL") + 8;
    let mut bytes = CS.to_vec();
    bytes.truncate(bytes.len() - 4);
    let size = bytes.len() as u32;
    set_word(&mut bytes, 24, size);
    set_word(&mut bytes, base - 4, size - base as u32);
    sign(&mut bytes);
    assert_eq!(kinds(&bytes), [DiagnosticKind::BitcodeSize]);

    let mut bytes = CS.to_vec();
    set_word(&mut bytes, base + 16, u32::MAX);
    sign(&mut bytes);
    assert_eq!(kinds(&bytes), [DiagnosticKind::BitcodeOffset]);

    let mut bytes = CS.to_vec();
    bytes[base + 24] = b'!';
    sign(&mut bytes);
    assert_eq!(kinds(&bytes), [DiagnosticKind::BitcodeMagic]);
}

#[test]
#[ignore = "Writes files for the external validator cross-check"]
fn write_dxv_inputs() {
    let dir = PathBuf::from(env::var_os("RIPTIDE_VERIFY_EVIDENCE_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in [
        (
            "writer-control",
            repack(CONTROL_60, Some(RuntimeVersion::V0)),
        ),
        (
            "program-version",
            repack(CONTROL_65, Some(RuntimeVersion::V1)),
        ),
        ("stale-size-too-large", stale_size_too_large()),
        ("stale-size-too-small", stale_size_too_small()),
        ("stale-psv0", stale_psv0()),
        ("cs-no-psv0", without_psv0(CS)),
        ("vs-no-psv0", without_psv0(VS)),
        ("ps-no-psv0", without_psv0(PS)),
        (
            "dxil-stat-only",
            with_parts(CS, |fourcc| fourcc == *b"DXIL" || fourcc == *b"STAT"),
        ),
        (
            "dxil-hash-only",
            with_parts(CS, |fourcc| fourcc == *b"DXIL" || fourcc == *b"HASH"),
        ),
    ] {
        fs::write(dir.join(format!("{name}.dxbc")), bytes).unwrap();
    }
}
