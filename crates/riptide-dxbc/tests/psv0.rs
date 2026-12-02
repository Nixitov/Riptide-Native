use riptide_dxbc::{
    Container,
    psv0::{
        BuildError, ComputeResourceBinding, ComputeResourceKind, Psv0, ResourceViewKind,
        RuntimeVersion,
    },
};

const RESOURCE_FIXTURE: &[u8] = include_bytes!("fixtures/cs_resources/cs_6_0.dxbc");
const BINDINGS: [ComputeResourceBinding; 4] = [
    ComputeResourceBinding {
        kind: ComputeResourceKind::Uav {
            kind: ResourceViewKind::StructuredBuffer,
            has_counter: false,
            used_by_atomic64: false,
        },
        space: 3,
        first_register: 2,
        last_register: 2,
    },
    ComputeResourceBinding {
        kind: ComputeResourceKind::Srv(ResourceViewKind::Texture2D),
        space: 2,
        first_register: 3,
        last_register: 4,
    },
    ComputeResourceBinding {
        kind: ComputeResourceKind::Sampler,
        space: 2,
        first_register: 1,
        last_register: 1,
    },
    ComputeResourceBinding {
        kind: ComputeResourceKind::ConstantBuffer,
        space: 1,
        first_register: 7,
        last_register: 7,
    },
];

fn payload(container: &[u8]) -> &[u8] {
    let parsed = Container::parse(container).unwrap();
    let part = parsed.parts.iter().find(|p| p.fourcc == *b"PSV0").unwrap();
    &container[part.data_range.clone()]
}

fn build_resource_fixture(bindings: &[ComputeResourceBinding]) -> Result<Psv0, BuildError> {
    Psv0::build_compute_with_resources([4, 2, 1], RuntimeVersion::V4, "main", bindings)
}

#[test]
fn builds_the_same_compute_resource_records_as_dxc() {
    let built = build_resource_fixture(&BINDINGS).unwrap();
    let bytes = built.to_bytes();
    assert_eq!(bytes, payload(RESOURCE_FIXTURE));
    assert_eq!(Psv0::parse(&bytes).unwrap(), built);
    assert_eq!(repack_resource_fixture(&built), RESOURCE_FIXTURE);
}

fn repack_resource_fixture(psv: &Psv0) -> Vec<u8> {
    Container::parse(RESOURCE_FIXTURE)
        .unwrap()
        .replace_part(*b"PSV0", &psv.to_bytes())
        .unwrap()
}

#[test]
fn rejects_stale_compute_resource_records() {
    use riptide_dxbc::psv0::ResourceBindingMismatch;

    let expected = Psv0::parse(payload(RESOURCE_FIXTURE)).unwrap();
    let rebuilt = build_resource_fixture(&BINDINGS).unwrap();
    assert_eq!(rebuilt.check_resource_bindings(&expected), Ok(()));

    let removed_uav = build_resource_fixture(&BINDINGS[1..]).unwrap();
    assert_eq!(
        removed_uav.check_resource_bindings(&expected),
        Err(ResourceBindingMismatch)
    );

    let mut bindings = BINDINGS;
    bindings[1].last_register = 3;
    let shortened_srv_range = build_resource_fixture(&bindings).unwrap();
    assert_eq!(
        shortened_srv_range.check_resource_bindings(&expected),
        Err(ResourceBindingMismatch)
    );
}

#[test]
fn rejects_invalid_compute_resource_ranges() {
    let mut invalid = BINDINGS[1];
    invalid.last_register = invalid.first_register - 1;
    assert_eq!(
        build_resource_fixture(&[invalid]),
        Err(BuildError::InvalidResourceRange)
    );
}

#[test]
fn rejects_invalid_compute_resource_record_stride() {
    use riptide_dxbc::psv0::{ErrorKind, ParseError};

    let mut bad = payload(RESOURCE_FIXTURE).to_vec();
    let stride_offset = 4 + RuntimeVersion::V4.size() as usize + 4;
    bad[stride_offset..stride_offset + 4].copy_from_slice(&12u32.to_le_bytes());
    assert_eq!(
        Psv0::parse(&bad),
        Err(ParseError {
            kind: ErrorKind::ResourceStride,
            offset: stride_offset,
        })
    );
}

