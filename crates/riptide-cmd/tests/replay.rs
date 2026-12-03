use riptide_cmd::{CommandList, Entry, Header, HostCall, ReplayError, replay};
use riptide_pack::{PackBuilder, PackError, PackMiss, PackReader, PipelineKey, Stage};
use riptide_render::{
    barrier::{ALL_SUBRESOURCES, Barrier, BarrierError, ResourceStates, TransitionFlags},
    pipeline_source::SourceError,
};

const DRAWS: [Entry; 2] = [
    Entry {
        id: 41,
        index_count_per_instance: 3,
        instance_count: 1,
        start_index: 0,
        base_vertex: 0,
        start_instance: 0,
    },
    Entry {
        id: 7,
        index_count_per_instance: 6,
        instance_count: 2,
        start_index: 3,
        base_vertex: -2,
        start_instance: 1,
    },
];

fn fixture() -> Result<(Header, PackReader), PackError> {
    let mut builder = PackBuilder::default();
    let vertex_shader = builder.add(Stage::Vs, b"vertex fixture", b"", vec![1, 2])?;
    let pixel_shader = builder.add(Stage::Ps, b"pixel fixture", b"", vec![3, 4])?;
    let (bytes, _) = builder.build()?;
    let header = Header {
        list_id: 17,
        entry_count: 2,
        vertex_shader,
        pixel_shader,
        index_buffer: 91,
        initial_index_state: ResourceStates::COPY_DEST,
    };
    Ok((header, PackReader::open(bytes)?))
}

fn empty_shader_fixture(empty_stage: Stage) -> Result<(Header, PackReader), PackError> {
    let mut builder = PackBuilder::default();
    let vertex_shader = builder.add(
        Stage::Vs,
        b"vertex fixture",
        b"",
        if empty_stage == Stage::Vs {
            vec![]
        } else {
            vec![1, 2]
        },
    )?;
    let pixel_shader = builder.add(
        Stage::Ps,
        b"pixel fixture",
        b"",
        if empty_stage == Stage::Ps {
            vec![]
        } else {
            vec![3, 4]
        },
    )?;
    let (bytes, _) = builder.build()?;
    let header = Header {
        list_id: 17,
        entry_count: 2,
        vertex_shader,
        pixel_shader,
        index_buffer: 91,
        initial_index_state: ResourceStates::COPY_DEST,
    };
    Ok((header, PackReader::open(bytes)?))
}

#[test]
fn emits_barrier_draws_and_list_events_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let (header, mut pack) = fixture()?;
    let mut calls = Vec::new();
    replay(
        CommandList {
            header,
            entries: &DRAWS,
        },
        &mut pack,
        |call| calls.push(call),
    )?;
    assert_eq!(
        calls,
        [
            HostCall::ResourceBarrier {
                entry_id: 41,
                barrier: Barrier::Transition {
                    resource: 91,
                    subresource: ALL_SUBRESOURCES,
                    before: ResourceStates::COPY_DEST,
                    after: ResourceStates::INDEX_BUFFER,
                    flags: TransitionFlags::None,
                },
            },
            HostCall::DrawIndexedInstanced(DRAWS[0]),
            HostCall::DrawIndexedInstanced(DRAWS[1]),
            HostCall::Close { list_id: 17 },
            HostCall::ExecuteCommandLists { list_id: 17 },
        ]
    );
    assert_eq!(pack.coverage().get(Stage::Vs).hits, 1);
    assert_eq!(pack.coverage().get(Stage::Ps).hits, 1);
    for call in calls {
        println!("{call:?}");
    }
    Ok(())
}

#[test]
fn rejects_a_duplicate_id_before_recording() -> Result<(), PackError> {
    let (header, mut pack) = fixture()?;
    let entries = [DRAWS[0], Entry { id: 41, ..DRAWS[1] }];
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &entries,
        },
        &mut pack,
        |call| {
            calls.push(call);
        },
    );
    assert_eq!(result, Err(ReplayError::DuplicateId { id: 41 }));
    assert!(calls.is_empty());
    Ok(())
}

#[test]
fn rejects_a_truncated_list_before_recording() -> Result<(), PackError> {
    let (header, mut pack) = fixture()?;
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &DRAWS[..1],
        },
        &mut pack,
        |call| calls.push(call),
    );
    assert_eq!(
        result,
        Err(ReplayError::Truncated {
            expected: 2,
            actual: 1,
        })
    );
    assert!(calls.is_empty());
    Ok(())
}

#[test]
fn rejects_extra_entries_instead_of_dropping_them() -> Result<(), PackError> {
    let (mut header, mut pack) = fixture()?;
    header.entry_count = 1;
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &DRAWS,
        },
        &mut pack,
        |call| calls.push(call),
    );
    assert_eq!(
        result,
        Err(ReplayError::ExtraEntries {
            expected: 1,
            actual: 2,
        })
    );
    assert!(calls.is_empty());
    Ok(())
}

#[test]
fn pack_miss_emits_nothing_and_preserves_coverage() -> Result<(), PackError> {
    let (mut header, mut pack) = fixture()?;
    header.pixel_shader = PipelineKey::derive(Stage::Ps, b"absent", b"");
    let before = Stage::ALL.map(|stage| *pack.coverage().get(stage));
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &DRAWS,
        },
        &mut pack,
        |call| calls.push(call),
    );
    assert_eq!(
        result,
        Err(ReplayError::Pack(SourceError::Miss(PackMiss {
            key: header.pixel_shader.hash,
            stage: Stage::Ps,
        })))
    );
    assert!(calls.is_empty());
    assert_eq!(Stage::ALL.map(|stage| *pack.coverage().get(stage)), before);
    Ok(())
}

#[test]
fn rejects_empty_vertex_shader_without_events_or_coverage() -> Result<(), PackError> {
    rejects_empty_shader(Stage::Vs)
}

#[test]
fn rejects_empty_pixel_shader_without_events_or_coverage() -> Result<(), PackError> {
    rejects_empty_shader(Stage::Ps)
}

fn rejects_empty_shader(stage: Stage) -> Result<(), PackError> {
    let (header, mut pack) = empty_shader_fixture(stage)?;
    let key = if stage == Stage::Vs {
        header.vertex_shader
    } else {
        header.pixel_shader
    };
    let before = Stage::ALL.map(|stage| *pack.coverage().get(stage));
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &DRAWS,
        },
        &mut pack,
        |call| calls.push(call),
    );
    assert_eq!(
        result,
        Err(ReplayError::EmptyShader {
            key: key.hash,
            stage,
        })
    );
    assert!(calls.is_empty());
    assert_eq!(Stage::ALL.map(|stage| *pack.coverage().get(stage)), before);
    Ok(())
}

#[test]
fn barrier_failure_prevents_any_host_calls() -> Result<(), PackError> {
    let (mut header, mut pack) = fixture()?;
    header.initial_index_state = ResourceStates::RAYTRACING_ACCELERATION_STRUCTURE;
    let mut calls = Vec::new();
    let result = replay(
        CommandList {
            header,
            entries: &DRAWS,
        },
        &mut pack,
        |call| calls.push(call),
    );
    assert_eq!(
        result,
        Err(ReplayError::Barrier(
            BarrierError::AccelerationStructureTransition { resource: 91 }
        ))
    );
    assert!(calls.is_empty());
    Ok(())
}
