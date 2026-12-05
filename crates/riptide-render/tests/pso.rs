use std::convert::Infallible;

use riptide_pack::{Pack, PackBuilder, PackMiss, PackReader, PipelineKey, Stage};
use riptide_render::pipeline_source::{
    PackSource, PipelineSource, SourceError, SourcePsoError, build_and_create_from_source,
};
use riptide_render::pso::*;

#[derive(Debug, PartialEq)]
enum Create {
    RootSignature,
    Graphics {
        root_signature: u32,
        vs: Option<Vec<u8>>,
        ps: Option<Vec<u8>>,
        ms: Option<Vec<u8>>,
        rtv_formats: [Format; 8],
        dsv_format: Format,
    },
    Compute {
        root_signature: u32,
        cs: Vec<u8>,
    },
}

#[derive(Default)]
struct FakeDevice<'a> {
    expected_root_signature: Option<&'a RootSignatureDesc<'a>>,
    expected_graphics: Option<GraphicsPipelineDesc<'a, u32>>,
    expected_compute: Option<ComputePipelineDesc<'a, u32>>,
    creates: Vec<Create>,
}

impl PipelineDevice for FakeDevice<'_> {
    type RootSignature = u32;
    type Pipeline = u32;
    type Error = Infallible;

    fn create_root_signature(
        &mut self,
        desc: &RootSignatureDesc<'_>,
    ) -> Result<Self::RootSignature, Self::Error> {
        self.creates.push(Create::RootSignature);
        if let Some(expected) = self.expected_root_signature {
            assert_eq!(desc, expected);
        }
        Ok(77)
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        self.creates.push(Create::Graphics {
            root_signature: *desc.root_signature,
            vs: desc.vs.map(<[u8]>::to_vec),
            ps: desc.ps.map(<[u8]>::to_vec),
            ms: desc.ms.map(<[u8]>::to_vec),
            rtv_formats: desc.rtv_formats,
            dsv_format: desc.dsv_format,
        });
        if let Some(expected) = &self.expected_graphics {
            assert_eq!(desc, expected);
        }
        Ok(120)
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        self.creates.push(Create::Compute {
            root_signature: *desc.root_signature,
            cs: desc.cs.to_vec(),
        });
        if let Some(expected) = &self.expected_compute {
            assert_eq!(desc, expected);
        }
        Ok(121)
    }
}

fn pack_bytes<const N: usize>(stages: [(Stage, &[u8]); N]) -> (Vec<u8>, [PipelineKey; N]) {
    let mut builder = PackBuilder::default();
    let keys = stages.map(|(stage, blob)| {
        builder
            .add(stage, blob, b"synthetic pack flags", blob.to_vec())
            .unwrap()
    });
    (builder.build().unwrap().0, keys)
}

fn default_graphics_desc() -> GraphicsPipelineDesc<'static, u32> {
    GraphicsPipelineDesc {
        root_signature: &77,
        vs: None,
        ps: None,
        ms: None,
        input_layout: &[],
        blend_state: BlendDesc {
            alpha_to_coverage_enable: false,
            independent_blend_enable: false,
            render_target: [RenderTargetBlendDesc {
                blend_enable: false,
                logic_op_enable: false,
                src_blend: 2,  // ONE
                dest_blend: 1, // ZERO
                blend_op: 1,   // ADD
                src_blend_alpha: 2,
                dest_blend_alpha: 1,
                blend_op_alpha: 1,
                logic_op: 4, // NOOP
                render_target_write_mask: 0x0f,
            }; 8],
        },
        sample_mask: u32::MAX,
        rasterizer_state: RasterizerDesc {
            fill_mode: 3, // SOLID
            cull_mode: 3, // BACK
            front_counter_clockwise: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            multisample_enable: false,
            antialiased_line_enable: false,
            forced_sample_count: 0,
            conservative_raster: 0, // OFF
        },
        depth_stencil_state: DepthStencilDesc {
            depth_enable: false,
            depth_write_mask: 0, // ZERO
            depth_func: 2,       // LESS
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: StencilOpDesc {
                stencil_fail_op: 1, // KEEP
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8, // ALWAYS
            },
            back_face: StencilOpDesc {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
        },
        primitive_topology_type: PrimitiveTopologyType::Triangle,
        num_render_targets: 0,
        rtv_formats: [Format(0); 8],
        dsv_format: Format(0),
        sample_desc: SampleDesc {
            count: 1,
            quality: 0,
        },
        node_mask: 0,
        flags: 0,
    }
}

