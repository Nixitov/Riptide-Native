use std::{env, fs, path::PathBuf, process::Command};

use riptide_dxbc::{
    Container, ErrorKind,
    psv0::{ComputeResourceBinding, ComputeResourceKind, Psv0, ResourceViewKind, RuntimeVersion},
};
use riptide_dxil_writer::{Module, Target, Term};
use riptide_verify::{
    ArgumentShape, CallClass, CallSite, DiagnosticKind, calls, intrinsics, verify, verify_with_psv0,
};

const CS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/cs_6_0.dxbc");
const VS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/vs_6_0.dxbc");
const PS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/ps_6_0.dxbc");
const CS_RESOURCES: &[u8] =
    include_bytes!("../../riptide-dxbc/tests/fixtures/cs_resources/cs_6_0.dxbc");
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
    let psv = psv_version.map(|version| {
        Psv0::build_compute([1, 1, 1], version, "main")
            .unwrap()
            .to_bytes()
    });
    repack_program(bitcode, 0x0005_0060, 0x100, psv.as_deref())
}

fn repack_program(bitcode: &[u8], version: u32, dxil_version: u32, psv: Option<&[u8]>) -> Vec<u8> {
    let template = Container::parse(CS).unwrap();
    let mut program = Vec::new();
    program.extend_from_slice(&version.to_le_bytes());
    program.extend_from_slice(&words(bitcode.len()).to_le_bytes());
    program.extend_from_slice(b"DXIL");
    program.extend_from_slice(&dxil_version.to_le_bytes());
    program.extend_from_slice(&16u32.to_le_bytes());
    program.extend_from_slice(&(bitcode.len() as u32).to_le_bytes());
    program.extend_from_slice(bitcode);
    let bytes = template.replace_part(*b"DXIL", &program).unwrap();
    match psv {
        Some(payload) => Container::parse(&bytes)
            .unwrap()
            .replace_part(*b"PSV0", payload)
            .unwrap(),
        None => bytes,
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
fn checks_compute_psv0_only_on_request() {
    let binding = ComputeResourceBinding {
        kind: ComputeResourceKind::Uav {
            kind: ResourceViewKind::StructuredBuffer,
            has_counter: true,
            used_by_atomic64: true,
        },
        space: 3,
        first_register: 2,
        last_register: u32::MAX,
    };
    let psv = Psv0::build_compute_with_resources([1, 1, 1], RuntimeVersion::V2, "main", &[binding])
        .unwrap()
        .to_bytes();
    let with_psv = |range, payload: &[u8]| writer_compute_with_psv0(6, range, payload);

    let correct = with_psv(Some(u32::MAX), &psv);
    let default = run_verify(&correct, &[]);
    assert!(default.status.success(), "{default:?}");
    let checked = run_verify(&correct, &["--check-psv0"]);
    assert!(checked.status.success(), "{checked:?}");
    assert_eq!(default.stdout, checked.stdout);
    assert!(checked.stderr.is_empty());

    let count = 4 + RuntimeVersion::V2.size() as usize;
    let mut wrong_stage = psv.clone();
    wrong_stage[4 + RuntimeVersion::V0.size() as usize] = 0; // Pixel.
    let mut wrong_binding = psv.clone();
    set_word(&mut wrong_binding, count + 12, 4); // Register space.
    let mut wrong_kind = psv.clone();
    set_word(&mut wrong_kind, count + 24, 11); // Raw instead of structured.
    let mut wrong_stride = psv.clone();
    set_word(&mut wrong_stride, count + 4, 20);
    wrong_stride.drain(count + 28..count + 32);
    let unbounded = Some(u32::MAX);
    for (range, payload, expected) in [
        (None, psv.as_slice(), "PsvResourceMismatch"),
        (unbounded, &psv[..count], "PsvResourceCountMissing"),
        (unbounded, &psv[..count + 4], "Psv0Malformed"),
        (unbounded, &wrong_stage, "PsvStageMismatch"),
        (unbounded, &wrong_binding, "PsvResourceMismatch"),
        (unbounded, &wrong_kind, "PsvResourceMismatch"),
        (unbounded, &wrong_stride, "PsvResourceMismatch"),
        (Some(0), &psv, "ResourceMetadata"),
    ] {
        let bytes = with_psv(range, payload);
        // These are valid retail checksums and the legacy checks accept them.
        let default = run_verify(&bytes, &[]);
        assert!(default.status.success(), "{default:?}");
        assert!(default.stderr.is_empty());
        let checked = run_verify(&bytes, &["--check-psv0"]);
        assert_eq!(checked.status.code(), Some(1), "{checked:?}");
        assert!(checked.stdout.is_empty());
        let stderr = std::str::from_utf8(&checked.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert_eq!(stderr.split_once(": ").unwrap().0, expected, "{stderr}");
        print!("{stderr}");
    }
}

#[test]
fn checks_legacy_compute_psv0_without_a_stage_or_kind_field() {
    let psv = Psv0::build_compute_with_resources(
        [1, 1, 1],
        RuntimeVersion::V0,
        "main",
        &[ComputeResourceBinding {
            kind: ComputeResourceKind::Uav {
                kind: ResourceViewKind::StructuredBuffer,
                has_counter: true,
                used_by_atomic64: false,
            },
            space: 3,
            first_register: 2,
            last_register: 4,
        }],
    )
    .unwrap()
    .to_bytes();
    let bytes = writer_compute_with_psv0(0, Some(3), &psv);
    let output = run_verify(&bytes, &["--check-psv0"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
}

const GRAPHICS_STAGES: [(&str, u8); 7] = [
    ("ps", 0),
    ("vs", 1),
    ("gs", 2),
    ("hs", 3),
    ("ds", 4),
    ("ms", 13),
    ("as", 14),
];

#[test]
fn checks_graphics_psv0_stage_tags() {
    for (stage, kind) in GRAPHICS_STAGES {
        let psv = graphics_psv0(kind, RuntimeVersion::V1);
        let bytes = writer_with_psv0(stage, kind, 1, None, &psv);
        assert_psv0_ok(&bytes, stage);

        let mut wrong = psv;
        wrong[4 + RuntimeVersion::V0.size() as usize] = (kind + 1) & 0xf;
        let bytes = writer_with_psv0(stage, kind, 1, None, &wrong);
        assert_eq!(psv0_diagnostic(&bytes), "PsvStageMismatch", "{stage}");
    }

    // The real DXC vertex fixture is checked, not skipped.
    let mut wrong = VS.to_vec();
    let psv = part_offset(&wrong, *b"PSV0") + 8;
    wrong[psv + 4 + RuntimeVersion::V0.size() as usize] = 0; // Pixel.
    sign(&mut wrong);
    assert_eq!(psv0_diagnostic(&wrong), "PsvStageMismatch");
}

#[test]
fn checks_graphics_psv0_resources_and_negative_controls() {
    let binding = ComputeResourceBinding {
        kind: ComputeResourceKind::Uav {
            kind: ResourceViewKind::StructuredBuffer,
            has_counter: true,
            used_by_atomic64: true,
        },
        space: 3,
        first_register: 2,
        last_register: u32::MAX,
    };
    let psv = Psv0::build_compute_with_resources([1, 1, 1], RuntimeVersion::V2, "main", &[binding])
        .unwrap()
        .to_bytes();
    let count = 4 + RuntimeVersion::V2.size() as usize;

    for (stage, kind) in [("vs", 1u8), ("ms", 13u8)] {
        let staged = as_graphics_psv0(psv.clone(), kind, RuntimeVersion::V2);
        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &staged);
        assert_psv0_ok(&bytes, stage);

        let mut wrong_space = staged.clone();
        set_word(&mut wrong_space, count + 12, 4);
        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &wrong_space);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "PsvResourceMismatch",
            "{stage} space"
        );

        let mut wrong_kind = staged.clone();
        set_word(&mut wrong_kind, count + 24, 11);
        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &wrong_kind);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "PsvResourceMismatch",
            "{stage} kind"
        );

        let empty = graphics_psv0(kind, RuntimeVersion::V2);
        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &empty);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "PsvResourceMismatch",
            "{stage} count"
        );

        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &staged[..count]);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "PsvResourceCountMissing",
            "{stage} count word"
        );

        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &staged[..count + 4]);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "Psv0Malformed",
            "{stage} truncated"
        );

        let mut wrong_stride = staged.clone();
        set_word(&mut wrong_stride, count + 4, 20);
        wrong_stride.drain(count + 28..count + 32);
        let bytes = writer_with_psv0(stage, kind, 6, Some(u32::MAX), &wrong_stride);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "PsvResourceMismatch",
            "{stage} stride"
        );

        let bytes = writer_with_psv0(stage, kind, 6, Some(0), &staged);
        assert_eq!(
            psv0_diagnostic(&bytes),
            "ResourceMetadata",
            "{stage} metadata"
        );
    }
}

