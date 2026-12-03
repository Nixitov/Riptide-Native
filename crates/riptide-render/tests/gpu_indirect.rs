#![cfg(windows)]

mod common;

use std::ptr::{null, null_mut};

use common::{
    COPY_BYTES, Com, INDICES, Out, Ptr, ROW_PITCH, SIDE, TARGET_DESC, buffer_desc, compare_pixels,
    copy_target, cpu_handle, descriptor_heap, direct_commands, expected_pixels, readback_bytes,
    real_device, record_draw_setup, record_transition, render_target_view, resource,
    submit_and_wait, triangle_pso, upload,
};
use riptide_render::barrier::{Barrier, Event, ResourceStates as State, StateTracker, TrackerMode};
use windows_sys::core::{GUID, HRESULT};

const CLEAR: [u8; 4] = [16, 32, 64, 255];
// D3D12_DRAW_INDEXED_ARGUMENTS in field order. The fourth word encodes an i32.
const DRAW_ARGS: [u32; 5] = [INDICES.len() as u32, 1, 0, 0, 0];
const ZERO_INDEX_ARGS: [u32; 5] = [0, 1, 0, 0, 0];
const ARG_STRIDE: u32 = size_of_val(&DRAW_ARGS) as u32;
const MAX_COMMAND_COUNT: u32 = 1;
const COUNT_BYTES: usize = size_of::<u32>();
const IID_COMMAND_SIGNATURE: GUID = GUID::from_u128(0xc36a797c_ec80_4f0a_8985_a7b2475082d1);

struct Case {
    name: &'static str,
    count: u32,
    zero_indices: bool,
    null_count: bool,
    expect_triangle: bool,
}

const CASES: [Case; 4] = [
    Case {
        name: "count=1",
        count: 1,
        zero_indices: false,
        null_count: false,
        expect_triangle: true,
    },
    Case {
        name: "count=0",
        count: 0,
        zero_indices: false,
        null_count: false,
        expect_triangle: false,
    },
    Case {
        name: "count=1, zero indices",
        count: 1,
        zero_indices: true,
        null_count: false,
        expect_triangle: false,
    },
    Case {
        name: "count=0, null pCountBuffer",
        count: 0,
        zero_indices: false,
        null_count: true,
        expect_triangle: true,
    },
];

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_execute_indirect_indexed_draw_and_count() {
    let Some(mut device) = real_device("gpu_execute_indirect_indexed_draw_and_count") else {
        return;
    };

    let pso = triangle_pso(&mut device);
    println!(
        "DRAW_INDEXED arguments: stride {ARG_STRIDE}, offset 0, \
         [IndexCountPerInstance, InstanceCount, StartIndexLocation, BaseVertexLocation, \
         StartInstanceLocation] = {DRAW_ARGS:?} or {ZERO_INDEX_ARGS:?}; count: UINT32 at offset 0"
    );
    let signature = command_signature(&device.device);
    let readbacks = draw_and_readback(
        &device.device,
        &pso.root_signature,
        &pso.pipeline,
        &signature,
    );
    for (case, (actual, count)) in CASES.iter().zip(readbacks) {
        let expected = expected_pixels(CLEAR, case.expect_triangle);
        let result = compare_pixels(&expected, &actual);
        println!(
            "{}: differing_pixels={}, expected BLAKE3={}, readback BLAKE3={}, count readback={count}",
            case.name, result.differing_pixels, result.hash_a, result.hash_b
        );
        assert!(result.exact, "{}: {result:?}", case.name);
        assert_eq!(count, case.count, "{}: GPU count readback", case.name);
    }
}

#[repr(C)]
struct CommandSignatureDesc {
    stride: u32,
    argument_count: u32,
    arguments: *const [u32; 4],
    node_mask: u32,
}

fn command_signature(device: &Com) -> Com {
    // D3D12_INDIRECT_ARGUMENT_DESC: DRAW_INDEXED, with no extra union fields.
    let argument = [1, 0, 0, 0];
    let desc = CommandSignatureDesc {
        stride: ARG_STRIDE,
        argument_count: 1,
        arguments: &argument,
        node_mask: 0,
    };
    type Create = unsafe extern "system" fn(
        Ptr,
        *const CommandSignatureDesc,
        Ptr,
        *const GUID,
        Out,
    ) -> HRESULT;
    // SAFETY: the descriptors outlive the call. The command does not change
    // any root parameters, so the command signature takes no root signature.
    Com::create("CreateCommandSignature", |out| unsafe {
        device.method::<Create>(41)(device.0, &desc, null_mut(), &IID_COMMAND_SIGNATURE, out)
    })
}

