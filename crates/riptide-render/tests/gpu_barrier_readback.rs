use riptide_render::barrier::{
    Barrier, BarrierError, Event, ResourceId, ResourceStates as State, StateTracker, TrackerMode,
};

const UPLOAD: ResourceId = 0;
const TEXTURE_A: ResourceId = 1;
const TEXTURE_B: ResourceId = 2;
const READBACK: ResourceId = 3;
const INITIAL_STATES: [State; 4] = [
    State::GENERIC_READ,
    State::COPY_DEST,
    State::COPY_DEST,
    State::COPY_DEST,
];
const COPIES: [(ResourceId, ResourceId); 3] = [
    (UPLOAD, TEXTURE_A),
    (TEXTURE_A, TEXTURE_B),
    (TEXTURE_B, READBACK),
];

fn tracker(mode: TrackerMode) -> StateTracker {
    let mut tracker = StateTracker::new(mode);
    for (id, state) in INITIAL_STATES.into_iter().enumerate() {
        tracker.register(id as ResourceId, 1, state).unwrap();
    }
    tracker
}

fn copy_uses((source, dest): (ResourceId, ResourceId)) -> [Event; 2] {
    [(source, State::COPY_SOURCE), (dest, State::COPY_DEST)].map(|(resource, required_state)| {
        Event::Use {
            resource,
            subresource: 0,
            required_state,
        }
    })
}

fn plan(tracker: &mut StateTracker, uses: &[Event]) -> Vec<Barrier> {
    uses.iter()
        .flat_map(|&event| tracker.process(event).unwrap())
        .collect()
}

#[test]
fn strict_copy_check_names_the_missing_texture_a_transition() {
    let mut auto = tracker(TrackerMode::Auto);
    let mut strict = tracker(TrackerMode::Strict);
    let upload = copy_uses(COPIES[0]);
    assert!(plan(&mut auto, &upload).is_empty());
    assert!(plan(&mut strict, &upload).is_empty());

    let copy = copy_uses(COPIES[1]);
    // Omit the source use from planning, then check the use the copy still needs.
    for barrier in plan(&mut auto, &copy[1..]) {
        strict.process(Event::Barrier(barrier)).unwrap();
    }
    assert_eq!(
        strict.process(copy[0]),
        Err(BarrierError::MissingBarrier {
            resource: TEXTURE_A,
            subresource: 0,
            tracked: State::COPY_DEST,
            required: State::COPY_SOURCE,
        })
    );
}

#[cfg(windows)]
mod gpu {
    use super::*;
    use riptide_render::compare::{Image, compare};
    use riptide_texture::{Desc, Dimension, Layout, Swizzle};
    use std::ffi::c_void;
    use std::mem::transmute_copy;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows_sys::core::{GUID, HRESULT};

    const IID_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
    const IID_QUEUE: GUID = GUID::from_u128(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed);
    const IID_ALLOCATOR: GUID = GUID::from_u128(0x6102dee4_af59_4b09_b999_b44d73f09b24);
    const IID_LIST: GUID = GUID::from_u128(0x5b160d0f_ac1b_4185_8ba8_b3ae42a5a455);
    const IID_FENCE: GUID = GUID::from_u128(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76);
    const IID_RESOURCE: GUID = GUID::from_u128(0x696442be_a72e_4059_bc79_5b5c98040fad);

    const D3D_FEATURE_LEVEL_12_0: u32 = 0xc000;
    const DIRECT: u32 = 0; // D3D12_COMMAND_LIST_TYPE_DIRECT
    const RGBA8: u32 = 28; // DXGI_FORMAT_R8G8B8A8_UNORM
    const WIDTH: usize = 65;
    const HEIGHT: usize = 32;
    const ROW_BYTES: usize = WIDTH * 4;
    const ROW_PITCH: usize = ROW_BYTES.next_multiple_of(256); // D3D12_TEXTURE_DATA_PITCH_ALIGNMENT
    const BUFFER_BYTES: usize = ROW_PITCH * HEIGHT;

    type Ptr = *mut c_void;
    type Out = *mut Ptr;

