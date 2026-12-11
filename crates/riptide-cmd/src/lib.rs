//! Preflight and replay one synthetic indexed draw list without a device.

pub mod typed;

use std::{cmp::Ordering, collections::HashSet};

use riptide_pack::{PackMiss, PackReader, PipelineKey, Stage};
use riptide_render::{
    barrier::{
        ALL_SUBRESOURCES, Barrier, BarrierError, Event, ResourceId, ResourceStates, StateTracker,
        TrackerMode,
    },
    pipeline_source::{PackSource, PipelineSource, SourceError},
};

/// List-wide state and the expected number of entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub list_id: u64,
    pub entry_count: usize,
    pub vertex_shader: PipelineKey,
    pub pixel_shader: PipelineKey,
    pub index_buffer: ResourceId,
    pub initial_index_state: ResourceStates,
}

/// One indexed draw with an ID independent of its position in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub index_count_per_instance: u32,
    pub instance_count: u32,
    pub start_index: u32,
    pub base_vertex: i32,
    pub start_instance: u32,
}

/// A list header followed by entries in recording order.
#[derive(Clone, Copy, Debug)]
pub struct CommandList<'a> {
    pub header: Header,
    pub entries: &'a [Entry],
}

/// An emitted test event, not a call to the loader or host device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostCall {
    ResourceBarrier { entry_id: u64, barrier: Barrier },
    DrawIndexedInstanced(Entry),
    Close { list_id: u64 },
    ExecuteCommandLists { list_id: u64 },
}

/// Why a list could not be replayed.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    #[error("duplicate command ID {id}")]
    DuplicateId { id: u64 },
    #[error("truncated command list: expected {expected} entries, got {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("extra command entries: expected {expected}, got {actual}")]
    ExtraEntries { expected: usize, actual: usize },
    #[error("empty required {stage:?} shader (key {key:?})")]
    EmptyShader { key: [u8; 32], stage: Stage },
    #[error(transparent)]
    Pack(#[from] SourceError),
    #[error(transparent)]
    Barrier(#[from] BarrierError),
}

/// Check the entry count, IDs, pack, and barriers before emitting any events.
/// On success, emit the barrier and draw events in list order, followed by
/// `Close` and `ExecuteCommandLists` events.
pub fn replay(
    list: CommandList<'_>,
    pack: &mut PackReader,
    mut emit: impl FnMut(HostCall),
) -> Result<(), ReplayError> {
    let CommandList { header, entries } = list;
    let expected = header.entry_count;
    let actual = entries.len();
    match actual.cmp(&expected) {
        Ordering::Less => return Err(ReplayError::Truncated { expected, actual }),
        Ordering::Greater => return Err(ReplayError::ExtraEntries { expected, actual }),
        Ordering::Equal => {}
    }
    let mut ids = HashSet::new();
    for entry in entries {
        if !ids.insert(entry.id) {
            return Err(ReplayError::DuplicateId { id: entry.id });
        }
    }
    // Check both keys before either lookup can change the coverage counters.
    for (key, requested) in [
        (header.vertex_shader, Stage::Vs),
        (header.pixel_shader, Stage::Ps),
    ] {
        let entry = if key.stage != requested {
            None
        } else {
            Some(
                pack.entries()
                    .find(|entry| entry.key.hash == key.hash)
                    .ok_or(SourceError::Miss(PackMiss {
                        key: key.hash,
                        stage: requested,
                    }))?,
            )
        };
        let actual = entry.as_ref().map_or(key.stage, |entry| entry.key.stage);
        if actual != requested {
            return Err(SourceError::StageMismatch {
                key: key.hash,
                requested,
                actual,
            }
            .into());
        }
        if entry
            .as_ref()
            .is_some_and(|entry| entry.blob_range.is_empty())
        {
            return Err(ReplayError::EmptyShader {
                key: key.hash,
                stage: requested,
            });
        }
    }
    let mut source = PackSource::new(pack);
    source.resolve(&header.vertex_shader, Stage::Vs)?;
    source.resolve(&header.pixel_shader, Stage::Ps)?;

    let mut tracker = StateTracker::new(TrackerMode::Auto);
    tracker.register(header.index_buffer, 1, header.initial_index_state)?;
    let mut calls = Vec::new();
    for &entry in entries {
        for barrier in tracker.process(Event::Use {
            resource: header.index_buffer,
            subresource: ALL_SUBRESOURCES,
            required_state: ResourceStates::INDEX_BUFFER,
        })? {
            calls.push(HostCall::ResourceBarrier {
                entry_id: entry.id,
                barrier,
            });
        }
        calls.push(HostCall::DrawIndexedInstanced(entry));
    }

    for call in calls {
        emit(call);
    }
    let list_id = header.list_id;
    emit(HostCall::Close { list_id });
    emit(HostCall::ExecuteCommandLists { list_id });
    Ok(())
}
