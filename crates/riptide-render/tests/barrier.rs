use riptide_render::barrier::{
    ALL_SUBRESOURCES, Barrier, BarrierCounters, BarrierError, Event, ResourceStates as State,
    StateTracker, TrackerMode, TransitionFlags,
};

// ---------------------------------------------------------------------------
// Helpers for multi-resource tests
// ---------------------------------------------------------------------------

fn transition_r(resource: u64, subresource: u32, before: State, after: State) -> Barrier {
    Barrier::Transition {
        resource,
        subresource,
        before,
        after,
        flags: TransitionFlags::None,
    }
}

fn use_r(resource: u64, subresource: u32, required_state: State) -> Event {
    Event::Use {
        resource,
        subresource,
        required_state,
    }
}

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

// ---------------------------------------------------------------------------
// New edge-case tests (issue #194 / claim #198)
// ---------------------------------------------------------------------------

/// Two uses of one resource in one planned pass: the first use produces the
/// transition, the second produces no duplicate barrier to the same state.
///
/// Rule (barrier.rs line 406-409, `use_resource`): after a transition is
/// planned the tracked state is updated, so a later `satisfies` call on the
/// same resource returns true and emits nothing.
///
/// D3D12 rule: issuing a redundant transition barrier to a state the resource
/// is already in is legal but wasteful; the tracker must not produce one.
#[test]
fn two_uses_of_one_resource_in_one_pass_emit_one_transition_then_nothing() {
    // Both uses want COPY_SOURCE; resource starts in COPY_DEST.
    // Auto mode: first use emits COPY_DEST -> COPY_SOURCE; second emits nothing.
    let mut tracker = StateTracker::new(TrackerMode::Auto);
    tracker.register(1, 1, State::COPY_DEST).unwrap();

    let use_a = use_r(1, 0, State::COPY_SOURCE);
    let first = tracker.process(use_a).unwrap();
    // Rule: state is updated after the first planned transition (barrier.rs 413-421),
    // so the second use in the same pass must produce no barrier.
    let second = tracker.process(use_a).unwrap();

    assert_eq!(
        first,
        [transition_r(1, 0, State::COPY_DEST, State::COPY_SOURCE)],
        "first use must emit exactly the COPY_DEST -> COPY_SOURCE barrier"
    );
    assert!(
        second.is_empty(),
        "second use to the same state must emit no duplicate barrier"
    );
    assert_eq!(
        tracker.counters(),
        BarrierCounters {
            emitted: 1,
            redundant: 0,
            missing: 1,
        },
        "one transition emitted, one missing counter (from first use)"
    );
}

/// Combined states: pin strict-mode and auto-mode behaviour for
/// (a) a write state combined with a read state (invalid combination) and
/// (b) a combined read state whose mask already includes the target read state.
///
/// Rule (barrier.rs 85-90, `validate`): any state mask that sets an EXCLUSIVE
/// bit together with another bit fails `InvalidStateCombination`.
/// Rule (barrier.rs 92-94, `satisfies`): a combined read mask that already
/// includes the required sub-mask satisfies the use without a barrier.
///
/// D3D12 rule (D3D12_RESOURCE_STATES docs): read-only states may combine
/// freely; write (exclusive) states must stand alone.
#[test]
fn combined_states_invalid_combination_rejected_superset_read_requires_no_barrier() {
    // (a) COPY_DEST (exclusive) | COPY_SOURCE (read) is an invalid combination.
    // The tracker must reject it in both strict and auto mode; it is never legal.
    let invalid = State::COPY_DEST | State::COPY_SOURCE;
    // from_bits validates; ensure the combined mask is what we think it is.
    assert_eq!(
        State::from_bits(invalid.bits()),
        Err(BarrierError::InvalidStateCombination { state: invalid }),
        // Rule: barrier.rs line 86-88 — any exclusive bit combined with \
        // another bit fails validate()
        "COPY_DEST | COPY_SOURCE must be named InvalidStateCombination"
    );

    // Requesting the invalid state as a Use must also be rejected.
    let mut strict = StateTracker::new(TrackerMode::Strict);
    strict.register(1, 1, State::COPY_DEST).unwrap();
    assert_eq!(
        strict.process(use_r(1, 0, invalid)),
        Err(BarrierError::InvalidStateCombination { state: invalid }),
        "strict mode must reject a use requesting an invalid combined state"
    );
    let mut auto = StateTracker::new(TrackerMode::Auto);
    auto.register(1, 1, State::COPY_DEST).unwrap();
    assert_eq!(
        auto.process(use_r(1, 0, invalid)),
        Err(BarrierError::InvalidStateCombination { state: invalid }),
        "auto mode must also reject a use requesting an invalid combined state"
    );

    // (b) Resource tracked as GENERIC_READ (which includes COPY_SOURCE, 0x800).
    // A use requiring COPY_SOURCE alone must produce no barrier because
    // `satisfies` returns true: (0xac3 & 0x800) == 0x800.
    let mut tracker = StateTracker::new(TrackerMode::Strict);
    tracker.register(2, 1, State::GENERIC_READ).unwrap();
    let result = tracker.process(use_r(2, 0, State::COPY_SOURCE)).unwrap();
    assert!(
        result.is_empty(),
        // Rule: barrier.rs line 92-94, satisfies() — a combined read mask \
        // that already includes the required bit satisfies the use
        "GENERIC_READ already includes COPY_SOURCE; no barrier must be emitted"
    );
    // Also verify VERTEX_AND_CONSTANT_BUFFER (also in GENERIC_READ) is satisfied.
    assert!(
        tracker
            .process(use_r(2, 0, State::VERTEX_AND_CONSTANT_BUFFER))
            .unwrap()
            .is_empty(),
        "GENERIC_READ already includes VERTEX_AND_CONSTANT_BUFFER; no barrier must be emitted"
    );
    assert_eq!(tracker.counters().emitted, 0);
    assert_eq!(tracker.counters().missing, 0);
}