    // Test-local subset of d3d12.h; windows-sys does not expose these interfaces.
    #[link(name = "d3d12")]
    unsafe extern "system" {
        fn D3D12CreateDevice(adapter: Ptr, level: u32, iid: *const GUID, out: Out) -> HRESULT;
    }

    #[repr(C)]
    struct ResourceDesc {
        dimension: u32,
        alignment: u64,
        width: u64,
        height: u32,
        depth_or_array_size: u16,
        mip_levels: u16,
        format: u32,
        sample_count: u32,
        sample_quality: u32,
        layout: u32,
        flags: u32,
    }

    #[repr(C)]
    struct HeapProperties {
        kind: u32,
        cpu_page_property: u32,
        memory_pool_preference: u32,
        creation_node_mask: u32,
        visible_node_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PlacedFootprint {
        offset: u64,
        format: u32,
        width: u32,
        height: u32,
        depth: u32,
        row_pitch: u32,
    }

    #[repr(C)]
    union CopyLocationData {
        footprint: PlacedFootprint,
        subresource: u32,
    }

    #[repr(C)]
    struct CopyLocation {
        resource: Ptr,
        kind: u32,
        data: CopyLocationData,
    }

    #[repr(C)]
    struct ResourceBarrier {
        // D3D12_RESOURCE_BARRIER with only its largest union arm (Transition).
        kind: u32,
        flags: u32,
        resource: Ptr,
        subresource: u32,
        before: u32,
        after: u32,
    }

    #[repr(C)]
    struct Range {
        begin: usize,
        end: usize,
    }

    const EMPTY_RANGE: Range = Range { begin: 0, end: 0 };
    const BUFFER_RANGE: Range = Range {
        begin: 0,
        end: BUFFER_BYTES,
    };

    struct Com(Ptr);

    impl Com {
        fn receive(create: impl FnOnce(Out) -> HRESULT) -> Result<Self, HRESULT> {
            let mut ptr = null_mut();
            let hr = create(&mut ptr);
            if hr < 0 {
                Err(hr)
            } else {
                assert!(
                    !ptr.is_null(),
                    "successful creation returned a null COM pointer"
                );
                Ok(Self(ptr))
            }
        }

        /// The slot and signature must match the interface held by this pointer.
        unsafe fn method<F: Copy>(&self, slot: usize) -> F {
            // SAFETY: live COM pointer; the caller supplies the exact slot and type.
            unsafe { transmute_copy(&(*self.0.cast::<*const Ptr>()).add(slot).read()) }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: the pointer owns one reference and every interface starts with IUnknown.
            unsafe { self.method::<unsafe extern "system" fn(Ptr) -> u32>(2)(self.0) };
        }
    }

    struct FenceEvent(HANDLE);

    impl Drop for FenceEvent {
        fn drop(&mut self) {
            // SAFETY: this test owns the non-null Win32 event handle.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn check(hr: HRESULT, operation: &str) {
        assert!(hr >= 0, "{operation} failed: HRESULT {hr:#010x}");
    }

    fn create(create: impl FnOnce(Out) -> HRESULT, operation: &str) -> Com {
        Com::receive(create).unwrap_or_else(|hr| panic!("{operation} failed: HRESULT {hr:#010x}"))
    }

    fn resource(device: &Com, heap_kind: u32, desc: &ResourceDesc, state: State) -> Com {
        type CreateResource = unsafe extern "system" fn(
            Ptr,
            *const HeapProperties,
            u32,
            *const ResourceDesc,
            u32,
            Ptr,
            *const GUID,
            Out,
        ) -> HRESULT;
        let heap = HeapProperties {
            kind: heap_kind,
            cpu_page_property: 0,      // UNKNOWN
            memory_pool_preference: 0, // UNKNOWN
            creation_node_mask: 1,
            visible_node_mask: 1,
        };
        // SAFETY: device is ID3D12Device; creation reads the heap and resource descriptions.
        let alloc = unsafe { device.method::<CreateResource>(27) }; // CreateCommittedResource
        create(
            |out| unsafe {
                alloc(
                    device.0,
                    &heap,
                    0,
                    desc,
                    state.bits(),
                    null_mut(),
                    &IID_RESOURCE,
                    out,
                )
            },
            "CreateCommittedResource",
        )
    }