#[test]
fn creates_vertex_pixel_graphics_with_the_pack_blobs_and_graphics_state() {
    let (bytes, keys) = pack_bytes([(Stage::Ps, b"DXIL\x02"), (Stage::Vs, b"DXIL\x01")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc {
        flags: 1, // ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
        ..RootSignatureDesc::default()
    };
    let layout = [
        InputElementDesc {
            semantic_name: c"POSITION",
            semantic_index: 0,
            format: Format(6), // R32G32B32_FLOAT
            input_slot: 0,
            aligned_byte_offset: 0,
            input_slot_class: 0, // PER_VERTEX_DATA
            instance_data_step_rate: 0,
        },
        InputElementDesc {
            semantic_name: c"COLOR",
            semantic_index: 0,
            format: Format(28), // R8G8B8A8_UNORM
            input_slot: 1,
            aligned_byte_offset: 0,
            input_slot_class: 1, // PER_INSTANCE_DATA
            instance_data_step_rate: 1,
        },
    ];
    let state = GraphicsState {
        input_layout: &layout,
        rtv_formats: &[Format(28), Format(10)],
        dsv_format: Format(40),
        node_mask: 1,
        flags: 1,
        ..GraphicsState::default()
    };
    let rtv_formats = [
        Format(28),
        Format(10),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
    ];
    let mut device = FakeDevice {
        expected_root_signature: Some(&root),
        expected_graphics: Some(GraphicsPipelineDesc {
            vs: Some(b"DXIL\x01"),
            ps: Some(b"DXIL\x02"),
            input_layout: &layout,
            num_render_targets: 2,
            rtv_formats,
            dsv_format: Format(40),
            node_mask: 1,
            flags: 1,
            ..default_graphics_desc()
        }),
        ..FakeDevice::default()
    };

    let handles = build_and_create(
        &mut device,
        &mut pack,
        &keys,
        &root,
        PipelineKind::Graphics(&state),
    )
    .unwrap();

    assert_eq!(handles.root_signature, 77);
    assert_eq!(handles.pipeline, 120);
    // Create the root signature once, then create one graphics PSO with it.
    assert_eq!(
        device.creates,
        [
            Create::RootSignature,
            Create::Graphics {
                root_signature: 77,
                vs: Some(b"DXIL\x01".to_vec()),
                ps: Some(b"DXIL\x02".to_vec()),
                ms: None,
                rtv_formats,
                dsv_format: Format(40),
            },
        ]
    );
}

#[test]
fn creates_compute_with_the_pack_blob_and_compute_state() {
    let (bytes, keys) = pack_bytes([(Stage::Cs, b"DXIL\x03")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc {
        parameters: &[RootParameter {
            parameter: RootParameterKind::Constants {
                shader_register: 2,
                register_space: 1,
                num_32_bit_values: 8,
            },
            shader_visibility: ShaderVisibility::All,
        }],
        ..RootSignatureDesc::default()
    };
    let mut device = FakeDevice {
        expected_root_signature: Some(&root),
        expected_compute: Some(ComputePipelineDesc {
            root_signature: &77,
            cs: b"DXIL\x03",
            node_mask: 1,
            flags: 1, // DEBUG
        }),
        ..FakeDevice::default()
    };

    let handles = build_and_create(
        &mut device,
        &mut pack,
        &keys,
        &root,
        PipelineKind::Compute(ComputeState {
            node_mask: 1,
            flags: 1,
        }),
    )
    .unwrap();

    assert_eq!(handles.root_signature, 77);
    assert_eq!(handles.pipeline, 121);
    // Create the root signature once, then create one compute PSO with it.
    assert_eq!(
        device.creates,
        [
            Create::RootSignature,
            Create::Compute {
                root_signature: 77,
                cs: b"DXIL\x03".to_vec(),
            },
        ]
    );
}

#[test]
fn source_builds_hash_each_entry_once() {
    let (bytes, [cs, vs]) = pack_bytes([(Stage::Cs, b"compute"), (Stage::Vs, b"vertex")]);
    let mut reader = PackReader::open(bytes).unwrap();
    assert_eq!(reader.blob_hashes(), 0);
    let root = RootSignatureDesc::default();
    let graphics = GraphicsState::default();
    let mut device = FakeDevice {
        expected_root_signature: Some(&root),
        expected_graphics: Some(GraphicsPipelineDesc {
            vs: Some(b"vertex"),
            ..default_graphics_desc()
        }),
        expected_compute: Some(ComputePipelineDesc {
            root_signature: &77,
            cs: b"compute",
            node_mask: 0,
            flags: 0,
        }),
        ..FakeDevice::default()
    };

    let mut source = PackSource::new(&mut reader);
    for _ in 0..10 {
        for (key, kind, pipeline) in [
            (cs, PipelineKind::Compute(ComputeState::default()), 121),
            (vs, PipelineKind::Graphics(&graphics), 120),
        ] {
            assert_eq!(
                build_and_create_from_source(&mut device, &mut source, &[key], &root, kind),
                Ok(CreatedPipeline {
                    pipeline,
                    root_signature: 77,
                })
            );
        }
    }

    assert_eq!(reader.blob_hashes(), 2);
    assert_eq!(reader.coverage().get(Stage::Cs).hits, 10);
    assert_eq!(reader.coverage().get(Stage::Vs).hits, 10);
    println!(
        "builds=20 blob_hashes={} entries={}",
        reader.blob_hashes(),
        reader.entries().count()
    );
}

#[test]
fn source_passes_both_graphics_stages_to_the_device() {
    let (bytes, keys) = pack_bytes([(Stage::Ps, b"pixel"), (Stage::Vs, b"vertex")]);
    let mut reader = PackReader::open(bytes).unwrap();
    let mut device = FakeDevice {
        expected_graphics: Some(GraphicsPipelineDesc {
            vs: Some(b"vertex"),
            ps: Some(b"pixel"),
            ..default_graphics_desc()
        }),
        ..FakeDevice::default()
    };

    let created = build_and_create_from_source(
        &mut device,
        &mut PackSource::new(&mut reader),
        &keys,
        &RootSignatureDesc::default(),
        PipelineKind::Graphics(&GraphicsState::default()),
    )
    .unwrap();
    assert_eq!(created.pipeline, 120);
}

#[test]
fn source_names_misses_and_stage_mismatches_before_creation() {
    let (bytes, [cs, vs]) = pack_bytes([(Stage::Cs, b"compute"), (Stage::Vs, b"vertex")]);
    let mut reader = PackReader::open(bytes).unwrap();
    let mut source = PackSource::new(&mut reader);
    let mut device = FakeDevice::default();
    let root = RootSignatureDesc::default();
    let graphics = GraphicsState::default();

    assert_eq!(
        source.resolve(&cs, Stage::Ps),
        Err(SourceError::StageMismatch {
            key: cs.hash,
            requested: Stage::Ps,
            actual: Stage::Cs,
        })
    );
    let wrong_stage = PipelineKey {
        stage: Stage::Ps,
        hash: cs.hash,
    };
    let missing = PipelineKey::derive(Stage::Ps, b"absent", b"");
    for (key, error) in [
        (
            wrong_stage,
            SourceError::StageMismatch {
                key: cs.hash,
                requested: Stage::Ps,
                actual: Stage::Cs,
            },
        ),
        (
            missing,
            SourceError::Miss(PackMiss {
                key: missing.hash,
                stage: missing.stage,
            }),
        ),
    ] {
        assert_eq!(
            build_and_create_from_source(
                &mut device,
                &mut source,
                &[vs, key],
                &root,
                PipelineKind::Graphics(&graphics),
            ),
            Err(SourcePsoError::Source(error))
        );
    }
    assert!(device.creates.is_empty());
    assert_eq!(reader.blob_hashes(), 1); // Only the valid VS was hashed.
}

#[test]
fn source_names_a_corrupt_blob_without_rejecting_the_other_entry() {
    let (mut bytes, [cs, vs]) = pack_bytes([(Stage::Cs, b"compute"), (Stage::Vs, b"vertex")]);
    let (entry, blob) = Pack::parse(&bytes)
        .unwrap()
        .entries()
        .enumerate()
        .find(|(_, blob)| blob.key == cs)
        .unwrap();
    bytes[blob.blob_range.start] ^= 1;
    let mut reader = PackReader::open(bytes).unwrap();
    assert_eq!(reader.blob_hashes(), 0);
    let mut source = PackSource::new(&mut reader);
    let mut device = FakeDevice::default();
    let root = RootSignatureDesc::default();
    let graphics = GraphicsState::default();

    assert_eq!(
        build_and_create_from_source(
            &mut device,
            &mut source,
            &[cs],
            &root,
            PipelineKind::Compute(ComputeState::default()),
        ),
        Err(SourcePsoError::Source(SourceError::BlobHashMismatch {
            key: cs,
            entry,
        }))
    );
    assert!(device.creates.is_empty());
    assert_eq!(
        build_and_create_from_source(
            &mut device,
            &mut source,
            &[vs],
            &root,
            PipelineKind::Graphics(&graphics),
        )
        .unwrap()
        .pipeline,
        120
    );
}

#[test]
fn creates_mesh_graphics_with_the_pack_blob_and_no_input_layout() {
    let (bytes, keys) = pack_bytes([(Stage::Ms, b"DXIL\x06"), (Stage::Ps, b"DXIL\x02")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let ranges = [DescriptorRange {
        range_type: DescriptorRangeType::Srv,
        num_descriptors: 4,
        base_shader_register: 0,
        register_space: 2,
        flags: 0,
        offset_in_descriptors_from_table_start: u32::MAX,
    }];
    let parameters = [RootParameter {
        parameter: RootParameterKind::DescriptorTable(&ranges),
        shader_visibility: ShaderVisibility::Mesh,
    }];
    let root = RootSignatureDesc {
        parameters: &parameters,
        static_samplers: &[StaticSamplerDesc {
            filter: 0,    // MIN_MAG_MIP_POINT
            address_u: 3, // CLAMP
            address_v: 3,
            address_w: 3,
            mip_lod_bias: 0.0,
            max_anisotropy: 1,
            comparison_func: 8, // ALWAYS
            border_color: 0,    // TRANSPARENT_BLACK
            min_lod: 0.0,
            max_lod: f32::MAX,
            shader_register: 0,
            register_space: 2,
            shader_visibility: ShaderVisibility::Mesh,
        }],
        flags: 0,
    };
    let state = GraphicsState {
        rtv_formats: &[Format(87)], // B8G8R8A8_UNORM
        primitive_topology_type: PrimitiveTopologyType::Line,
        ..GraphicsState::default()
    };
    let rtv_formats = [
        Format(87),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
        Format(0),
    ];
    let mut device = FakeDevice {
        expected_root_signature: Some(&root),
        expected_graphics: Some(GraphicsPipelineDesc {
            ps: Some(b"DXIL\x02"),
            ms: Some(b"DXIL\x06"),
            num_render_targets: 1,
            rtv_formats,
            primitive_topology_type: PrimitiveTopologyType::Line,
            ..default_graphics_desc()
        }),
        ..FakeDevice::default()
    };

    let handles = build_and_create(
        &mut device,
        &mut pack,
        &keys,
        &root,
        PipelineKind::Graphics(&state),
    )
    .unwrap();

    assert_eq!(handles.root_signature, 77);
    assert_eq!(handles.pipeline, 120);
    assert_eq!(
        device.creates,
        [
            Create::RootSignature,
            Create::Graphics {
                root_signature: 77,
                vs: None,
                ps: Some(b"DXIL\x02".to_vec()),
                ms: Some(b"DXIL\x06".to_vec()),
                rtv_formats,
                dsv_format: Format(0),
            },
        ]
    );
}

fn assert_rejected(
    bytes: &[u8],
    keys: &[PipelineKey],
    kind: PipelineKind<'_>,
    error: PsoError<Infallible>,
) {
    let mut pack = Pack::parse(bytes).unwrap();
    let mut device = FakeDevice::default();
    assert_eq!(
        build_and_create(
            &mut device,
            &mut pack,
            keys,
            &RootSignatureDesc::default(),
            kind
        ),
        Err(error)
    );
    assert!(device.creates.is_empty());
}

#[test]
fn rejects_each_unsupported_stage_by_stage_and_key() {
    let state = GraphicsState::default();
    for stage in [Stage::Hs, Stage::Ds, Stage::Gs, Stage::As] {
        let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (stage, b"unsupported")]);
        assert_rejected(
            &bytes,
            &keys,
            PipelineKind::Graphics(&state),
            PsoError::UnsupportedStage {
                stage,
                key: keys[1].hash,
            },
        );
    }
}

#[test]
fn propagates_the_pack_miss_without_creating_anything() {
    let (bytes, [vs, _]) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ps, b"pixel")]);
    let ps = PipelineKey::derive(Stage::Ps, b"pixel", b"other flags");
    assert_rejected(
        &bytes,
        &[vs, ps],
        PipelineKind::Graphics(&GraphicsState::default()),
        PsoError::PackMiss(PackMiss {
            stage: ps.stage,
            key: ps.hash,
        }),
    );
}

#[test]
fn rejects_invalid_shader_inputs_before_device_calls() {
    let (bytes, [vs, ps, cs, empty_cs, second_cs]) = pack_bytes([
        (Stage::Vs, b"vertex"),
        (Stage::Ps, b"pixel"),
        (Stage::Cs, b"compute"),
        (Stage::Cs, b""),
        (Stage::Cs, b"other compute"),
    ]);
    let wrong_stage = PipelineKey {
        stage: Stage::Ps,
        hash: cs.hash,
    };
    let state = GraphicsState::default();
    let graphics = PipelineKind::Graphics(&state);
    let compute = PipelineKind::Compute(ComputeState::default());

    // Zero numthreads on any axis: ComputeState has no such field, and bytecode is opaque here.
    // Missing root signature: the builder requires a description, and each PSO has a reference.
    // The rule for an omitted PS is pending in #285.
    let cases: [(_, &[_], _, _); 5] = [
        (
            "Graphics requires a VS or MS",
            &[ps],
            graphics,
            PsoError::MissingVertexOrMesh,
        ),
        (
            "Compute requires a CS",
            &[],
            compute,
            PsoError::MissingCompute,
        ),
        (
            "A pack entry must match the requested stage as well as the hash",
            &[vs, wrong_stage],
            graphics,
            PsoError::PackMiss(PackMiss {
                stage: Stage::Ps,
                key: cs.hash,
            }),
        ),
        (
            "A shader blob must not be empty",
            &[empty_cs],
            compute,
            PsoError::EmptyBytecode {
                stage: Stage::Cs,
                key: empty_cs.hash,
            },
        ),
        (
            "A second shader for the same stage must not replace the first",
            &[cs, second_cs],
            compute,
            PsoError::DuplicateStage {
                stage: Stage::Cs,
                key: second_cs.hash,
            },
        ),
    ];
    for (rule, keys, kind, error) in cases {
        let mut pack = Pack::parse(&bytes).unwrap();
        let mut device = FakeDevice::default();
        let result = build_and_create(
            &mut device,
            &mut pack,
            keys,
            &RootSignatureDesc::default(),
            kind,
        );
        assert_eq!(result, Err(error), "{rule}");
        assert!(device.creates.is_empty(), "{rule}: {:?}", device.creates);
    }
}

#[test]
fn rejects_mixed_compute_and_graphics_in_either_pipeline_kind() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Cs, b"compute")]);
    let state = GraphicsState::default();
    for kind in [
        PipelineKind::Graphics(&state),
        PipelineKind::Compute(ComputeState::default()),
    ] {
        assert_rejected(&bytes, &keys, kind, PsoError::MixedStages);
    }
}

