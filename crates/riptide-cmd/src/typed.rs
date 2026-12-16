//! Typed N4 command IR: resolved handles, a recorder, and device-free replay.
//!
//! A command records a handle the runtime already resolved (`ResourceId` or
//! [`PipelineId`]), never a guest address. The design and its explicit exclusions
//! are in `docs/plans/N4-typed-command-ir.md`.

use std::{cmp::Ordering, collections::HashSet};

use riptide_render::barrier::{Barrier, ResourceId};

use crate::Header;

/// One command's position-independent identity inside a recorded list.
pub type CommandId = u64;

/// A host pipeline state object the runtime resolved before recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipelineId(pub u64);

/// A non-indexed instanced draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstancedDraw {
    pub vertex_count_per_instance: u32,
    pub instance_count: u32,
    pub start_vertex: u32,
    pub start_instance: u32,
}

/// An indexed instanced draw with the index buffer handle already resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexedDraw {
    pub index_buffer: ResourceId,
    pub index_count_per_instance: u32,
    pub instance_count: u32,
    pub start_index: u32,
    pub base_vertex: i32,
    pub start_instance: u32,
}

/// The draw arguments a recorded draw carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawKind {
    Instanced(InstancedDraw),
    Indexed(IndexedDraw),
}

/// A compute dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DispatchArguments {
    pub thread_group_count_x: u32,
    pub thread_group_count_y: u32,
    pub thread_group_count_z: u32,
}

/// A buffer-to-buffer copy with both handles resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyBufferRegion {
    pub source: ResourceId,
    pub source_offset: u64,
    pub destination: ResourceId,
    pub destination_offset: u64,
    pub byte_count: u64,
}

/// One typed command in recording order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Barrier {
        id: CommandId,
        barrier: Barrier,
    },
    SetPipeline {
        id: CommandId,
        pipeline: PipelineId,
    },
    Draw {
        id: CommandId,
        draw: DrawKind,
    },
    Dispatch {
        id: CommandId,
        dispatch: DispatchArguments,
    },
    CopyBuffer {
        id: CommandId,
        region: CopyBufferRegion,
    },
}

impl Command {
    /// The command's identity, independent of its position in the list.
    pub fn id(&self) -> CommandId {
        match self {
            Self::Barrier { id, .. }
            | Self::SetPipeline { id, .. }
            | Self::Draw { id, .. }
            | Self::Dispatch { id, .. }
            | Self::CopyBuffer { id, .. } => *id,
        }
    }
}

/// A recorded typed list, ready for offline replay or live submission.
///
/// The list header is carried unchanged from the preflight path, so the declared
/// number of commands survives the recorder rather than being inferred from the
/// vector at replay time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedList {
    header: Header,
    commands: Vec<Command>,
}

impl RecordedList {
    /// Wrap a header and the commands that came from a recorder or a decoder.
    pub fn from_commands(header: Header, commands: Vec<Command>) -> Self {
        Self { header, commands }
    }

    /// The list header, including the declared entry count.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The commands in recording order.
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
}

/// Why a typed list could not be replayed.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TypedReplayError {
    #[error("duplicate command ID {id}")]
    DuplicateId { id: CommandId },
    #[error("truncated command list: expected {expected} commands, got {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("extra command entries: expected {expected}, got {actual}")]
    ExtraEntries { expected: usize, actual: usize },
}

/// Validate the declared count and the IDs before emitting every command in
/// recording order.
pub fn replay(
    recorded: &RecordedList,
    mut emit: impl FnMut(Command),
) -> Result<(), TypedReplayError> {
    let expected = recorded.header.entry_count;
    let actual = recorded.commands.len();
    match actual.cmp(&expected) {
        Ordering::Less => return Err(TypedReplayError::Truncated { expected, actual }),
        Ordering::Greater => return Err(TypedReplayError::ExtraEntries { expected, actual }),
        Ordering::Equal => {}
    }
    let mut ids = HashSet::with_capacity(recorded.commands.len());
    for command in &recorded.commands {
        let id = command.id();
        if !ids.insert(id) {
            return Err(TypedReplayError::DuplicateId { id });
        }
    }
    for command in &recorded.commands {
        emit(*command);
    }
    Ok(())
}

/// Builds a typed list with unique, position-independent IDs.
#[derive(Clone, Debug)]
pub struct Recorder {
    header: Header,
    commands: Vec<Command>,
    next_id: CommandId,
}

impl Recorder {
    /// Start an empty list for `header`; the first ID is 1 and the header's
    /// declared entry count is preserved.
    pub fn new(header: Header) -> Self {
        Self {
            header,
            commands: Vec::new(),
            next_id: 1,
        }
    }

    fn push(&mut self, build: impl FnOnce(CommandId) -> Command) -> CommandId {
        let id = self.next_id;
        self.next_id += 1;
        self.commands.push(build(id));
        id
    }

    /// Append an explicit barrier.
    pub fn barrier(&mut self, barrier: Barrier) -> CommandId {
        self.push(|id| Command::Barrier { id, barrier })
    }

    /// Append a pipeline-state change.
    pub fn set_pipeline(&mut self, pipeline: PipelineId) -> CommandId {
        self.push(|id| Command::SetPipeline { id, pipeline })
    }

    /// Append a draw.
    pub fn draw(&mut self, draw: DrawKind) -> CommandId {
        self.push(|id| Command::Draw { id, draw })
    }

    /// Append a dispatch.
    pub fn dispatch(&mut self, dispatch: DispatchArguments) -> CommandId {
        self.push(|id| Command::Dispatch { id, dispatch })
    }

    /// Append a buffer copy.
    pub fn copy_buffer(&mut self, region: CopyBufferRegion) -> CommandId {
        self.push(|id| Command::CopyBuffer { id, region })
    }

    /// Finish recording.
    pub fn finish(self) -> RecordedList {
        RecordedList {
            header: self.header,
            commands: self.commands,
        }
    }
}