    fn with_mapping(resource: &Com, read: Range, written: Range, access: impl FnOnce(*mut u8)) {
        type Map = unsafe extern "system" fn(Ptr, u32, *const Range, Out) -> HRESULT;
        type Unmap = unsafe extern "system" fn(Ptr, u32, *const Range);
        let mut ptr = null_mut();
        // SAFETY: resource is a live CPU-visible ID3D12Resource with one subresource.
        unsafe {
            check(
                resource.method::<Map>(8)(resource.0, 0, &read, &mut ptr),
                "Map",
            );
            assert!(!ptr.is_null(), "Map returned a null pointer");
            access(ptr.cast());
            resource.method::<Unmap>(9)(resource.0, 0, &written);
        }
    }

    fn native_barrier(barrier: Barrier, resources: &[Com; 4]) -> ResourceBarrier {
        let Barrier::Transition {
            resource,
            subresource,
            before,
            after,
            flags,
        } = barrier
        else {
            panic!("unexpected barrier in a copy: {barrier:?}");
        };
        let name = ["upload", "texture A", "texture B", "readback"][resource as usize];
        println!(
            "{name} (resource {resource}) subresource {subresource}: {:#05x} -> {:#05x}, flags {flags:?}",
            before.bits(),
            after.bits()
        );
        ResourceBarrier {
            kind: 0, // D3D12_RESOURCE_BARRIER_TYPE_TRANSITION
            flags: flags as u32,
            resource: resources[resource as usize].0,
            subresource,
            before: before.bits(),
            after: after.bits(),
        }
    }

    #[test]
    #[ignore = "requires a real D3D12 GPU"]
    fn gpu_texture_copy_and_readback_with_tracked_barriers() {
        // SAFETY: null selects the default adapter; the IID and output match ID3D12Device.
        let device = match Com::receive(|out| unsafe {
            D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
        }) {
            Ok(device) => device,
            Err(hr) => {
                println!(
                    "skip gpu_texture_copy_and_readback_with_tracked_barriers: no D3D12 device (HRESULT {hr:#010x})"
                );
                return;
            }
        };

        let mut source = Vec::with_capacity(ROW_BYTES * HEIGHT);
        let mut upload = vec![0; BUFFER_BYTES];
        for (y, row) in upload.as_chunks_mut::<ROW_PITCH>().0.iter_mut().enumerate() {
            let (texels, _) = row[..ROW_BYTES].as_chunks_mut::<4>();
            for (x, texel) in texels.iter_mut().enumerate() {
                let pixel = rgba8_pixel(x, y);
                source.extend_from_slice(&pixel);
                *texel = pixel;
            }
        }
        compare_readback(&source, &copy_and_readback(&device, &upload));
    }

    #[test]
    #[ignore = "requires a real D3D12 GPU"]
    fn gpu_detiled_texture_upload_and_readback() {
        let layout = Layout::new(&Desc {
            dimension: Dimension::Tex2d,
            width: WIDTH as u32,
            height: HEIGHT as u32,
            depth: 1,
            mips: 1,
            element_bytes: 4,
            block: 1,
            samples: 1,
            swizzle: Swizzle::SW_256B_S,
        })
        .unwrap();
        let tiles_per_row = WIDTH.div_ceil(8);
        let mut tiled = vec![0; tiles_per_row * HEIGHT.div_ceil(8) * 256];
        let mut expected = Vec::with_capacity(ROW_BYTES * HEIGHT);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let pixel = rgba8_pixel(x, y);
                expected.extend_from_slice(&pixel);
                // 256 B S uses 8x8 RGBA8 tiles: two four-column strips in row order.
                let tile = (y / 8) * tiles_per_row + x / 8;
                let offset = tile * 256 + (x % 8 / 4) * 128 + (y % 8) * 16 + (x % 4) * 4;
                tiled[offset..offset + 4].copy_from_slice(&pixel);
            }
        }
        let mut upload = vec![0; BUFFER_BYTES];
        layout
            .detile(&tiled, 0, 0, &mut upload, ROW_PITCH, BUFFER_BYTES)
            .unwrap();