#[test]
fn keeps_the_v0_no_stage_rule_for_graphics_psv0() {
    let psv = Psv0::build_compute_with_resources(
        [1, 1, 1],
        RuntimeVersion::V0,
        "main",
        &[ComputeResourceBinding {
            kind: ComputeResourceKind::Uav {
                kind: ResourceViewKind::StructuredBuffer,
                has_counter: true,
                used_by_atomic64: false,
            },
            space: 3,
            first_register: 2,
            last_register: 4,
        }],
    )
    .unwrap()
    .to_bytes();
    let bytes = writer_with_psv0("ms", 13, 0, Some(3), &psv);
    assert_psv0_ok(&bytes, "V0 ms");

    // V0 carries no stage tag: bytes in the untagged union cannot mismatch a stage.
    let mut union_bytes = psv.clone();
    union_bytes[4] = 13;
    let bytes = writer_with_psv0("ms", 13, 0, Some(3), &union_bytes);
    assert_psv0_ok(&bytes, "V0 ms union");

    // The resource comparison still runs without a stage tag.
    let mut wrong = psv;
    set_word(&mut wrong, 4 + RuntimeVersion::V0.size() as usize + 12, 4);
    let bytes = writer_with_psv0("ms", 13, 0, Some(3), &wrong);
    assert_eq!(psv0_diagnostic(&bytes), "PsvResourceMismatch");
}