struct CountView {
    _cpu_heap: Com,
    gpu_heap: Com,
    cpu: usize,
    gpu: u64,
}

impl CountView {
    fn new(device: &Com, count: &Com) -> Self {
        #[repr(C)]
        struct BufferUavDesc {
            format: u32,
            dimension: u32,
            first_element: u64,
            num_elements: u32,
            stride: u32,
            counter_offset: u64,
            flags: u32,
        }
        let desc = BufferUavDesc {
            format: 42,   // DXGI_FORMAT_R32_UINT
            dimension: 1, // D3D12_UAV_DIMENSION_BUFFER
            first_element: 0,
            num_elements: 1,
            stride: 0,
            counter_offset: 0,
            flags: 0,
        };
        let cpu_heap = descriptor_heap(device, 0, 0); // CBV_SRV_UAV, not shader-visible
        let gpu_heap = descriptor_heap(device, 0, 1); // CBV_SRV_UAV, shader-visible
        let cpu = cpu_handle(&cpu_heap);
        let mut gpu = 0;
        type GetGpuHandle = unsafe extern "system" fn(Ptr, *mut u64) -> *mut u64;
        type CreateUav = unsafe extern "system" fn(Ptr, Ptr, Ptr, *const BufferUavDesc, usize);
        // SAFETY: both heaps and the count buffer are live. ClearUAV needs the
        // same view in a CPU-only heap and the bound shader-visible heap.
        unsafe {
            gpu_heap.method::<GetGpuHandle>(10)(gpu_heap.0, &mut gpu);
            let create = device.method::<CreateUav>(19);
            for handle in [cpu, cpu_handle(&gpu_heap)] {
                create(device.0, count.0, null_mut(), &desc, handle);
            }
        }
        assert_ne!(gpu, 0);
        Self {
            _cpu_heap: cpu_heap,
            gpu_heap,
            cpu,
            gpu,
        }
    }

    fn record_write(&self, list: &Com, buffer: &Com, value: u32) {
        type SetHeaps = unsafe extern "system" fn(Ptr, u32, *const Ptr);
        type ClearUint =
            unsafe extern "system" fn(Ptr, u64, usize, Ptr, *const u32, u32, *const i32);
        // SAFETY: the list is open, the buffer is in UAV state, and both heaps
        // and the buffer remain live through the fence.
        unsafe {
            list.method::<SetHeaps>(28)(list.0, 1, &self.gpu_heap.0);
            list.method::<ClearUint>(49)(
                list.0,
                self.gpu,
                self.cpu,
                buffer.0,
                [value, 0, 0, 0].as_ptr(),
                0,
                null(),
            );
        }
    }
}

fn record_use(
    list: &Com,
    tracker: &mut StateTracker,
    resources: &[(&str, &Com, State)],
    id: usize,
    state: State,
) {
    let barriers = tracker
        .process(Event::Use {
            resource: id as u64,
            subresource: 0,
            required_state: state,
        })
        .unwrap();
    for barrier in barriers {
        let Barrier::Transition {
            resource,
            subresource,
            before,
            after,
            flags,
        } = barrier
        else {
            panic!("expected a transition: {barrier:?}");
        };
        let (name, object, _) = resources[resource as usize];
        record_transition(list, object, subresource, before, after, flags);
        println!(
            "{name} subresource {subresource}: {:#05x} -> {:#05x}",
            before.bits(),
            after.bits()
        );
    }
}

