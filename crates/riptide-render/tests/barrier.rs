use riptide_render::barrier::{
    ALL_SUBRESOURCES, Barrier, BarrierCounters, BarrierError, Event, ResourceStates as State,
    StateTracker, TrackerMode, TransitionFlags,
};

fn transition(subresource: u32, before: State, after: State) -> Barrier {
    Barrier::Transition {
        resource: 1,
        subresource,
        before,
        after,
        flags: TransitionFlags::None,
    }
}

fn use_resource(subresource: u32, required_state: State) -> Event {
    Event::Use {
        resource: 1,
        subresource,
        required_state,
    }
}

fn tracker(mode: TrackerMode, subresources: u32, initial_state: State) -> StateTracker {
    let mut tracker = StateTracker::new(mode);
    tracker.register(1, subresources, initial_state).unwrap();
    tracker
}

#[test]
fn draw_and_present_forward_the_exact_explicit_transitions() {
    let draw = transition(ALL_SUBRESOURCES, State::PRESENT, State::RENDER_TARGET);
    let present = transition(ALL_SUBRESOURCES, State::RENDER_TARGET, State::PRESENT);
    let events = [
        Event::Barrier(draw),
        use_resource(0, State::RENDER_TARGET),
        Event::Barrier(present),
        use_resource(ALL_SUBRESOURCES, State::PRESENT),
    ];
    let mut tracker = tracker(TrackerMode::Strict, 1, State::COMMON);
    let emitted: Vec<_> = events
        .into_iter()
        .flat_map(|event| tracker.process(event).unwrap())
        .collect();
    assert_eq!(emitted, [draw, present]);
    assert_eq!(
        tracker.counters(),
        BarrierCounters {
            emitted: 2,
            redundant: 0,
            missing: 0,
        }
    );
}

#[test]
fn strict_mode_names_a_missing_transition_without_changing_state() {
    let mut tracker = tracker(TrackerMode::Strict, 1, State::COPY_DEST);
    let event = use_resource(0, State::COPY_SOURCE);
    assert_eq!(
        tracker.process(event),
        Err(BarrierError::MissingBarrier {
            resource: 1,
            subresource: 0,
            tracked: State::COPY_DEST,
            required: State::COPY_SOURCE,
        })
    );
    assert_eq!(tracker.counters().missing, 1);
    assert_eq!(tracker.counters().emitted, 0);
    let fix = transition(0, State::COPY_DEST, State::COPY_SOURCE);
    assert_eq!(tracker.process(Event::Barrier(fix)).unwrap(), [fix]);
    assert!(tracker.process(event).unwrap().is_empty());
}

#[test]
fn auto_mode_emits_one_whole_resource_transition_for_a_uniform_state() {
    let mut tracker = tracker(TrackerMode::Auto, 3, State::COPY_DEST);
    let event = use_resource(ALL_SUBRESOURCES, State::COPY_SOURCE);
    assert_eq!(
        tracker.process(event).unwrap(),
        [transition(
            ALL_SUBRESOURCES,
            State::COPY_DEST,
            State::COPY_SOURCE
        )]
    );
    assert!(tracker.process(event).unwrap().is_empty());
    assert_eq!(
        tracker.counters(),
        BarrierCounters {
            emitted: 1,
            redundant: 0,
            missing: 1,
        }
    );
}

#[test]
fn a_matching_noop_is_redundant_but_a_mismatched_noop_is_an_error() {
    let mut tracker = tracker(TrackerMode::Strict, 1, State::COPY_DEST);
    let noop = transition(0, State::COPY_DEST, State::COPY_DEST);
    let mismatch = transition(0, State::COPY_SOURCE, State::COPY_SOURCE);
    assert!(tracker.process(Event::Barrier(noop)).unwrap().is_empty());
    assert_eq!(
        tracker.process(Event::Barrier(mismatch)),
        Err(BarrierError::BeforeStateMismatch {
            resource: 1,
            subresource: 0,
            before: State::COPY_SOURCE,
            tracked: State::COPY_DEST,
        })
    );
    assert_eq!(tracker.counters().redundant, 1);
    assert_eq!(tracker.counters().emitted, 0);
}

