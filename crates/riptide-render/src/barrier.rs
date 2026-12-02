//! Track legacy D3D12 resource states in an ordered, device-independent stream.
//!
//! These types are not FFI structs. A device adapter maps resource IDs to
//! resource pointers and maps the barrier fields to their D3D12 counterparts.
//! The tracker does not model implicit promotion or decay, split transitions,
//! resource capabilities, queue rules, or heap overlap.

use std::collections::{HashMap, hash_map::Entry};
use std::ops::{BitOr, Range};

/// D3D12 subresource selector for the entire resource.
pub const ALL_SUBRESOURCES: u32 = u32::MAX;

/// Resource identifier assigned by the caller.
pub type ResourceId = u64;

/// Graphics and compute flags from `D3D12_RESOURCE_STATES`.
///
/// [D3D12 allows read flags to combine][rules]. A write or read/write flag
/// must stand alone. `COMMON` and `PRESENT` are both zero; a use that requires
/// this state matches only zero. Video and reserved flags are not supported.
///
/// [rules]: https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12#readwrite-resource-state-restrictions
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceStates(u32);

impl ResourceStates {
    pub const COMMON: Self = Self(0);
    pub const VERTEX_AND_CONSTANT_BUFFER: Self = Self(0x1);
    pub const INDEX_BUFFER: Self = Self(0x2);
    pub const RENDER_TARGET: Self = Self(0x4);
    pub const UNORDERED_ACCESS: Self = Self(0x8);
    pub const DEPTH_WRITE: Self = Self(0x10);
    pub const DEPTH_READ: Self = Self(0x20);
    pub const NON_PIXEL_SHADER_RESOURCE: Self = Self(0x40);
    pub const PIXEL_SHADER_RESOURCE: Self = Self(0x80);
    pub const STREAM_OUT: Self = Self(0x100);
    pub const INDIRECT_ARGUMENT: Self = Self(0x200);
    pub const COPY_DEST: Self = Self(0x400);
    pub const COPY_SOURCE: Self = Self(0x800);
    pub const RESOLVE_DEST: Self = Self(0x1000);
    pub const RESOLVE_SOURCE: Self = Self(0x2000);
    pub const RAYTRACING_ACCELERATION_STRUCTURE: Self = Self(0x400000);
    pub const SHADING_RATE_SOURCE: Self = Self(0x1000000);
    pub const GENERIC_READ: Self = Self(
        Self::VERTEX_AND_CONSTANT_BUFFER.0
            | Self::INDEX_BUFFER.0
            | Self::NON_PIXEL_SHADER_RESOURCE.0
            | Self::PIXEL_SHADER_RESOURCE.0
            | Self::INDIRECT_ARGUMENT.0
            | Self::COPY_SOURCE.0,
    );
    pub const PRESENT: Self = Self::COMMON;

    // Acceleration structures also have a dedicated state that cannot combine.
    const EXCLUSIVE_BITS: u32 = Self::RENDER_TARGET.0
        | Self::UNORDERED_ACCESS.0
        | Self::DEPTH_WRITE.0
        | Self::STREAM_OUT.0
        | Self::COPY_DEST.0
        | Self::RESOLVE_DEST.0
        | Self::RAYTRACING_ACCELERATION_STRUCTURE.0;
    const KNOWN_BITS: u32 = Self::EXCLUSIVE_BITS
        | Self::GENERIC_READ.0
        | Self::DEPTH_READ.0
        | Self::RESOLVE_SOURCE.0
        | Self::SHADING_RATE_SOURCE.0;

    /// Decode and validate a native state mask.
    pub fn from_bits(bits: u32) -> Result<Self, BarrierError> {
        let unknown = bits & !Self::KNOWN_BITS;
        if unknown != 0 {
            return Err(BarrierError::UnknownStateBits { bits: unknown });
        }
        let state = Self(bits);
        state.validate()?;
        Ok(state)
    }

    /// The native state mask.
    pub const fn bits(self) -> u32 {
        self.0
    }

    fn validate(self) -> Result<(), BarrierError> {
        if self.0 & Self::EXCLUSIVE_BITS != 0 && !self.0.is_power_of_two() {
            return Err(BarrierError::InvalidStateCombination { state: self });
        }
        Ok(())
    }

    fn satisfies(self, required: Self) -> bool {
        self == required || (required != Self::COMMON && self.0 & required.0 == required.0)
    }
}

impl BitOr for ResourceStates {
    type Output = Self;

    /// Combine masks. The tracker checks the result when it registers or uses it.
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// Values of `D3D12_RESOURCE_BARRIER_FLAGS` for a transition.
/// The tracker accepts only `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TransitionFlags {
    None = 0,
    BeginOnly = 1,
    EndOnly = 2,
}

