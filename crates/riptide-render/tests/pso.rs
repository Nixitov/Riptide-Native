use std::convert::Infallible;

use riptide_pack::{Pack, PackBuilder, PackMiss, PipelineKey, Stage};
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
        if let Some(expected) = self.expected_root_signature {
            assert_eq!(desc, expected);
        }
        self.creates.push(Create::RootSignature);
        Ok(77)
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        if let Some(expected) = &self.expected_graphics {
            assert_eq!(desc, expected);
        }
        self.creates.push(Create::Graphics {
            root_signature: *desc.root_signature,
            vs: desc.vs.map(<[u8]>::to_vec),
            ps: desc.ps.map(<[u8]>::to_vec),
            ms: desc.ms.map(<[u8]>::to_vec),
            rtv_formats: desc.rtv_formats,
            dsv_format: desc.dsv_format,
        });
        Ok(120)
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        if let Some(expected) = &self.expected_compute {
            assert_eq!(desc, expected);
        }
        self.creates.push(Create::Compute {
            root_signature: *desc.root_signature,
            cs: desc.cs.to_vec(),
        });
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
    let layout = [InputElementDesc {
        semantic_name: c"POSITION",
        semantic_index: 0,
        format: Format(6), // R32G32B32_FLOAT
        input_slot: 0,
        aligned_byte_offset: 0,
        input_slot_class: 0, // PER_VERTEX_DATA
        instance_data_step_rate: 0,
    }];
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
fn rejects_missing_required_stages() {
    let (bytes, keys) = pack_bytes([(Stage::Ps, b"pixel")]);
    assert_rejected(
        &bytes,
        &keys,
        PipelineKind::Graphics(&GraphicsState::default()),
        PsoError::MissingVertexOrMesh,
    );
    assert_rejected(
        &bytes,
        &[],
        PipelineKind::Compute(ComputeState::default()),
        PsoError::MissingCompute,
    );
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
fn rejects_empty_or_duplicate_bytecode_with_the_stage_and_key() {
    let (bytes, [empty, cs, second_cs]) = pack_bytes([
        (Stage::Cs, b""),
        (Stage::Cs, b"compute"),
        (Stage::Cs, b"other compute"),
    ]);
    let kind = PipelineKind::Compute(ComputeState::default());
    assert_rejected(
        &bytes,
        &[empty],
        kind,
        PsoError::EmptyBytecode {
            stage: empty.stage,
            key: empty.hash,
        },
    );
    assert_rejected(
        &bytes,
        &[cs, second_cs],
        kind,
        PsoError::DuplicateStage {
            stage: second_cs.stage,
            key: second_cs.hash,
        },
    );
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