fn writer_compute_with_psv0(validator_minor: u32, range: Option<u32>, payload: &[u8]) -> Vec<u8> {
    writer_with_psv0("cs", 5, validator_minor, range, payload)
}

fn writer_with_psv0(
    stage: &str,
    stage_kind: u8,
    validator_minor: u32,
    range: Option<u32>,
    payload: &[u8],
) -> Vec<u8> {
    let mut module = Module::default();
    let void = module.void();
    let main_ty = module.func_ty(void, vec![]);
    module.function("main", main_ty, None, true);
    let block = module.new_block();
    module.terminate(block, Term::Ret);

    let stage = module.md_str(stage);
    let mut i32_md = |value| {
        let constant = module.i32(value);
        module.md_value(constant)
    };
    let [zero, one, two, three, six, twelve, minor, range_size] =
        [0, 1, 2, 3, 6, 12, validator_minor, range.unwrap_or(0)].map(&mut i32_md);
    let model = module.md_node(vec![Some(stage), Some(six), Some(zero)]);
    module.named_md("dx.shaderModel", vec![model]);
    let version = module.md_node(vec![Some(one), Some(zero)]);
    module.named_md("dx.version", vec![version]);
    let valver = module.md_node(vec![Some(one), Some(minor)]);
    module.named_md("dx.valver", vec![valver]);

    if range.is_some() {
        let buffer_ty = module.named_struct("struct.RWStructuredBuffer", vec![]);
        let ptr_ty = module.ptr(buffer_ty);
        let buffer = module.undef(ptr_ty);
        let buffer = module.md_value(buffer);
        let name = module.md_str("output");
        let no = module.bool(false);
        let no = module.md_value(no);
        let yes = module.bool(true);
        let yes = module.md_value(yes);
        let mut properties = vec![Some(one), Some(six)]; // Element stride.
        if validator_minor >= 6 {
            properties.extend([Some(three), Some(one)]); // Used by 64-bit atomics.
        }
        let properties = module.md_node(properties);
        let mut operands = [
            zero, buffer, name, three, two, range_size, twelve, no, yes, no,
        ]
        .map(Some)
        .to_vec();
        operands.push(Some(properties));
        let binding = module.md_node(operands);
        let uavs = module.md_node(vec![Some(binding)]);
        let resources = module.md_node(vec![None, Some(uavs), None, None]);
        module.named_md("dx.resources", vec![resources]);
    }
    let bitcode = module.write(Target::host());
    repack_program(
        &bitcode,
        (u32::from(stage_kind) << 16) | 0x60,
        0x100,
        Some(payload),
    )
}