#[test]
fn rejects_incompatible_mesh_and_graphics_inputs() {
    let (bytes, [vs, ms]) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ms, b"mesh")]);
    assert_rejected(
        &bytes,
        &[vs, ms],
        PipelineKind::Graphics(&GraphicsState::default()),
        PsoError::VertexAndMesh,
    );
    let state = GraphicsState {
        input_layout: &[InputElementDesc {
            semantic_name: c"POSITION",
            semantic_index: 0,
            format: Format(6),
            input_slot: 0,
            aligned_byte_offset: 0,
            input_slot_class: 0,
            instance_data_step_rate: 0,
        }],
        ..GraphicsState::default()
    };
    assert_rejected(
        &bytes,
        &[ms],
        PipelineKind::Graphics(&state),
        PsoError::MeshInputLayout,
    );
}

#[test]
fn rejects_more_than_eight_render_targets() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex")]);
    let state = GraphicsState {
        rtv_formats: &[Format(28); 9],
        ..GraphicsState::default()
    };
    assert_rejected(
        &bytes,
        &keys,
        PipelineKind::Graphics(&state),
        PsoError::TooManyRenderTargets { count: 9 },
    );
}

#[test]
fn rejects_nonzero_per_vertex_step_rate_before_creation() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let root = RootSignatureDesc {
        flags: 1, // ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
        ..RootSignatureDesc::default()
    };
    let position = InputElementDesc {
        semantic_name: c"POSITION",
        semantic_index: 0,
        format: Format(6), // R32G32B32_FLOAT
        input_slot: 0,
        aligned_byte_offset: 0,
        input_slot_class: 0, // PER_VERTEX_DATA
        instance_data_step_rate: 0,
    };
    let layout = [
        position,
        InputElementDesc {
            semantic_name: c"NORMAL",
            input_slot: 1,
            instance_data_step_rate: 1,
            ..position
        },
    ];
    let state = GraphicsState {
        input_layout: &layout,
        ..GraphicsState::default()
    };
    let mut device = FakeDevice {
        expected_graphics: Some(GraphicsPipelineDesc {
            vs: Some(b"vertex"),
            input_layout: &layout,
            ..default_graphics_desc()
        }),
        ..FakeDevice::default()
    };

    let result = build_and_create(
        &mut device,
        &mut pack,
        &keys,
        &root,
        PipelineKind::Graphics(&state),
    );
    assert!(device.creates.is_empty(), "{:?}", device.creates);
    assert_eq!(
        result,
        Err(PsoError::PerVertexStepRate {
            index: 1,
            instance_data_step_rate: 1,
        })
    );
}