#[test]
fn state_bits_match_d3d12_and_unknown_bits_are_named() {
    for (state, bits) in [
        (State::COMMON, 0),
        (State::VERTEX_AND_CONSTANT_BUFFER, 0x1),
        (State::INDEX_BUFFER, 0x2),
        (State::RENDER_TARGET, 0x4),
        (State::UNORDERED_ACCESS, 0x8),
        (State::DEPTH_WRITE, 0x10),
        (State::DEPTH_READ, 0x20),
        (State::NON_PIXEL_SHADER_RESOURCE, 0x40),
        (State::PIXEL_SHADER_RESOURCE, 0x80),
        (State::STREAM_OUT, 0x100),
        (State::INDIRECT_ARGUMENT, 0x200),
        (State::COPY_DEST, 0x400),
        (State::COPY_SOURCE, 0x800),
        (State::RESOLVE_DEST, 0x1000),
        (State::RESOLVE_SOURCE, 0x2000),
        (State::RAYTRACING_ACCELERATION_STRUCTURE, 0x400000),
        (State::SHADING_RATE_SOURCE, 0x1000000),
        (State::GENERIC_READ, 0xac3),
        (State::PRESENT, 0),
    ] {
        assert_eq!(state.bits(), bits);
        assert_eq!(State::from_bits(bits), Ok(state));
    }
    assert_eq!(
        State::from_bits(0x8000_0800),
        Err(BarrierError::UnknownStateBits { bits: 0x8000_0000 })
    );
}

#[test]
fn read_masks_cover_read_subsets_but_not_present_and_writes_cannot_combine() {
    let combined = State::DEPTH_READ | State::PIXEL_SHADER_RESOURCE;
    let mut tracker = tracker(TrackerMode::Strict, 1, combined);
    for required in [State::DEPTH_READ, State::PIXEL_SHADER_RESOURCE, combined] {
        assert!(
            tracker
                .process(use_resource(0, required))
                .unwrap()
                .is_empty()
        );
    }
    assert!(matches!(
        tracker.process(use_resource(0, State::PRESENT)),
        Err(BarrierError::MissingBarrier { .. })
    ));
    for state in [
        State::RENDER_TARGET | State::UNORDERED_ACCESS,
        State::DEPTH_WRITE | State::DEPTH_READ,
    ] {
        assert_eq!(
            tracker.process(use_resource(0, state)),
            Err(BarrierError::InvalidStateCombination { state })
        );
    }
}

#[test]
fn mixed_subresources_reject_an_incorrect_all_barrier_and_auto_fix_only_what_is_missing() {
    let mut tracker = tracker(TrackerMode::Auto, 3, State::COPY_DEST);
    for barrier in [
        transition(0, State::COPY_DEST, State::PIXEL_SHADER_RESOURCE),
        transition(1, State::COPY_DEST, State::RESOLVE_SOURCE),
    ] {
        assert_eq!(tracker.process(Event::Barrier(barrier)).unwrap(), [barrier]);
    }
    let mismatched = transition(ALL_SUBRESOURCES, State::COPY_DEST, State::COPY_SOURCE);
    assert_eq!(
        tracker.process(Event::Barrier(mismatched)),
        Err(BarrierError::BeforeStateMismatch {
            resource: 1,
            subresource: 0,
            before: State::COPY_DEST,
            tracked: State::PIXEL_SHADER_RESOURCE,
        })
    );
    let all = use_resource(ALL_SUBRESOURCES, State::PIXEL_SHADER_RESOURCE);
    assert_eq!(
        tracker.process(all).unwrap(),
        [
            transition(1, State::RESOLVE_SOURCE, State::PIXEL_SHADER_RESOURCE),
            transition(2, State::COPY_DEST, State::PIXEL_SHADER_RESOURCE),
        ]
    );
    assert!(tracker.process(all).unwrap().is_empty());
    let now_uniform = transition(
        ALL_SUBRESOURCES,
        State::PIXEL_SHADER_RESOURCE,
        State::COPY_SOURCE,
    );
    assert_eq!(
        tracker.process(Event::Barrier(now_uniform)).unwrap(),
        [now_uniform]
    );
    assert_eq!(
        tracker.counters(),
        BarrierCounters {
            emitted: 5,
            redundant: 0,
            missing: 1,
        }
    );
}