/// Fields of a `D3D12_RESOURCE_BARRIER`. `None` maps to a null resource pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barrier {
    Transition {
        resource: ResourceId,
        subresource: u32,
        before: ResourceStates,
        after: ResourceStates,
        flags: TransitionFlags,
    },
    Uav {
        resource: Option<ResourceId>,
    },
    Aliasing {
        before: Option<ResourceId>,
        after: Option<ResourceId>,
    },
}

/// One explicit barrier or resource use in the input stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Barrier(Barrier),
    /// A UAV use is treated as a write. Use `ALL_SUBRESOURCES` for every
    /// subresource, or a zero-based index for one.
    Use {
        resource: ResourceId,
        subresource: u32,
        required_state: ResourceStates,
    },
}

/// How to handle a use that needs a state transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackerMode {
    Strict,
    Auto,
}

/// Counts since tracker creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarrierCounters {
    /// Barriers returned to the caller, both explicit and inserted.
    pub emitted: usize,
    /// Explicit no-op transitions that matched the tracked state and were dropped.
    pub redundant: usize,
    /// Uses that needed at least one state transition, including rejected uses.
    pub missing: usize,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BarrierError {
    #[error("unknown resource state bits {bits:#x}")]
    UnknownStateBits { bits: u32 },
    #[error("invalid resource state combination {state:?}")]
    InvalidStateCombination { state: ResourceStates },
    #[error("unknown resource {resource:#x}")]
    UnknownResource { resource: ResourceId },
    #[error("resource {resource:#x} is already registered")]
    DuplicateResource { resource: ResourceId },
    #[error("resource {resource:#x} must have at least one subresource")]
    EmptyResource { resource: ResourceId },
    #[error("unknown subresource {subresource} of resource {resource:#x}")]
    UnknownSubresource {
        resource: ResourceId,
        subresource: u32,
    },
    #[error(
        "resource {resource:#x} subresource {subresource}: barrier before {before:?}, tracked {tracked:?}"
    )]
    BeforeStateMismatch {
        resource: ResourceId,
        subresource: u32,
        before: ResourceStates,
        tracked: ResourceStates,
    },
    #[error(
        "missing barrier for resource {resource:#x} subresource {subresource}: tracked {tracked:?}, required {required:?}"
    )]
    MissingBarrier {
        resource: ResourceId,
        subresource: u32,
        tracked: ResourceStates,
        required: ResourceStates,
    },
    #[error("unsupported transition flags {flags:?}")]
    UnsupportedTransitionFlags { flags: TransitionFlags },
    #[error(
        "resource {resource:#x} cannot transition into or out of the acceleration structure state"
    )]
    AccelerationStructureTransition { resource: ResourceId },
}

#[derive(Clone, Copy)]
struct Subresource {
    state: ResourceStates,
    pending_uav_write: bool,
}

struct Resource(Vec<Subresource>);

impl Resource {
    fn select(&self, resource: ResourceId, subresource: u32) -> Result<Range<usize>, BarrierError> {
        let index = subresource as usize;
        if subresource == ALL_SUBRESOURCES {
            Ok(0..self.0.len())
        } else if index < self.0.len() {
            Ok(index..index + 1)
        } else {
            Err(BarrierError::UnknownSubresource {
                resource,
                subresource,
            })
        }
    }

    fn transition(&mut self, range: Range<usize>, after: ResourceStates) {
        self.0[range].fill(Subresource {
            state: after,
            pending_uav_write: false,
        });
    }

    fn order_uav_writes(&mut self) {
        for subresource in &mut self.0 {
            subresource.pending_uav_write = false;
        }
    }
}

/// Validate a stream and return the barriers to issue before its next command.
pub struct StateTracker {
    resources: HashMap<ResourceId, Resource>,
    mode: TrackerMode,
    counters: BarrierCounters,
}

impl StateTracker {
    pub fn new(mode: TrackerMode) -> Self {
        Self {
            resources: HashMap::new(),
            mode,
            counters: BarrierCounters::default(),
        }
    }

    /// Register a resource and initialize all its subresources to the same state.
    /// Pass the actual D3D12 subresource count, including all planes.
    pub fn register(
        &mut self,
        resource: ResourceId,
        subresource_count: u32,
        initial_state: ResourceStates,
    ) -> Result<(), BarrierError> {
        initial_state.validate()?;
        if subresource_count == 0 {
            return Err(BarrierError::EmptyResource { resource });
        }
        let Entry::Vacant(entry) = self.resources.entry(resource) else {
            return Err(BarrierError::DuplicateResource { resource });
        };
        entry.insert(Resource(vec![
            Subresource {
                state: initial_state,
                pending_uav_write: false,
            };
            subresource_count as usize
        ]));
        Ok(())
    }

    pub fn counters(&self) -> BarrierCounters {
        self.counters
    }