#[test]
fn builds_legacy_compute_resource_record_widths() {
    for version in [RuntimeVersion::V0, RuntimeVersion::V1, RuntimeVersion::V2] {
        let built =
            Psv0::build_compute_with_resources([4, 2, 1], version, "main", &BINDINGS).unwrap();
        let bytes = built.to_bytes();
        let stride = 4 + version.size() as usize + 4;
        let width = if version == RuntimeVersion::V2 {
            24
        } else {
            16
        };
        assert_eq!(bytes[stride..stride + 4], u32::to_le_bytes(width));
        assert_eq!(Psv0::parse(&bytes).unwrap(), built);
    }
}

#[test]
#[ignore = "writes inputs for the pinned dxv cross-check"]
fn write_resource_dxv_inputs() {
    use std::{env, fs, path::PathBuf};

    let dir = PathBuf::from(env::var_os("RIPTIDE_PSV0_EVIDENCE_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    for (name, bindings) in [("rebuilt", BINDINGS.as_slice()), ("stale", &BINDINGS[1..])] {
        let psv = build_resource_fixture(bindings).unwrap();
        let bytes = repack_resource_fixture(&psv);
        Container::parse(&bytes).unwrap().verify_checksum().unwrap();
        fs::write(dir.join(format!("{name}.dxbc")), bytes).unwrap();
    }
}

#[test]
fn round_trips_dxc_compute_vertex_and_pixel() {
    for (profile, fixture) in [
        ("cs_6_0", include_bytes!("fixtures/cs_6_0.dxbc").as_slice()),
        ("vs_6_0", include_bytes!("fixtures/vs_6_0.dxbc").as_slice()),
        ("ps_6_0", include_bytes!("fixtures/ps_6_0.dxbc").as_slice()),
    ] {
        let bytes = payload(fixture);
        assert_eq!(Psv0::parse(bytes).unwrap().to_bytes(), bytes, "{profile}");
    }
}

#[test]
fn builds_compute_metadata_for_the_modules_validator_version() {
    use RuntimeVersion::*;

    let control: [u8; 32] = [
        24, 0, 0, 0, // Runtime-info size.
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // Stage union.
        0, 0, 0, 0, 255, 255, 255, 255, // No wave lane count constraint.
        0, 0, 0, 0, // No resources or extra tables.
    ];
    for (minor, version, size) in [
        (0, V0, 24),
        (1, V1, 36),
        (5, V1, 36),
        (6, V2, 48),
        (7, V2, 48),
        (8, V3, 52),
        (9, V3, 52),
        (10, V4, 60),
    ] {
        let selected = RuntimeVersion::for_validator(1, minor);
        assert_eq!(selected, version);
        let built = Psv0::build_compute([4, 2, 1], selected, "main").unwrap();
        let bytes = built.to_bytes();
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), size);
        let parsed = Psv0::parse(&bytes).unwrap();
        assert_eq!(parsed, built);
        assert!(parsed.resources().is_empty());
        assert_eq!(
            parsed.runtime().v2.as_ref().map(|v2| v2.thread_group_size),
            (minor >= 6).then_some([4, 2, 1])
        );
    }
    assert_eq!(
        Psv0::build_compute([1, 1, 1], V0, "main")
            .unwrap()
            .to_bytes(),
        control
    );
    assert_eq!(
        Psv0::build_compute([1, 1, 1], V4, "main")
            .unwrap()
            .to_bytes(),
        payload(include_bytes!("fixtures/cs_6_0.dxbc"))
    );
    assert_eq!(
        Psv0::build_compute([0, 1, 1], V0, "main"),
        Err(BuildError::ZeroThreadDimension)
    );
    assert_eq!(
        Psv0::build_compute([1, 1, 1], V4, "bad\0name"),
        Err(BuildError::InvalidEntryName)
    );
}