#[test]
fn uav_barriers_order_overlapping_writes_and_clear_pending_writes() {
    let mut tracker = tracker(TrackerMode::Strict, 2, State::UNORDERED_ACCESS);
    let one = use_resource(0, State::UNORDERED_ACCESS);
    let other = use_resource(1, State::UNORDERED_ACCESS);
    let all = use_resource(ALL_SUBRESOURCES, State::UNORDERED_ACCESS);
    let local = Barrier::Uav { resource: Some(1) };
    let global = Barrier::Uav { resource: None };
    assert!(tracker.process(one).unwrap().is_empty());
    assert!(tracker.process(other).unwrap().is_empty());
    assert_eq!(tracker.process(one).unwrap(), [local]);
    assert!(tracker.process(other).unwrap().is_empty());
    assert_eq!(tracker.process(Event::Barrier(global)).unwrap(), [global]);
    assert!(tracker.process(all).unwrap().is_empty());
    for barrier in [
        transition(0, State::UNORDERED_ACCESS, State::COPY_SOURCE),
        transition(0, State::COPY_SOURCE, State::UNORDERED_ACCESS),
    ] {
        assert_eq!(tracker.process(Event::Barrier(barrier)).unwrap(), [barrier]);
    }
    assert!(tracker.process(one).unwrap().is_empty());
    assert_eq!(tracker.process(other).unwrap(), [local]);
    assert_eq!(tracker.counters().emitted, 5);
    assert_eq!(tracker.counters().missing, 0);
}

#[test]
fn aliasing_barriers_pass_through_and_unknown_ids_are_named() {
    let mut tracker = tracker(TrackerMode::Strict, 1, State::COPY_SOURCE);
    let aliasing = Barrier::Aliasing {
        before: None,
        after: Some(1),
    };
    assert_eq!(
        tracker.process(Event::Barrier(aliasing)).unwrap(),
        [aliasing]
    );
    assert!(
        tracker
            .process(use_resource(0, State::COPY_SOURCE))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        tracker.process(Event::Use {
            resource: 2,
            subresource: ALL_SUBRESOURCES,
            required_state: State::COPY_SOURCE,
        }),
        Err(BarrierError::UnknownResource { resource: 2 })
    );
    assert_eq!(
        tracker.process(Event::Barrier(Barrier::Aliasing {
            before: Some(1),
            after: Some(2),
        })),
        Err(BarrierError::UnknownResource { resource: 2 })
    );
    assert_eq!(
        tracker.process(use_resource(1, State::COPY_SOURCE)),
        Err(BarrierError::UnknownSubresource {
            resource: 1,
            subresource: 1,
        })
    );
}

#[test]
fn invalid_transitions_do_not_mutate_state() {
    let mut tracker = tracker(
        TrackerMode::Auto,
        1,
        State::RAYTRACING_ACCELERATION_STRUCTURE,
    );
    assert!(matches!(
        tracker.process(use_resource(0, State::COPY_SOURCE)),
        Err(BarrierError::AccelerationStructureTransition { .. })
    ));
    let split = Event::Barrier(Barrier::Transition {
        resource: 1,
        subresource: 0,
        before: State::RAYTRACING_ACCELERATION_STRUCTURE,
        after: State::COPY_SOURCE,
        flags: TransitionFlags::BeginOnly,
    });
    assert_eq!(
        tracker.process(split),
        Err(BarrierError::UnsupportedTransitionFlags {
            flags: TransitionFlags::BeginOnly,
        })
    );
    assert!(
        tracker
            .process(use_resource(0, State::RAYTRACING_ACCELERATION_STRUCTURE))
            .unwrap()
            .is_empty()
    );
    assert_eq!(tracker.counters().emitted, 0);
}