    /// Process one event. For a use, issue the returned barriers before the
    /// command that accesses the resource. Both modes insert a UAV barrier
    /// before a write that overlaps a pending UAV write to the same resource.
    /// An error leaves tracked states and pending writes unchanged.
    pub fn process(&mut self, event: Event) -> Result<Vec<Barrier>, BarrierError> {
        let emitted = match event {
            Event::Barrier(barrier) => self.explicit(barrier)?.into_iter().collect(),
            Event::Use {
                resource,
                subresource,
                required_state,
            } => self.use_resource(resource, subresource, required_state)?,
        };
        self.counters.emitted += emitted.len();
        Ok(emitted)
    }

    fn resource(&mut self, resource: ResourceId) -> Result<&mut Resource, BarrierError> {
        self.resources
            .get_mut(&resource)
            .ok_or(BarrierError::UnknownResource { resource })
    }

    fn explicit(&mut self, barrier: Barrier) -> Result<Option<Barrier>, BarrierError> {
        match barrier {
            Barrier::Transition {
                resource,
                subresource,
                before,
                after,
                flags,
            } => {
                if flags != TransitionFlags::None {
                    return Err(BarrierError::UnsupportedTransitionFlags { flags });
                }
                before.validate()?;
                after.validate()?;
                let tracked = self.resource(resource)?;
                let range = tracked.select(resource, subresource)?;
                for index in range.clone() {
                    let state = tracked.0[index].state;
                    if before != state {
                        return Err(BarrierError::BeforeStateMismatch {
                            resource,
                            subresource: index as u32,
                            before,
                            tracked: state,
                        });
                    }
                }
                if before == after {
                    self.counters.redundant += 1;
                    return Ok(None);
                }
                check_transition(resource, before, after)?;
                tracked.transition(range, after);
            }
            Barrier::Uav {
                resource: Some(resource),
            } => self.resource(resource)?.order_uav_writes(),
            Barrier::Uav { resource: None } => {
                for resource in self.resources.values_mut() {
                    resource.order_uav_writes();
                }
            }
            Barrier::Aliasing { before, after } => {
                for resource in [before, after].into_iter().flatten() {
                    self.resource(resource)?;
                }
            }
        }
        Ok(Some(barrier))
    }

    fn use_resource(
        &mut self,
        resource: ResourceId,
        subresource: u32,
        required: ResourceStates,
    ) -> Result<Vec<Barrier>, BarrierError> {
        required.validate()?;
        let tracked = self
            .resources
            .get_mut(&resource)
            .ok_or(BarrierError::UnknownResource { resource })?;
        let range = tracked.select(resource, subresource)?;
        let mut emitted = Vec::new();
        let missing = range
            .clone()
            .find(|&index| !tracked.0[index].state.satisfies(required));
        if let Some(index) = missing {
            self.counters.missing += 1;
            let before = tracked.0[index].state;
            if self.mode == TrackerMode::Strict {
                return Err(BarrierError::MissingBarrier {
                    resource,
                    subresource: index as u32,
                    tracked: before,
                    required,
                });
            }
            let plan = |subresource, before| {
                check_transition(resource, before, required)?;
                Ok(Barrier::Transition {
                    resource,
                    subresource,
                    before,
                    after: required,
                    flags: TransitionFlags::None,
                })
            };
            if subresource == ALL_SUBRESOURCES && tracked.0.iter().all(|sub| sub.state == before) {
                emitted.push(plan(ALL_SUBRESOURCES, before)?);
            } else {
                for index in index..range.end {
                    let state = tracked.0[index].state;
                    if !state.satisfies(required) {
                        emitted.push(plan(index as u32, state)?);
                    }
                }
            }
            // Plan every transition before updating any subresource.
            for barrier in &emitted {
                if let Barrier::Transition { subresource, .. } = *barrier {
                    if subresource == ALL_SUBRESOURCES {
                        tracked.transition(range.clone(), required);
                    } else {
                        let index = subresource as usize;
                        tracked.transition(index..index + 1, required);
                    }
                }
            }
        }
        if required == ResourceStates::UNORDERED_ACCESS {
            if tracked.0[range.clone()]
                .iter()
                .any(|sub| sub.pending_uav_write)
            {
                emitted.push(Barrier::Uav {
                    resource: Some(resource),
                });
                tracked.order_uav_writes();
            }
            for subresource in &mut tracked.0[range] {
                subresource.pending_uav_write = true;
            }
        }
        Ok(emitted)
    }
}

fn check_transition(
    resource: ResourceId,
    before: ResourceStates,
    after: ResourceStates,
) -> Result<(), BarrierError> {
    let acceleration_structure = ResourceStates::RAYTRACING_ACCELERATION_STRUCTURE;
    if before == acceleration_structure || after == acceleration_structure {
        return Err(BarrierError::AccelerationStructureTransition { resource });
    }
    Ok(())
}