fn draw_and_readback(
    device: &Com,
    root: &Com,
    pso: &Com,
    signature: &Com,
) -> [(Vec<u8>, u32); CASES.len()] {
    let target = resource(device, 1, &TARGET_DESC, State::RENDER_TARGET);
    let index = upload(device, &INDICES.map(u16::to_le_bytes).concat());
    let args = upload(device, &DRAW_ARGS.map(u32::to_le_bytes).concat());
    let zero_index_args = upload(device, &ZERO_INDEX_ARGS.map(u32::to_le_bytes).concat());
    let mut count_desc = buffer_desc(COUNT_BYTES);
    count_desc.flags = 4; // ALLOW_UNORDERED_ACCESS
    let count = resource(
        device,
        1, // DEFAULT heap
        &count_desc,
        State::UNORDERED_ACCESS,
    );
    let readbacks = CASES.map(|_| resource(device, 3, &buffer_desc(COPY_BYTES), State::COPY_DEST));
    let count_readback = resource(
        device,
        3, // READBACK heap
        &buffer_desc(CASES.len() * COUNT_BYTES),
        State::COPY_DEST,
    );
    let count_view = CountView::new(device, &count);
    let (_rtv_heap, rtv) = render_target_view(device, &target);

    let (queue, _allocator, list, fence) = direct_commands(device, pso);
    const TARGET: usize = 0;
    const COUNT: usize = 1;
    const ARGS: usize = 2;
    const ZERO_INDEX_ARGS_SLOT: usize = 3;
    const INDEX: usize = 4;
    let resources = [
        ("target", &target, State::RENDER_TARGET),
        ("count", &count, State::UNORDERED_ACCESS),
        ("args", &args, State::GENERIC_READ),
        ("zero-index args", &zero_index_args, State::GENERIC_READ),
        ("index", &index, State::GENERIC_READ),
    ];
    let mut tracker = StateTracker::new(TrackerMode::Auto);
    for (id, &(_, _, initial)) in resources.iter().enumerate() {
        tracker.register(id as u64, 1, initial).unwrap();
    }

    for (slot, (case, readback)) in CASES.iter().zip(&readbacks).enumerate() {
        let mut use_resource = |id, state| record_use(&list, &mut tracker, &resources, id, state);
        use_resource(COUNT, State::UNORDERED_ACCESS);
        count_view.record_write(&list, &count, case.count);
        let count_ptr = if case.null_count {
            null_mut()
        } else {
            use_resource(COUNT, State::INDIRECT_ARGUMENT);
            count.0
        };
        let args_slot = if case.zero_indices {
            ZERO_INDEX_ARGS_SLOT
        } else {
            ARGS
        };
        use_resource(args_slot, State::INDIRECT_ARGUMENT);
        let (_, arguments, _) = resources[args_slot];
        use_resource(INDEX, State::INDEX_BUFFER);
        use_resource(TARGET, State::RENDER_TARGET);
        record_draw_setup(&list, root, &index, rtv, CLEAR);
        type ExecuteIndirect = unsafe extern "system" fn(Ptr, Ptr, u32, Ptr, u64, Ptr, u64);
        // SAFETY: the open direct list has the graphics PSO and draw state.
        // Both buffer offsets are aligned and the buffers outlive the fence.
        unsafe {
            list.method::<ExecuteIndirect>(59)(
                list.0,
                signature.0,
                MAX_COMMAND_COUNT,
                arguments.0,
                0,
                count_ptr,
                0,
            );
        }
        println!("ExecuteIndirect(max={MAX_COMMAND_COUNT}): {}", case.name);
        use_resource(TARGET, State::COPY_SOURCE);
        copy_target(&list, &target, readback);
        use_resource(COUNT, State::COPY_SOURCE);
        copy_count(&list, &count, &count_readback, slot * COUNT_BYTES);
    }
    assert_eq!(tracker.counters().emitted, 17);
    submit_and_wait(&list, &queue, &fence);
    println!(
        "fence 1 passed; copied {COPY_BYTES} bytes per image ({SIDE}x{SIDE}, pitch {ROW_PITCH})"
    );

    let counts = readback_bytes(&count_readback, CASES.len() * COUNT_BYTES);
    let (counts, []) = counts.as_chunks::<COUNT_BYTES>() else {
        panic!("incomplete count readback");
    };
    let mut counts = counts.iter().copied();
    readbacks.map(|readback| {
        let count = u32::from_le_bytes(counts.next().unwrap());
        (readback_bytes(&readback, COPY_BYTES), count)
    })
}

fn copy_count(list: &Com, source: &Com, dest: &Com, dest_offset: usize) {
    type CopyBufferRegion = unsafe extern "system" fn(Ptr, Ptr, u64, Ptr, u64, u64);
    // SAFETY: the open list has live copy source and destination buffers,
    // and the destination has one four-byte slot per case.
    unsafe {
        list.method::<CopyBufferRegion>(15)(
            list.0,
            dest.0,
            dest_offset as u64,
            source.0,
            0,
            COUNT_BYTES as u64,
        );
    }
}
