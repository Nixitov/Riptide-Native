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
    use riptide_dxbc::{Container, psv0::Psv0};
    use riptide_pack::{Pack, PackBuilder, Stage};
    use riptide_render::compare::{Image, compare};
    use riptide_render::pso::{
        ComputePipelineDesc, ComputeState, GraphicsPipelineDesc, PipelineDevice, PipelineKind,
        RootDescriptor, RootParameter, RootParameterKind, RootSignatureDesc, ShaderVisibility,
        build_and_create,
    };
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
    const IID_ROOT_SIGNATURE: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
    const IID_PIPELINE_STATE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);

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
        fn D3D12SerializeRootSignature(
            desc: *const NativeRootDesc,
            version: u32,
            blob: Out,
            errors: Out,
        ) -> HRESULT;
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

    #[derive(Debug)]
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

    fn native_barrier(barrier: Barrier, resources: &[(&str, &Com)]) -> ResourceBarrier {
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
        let (name, object) = resources[resource as usize];
        println!(
            "{name} (resource {resource}) subresource {subresource}: {:#05x} -> {:#05x}, flags {flags:?}",
            before.bits(),
            after.bits()
        );
        ResourceBarrier {
            kind: 0, // D3D12_RESOURCE_BARRIER_TYPE_TRANSITION
            flags: flags as u32,
            resource: object.0,
            subresource,
            before: before.bits(),
            after: after.bits(),
        }
    }

    fn record_uses(
        list: &Com,
        tracker: &mut StateTracker,
        uses: &[Event],
        resources: &[(&str, &Com)],
    ) {
        let native: Vec<_> = plan(tracker, uses)
            .into_iter()
            .map(|barrier| native_barrier(barrier, resources))
            .collect();
        if !native.is_empty() {
            type Barriers = unsafe extern "system" fn(Ptr, u32, *const ResourceBarrier);
            // SAFETY: list is open and the translated barriers refer to live resources.
            unsafe { list.method::<Barriers>(26)(list.0, native.len() as u32, native.as_ptr()) };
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

    const COMPUTE_SOURCE: &[u8] =
        include_bytes!("../../riptide-verify/tests/fixtures/f16/half2-minmax.hlsl");
    const COMPUTE_DXIL: &[u8] =
        include_bytes!("../../riptide-verify/tests/fixtures/f16/half2-minmax.dxbc");
    const ROOT_PARAMETERS: [RootParameter<'static>; 2] = [
        RootParameter {
            parameter: RootParameterKind::Srv(RootDescriptor {
                shader_register: 0,
                register_space: 0,
                flags: 0,
            }),
            shader_visibility: ShaderVisibility::All,
        },
        RootParameter {
            parameter: RootParameterKind::Uav(RootDescriptor {
                shader_register: 0,
                register_space: 0,
                flags: 0,
            }),
            shader_visibility: ShaderVisibility::All,
        },
    ];

    #[repr(C)]
    struct NativeRootParameter {
        kind: u32,
        data: NativeRootParameterData,
        visibility: u32,
    }

    #[repr(C)]
    union NativeRootParameterData {
        descriptor: [u32; 2],
        // The other union arms determine its native size and alignment.
        constants_layout: [u32; 3],
        table_layout: [usize; 2],
    }

    #[repr(C)]
    struct NativeRootDesc {
        num_parameters: u32,
        parameters: *const NativeRootParameter,
        num_static_samplers: u32,
        static_samplers: Ptr,
        flags: u32,
    }

    #[repr(C)]
    struct NativeComputeDesc {
        root_signature: Ptr,
        cs: *const u8,
        cs_len: usize,
        node_mask: u32,
        cached_pso: *const c_void,
        cached_pso_len: usize,
        flags: u32,
    }

    #[derive(Debug, thiserror::Error)]
    #[error("HRESULT {0:#010x}")]
    struct ComError(HRESULT);

    struct ComputeDevice<'a> {
        device: &'a Com,
    }

    impl PipelineDevice for ComputeDevice<'_> {
        type RootSignature = Com;
        type Pipeline = Com;
        type Error = ComError;

        fn create_root_signature(&mut self, desc: &RootSignatureDesc<'_>) -> Result<Com, ComError> {
            assert_eq!(desc.parameters, ROOT_PARAMETERS);
            assert!(desc.static_samplers.is_empty());
            assert_eq!(desc.flags, 0);
            let parameters: [RootParameter<'_>; 2] = desc.parameters.try_into().unwrap();
            let parameters = parameters.map(|parameter| {
                let (kind, descriptor) = match parameter.parameter {
                    RootParameterKind::Srv(descriptor) => (3, descriptor),
                    RootParameterKind::Uav(descriptor) => (4, descriptor),
                    _ => unreachable!("expected a root SRV or UAV"),
                };
                assert_eq!(descriptor.flags, 0); // The v1.0 serializer has no descriptor flags.
                NativeRootParameter {
                    kind,
                    data: NativeRootParameterData {
                        descriptor: [descriptor.shader_register, descriptor.register_space],
                    },
                    visibility: parameter.shader_visibility as u32,
                }
            });
            let native = NativeRootDesc {
                num_parameters: parameters.len() as u32,
                parameters: parameters.as_ptr(),
                num_static_samplers: 0,
                static_samplers: null_mut(),
                flags: desc.flags,
            };
            type CreateRoot =
                unsafe extern "system" fn(Ptr, u32, Ptr, usize, *const GUID, Out) -> HRESULT;
            // SAFETY: the v1.0 descriptor is live through serialization. The blob stays
            // live while ID3D12Device creates the root signature from its bytes.
            unsafe {
                let blob =
                    Com::receive(|out| D3D12SerializeRootSignature(&native, 1, out, null_mut()))
                        .map_err(ComError)?;
                let ptr = blob.method::<unsafe extern "system" fn(Ptr) -> Ptr>(3)(blob.0);
                let len = blob.method::<unsafe extern "system" fn(Ptr) -> usize>(4)(blob.0);
                let create = self.device.method::<CreateRoot>(16);
                Com::receive(|out| create(self.device.0, 0, ptr, len, &IID_ROOT_SIGNATURE, out))
                    .map_err(ComError)
            }
        }

        fn create_graphics_pipeline(
            &mut self,
            _: &GraphicsPipelineDesc<'_, Com>,
        ) -> Result<Com, ComError> {
            unreachable!("compute-only test adapter")
        }

        fn create_compute_pipeline(
            &mut self,
            desc: &ComputePipelineDesc<'_, Com>,
        ) -> Result<Com, ComError> {
            let native = NativeComputeDesc {
                root_signature: desc.root_signature.0,
                cs: desc.cs.as_ptr(),
                cs_len: desc.cs.len(),
                node_mask: desc.node_mask,
                cached_pso: null(),
                cached_pso_len: 0,
                flags: desc.flags,
            };
            type CreateCompute = unsafe extern "system" fn(
                Ptr,
                *const NativeComputeDesc,
                *const GUID,
                Out,
            ) -> HRESULT;
            // SAFETY: slot 11 is ID3D12Device::CreateComputePipelineState;
            // the root signature and shader outlive the call.
            unsafe {
                let create = self.device.method::<CreateCompute>(11);
                Com::receive(|out| create(self.device.0, &native, &IID_PIPELINE_STATE, out))
                    .map_err(ComError)
            }
        }
    }

    #[test]
    #[ignore = "requires a real D3D12 GPU"]
    fn gpu_compute_dispatch_and_uav_readback() {
        let container = Container::parse(COMPUTE_DXIL).unwrap();
        let psv_part = container
            .parts
            .iter()
            .find(|part| part.fourcc == *b"PSV0")
            .unwrap();
        let psv = Psv0::parse(&COMPUTE_DXIL[psv_part.data_range.clone()]).unwrap();
        let threads = psv.runtime().v2.as_ref().unwrap().thread_group_size;
        assert_eq!(threads, [1, 1, 1]);
        let bindings: Vec<_> = psv
            .resources()
            .iter()
            .map(|binding| {
                (
                    binding.resource_type,
                    binding.space,
                    binding.lower_bound,
                    binding.upper_bound,
                )
            })
            .collect();
        assert_eq!(bindings, [(4, 0, 0, 0), (7, 0, 0, 0)]); // Raw t0 and raw u0, space 0.

        let device = create(
            // SAFETY: null selects the default adapter; the IID and output match ID3D12Device.
            |out| unsafe {
                D3D12CreateDevice(null_mut(), D3D_FEATURE_LEVEL_12_0, &IID_DEVICE, out)
            },
            "D3D12CreateDevice",
        );
        let mut builder = PackBuilder::default();
        let key = builder
            .add(
                Stage::Cs,
                COMPUTE_SOURCE,
                b"cs_6_5 main -enable-16bit-types",
                COMPUTE_DXIL.to_vec(),
            )
            .unwrap();
        let (bytes, _) = builder.build().unwrap();
        let pso = build_and_create(
            &mut ComputeDevice { device: &device },
            &mut Pack::parse(&bytes).unwrap(),
            &[key],
            &RootSignatureDesc {
                parameters: &ROOT_PARAMETERS,
                ..Default::default()
            },
            PipelineKind::Compute(ComputeState::default()),
        )
        .expect("create compute PSO from the pack");

        // Packed positive finite binary16 values: (1, 3) and (4, 2).
        // For these values, unsigned order is numeric order in each 16-bit lane.
        let a = [0x3c00_u16, 0x4200];
        let b = [0x4400_u16, 0x4000];
        let input = [a, b]
            .into_iter()
            .flatten()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let expected = [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].max(b[0]),
            a[1].max(b[1]),
        ]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
        const BYTES: usize = 8;
        const SEED: u8 = 0xa5;
        assert_eq!(input.len(), BYTES);
        assert!(expected.iter().all(|&byte| byte != SEED));

        let buffer_desc = ResourceDesc {
            dimension: 1, // BUFFER
            alignment: 0,
            width: BYTES as u64,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 0, // UNKNOWN
            sample_count: 1,
            sample_quality: 0,
            layout: 1, // ROW_MAJOR
            flags: 0,
        };
        let upload = resource(
            &device,
            2,
            &ResourceDesc {
                width: 2 * BYTES as u64,
                ..buffer_desc
            },
            State::GENERIC_READ,
        );
        let uav = resource(
            &device,
            1,
            &ResourceDesc {
                flags: 4,
                ..buffer_desc
            },
            State::COPY_DEST,
        );
        let readback = resource(&device, 3, &buffer_desc, State::COPY_DEST);
        with_mapping(
            &upload,
            EMPTY_RANGE,
            Range {
                begin: 0,
                end: 2 * BYTES,
            },
            |ptr| {
                // SAFETY: the mapped upload buffer has room for the input and the seed.
                unsafe {
                    input.as_ptr().copy_to_nonoverlapping(ptr, BYTES);
                    ptr.add(BYTES).write_bytes(SEED, BYTES);
                }
            },
        );

        const UAV: ResourceId = 1;
        const OUTPUT: ResourceId = 2;
        let resources = [("upload", &upload), ("UAV", &uav), ("readback", &readback)];
        let mut tracker = StateTracker::new(TrackerMode::Auto);
        for (id, state) in [State::GENERIC_READ, State::COPY_DEST, State::COPY_DEST]
            .into_iter()
            .enumerate()
        {
            tracker.register(id as ResourceId, 1, state).unwrap();
        }
        let commands = direct_commands(&device);
        let list = &commands.list;
        type GpuAddress = unsafe extern "system" fn(Ptr) -> u64;
        type CopyBuffer = unsafe extern "system" fn(Ptr, Ptr, u64, Ptr, u64, u64);
        type SetObject = unsafe extern "system" fn(Ptr, Ptr);
        type SetRootAddress = unsafe extern "system" fn(Ptr, u32, u64);
        type Dispatch = unsafe extern "system" fn(Ptr, u32, u32, u32);
        let groups = [1, 1, 1];
        assert_eq!(
            std::array::from_fn::<_, 3, _>(|i| groups[i] * threads[i]),
            [1, 1, 1]
        );

        // SAFETY: the command list is open, the signatures match its slots, and
        // the buffers and PSO stay live through the fence. Both raw addresses
        // start at offset 0. The shader reads and writes only the first 8 bytes.
        unsafe {
            let copy = list.method::<CopyBuffer>(15);
            record_uses(list, &mut tracker, &copy_uses((UPLOAD, UAV)), &resources);
            copy(list.0, uav.0, 0, upload.0, BYTES as u64, BYTES as u64);
            record_uses(
                list,
                &mut tracker,
                &[
                    Event::Use {
                        resource: UPLOAD,
                        subresource: 0,
                        required_state: State::NON_PIXEL_SHADER_RESOURCE,
                    },
                    Event::Use {
                        resource: UAV,
                        subresource: 0,
                        required_state: State::UNORDERED_ACCESS,
                    },
                ],
                &resources,
            );
            list.method::<SetObject>(25)(list.0, pso.pipeline.0); // SetPipelineState
            list.method::<SetObject>(29)(list.0, pso.root_signature.0); // SetComputeRootSignature
            let srv_address = upload.method::<GpuAddress>(11)(upload.0);
            let uav_address = uav.method::<GpuAddress>(11)(uav.0);
            assert!(srv_address != 0 && uav_address != 0);
            list.method::<SetRootAddress>(39)(list.0, 0, srv_address); // SetComputeRootShaderResourceView
            list.method::<SetRootAddress>(41)(list.0, 1, uav_address); // SetComputeRootUnorderedAccessView
            let [x, y, z] = groups;
            list.method::<Dispatch>(14)(list.0, x, y, z);
            println!(
                "Dispatch({x}, {y}, {z}), threads per group {threads:?}, root SRV t0 and UAV u0"
            );

            record_uses(list, &mut tracker, &copy_uses((UAV, OUTPUT)), &resources);
            copy(list.0, readback.0, 0, uav.0, 0, BYTES as u64);
        }
        assert_eq!(tracker.counters().emitted, 2);
        submit_and_wait(commands);
        println!("fence 1 passed");

        let mut actual = [0; BYTES];
        with_mapping(
            &readback,
            Range {
                begin: 0,
                end: BYTES,
            },
            EMPTY_RANGE,
            |ptr| {
                // SAFETY: the completed copy initialized BYTES in the mapped buffer.
                unsafe { ptr.copy_to_nonoverlapping(actual.as_mut_ptr(), BYTES) };
            },
        );
        let expected_hash = blake3::hash(&expected);
        let actual_hash = blake3::hash(&actual);
        println!("expected BLAKE3: {expected_hash}");
        println!("readback BLAKE3: {actual_hash}");
        assert!(
            actual.iter().all(|&byte| byte != SEED),
            "UAV still contains seed bytes: {actual:02x?}"
        );
        assert_eq!(actual, expected.as_slice());
        assert_eq!(actual_hash, expected_hash);
    }

    fn rgba8_pixel(x: usize, y: usize) -> [u8; 4] {
        [x as u8, y as u8, (x ^ y) as u8, 255]
    }

    struct DirectCommands {
        list: Com,
        _allocator: Com,
        queue: Com,
        fence: Com,
    }

    fn direct_commands(device: &Com) -> DirectCommands {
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
        unsafe {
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
            DirectCommands {
                list,
                _allocator: allocator,
                queue,
                fence,
            }
        }
    }

    fn submit_and_wait(commands: DirectCommands) {
        let DirectCommands {
            list, queue, fence, ..
        } = &commands;
        // SAFETY: this is an open graphics command list.
        unsafe {
            check(
                list.method::<unsafe extern "system" fn(Ptr) -> HRESULT>(9)(list.0),
                "Close",
            );
        }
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
    }

    fn copy_and_readback(device: &Com, upload: &[u8]) -> Vec<u8> {
        assert_eq!(upload.len(), BUFFER_BYTES);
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
        let names = ["upload", "texture A", "texture B", "readback"];
        let named = std::array::from_fn::<_, 4, _>(|i| (names[i], &resources[i]));
        let mut tracker = tracker(TrackerMode::Auto);
        let commands = direct_commands(device);
        let list = &commands.list;
        // SAFETY: list is an open ID3D12GraphicsCommandList. The resources remain live
        // until after the fence, and the copy locations match their descriptions.
        unsafe {
            let copies = list.method::<CopyTexture>(16); // CopyTextureRegion
            for (src, dst) in COPIES {
                record_uses(list, &mut tracker, &copy_uses((src, dst)), &named);
                copies(list.0, &location(dst), 0, 0, 0, &location(src), null());
            }
        }
        assert_eq!(tracker.counters().emitted, 2);
        submit_and_wait(commands);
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