fn assert_target_zero_logic_op_rejected(blend_enable: bool, independent_blend_enable: bool) {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ps, b"pixel")]);
    let mut state = GraphicsState {
        rtv_formats: &[Format(28)], // R8G8B8A8_UNORM
        ..GraphicsState::default()
    };
    state.blend_state.render_target[0].logic_op_enable = true;
    state.blend_state.render_target[0].blend_enable = blend_enable;
    state.blend_state.independent_blend_enable = independent_blend_enable;
    let mut pack = Pack::parse(&bytes).unwrap();
    let mut device = FakeDevice::default();

    let result = build_and_create(
        &mut device,
        &mut pack,
        &keys,
        &RootSignatureDesc::default(),
        PipelineKind::Graphics(&state),
    );
    assert!(device.creates.is_empty(), "{:?}", device.creates);
    assert_eq!(
        result,
        Err(PsoError::TargetZeroLogicOpBlendConflict {
            blend_enable,
            independent_blend_enable,
        })
    );
}

#[test]
fn rejects_target_zero_logic_op_with_blend_enabled() {
    assert_target_zero_logic_op_rejected(true, false);
}

#[test]
fn rejects_target_zero_logic_op_with_independent_blend_enabled() {
    assert_target_zero_logic_op_rejected(false, true);
}