enum EntryPoint<'a> {
    Unnamed,
    Named(&'a str),
    NoFunction(&'a str),
    Declaration(&'a str),
    Library,
}

fn writer_module(stage: &str, stage_kind: u32, entry_points: &[EntryPoint<'_>]) -> Vec<u8> {
    let mut module = Module::default();
    let void = module.void();
    let main_ty = module.func_ty(void, vec![]);
    module.ptr(main_ty); // The entry-point metadata references a function pointer.
    let main = module.function("main", main_ty, None, true);
    let block = module.new_block();
    module.terminate(block, Term::Ret);

    let stage = module.md_str(stage);
    let six = module.i32(6);
    let zero = module.i32(0);
    let one = module.i32(1);
    let six = module.md_value(six);
    let zero = module.md_value(zero);
    let one = module.md_value(one);
    let model = module.md_node(vec![Some(stage), Some(six), Some(zero)]);
    module.named_md("dx.shaderModel", vec![model]);
    let version = module.md_node(vec![Some(one), Some(zero)]);
    module.named_md("dx.version", vec![version]);
    module.named_md("dx.valver", vec![version]);

    let entries = entry_points
        .iter()
        .map(|entry| match entry {
            EntryPoint::Unnamed => {
                let function = module.md_value(main);
                module.md_node(vec![Some(function)])
            }
            EntryPoint::Named(name) => {
                let function = module.md_value(main);
                let name = module.md_str(name);
                module.md_node(vec![Some(function), Some(name)])
            }
            EntryPoint::NoFunction(name) => {
                let name = module.md_str(name);
                module.md_node(vec![None, Some(name)])
            }
            EntryPoint::Declaration(name) => {
                let declaration = module.function(name, main_ty, None, false);
                let function = module.md_value(declaration);
                let name = module.md_str(name);
                module.md_node(vec![Some(function), Some(name)])
            }
            EntryPoint::Library => {
                let name = module.md_str("");
                module.md_node(vec![None, Some(name)])
            }
        })
        .collect::<Vec<_>>();
    if !entries.is_empty() {
        module.named_md("dx.entryPoints", entries);
    }

    let bitcode = module.write(Target::host());
    let version = (stage_kind << 16) | 0x60;
    if stage_kind == 5 {
        let psv = Psv0::build_compute([1, 1, 1], RuntimeVersion::V0, "main")
            .unwrap()
            .to_bytes();
        repack_program(&bitcode, version, 0x100, Some(&psv))
    } else {
        without_psv0(&repack_program(&bitcode, version, 0x100, None))
    }
}

fn writer_compute(entry_points: &[EntryPoint<'_>]) -> Vec<u8> {
    writer_module("cs", 5, entry_points)
}

#[test]
fn requires_a_named_entry_point_to_resolve_to_a_defined_function() {
    let defined = writer_compute(&[EntryPoint::Named("main")]);
    assert_eq!(verify(&defined).unwrap().module.entry_points, ["main"]);

    let missing = writer_compute(&[EntryPoint::Named("missing")]);
    let errors = verify(&missing).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("missing"), "{errors:?}");
    assert!(errors[0].message.contains("entry 0"), "{errors:?}");

    let checked = run_verify(&missing, &[]);
    assert_eq!(checked.status.code(), Some(1), "{checked:?}");
    let stderr = std::str::from_utf8(&checked.stderr).unwrap();
    assert!(stderr.starts_with("EntryPointMissing: "), "{stderr}");
}

#[test]
fn requires_the_entry_function_operand_to_resolve() {
    let no_function = writer_compute(&[EntryPoint::NoFunction("main")]);
    let errors = verify(&no_function).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("main"), "{errors:?}");

    let declaration = writer_compute(&[EntryPoint::Declaration("ghost")]);
    let errors = verify(&declaration).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("ghost"), "{errors:?}");
}

#[test]
fn names_an_entry_point_node_without_a_readable_name() {
    let malformed = writer_compute(&[EntryPoint::Unnamed]);
    let errors = verify(&malformed).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("entry 0"), "{errors:?}");
    assert!(errors[0].message.contains("name"), "{errors:?}");
}

