#![cfg(windows)]

mod common;

use common::{
    COPY_BYTES, Com, DRAW_COLOR, INDICES, Ptr, ROW_PITCH, SIDE, TARGET_DESC, buffer_desc,
    compare_pixels, copy_target, direct_commands, expected_pixels, readback_bytes, real_device,
    record_draw_setup, record_transition, render_target_view, resource, submit_and_wait,
    triangle_pso, upload,
};
use riptide_render::barrier::{
    Barrier, Event, ResourceStates as State, StateTracker, TrackerMode, TransitionFlags,
};

const CLEAR: [u8; 4] = [0; 4];
const TARGET: u64 = 0;
const INDEX: u64 = 1;
const READBACK: u64 = 2;

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_indexed_triangle_draw_and_readback() {
    let Some(mut device) = real_device("gpu_indexed_triangle_draw_and_readback") else {
        return;
    };

    let pso = triangle_pso(&mut device);
    let color = DRAW_COLOR.to_le_bytes();
    let expected = expected_pixels(CLEAR, true);
    let actual = draw_and_readback(&device.device, &pso.root_signature, &pso.pipeline);
    let result = compare_pixels(&expected, &actual);
    println!(
        "result: differing_pixels={}, expected BLAKE3={}, readback BLAKE3={}",
        result.differing_pixels, result.hash_a, result.hash_b
    );
    for ((x, y), wanted) in [
        ((8, 8), color),
        ((24, 15), color),
        ((0, 0), CLEAR),
        ((40, 8), CLEAR),
    ] {
        let offset = y * ROW_PITCH + x * 4;
        let pixel = &actual[offset..offset + 4];
        println!("pixel ({x}, {y}): {pixel:?}");
        assert_eq!(pixel, wanted, "pixel ({x}, {y})");
    }
    assert_eq!(result.differing_pixels, 0, "{result:?}");
}

fn transition(list: &Com, tracker: &mut StateTracker, target: &Com, before: State, after: State) {
    let barriers = tracker
        .process(Event::Barrier(Barrier::Transition {
            resource: TARGET,
            subresource: 0,
            before,
            after,
            flags: TransitionFlags::None,
        }))
        .unwrap();
    let [
        Barrier::Transition {
            resource,
            subresource,
            before,
            after,
            flags,
        },
    ] = barriers.as_slice()
    else {
        panic!("expected one target transition");
    };
    assert_eq!(*resource, TARGET);
    record_transition(list, target, *subresource, *before, *after, *flags);
    println!(
        "barrier target (resource {resource}) subresource {subresource}: {:#05x} -> {:#05x}, flags {flags:?}",
        before.bits(),
        after.bits()
    );
}

fn track_use(tracker: &mut StateTracker, resource: u64, required_state: State) {
    assert!(
        tracker
            .process(Event::Use {
                resource,
                subresource: 0,
                required_state
            })
            .unwrap()
            .is_empty()
    );
}

fn record_draw(list: &Com, root: &Com, index: &Com, rtv: usize) {
    record_draw_setup(list, root, index, rtv, CLEAR);
    type DrawIndexed = unsafe extern "system" fn(Ptr, u32, u32, u32, i32, u32);
    let index_count = INDICES.len() as u32;
    // SAFETY: the open list has the graphics PSO and draw state.
    unsafe { list.method::<DrawIndexed>(13)(list.0, index_count, 1, 0, 0, 0) };
    println!("draw calls: 1 (DrawIndexedInstanced({index_count}, 1, 0, 0, 0))");
}

fn draw_and_readback(device: &Com, root: &Com, pso: &Com) -> Vec<u8> {
    let target = resource(device, 1, &TARGET_DESC, State::COMMON); // DEFAULT heap
    let index = upload(device, &INDICES.map(u16::to_le_bytes).concat());
    let readback = resource(device, 3, &buffer_desc(COPY_BYTES), State::COPY_DEST); // READBACK heap
    let (_rtv_heap, rtv) = render_target_view(device, &target);

    let mut tracker = StateTracker::new(TrackerMode::Strict);
    tracker.register(TARGET, 1, State::COMMON).unwrap();
    tracker.register(INDEX, 1, State::GENERIC_READ).unwrap();
    tracker.register(READBACK, 1, State::COPY_DEST).unwrap();
    let (queue, _allocator, list, fence) = direct_commands(device, pso);
    transition(
        &list,
        &mut tracker,
        &target,
        State::COMMON,
        State::RENDER_TARGET,
    );
    track_use(&mut tracker, TARGET, State::RENDER_TARGET);
    track_use(&mut tracker, INDEX, State::INDEX_BUFFER);
    record_draw(&list, root, &index, rtv);
    transition(
        &list,
        &mut tracker,
        &target,
        State::RENDER_TARGET,
        State::COPY_SOURCE,
    );
    track_use(&mut tracker, TARGET, State::COPY_SOURCE);
    track_use(&mut tracker, READBACK, State::COPY_DEST);
    copy_target(&list, &target, &readback);
    assert_eq!(tracker.counters().emitted, 2);
    assert_eq!(tracker.counters().missing, 0);
    submit_and_wait(&list, &queue, &fence);
    println!("fence 1 passed; copied bytes: {COPY_BYTES} ({SIDE}x{SIDE} RGBA8, pitch {ROW_PITCH})");

    readback_bytes(&readback, COPY_BYTES)
}