#[test]
fn preserves_blend_state_outside_target_zero_logic_op_conflicts() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ps, b"pixel")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let formats = [Format(28); 2]; // R8G8B8A8_UNORM
    let default = GraphicsState::default().blend_state;

    let mut logic_only = default;
    logic_only.render_target[0].logic_op_enable = true;

    let mut independent = default;
    independent.independent_blend_enable = true;
    independent.render_target[0].blend_enable = true;

    let mut other_target = independent;
    other_target.render_target[1].logic_op_enable = true;
    other_target.render_target[1].blend_enable = true;

    let mut no_targets = logic_only;
    no_targets.render_target[0].blend_enable = true;
    no_targets.independent_blend_enable = true;

    for (blend_state, rtv_formats) in [
        (logic_only, &formats[..1]),
        (independent, &formats[..]),
        (other_target, &formats[..]),
        (other_target, &formats[..1]),
        (no_targets, &formats[..0]),
    ] {
        let state = GraphicsState {
            blend_state,
            rtv_formats,
            ..GraphicsState::default()
        };
        let mut expected_formats = [Format::UNKNOWN; MAX_RENDER_TARGETS];
        expected_formats[..rtv_formats.len()].copy_from_slice(rtv_formats);
        let mut device = FakeDevice {
            expected_graphics: Some(GraphicsPipelineDesc {
                vs: Some(b"vertex"),
                ps: Some(b"pixel"),
                blend_state,
                num_render_targets: rtv_formats.len() as u32,
                rtv_formats: expected_formats,
                ..default_graphics_desc()
            }),
            ..FakeDevice::default()
        };

        build_and_create(
            &mut device,
            &mut pack,
            &keys,
            &RootSignatureDesc::default(),
            PipelineKind::Graphics(&state),
        )
        .unwrap();
        assert!(matches!(
            device.creates.as_slice(),
            [Create::RootSignature, Create::Graphics { .. }]
        ));
    }
}