#[test]
fn decodes_vertex_signatures_and_the_input_dependency_table() {
    let parsed = Psv0::parse(payload(include_bytes!("fixtures/vs_6_0.dxbc"))).unwrap();
    let runtime = parsed.runtime();
    assert_eq!(runtime.v0.stage_data[0], 1); // Output position present.
    assert_eq!(runtime.v1.as_ref().unwrap().shader_stage, 1);
    assert_eq!(runtime.v3.as_ref().unwrap().entry_name_offset, 10);
    let sig = parsed.signatures().unwrap();
    assert_eq!(sig.string_table, b"\0POSITION\0main\0\0");
    assert_eq!(sig.semantic_indices, [0]);
    assert_eq!(sig.input[0].semantic_name_offset, 1);
    assert_eq!(sig.output[0].semantic_kind, 3); // SV_Position.
    assert_eq!(sig.input_to_output[0], [1, 2, 4, 8]);
}

#[test]
fn reads_record_extensions_and_preserves_unknown_trailing_data() {
    // V0 plus a future field, two extended resource records, then unknown bytes.
    let mut bytes: Vec<u8> = [
        28u32,
        0,
        0,
        0,
        0,
        0,
        u32::MAX,
        99,
        2,
        28,
        1,
        4,
        5,
        6,
        14,
        0,
        71,
        8,
        9,
        10,
        11,
        12,
        1,
        72,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    bytes.extend(b"suffix");
    let parsed = Psv0::parse(&bytes).unwrap();
    assert_eq!(parsed.runtime().version, RuntimeVersion::V0);
    assert_eq!(parsed.runtime().extension, 99u32.to_le_bytes());
    let [sampler, uav] = parsed.resources() else {
        panic!("expected two resources")
    };
    assert_eq!(
        (
            sampler.resource_type,
            sampler.space,
            sampler.lower_bound,
            sampler.upper_bound
        ),
        (1, 4, 5, 6)
    );
    assert_eq!(sampler.info1.as_ref().unwrap().resource_kind, 14);
    assert_eq!(uav.info1.as_ref().unwrap().flags, 1);
    assert_eq!(uav.extension, 72u32.to_le_bytes());
    assert_eq!(parsed.trailing_bytes(), b"suffix");
    assert_eq!(parsed.to_bytes(), bytes);
}

#[test]
fn reads_hull_view_id_masks_before_the_two_dependency_tables() {
    let bytes: Vec<u8> = [
        36u32,
        0,
        0,
        0,
        0,
        0,
        u32::MAX,
        0x0009_0103, // Hull, ViewID, nine patch vectors.
        0x0100_0000, // One input vector, no signature records.
        1,           // One output vector.
        0,
        0,
        0, // No resources, strings or semantic indices.
        10,
        20,
        30, // Output mask, then two words of patch mask.
        1,
        2,
        4,
        8, // One output mask for each of the four input components.
        11,
        12,
        21,
        22,
        31,
        32,
        41,
        42, // Two patch mask words per input component.
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let parsed = Psv0::parse(&bytes).unwrap();
    let sig = parsed.signatures().unwrap();
    assert_eq!(sig.view_id_output_masks[0], [10]);
    assert_eq!(sig.view_id_patch_or_primitive_mask, [20, 30]);
    assert_eq!(sig.input_to_output[0], [1, 2, 4, 8]);
    assert_eq!(sig.input_to_patch, [11, 12, 21, 22, 31, 32, 41, 42]);
    assert_eq!(parsed.to_bytes(), bytes);
}

#[test]
fn rejects_truncated_tables_and_unbounded_counts() {
    use riptide_dxbc::psv0::ErrorKind;

    let vertex = payload(include_bytes!("fixtures/vs_6_0.dxbc"));
    for end in 0..vertex.len() {
        let error = Psv0::parse(&vertex[..end]).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Truncated);
        assert!(error.offset <= end);
    }
    let mut bad = vertex.to_vec();
    bad[64..68].copy_from_slice(&u32::MAX.to_le_bytes());
    bad[68..72].copy_from_slice(&24u32.to_le_bytes());
    assert_eq!(Psv0::parse(&bad).unwrap_err().kind, ErrorKind::Truncated);
}