#[test]
fn accepts_a_module_without_entry_point_metadata() {
    let no_metadata = writer_compute(&[]);
    let report = verify(&no_metadata).unwrap();
    assert!(report.module.entry_points.is_empty());
}

#[test]
fn accepts_the_dxc_library_global_entry() {
    let empty = writer_module("lib", 6, &[EntryPoint::Library]);
    assert!(verify(&empty).unwrap().module.entry_points.is_empty());

    let with_shader = writer_module("lib", 6, &[EntryPoint::Library, EntryPoint::Named("main")]);
    assert_eq!(verify(&with_shader).unwrap().module.entry_points, ["main"]);

    let missing = writer_module(
        "lib",
        6,
        &[EntryPoint::Library, EntryPoint::Named("missing")],
    );
    let errors = verify(&missing).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("entry 1"), "{errors:?}");

    let wrong_stage = writer_compute(&[EntryPoint::Library]);
    let errors = verify(&wrong_stage).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, DiagnosticKind::EntryPointMissing);
    assert!(errors[0].message.contains("entry 0"), "{errors:?}");
}

fn graphics_psv0(stage_kind: u8, version: RuntimeVersion) -> Vec<u8> {
    let psv = Psv0::build_compute([1, 1, 1], version, "main")
        .unwrap()
        .to_bytes();
    as_graphics_psv0(psv, stage_kind, version)
}

fn as_graphics_psv0(mut psv: Vec<u8>, stage_kind: u8, version: RuntimeVersion) -> Vec<u8> {
    // A minimal common prefix and resource table; the stage tag is the only
    // stage-specific field these checks read. Clear the compute-only runtime
    // info and supply no signature or dependency tables.
    if version != RuntimeVersion::V0 {
        psv[4 + RuntimeVersion::V0.size() as usize] = stage_kind;
    }
    if matches!(
        version,
        RuntimeVersion::V2 | RuntimeVersion::V3 | RuntimeVersion::V4
    ) {
        let v2 = 4 + RuntimeVersion::V0.size() as usize + 12;
        psv[v2..v2 + 12].fill(0);
    }
    psv
}