/// Strict mode names the first missing transition deterministically when
/// several subresources all need a transition.
///
/// Rule (barrier.rs 378-391, `use_resource`): `range.find(...)` iterates
/// subresource indices in ascending order; strict mode returns on the first
/// unsatisfied index.  With three subresources all in COPY_DEST and a use
/// for ALL_SUBRESOURCES requiring COPY_SOURCE, subresource 0 is always first.
///
/// D3D12 rule: the caller must issue barriers in the right order; the tracker
/// identifies the first gap so the caller can fix it without guessing.
#[test]
fn strict_mode_names_the_first_missing_transition_deterministically() {
    // Three subresources all in COPY_DEST; use ALL_SUBRESOURCES for COPY_SOURCE.
    let mut tracker = StateTracker::new(TrackerMode::Strict);
    tracker.register(1, 3, State::COPY_DEST).unwrap();

    let err = tracker
        .process(use_r(1, ALL_SUBRESOURCES, State::COPY_SOURCE))
        .unwrap_err();

    assert_eq!(
        err,
        BarrierError::MissingBarrier {
            resource: 1,
            // Rule (barrier.rs 384): strict mode returns on the first
            // unsatisfied index, which is 0 for a uniform COPY_DEST resource.
            subresource: 0,
            tracked: State::COPY_DEST,
            required: State::COPY_SOURCE,
        },
        "strict mode must report subresource 0 as the first missing transition"
    );
    // The missing counter is incremented even though no barrier was emitted.
    assert_eq!(tracker.counters().missing, 1);
    assert_eq!(tracker.counters().emitted, 0);

    // Now fix only subresource 1 and 2; subresource 0 is still COPY_DEST.
    // Strict mode must still name subresource 0 (the first gap).
    for sub in [1u32, 2u32] {
        tracker
            .process(Event::Barrier(transition_r(
                1,
                sub,
                State::COPY_DEST,
                State::COPY_SOURCE,
            )))
            .unwrap();
    }
    let err2 = tracker
        .process(use_r(1, ALL_SUBRESOURCES, State::COPY_SOURCE))
        .unwrap_err();
    assert_eq!(
        err2,
        BarrierError::MissingBarrier {
            resource: 1,
            subresource: 0,
            tracked: State::COPY_DEST,
            required: State::COPY_SOURCE,
        },
        "after fixing subresources 1 and 2, strict mode must still name subresource 0"
    );
    assert_eq!(tracker.counters().missing, 2);
}

/// An empty plan is distinguishable from a plan that transitioned to the same
/// state: the empty plan emits no barriers and leaves all counters at zero;
/// a no-op transition (before == after) increments `redundant` but not
/// `emitted`, while a satisfied use emits nothing and increments neither.
///
/// Rule (barrier.rs 341-344, `explicit`): `before == after` → `redundant += 1`,
/// returns `Ok(None)` (not forwarded to the caller).
/// Rule (barrier.rs 302-305, `process`): `emitted` counts only barriers
/// returned to the caller.
/// Rule (barrier.rs 423, `use_resource`): a satisfied use produces an empty
/// `Vec`; neither `emitted` nor `redundant` is touched.
#[test]
fn empty_plan_and_noop_transition_are_distinguishable_via_counters() {
    // Empty plan: no events processed at all.
    let empty_tracker = StateTracker::new(TrackerMode::Strict);
    assert_eq!(
        empty_tracker.counters(),
        BarrierCounters {
            emitted: 0,
            redundant: 0,
            missing: 0,
        },
        "a tracker with no events processed must have all counters at zero"
    );

    // No-op transition: before == after.  Redundant counter increments; emitted does not.
    let mut noop_tracker = StateTracker::new(TrackerMode::Strict);
    noop_tracker.register(1, 1, State::COPY_SOURCE).unwrap();
    let noop_barrier = Barrier::Transition {
        resource: 1,
        subresource: 0,
        before: State::COPY_SOURCE,
        after: State::COPY_SOURCE,
        flags: TransitionFlags::None,
    };
    // Rule (barrier.rs 341-343): a no-op returns Ok(None), so the outer Vec is empty.
    assert!(
        noop_tracker
            .process(Event::Barrier(noop_barrier))
            .unwrap()
            .is_empty(),
        "a no-op transition must return an empty barrier list"
    );
    assert_eq!(
        noop_tracker.counters(),
        BarrierCounters {
            emitted: 0,   // not forwarded to caller
            redundant: 1, // Rule: barrier.rs 342 — redundant counter incremented
            missing: 0,
        },
        "a no-op transition must increment redundant but not emitted"
    );

    // Satisfied use: resource already in the required state.  No counter changes.
    let use_satisfied = noop_tracker
        .process(use_r(1, 0, State::COPY_SOURCE))
        .unwrap();
    assert!(
        use_satisfied.is_empty(),
        "a satisfied use must return no barriers"
    );
    assert_eq!(
        noop_tracker.counters(),
        BarrierCounters {
            emitted: 0,
            redundant: 1, // unchanged — satisfied use touches no counter
            missing: 0,
        },
        "a satisfied use must not change any counter"
    );
}