        // SAFETY: null selects the default adapter; the IID and output match ID3D12Device.
        let device = create(
            |out| unsafe {
                D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
            },
            "D3D12CreateDevice",
        );
        compare_readback(&expected, &copy_and_readback(&device, &upload));
    }

    fn rgba8_pixel(x: usize, y: usize) -> [u8; 4] {
        [x as u8, y as u8, (x ^ y) as u8, 255]
    }

    fn copy_and_readback(device: &Com, upload: &[u8]) -> Vec<u8> {
        assert_eq!(upload.len(), BUFFER_BYTES);
        #[repr(C)]
        struct QueueDesc {
            kind: u32,
            priority: i32,
            flags: u32,
            node_mask: u32,
        }
        type CreateQueue =
            unsafe extern "system" fn(Ptr, *const QueueDesc, *const GUID, Out) -> HRESULT;
        type CreateAllocator = unsafe extern "system" fn(Ptr, u32, *const GUID, Out) -> HRESULT;
        type CreateList =
            unsafe extern "system" fn(Ptr, u32, u32, Ptr, Ptr, *const GUID, Out) -> HRESULT;
        type CreateFence = unsafe extern "system" fn(Ptr, u64, u32, *const GUID, Out) -> HRESULT;
        let desc = QueueDesc {
            kind: DIRECT,
            priority: 0,
            flags: 0,
            node_mask: 0,
        };
        // SAFETY: device is ID3D12Device. The list and allocator are both direct.
        let (queue, allocator, list, fence) = unsafe {
            let queue = create(
                |out| device.method::<CreateQueue>(8)(device.0, &desc, &IID_QUEUE, out),
                "CreateCommandQueue",
            );
            let allocator = create(
                |out| device.method::<CreateAllocator>(9)(device.0, DIRECT, &IID_ALLOCATOR, out),
                "CreateCommandAllocator",
            );
            let list = create(
                |out| {
                    device.method::<CreateList>(12)(
                        device.0,
                        0,
                        DIRECT,
                        allocator.0,
                        null_mut(),
                        &IID_LIST,
                        out,
                    )
                },
                "CreateCommandList",
            );
            let fence = create(
                |out| device.method::<CreateFence>(36)(device.0, 0, 0, &IID_FENCE, out),
                "CreateFence",
            );
            (queue, allocator, list, fence)
        };

        let texture_desc = ResourceDesc {
            dimension: 3, // TEXTURE2D
            alignment: 0,
            width: WIDTH as u64,
            height: HEIGHT as u32,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: RGBA8,
            sample_count: 1,
            sample_quality: 0,
            layout: 0, // UNKNOWN
            flags: 0,
        };
        let buffer_desc = ResourceDesc {
            dimension: 1, // BUFFER
            width: BUFFER_BYTES as u64,
            height: 1,
            format: 0, // UNKNOWN
            layout: 1, // ROW_MAJOR
            ..texture_desc
        };
        let resources = [
            resource(device, 2, &buffer_desc, INITIAL_STATES[UPLOAD as usize]), // UPLOAD
            resource(device, 1, &texture_desc, INITIAL_STATES[TEXTURE_A as usize]), // DEFAULT
            resource(device, 1, &texture_desc, INITIAL_STATES[TEXTURE_B as usize]), // DEFAULT
            resource(device, 3, &buffer_desc, INITIAL_STATES[READBACK as usize]), // READBACK
        ];

        with_mapping(
            &resources[UPLOAD as usize],
            EMPTY_RANGE,
            BUFFER_RANGE,
            |ptr| {
                // SAFETY: both allocations contain BUFFER_BYTES and do not overlap.
                unsafe { upload.as_ptr().copy_to_nonoverlapping(ptr, BUFFER_BYTES) };
            },
        );

        let location = |id: ResourceId| {
            let (kind, data) = if id == UPLOAD || id == READBACK {
                (
                    1,
                    CopyLocationData {
                        footprint: PlacedFootprint {
                            offset: 0,
                            format: RGBA8,
                            width: WIDTH as u32,
                            height: HEIGHT as u32,
                            depth: 1,
                            row_pitch: ROW_PITCH as u32,
                        },
                    },
                )
            } else {
                (0, CopyLocationData { subresource: 0 })
            };
            CopyLocation {
                resource: resources[id as usize].0,
                kind,
                data,
            }
        };
        type CopyTexture = unsafe extern "system" fn(
            Ptr,
            *const CopyLocation,
            u32,
            u32,
            u32,
            *const CopyLocation,
            *const c_void,
        );
        type Barriers = unsafe extern "system" fn(Ptr, u32, *const ResourceBarrier);
        let mut tracker = tracker(TrackerMode::Auto);
        // SAFETY: list is an open ID3D12GraphicsCommandList. The resources remain live
        // until after the fence, and the copy locations match their descriptions.
        unsafe {
            let copies = list.method::<CopyTexture>(16); // CopyTextureRegion
            let barriers = list.method::<Barriers>(26); // ResourceBarrier
            for (src, dst) in COPIES {
                let native: Vec<_> = plan(&mut tracker, &copy_uses((src, dst)))
                    .into_iter()
                    .map(|barrier| native_barrier(barrier, &resources))
                    .collect();
                if !native.is_empty() {
                    barriers(list.0, native.len() as u32, native.as_ptr());
                }
                copies(list.0, &location(dst), 0, 0, 0, &location(src), null());
            }
            check(
                list.method::<unsafe extern "system" fn(Ptr) -> HRESULT>(9)(list.0),
                "Close",
            );
        }
        assert_eq!(tracker.counters().emitted, 2);

        // SAFETY: event creation takes no custom security descriptor or name.
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        assert!(
            !event.is_null(),
            "CreateEventW: {}",
            std::io::Error::last_os_error()
        );
        let event = FenceEvent(event);
        type Execute = unsafe extern "system" fn(Ptr, u32, *const Ptr);
        type Signal = unsafe extern "system" fn(Ptr, Ptr, u64) -> HRESULT;
        type SetEvent = unsafe extern "system" fn(Ptr, u64, HANDLE) -> HRESULT;
        type GetCompleted = unsafe extern "system" fn(Ptr) -> u64;
        // SAFETY: the list is closed, and its queue, fence, allocator and resources remain live.
        unsafe {
            check(
                fence.method::<SetEvent>(9)(fence.0, 1, event.0),
                "SetEventOnCompletion",
            );
            queue.method::<Execute>(10)(queue.0, 1, &list.0);
            check(queue.method::<Signal>(14)(queue.0, fence.0, 1), "Signal");
            assert_eq!(WaitForSingleObject(event.0, 10_000), WAIT_OBJECT_0);
            assert_eq!(fence.method::<GetCompleted>(8)(fence.0), 1); // MAX means device removal.
        }
        drop(list);
        drop(allocator);

        let mut readback = vec![0; BUFFER_BYTES];
        with_mapping(
            &resources[READBACK as usize],
            BUFFER_RANGE,
            EMPTY_RANGE,
            |ptr| {
                for (y, row) in readback
                    .as_chunks_mut::<ROW_PITCH>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    // SAFETY: the completed copy initialized these pixel bytes; skip padding.
                    unsafe {
                        ptr.add(y * ROW_PITCH)
                            .copy_to_nonoverlapping(row.as_mut_ptr(), ROW_BYTES)
                    };
                }
            },
        );
        readback
    }

    fn compare_readback(expected: &[u8], readback: &[u8]) {
        let image = |data, pitch| Image {
            width: WIDTH,
            height: HEIGHT,
            pitch,
            data,
        };
        let result = compare(image(expected, ROW_BYTES), image(readback, ROW_PITCH)).unwrap();
        println!(
            "{WIDTH}x{HEIGHT} RGBA8; expected pitch {ROW_BYTES}, GPU pitch {ROW_PITCH}, fence 1 passed"
        );
        println!("expected BLAKE3: {}", result.hash_a);
        println!("readback BLAKE3: {}", result.hash_b);
        println!("exact: {}", result.exact);
        assert!(result.exact, "{result:?}");
        assert_eq!(result.hash_a, result.hash_b);
    }
}