#[test]
fn rejects_forced_sampling_with_depth_or_stencil_before_creation() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ps, b"pixel")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    for (depth_enable, stencil_enable) in [(true, false), (false, true), (true, true)] {
        let mut state = GraphicsState {
            rtv_formats: &[Format(28)], // R8G8B8A8_UNORM
            dsv_format: Format(45),     // D24_UNORM_S8_UINT
            ..GraphicsState::default()
        };
        state.rasterizer_state.forced_sample_count = 4;
        state.depth_stencil_state.depth_enable = depth_enable;
        state.depth_stencil_state.stencil_enable = stencil_enable;
        let mut device = FakeDevice::default();

        let result = build_and_create(
            &mut device,
            &mut pack,
            &keys,
            &RootSignatureDesc::default(),
            PipelineKind::Graphics(&state),
        );
        assert!(
            device.creates.is_empty(),
            "depth_enable={depth_enable}, stencil_enable={stencil_enable}: {:?}",
            device.creates
        );
        assert_eq!(
            result,
            Err(PsoError::ForcedSampleCountDepthStencilConflict {
                forced_sample_count: 4,
                depth_enable,
                stencil_enable,
            })
        );
    }
}

#[test]
fn creates_graphics_with_forced_sampling_or_depth_stencil_alone() {
    let (bytes, keys) = pack_bytes([(Stage::Vs, b"vertex"), (Stage::Ps, b"pixel")]);
    let mut pack = Pack::parse(&bytes).unwrap();
    let mut rtv_formats = [Format::UNKNOWN; MAX_RENDER_TARGETS];
    rtv_formats[0] = Format(28); // R8G8B8A8_UNORM
    for (forced_sample_count, depth_enable, stencil_enable, dsv_format) in [
        (4, false, false, Format::UNKNOWN),
        (0, true, true, Format(45)), // D24_UNORM_S8_UINT
    ] {
        let mut state = GraphicsState {
            rtv_formats: &rtv_formats[..1],
            dsv_format,
            ..GraphicsState::default()
        };
        state.rasterizer_state.forced_sample_count = forced_sample_count;
        state.depth_stencil_state.depth_enable = depth_enable;
        state.depth_stencil_state.stencil_enable = stencil_enable;
        let mut device = FakeDevice {
            expected_graphics: Some(GraphicsPipelineDesc {
                vs: Some(b"vertex"),
                ps: Some(b"pixel"),
                rasterizer_state: state.rasterizer_state,
                depth_stencil_state: state.depth_stencil_state,
                num_render_targets: 1,
                rtv_formats,
                dsv_format,
                ..default_graphics_desc()
            }),
            ..FakeDevice::default()
        };

        build_and_create(
            &mut device,
            &mut pack,
            &keys,
            &RootSignatureDesc::default(),
            PipelineKind::Graphics(&state),
        )
        .unwrap();
        assert!(matches!(
            device.creates.as_slice(),
            [Create::RootSignature, Create::Graphics { .. }]
        ));
    }
}