fn psv0_diagnostic(bytes: &[u8]) -> String {
    let checked = run_verify(bytes, &["--check-psv0"]);
    assert_eq!(checked.status.code(), Some(1), "{checked:?}");
    assert!(checked.stdout.is_empty());
    let stderr = std::str::from_utf8(&checked.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    stderr.split_once(": ").unwrap().0.to_owned()
}

fn assert_psv0_ok(bytes: &[u8], label: &str) {
    let default = run_verify(bytes, &[]);
    let checked = run_verify(bytes, &["--check-psv0"]);
    assert!(default.status.success(), "{label} default: {default:?}");
    assert!(checked.status.success(), "{label} checked: {checked:?}");
    assert!(
        default.stderr.is_empty() && checked.stderr.is_empty(),
        "{label}"
    );
    assert_eq!(checked.stdout, default.stdout, "{label}");
}

fn run_verify(bytes: &[u8], flags: &[&str]) -> std::process::Output {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "verify-psv0-{}-{}.dxbc",
        std::process::id(),
        std::thread::current().name().unwrap()
    ));
    fs::write(&path, bytes).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_riptide-verify"))
        .args(flags)
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(path).unwrap();
    output
}

#[test]
fn dxc_fixtures_verify_with_psv0_check_and_default_output_is_unchanged() {
    for bytes in [
        CS,
        VS,
        PS,
        CS_RESOURCES,
        include_bytes!("fixtures/f16/half2-minmax.dxbc"),
        include_bytes!("fixtures/f16/half2-add-mul.dxbc"),
        include_bytes!("fixtures/f16/half-scalar-min.dxbc"),
        include_bytes!("fixtures/f16/i32-half2-bitcast.dxbc"),
    ] {
        let default = run_verify(bytes, &[]);
        let checked = run_verify(bytes, &["--check-psv0"]);
        assert!(default.status.success(), "{default:?}");
        assert!(checked.status.success(), "{checked:?}");
        assert!(default.stderr.is_empty() && checked.stderr.is_empty());
        assert_eq!(checked.stdout, default.stdout);
        if bytes == CS {
            assert_eq!(
                default.stdout,
                b"checksum: ok (DXC retail c12eed44421742388c83668cc60fcf8f)\n\
parts (payload sizes):\n\
\x20 SFI0 offset=0x3c size=8 B\n\
\x20 ISG1 offset=0x4c size=8 B\n\
\x20 OSG1 offset=0x5c size=8 B\n\
\x20 PSV0 offset=0x6c size=84 B\n\
\x20 STAT offset=0xc8 size=928 B [bitcode magic]\n\
\x20 HASH offset=0x470 size=20 B\n\
\x20 DXIL offset=0x48c size=888 B [bitcode magic]\n\
module:\n\
\x20 triple: dxil-ms-dx\n\
\x20 !dx.version: 1.0\n\
\x20 !dx.valver: 1.10\n\
\x20 !dx.shaderModel: cs 6.0\n\
\x20 !dx.entryPoints: main\n\
\x20 xbox.* declarations: 0\n\
ok: 2060 B, 7 parts, dxil-ms-dx, cs 6.0\n"
            );
        }
    }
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
fn random_bytes_never_panic() {
    // The same small LCG the parser crates use for their arbitrary-byte tests.
    // The seed is fixed, so every case is reproducible without a dependency.
    let mut state = 0x0852_0860_1234_5678u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };

    assert!(verify(CS).is_ok(), "the valid CS fixture must still verify");
    assert!(
        verify_with_psv0(CS).is_ok(),
        "the valid CS fixture must still verify with PSV0 checks"
    );

    let mut errors = 0;
    let mut checked_errors = 0;
    for case in 0..1024 {
        let len = 32 + (next() as usize) % 225;
        let mut bytes = vec![0u8; len];
        for byte in &mut bytes {
            *byte = next() as u8;
        }
        if case % 2 == 0 {
            bytes[..4].copy_from_slice(b"DXBC");
        }
        if case % 4 == 1 {
            bytes[24..28].copy_from_slice(&(len as u32).to_le_bytes());
        }
        let outcome = std::panic::catch_unwind(|| (verify(&bytes), verify_with_psv0(&bytes)));
        let (default, checked) = outcome.unwrap_or_else(|_| {
            panic!("a verify entry point panicked on case {case}: {bytes:02x?}")
        });
        errors += usize::from(default.is_err());
        checked_errors += usize::from(checked.is_err());
    }
    assert!(errors > 0, "verify accepted every arbitrary slice");
    assert!(
        checked_errors > 0,
        "verify_with_psv0 accepted every arbitrary slice"
    );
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

#[test]
fn intrinsics_tsv_keeps_example_control_whitespace_in_one_field() {
    let mut inventory = intrinsics::Inventory {
        symbols: vec![intrinsics::Symbol {
            symbol: "xbox.TestOp".into(),
            total: 1,
            shaders: 1,
            signatures: vec![intrinsics::Signature {
                types: vec!["i32".into()],
                count: 1,
                example: "example.dxbc".into(),
            }],
        }],
        skipped: vec![],
    };
    assert_eq!(
        inventory.to_tsv(),
        "symbol\ttotal\tshaders\tsignature\tcalls\texample\n\
         xbox.TestOp\t1\t1\ti32\t1\texample.dxbc\nskipped: 0\n"
    );

    inventory.symbols[0].signatures[0].example = "one\ttwo\nthree\rfour.dxbc".into();
    assert_eq!(
        inventory.to_tsv(),
        "symbol\ttotal\tshaders\tsignature\tcalls\texample\n\
         xbox.TestOp\t1\t1\ti32\t1\tone\\ttwo\\nthree\\rfour.dxbc\nskipped: 0\n"
    );
    assert_eq!(
        inventory.to_json(),
        concat!(
            r#"{"symbols":[{"symbol":"xbox.TestOp","total":1,"shaders":1,"signatures":["#,
            r#"{"types":["i32"],"count":1,"example":"one\ttwo\nthree\rfour.dxbc"}]}],"skipped":[]}"#,
            "\n"
        )
    );
}

#[test]
fn intrinsics_inventory_is_empty_for_clean_fixtures_and_aggregates_console_calls() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("intrinsics-inventory-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("control.dxbc"),
        repack(CONTROL_60, Some(RuntimeVersion::V0)),
    )
    .unwrap();
    fs::write(dir.join("bad.dxbc"), [0u8, 1, 2, 3]).unwrap();

    let inventory = intrinsics::scan(&dir).unwrap();
    assert!(inventory.symbols.is_empty());
    assert_eq!(inventory.skipped.len(), 1);
    assert_eq!(inventory.skipped[0].path, "bad.dxbc");
    assert!(inventory.to_tsv().contains("skipped: 1"));

    let mut module = Module::default();
    let void = module.void();
    let i32_ty = module.int(32);
    let main_ty = module.func_ty(void, vec![]);
    let test_ty = module.func_ty(void, vec![i32_ty, i32_ty, i32_ty]);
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
    fs::write(
        dir.join("xbox.dxbc"),
        repack(&module.write(Target::host()), Some(RuntimeVersion::V0)),
    )
    .unwrap();

    let first = intrinsics::scan(&dir).unwrap();
    let second = intrinsics::scan(&dir).unwrap();
    assert_eq!(first.to_tsv(), second.to_tsv());
    assert_eq!(first.to_json(), second.to_json());
    assert_eq!(first.skipped.len(), 1);
    assert_eq!(first.symbols.len(), 1);
    let symbol = &first.symbols[0];
    assert_eq!(symbol.symbol, "xbox.TestOp");
    assert_eq!(symbol.total, 2);
    assert_eq!(symbol.shaders, 1);
    assert_eq!(symbol.signatures[0].types, ["i32", "i32", "i32"]);
    assert_eq!(symbol.signatures[0].count, 2);
    assert_eq!(symbol.signatures[0].example, "xbox.dxbc");
    println!("{}", first.to_tsv());

    fs::remove_dir_all(dir).unwrap();
}
