//! Draw an indexed triangle whose pixel shader samples a texture through a
//! shader-visible SRV heap and a root descriptor table, then read the target back.
//!
//! The ignored test needs a native Windows D3D12 device. It builds the root
//! signature and PSO from the production descriptions, checks every pixel
//! against the synthetic 2x2 source texture, and does not touch the loader or
//! the title's resources.

#![cfg(windows)]

use std::mem::{ManuallyDrop, size_of};
use std::time::{Duration, Instant};

use riptide_pack::{Pack, PackBuilder, Stage};
use riptide_render::compare::{Comparison, Image, compare};
use riptide_render::pso::{
    DescriptorRange, DescriptorRangeType, Format, GraphicsPipelineDesc, GraphicsState,
    PipelineDevice, PipelineKind, RootParameter, RootParameterKind, RootSignatureDesc,
    ShaderVisibility, StaticSamplerDesc, build_and_create,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16_UINT, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1,
    IDXGIFactory4,
};
use windows::core::{BOOL, IUnknown, Interface};

const CLEAR: [f32; 4] = [0.0; 4];
const SIDE: usize = 64;
const ROW_PITCH: usize = (SIDE * 4).next_multiple_of(256);
const COPY_BYTES: usize = ROW_PITCH * SIDE;
const TEXTURE_ROW_PITCH: usize = 256;
const TEXTURE_SIDE: usize = 2;
const TEXELS: [[u8; 4]; 4] = [
    [255, 0, 0, 255],   // top left, red
    [0, 255, 0, 255],   // top right, green
    [0, 0, 255, 255],   // bottom left, blue
    [255, 255, 0, 255], // bottom right, yellow
];
const RENDER_TARGET_FORMAT: Format = Format(28); // DXGI_FORMAT_R8G8B8A8_UNORM

#[derive(Debug)]
struct DeviceError(String);

impl std::fmt::Display for DeviceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for DeviceError {}

struct TestDevice {
    device: ID3D12Device,
}

impl PipelineDevice for TestDevice {
    type RootSignature = ID3D12RootSignature;
    type Pipeline = ID3D12PipelineState;
    type Error = DeviceError;

    fn create_root_signature(
        &mut self,
        desc: &RootSignatureDesc<'_>,
    ) -> Result<Self::RootSignature, Self::Error> {
        create_root_signature(&self.device, desc)
    }

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        create_graphics_pipeline(&self.device, desc)
    }

    fn create_compute_pipeline(
        &mut self,
        _: &riptide_render::pso::ComputePipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error> {
        unreachable!("graphics-only descriptor-table test")
    }
}

fn main_test_device(test_name: &str) -> Option<TestDevice> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: null selects the default adapter; the output is a new device.
    if let Err(error) =
        unsafe { D3D12CreateDevice(None::<&IUnknown>, D3D_FEATURE_LEVEL_12_0, &mut device) }
    {
        println!("skip {test_name}: D3D12CreateDevice failed: {error}");
        return None;
    }
    let device = device.expect("D3D12CreateDevice reported success without a device");
    let (line, software) = adapter_line(&device);
    println!("{line}");
    if software {
        println!("skip {test_name}: {line} is a software adapter");
        return None;
    }
    println!("{}", feature_level_line(&device));
    Some(TestDevice { device })
}

fn adapter_line(device: &ID3D12Device) -> (String, bool) {
    let luid = unsafe { device.GetAdapterLuid() };
    // SAFETY: the factory and adapter describe the device's own adapter.
    let info = unsafe {
        let factory: IDXGIFactory4 =
            CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("CreateDXGIFactory2");
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(luid).expect("EnumAdapterByLuid");
        adapter.GetDesc1().expect("GetDesc1")
    };
    let end = info
        .Description
        .iter()
        .position(|&character| character == 0)
        .unwrap_or(info.Description.len());
    let name = String::from_utf16_lossy(&info.Description[..end]);
    let software = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    let kind = if software { "software" } else { "hardware" };
    (
        format!(
            "adapter: {name} ({:04x}:{:04x}, {kind})",
            info.VendorId, info.DeviceId
        ),
        software,
    )
}

fn feature_level_line(device: &ID3D12Device) -> String {
    let levels = [D3D_FEATURE_LEVEL_12_0];
    let mut query = D3D12_FEATURE_DATA_FEATURE_LEVELS {
        NumFeatureLevels: levels.len() as u32,
        pFeatureLevelsRequested: levels.as_ptr(),
        MaxSupportedFeatureLevel: D3D_FEATURE_LEVEL_12_0,
    };
    // SAFETY: the query points at a live level array and its own output field.
    unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_FEATURE_LEVELS,
                (&raw mut query).cast(),
                size_of::<D3D12_FEATURE_DATA_FEATURE_LEVELS>() as u32,
            )
            .expect("CheckFeatureSupport(D3D12_FEATURE_FEATURE_LEVELS)");
    }
    format!(
        "feature level: {:#06x} requested 12_0, max supported {:#06x}",
        levels[0].0, query.MaxSupportedFeatureLevel.0
    )
}

fn native_visibility(visibility: ShaderVisibility) -> D3D12_SHADER_VISIBILITY {
    D3D12_SHADER_VISIBILITY(visibility as i32)
}

fn native_range_type(range_type: DescriptorRangeType) -> D3D12_DESCRIPTOR_RANGE_TYPE {
    D3D12_DESCRIPTOR_RANGE_TYPE(range_type as i32)
}

fn create_root_signature(
    device: &ID3D12Device,
    desc: &RootSignatureDesc<'_>,
) -> Result<ID3D12RootSignature, DeviceError> {
    let mut tables: Vec<Vec<D3D12_DESCRIPTOR_RANGE>> = Vec::with_capacity(desc.parameters.len());
    for parameter in desc.parameters {
        let ranges = match parameter.parameter {
            RootParameterKind::DescriptorTable(ranges) => ranges
                .iter()
                .map(|range| D3D12_DESCRIPTOR_RANGE {
                    RangeType: native_range_type(range.range_type),
                    NumDescriptors: range.num_descriptors,
                    BaseShaderRegister: range.base_shader_register,
                    RegisterSpace: range.register_space,
                    OffsetInDescriptorsFromTableStart: range.offset_in_descriptors_from_table_start,
                })
                .collect(),
            _ => Vec::new(),
        };
        tables.push(ranges);
    }
    let parameters: Vec<D3D12_ROOT_PARAMETER> = desc
        .parameters
        .iter()
        .zip(&tables)
        .map(|(parameter, ranges)| D3D12_ROOT_PARAMETER {
            ParameterType: match parameter.parameter {
                RootParameterKind::DescriptorTable(_) => D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                RootParameterKind::Constants { .. } => D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                RootParameterKind::Cbv(_) => D3D12_ROOT_PARAMETER_TYPE_CBV,
                RootParameterKind::Srv(_) => D3D12_ROOT_PARAMETER_TYPE_SRV,
                RootParameterKind::Uav(_) => D3D12_ROOT_PARAMETER_TYPE_UAV,
            },
            Anonymous: match parameter.parameter {
                RootParameterKind::DescriptorTable(_) => D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                RootParameterKind::Constants {
                    shader_register,
                    register_space,
                    num_32_bit_values,
                } => D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: shader_register,
                        RegisterSpace: register_space,
                        Num32BitValues: num_32_bit_values,
                    },
                },
                RootParameterKind::Cbv(descriptor) => D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: descriptor.shader_register,
                        RegisterSpace: descriptor.register_space,
                    },
                },
                RootParameterKind::Srv(descriptor) => D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: descriptor.shader_register,
                        RegisterSpace: descriptor.register_space,
                    },
                },
                RootParameterKind::Uav(descriptor) => D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: descriptor.shader_register,
                        RegisterSpace: descriptor.register_space,
                    },
                },
            },
            ShaderVisibility: native_visibility(parameter.shader_visibility),
        })
        .collect();
    let samplers: Vec<D3D12_STATIC_SAMPLER_DESC> = desc
        .static_samplers
        .iter()
        .map(|sampler| D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER(sampler.filter as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(sampler.address_u as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(sampler.address_v as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(sampler.address_w as i32),
            MipLODBias: sampler.mip_lod_bias,
            MaxAnisotropy: sampler.max_anisotropy,
            ComparisonFunc: D3D12_COMPARISON_FUNC(sampler.comparison_func as i32),
            BorderColor: D3D12_STATIC_BORDER_COLOR(sampler.border_color as i32),
            MinLOD: sampler.min_lod,
            MaxLOD: sampler.max_lod,
            ShaderRegister: sampler.shader_register,
            RegisterSpace: sampler.register_space,
            ShaderVisibility: native_visibility(sampler.shader_visibility),
        })
        .collect();
    let native = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: samplers.len() as u32,
        pStaticSamplers: samplers.as_ptr(),
        Flags: D3D12_ROOT_SIGNATURE_FLAGS(desc.flags as i32),
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the native description points at live parameter and sampler
    // arrays; the blob and error blob are owned outputs.
    if let Err(error) = unsafe {
        D3D12SerializeRootSignature(
            &native,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut errors),
        )
    } {
        let detail = errors.map_or_else(String::new, |errors| {
            // SAFETY: the error blob owns its byte range until dropped here.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            format!(": {}", String::from_utf8_lossy(bytes))
        });
        return Err(DeviceError(format!(
            "D3D12SerializeRootSignature: {error}{detail}"
        )));
    }
    let blob = blob.ok_or_else(|| DeviceError("root signature blob is missing".into()))?;
    // SAFETY: the blob owns the serialized bytes.
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    // SAFETY: the serialized blob stays live until the runtime copies it.
    unsafe { device.CreateRootSignature(0, bytes) }
        .map_err(|error| DeviceError(format!("CreateRootSignature: {error}")))
}

fn create_graphics_pipeline(
    device: &ID3D12Device,
    desc: &GraphicsPipelineDesc<'_, ID3D12RootSignature>,
) -> Result<ID3D12PipelineState, DeviceError> {
    let blend = desc.blend_state;
    let raster = desc.rasterizer_state;
    let depth = desc.depth_stencil_state;
    let shader = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        },
        None => D3D12_SHADER_BYTECODE::default(),
    };
    let native = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: borrowed(desc.root_signature),
        VS: shader(desc.vs),
        PS: shader(desc.ps),
        BlendState: D3D12_BLEND_DESC {
            AlphaToCoverageEnable: BOOL::from(blend.alpha_to_coverage_enable),
            IndependentBlendEnable: BOOL::from(blend.independent_blend_enable),
            RenderTarget: blend
                .render_target
                .map(|target| D3D12_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: BOOL::from(target.blend_enable),
                    LogicOpEnable: BOOL::from(target.logic_op_enable),
                    SrcBlend: D3D12_BLEND(target.src_blend as i32),
                    DestBlend: D3D12_BLEND(target.dest_blend as i32),
                    BlendOp: D3D12_BLEND_OP(target.blend_op as i32),
                    SrcBlendAlpha: D3D12_BLEND(target.src_blend_alpha as i32),
                    DestBlendAlpha: D3D12_BLEND(target.dest_blend_alpha as i32),
                    BlendOpAlpha: D3D12_BLEND_OP(target.blend_op_alpha as i32),
                    LogicOp: D3D12_LOGIC_OP(target.logic_op as i32),
                    RenderTargetWriteMask: target.render_target_write_mask,
                }),
        },
        SampleMask: desc.sample_mask,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE(raster.fill_mode as i32),
            CullMode: D3D12_CULL_MODE(raster.cull_mode as i32),
            FrontCounterClockwise: BOOL::from(raster.front_counter_clockwise),
            DepthBias: raster.depth_bias,
            DepthBiasClamp: raster.depth_bias_clamp,
            SlopeScaledDepthBias: raster.slope_scaled_depth_bias,
            DepthClipEnable: BOOL::from(raster.depth_clip_enable),
            MultisampleEnable: BOOL::from(raster.multisample_enable),
            AntialiasedLineEnable: BOOL::from(raster.antialiased_line_enable),
            ForcedSampleCount: raster.forced_sample_count,
            ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE(
                raster.conservative_raster as i32,
            ),
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: BOOL::from(depth.depth_enable),
            DepthWriteMask: D3D12_DEPTH_WRITE_MASK(depth.depth_write_mask as i32),
            DepthFunc: D3D12_COMPARISON_FUNC(depth.depth_func as i32),
            StencilEnable: BOOL::from(depth.stencil_enable),
            StencilReadMask: depth.stencil_read_mask,
            StencilWriteMask: depth.stencil_write_mask,
            FrontFace: D3D12_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D12_STENCIL_OP(depth.front_face.stencil_fail_op as i32),
                StencilDepthFailOp: D3D12_STENCIL_OP(depth.front_face.stencil_depth_fail_op as i32),
                StencilPassOp: D3D12_STENCIL_OP(depth.front_face.stencil_pass_op as i32),
                StencilFunc: D3D12_COMPARISON_FUNC(depth.front_face.stencil_func as i32),
            },
            BackFace: D3D12_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D12_STENCIL_OP(depth.back_face.stencil_fail_op as i32),
                StencilDepthFailOp: D3D12_STENCIL_OP(depth.back_face.stencil_depth_fail_op as i32),
                StencilPassOp: D3D12_STENCIL_OP(depth.back_face.stencil_pass_op as i32),
                StencilFunc: D3D12_COMPARISON_FUNC(depth.back_face.stencil_func as i32),
            },
        },
        IBStripCutValue: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE(
            desc.primitive_topology_type as u32 as i32,
        ),
        NumRenderTargets: desc.num_render_targets,
        RTVFormats: desc.rtv_formats.map(|format| DXGI_FORMAT(format.0 as i32)),
        DSVFormat: DXGI_FORMAT(desc.dsv_format.0 as i32),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: desc.sample_desc.count,
            Quality: desc.sample_desc.quality,
        },
        NodeMask: desc.node_mask,
        ..Default::default()
    };
    // SAFETY: the root signature and shader bytes stay live through creation.
    unsafe { device.CreateGraphicsPipelineState(&native) }
        .map_err(|error| DeviceError(format!("CreateGraphicsPipelineState: {error}")))
}

fn borrowed<T: Interface>(value: &T) -> ManuallyDrop<Option<T>> {
    // SAFETY: COM interfaces are a non-null pointer; Option has a null niche,
    // so the copied pointer is a valid `Some` without an AddRef.
    unsafe { ManuallyDrop::new(Some(std::mem::transmute_copy(value))) }
}

fn committed(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> ID3D12Resource {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: heap,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let mut resource = None;
    // SAFETY: the descriptions are live and the output is a new resource.
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                None,
                &mut resource,
            )
            .expect("CreateCommittedResource");
    }
    resource.expect("committed resource")
}

fn texture_desc(
    width: u64,
    height: u32,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    }
}

fn buffer_desc(bytes: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    }
}

fn map<R>(
    resource: &ID3D12Resource,
    range: Option<D3D12_RANGE>,
    read: impl FnOnce(*mut u8) -> R,
) -> R {
    let mut pointer = std::ptr::null_mut();
    // SAFETY: the resource is CPU-visible; the callback runs between Map and
    // Unmap.
    unsafe {
        resource
            .Map(
                0,
                range.as_ref().map(|range| range as *const D3D12_RANGE),
                Some(&mut pointer),
            )
            .expect("Map");
        assert!(!pointer.is_null(), "Map returned null");
        let result = read(pointer.cast());
        resource.Unmap(0, None);
        result
    }
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: borrowed(resource),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn placed_footprint(
    buffer: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    row_pitch: u32,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(buffer),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: format,
                    Width: width,
                    Height: height,
                    Depth: 1,
                    RowPitch: row_pitch,
                },
            },
        },
    }
}

fn subresource(resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(resource),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

fn submit_and_wait(
    queue: &ID3D12CommandQueue,
    list: &ID3D12GraphicsCommandList,
    fence: &ID3D12Fence,
) {
    // SAFETY: the list is open and every resource it names stays live until the
    // queue reaches fence 1.
    unsafe {
        list.Close().expect("Close");
        let command_list: ID3D12CommandList = list.cast().expect("command list");
        queue.ExecuteCommandLists(&[Some(command_list)]);
        queue.Signal(fence, 1).expect("Signal");
    }
    let started = Instant::now();
    loop {
        // SAFETY: the fence is live; MAX means the device was removed.
        let completed = unsafe { fence.GetCompletedValue() };
        if completed == 1 {
            break;
        }
        assert!(completed != u64::MAX, "device removed");
        assert!(started.elapsed() < Duration::from_secs(10), "fence timeout");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn expected_pixels() -> Vec<u8> {
    let mut expected = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let column = usize::from(x >= SIDE / 2);
            let row = usize::from(y >= SIDE / 2);
            expected.extend_from_slice(&TEXELS[row * 2 + column]);
        }
    }
    expected
}

fn compare_pixels(expected: &[u8], actual: &[u8]) -> Comparison {
    let image = |data, pitch| Image {
        width: SIDE,
        height: SIDE,
        pitch,
        data,
    };
    compare(image(expected, SIDE * 4), image(actual, ROW_PITCH)).unwrap()
}

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_descriptor_table_texture_draw_and_readback() {
    let Some(mut test_device) = main_test_device("gpu_descriptor_table_texture_draw_and_readback")
    else {
        return;
    };

    let ranges = [DescriptorRange {
        range_type: DescriptorRangeType::Srv,
        num_descriptors: 1,
        base_shader_register: 0,
        register_space: 0,
        flags: 0,
        offset_in_descriptors_from_table_start: u32::MAX,
    }];
    let parameters = [RootParameter {
        parameter: RootParameterKind::DescriptorTable(&ranges),
        shader_visibility: ShaderVisibility::Pixel,
    }];
    let samplers = [StaticSamplerDesc {
        filter: 0,    // D3D12_FILTER_MIN_MAG_MIP_POINT
        address_u: 3, // D3D12_TEXTURE_ADDRESS_MODE_CLAMP
        address_v: 3,
        address_w: 3,
        mip_lod_bias: 0.0,
        max_anisotropy: 1,
        comparison_func: 8, // D3D12_COMPARISON_FUNC_ALWAYS
        border_color: 0,    // D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK
        min_lod: 0.0,
        max_lod: f32::MAX,
        shader_register: 0,
        register_space: 0,
        shader_visibility: ShaderVisibility::Pixel,
    }];
    let root_desc = RootSignatureDesc {
        parameters: &parameters,
        static_samplers: &samplers,
        flags: 1, // D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
    };

    let source = include_bytes!("fixtures/gpu_descriptor_table.hlsl");
    let vs = include_bytes!("fixtures/gpu_descriptor_table_vs.dxil");
    let ps = include_bytes!("fixtures/gpu_descriptor_table_ps.dxil");
    let mut builder = PackBuilder::default();
    let vs_key = builder
        .add(Stage::Vs, source, b"vs_6_0 vs_main", vs.to_vec())
        .unwrap();
    let ps_key = builder
        .add(Stage::Ps, source, b"ps_6_0 ps_main", ps.to_vec())
        .unwrap();
    let (bytes, _) = builder.build().unwrap();
    let mut pack = Pack::parse(&bytes).unwrap();
    let state = GraphicsState {
        rtv_formats: &[RENDER_TARGET_FORMAT],
        ..Default::default()
    };
    let created = build_and_create(
        &mut test_device,
        &mut pack,
        &[vs_key, ps_key],
        &root_desc,
        PipelineKind::Graphics(&state),
    )
    .expect("create descriptor-table root signature and triangle PSO");
    let device = &test_device.device;
    println!(
        "PSO shader bytes: VS {}, PS {}; pack bytes: {}",
        vs.len(),
        ps.len(),
        bytes.len()
    );

    let target = committed(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        &texture_desc(
            SIDE as u64,
            SIDE as u32,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ),
        D3D12_RESOURCE_STATE_COMMON,
    );
    let texture = committed(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        &texture_desc(
            TEXTURE_SIDE as u64,
            TEXTURE_SIDE as u32,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_NONE,
        ),
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    let texture_upload = committed(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        &buffer_desc((TEXTURE_ROW_PITCH * TEXTURE_SIDE) as u64),
        D3D12_RESOURCE_STATE_GENERIC_READ,
    );
    let index_upload = committed(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        &buffer_desc(6),
        D3D12_RESOURCE_STATE_GENERIC_READ,
    );
    let readback = committed(
        device,
        D3D12_HEAP_TYPE_READBACK,
        &buffer_desc(COPY_BYTES as u64),
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    map(&texture_upload, None, |pointer| {
        for (row, texels) in TEXELS.chunks(2).enumerate() {
            for (column, texel) in texels.iter().enumerate() {
                let offset = row * TEXTURE_ROW_PITCH + column * 4;
                // SAFETY: the upload buffer has one 256-byte row per texture row.
                unsafe {
                    pointer
                        .add(offset)
                        .copy_from_nonoverlapping(texel.as_ptr(), texel.len());
                }
            }
        }
    });
    map(&index_upload, None, |pointer| {
        // SAFETY: the upload buffer holds the three u16 indices.
        unsafe {
            pointer
                .cast::<u16>()
                .copy_from_nonoverlapping([0u16, 1, 2].as_ptr(), 3)
        };
    });

    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
            .expect("CreateDescriptorHeap(RTV)")
    };
    // SAFETY: the heap has one descriptor and the target is a render target.
    let rtv = unsafe {
        let handle = rtv_heap.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&target, None, handle);
        handle
    };
    let srv_heap: ID3D12DescriptorHeap = unsafe {
        device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .expect("CreateDescriptorHeap(SRV)")
    };
    let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.0,
            },
        },
    };
    // SAFETY: the SRV heap has one descriptor and the texture is COPY_DEST.
    unsafe {
        device.CreateShaderResourceView(
            &texture,
            Some(&srv),
            srv_heap.GetCPUDescriptorHandleForHeapStart(),
        );
    }
    let gpu_table = unsafe { srv_heap.GetGPUDescriptorHandleForHeapStart() };

    let queue: ID3D12CommandQueue = unsafe {
        device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                Priority: 0,
                Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
                NodeMask: 0,
            })
            .expect("CreateCommandQueue")
    };
    let allocator: ID3D12CommandAllocator = unsafe {
        device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .expect("CreateCommandAllocator")
    };
    let list: ID3D12GraphicsCommandList = unsafe {
        device
            .CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )
            .expect("CreateCommandList")
    };
    let fence: ID3D12Fence = unsafe {
        device
            .CreateFence(0, D3D12_FENCE_FLAG_NONE)
            .expect("CreateFence")
    };

    // SAFETY: the list is open; every resource, descriptor and shader stays
    // live through the fence.
    unsafe {
        list.CopyTextureRegion(
            &subresource(&texture),
            0,
            0,
            0,
            &placed_footprint(
                &texture_upload,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                TEXTURE_SIDE as u32,
                TEXTURE_SIDE as u32,
                TEXTURE_ROW_PITCH as u32,
            ),
            None,
        );
        list.ResourceBarrier(&[transition(
            &texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        )]);
        list.ResourceBarrier(&[transition(
            &target,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
        )]);
        list.OMSetRenderTargets(
            1,
            Some(&rtv as *const D3D12_CPU_DESCRIPTOR_HANDLE),
            false,
            None,
        );
        list.ClearRenderTargetView(rtv, &CLEAR, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: SIDE as f32,
            Height: SIDE as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: SIDE as i32,
            bottom: SIDE as i32,
        }]);
        list.SetDescriptorHeaps(&[Some(srv_heap.clone())]);
        list.SetGraphicsRootSignature(&created.root_signature);
        list.SetPipelineState(&created.pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu_table);
        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        list.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW {
            BufferLocation: index_upload.GetGPUVirtualAddress(),
            SizeInBytes: 6,
            Format: DXGI_FORMAT_R16_UINT,
        }));
        list.DrawIndexedInstanced(3, 1, 0, 0, 0);
        list.ResourceBarrier(&[transition(
            &target,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        list.CopyTextureRegion(
            &placed_footprint(
                &readback,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                SIDE as u32,
                SIDE as u32,
                ROW_PITCH as u32,
            ),
            0,
            0,
            0,
            &subresource(&target),
            None,
        );
    }
    println!(
        "barriers: texture COPY_DEST -> PIXEL_SHADER_RESOURCE; target COMMON -> RENDER_TARGET -> COPY_SOURCE"
    );
    println!("draw calls: 1 (DrawIndexedInstanced(3, 1, 0, 0, 0))");
    submit_and_wait(&queue, &list, &fence);
    println!("fence 1 passed; copied bytes: {COPY_BYTES} ({SIDE}x{SIDE} RGBA8, pitch {ROW_PITCH})");

    let mut actual = vec![0u8; SIDE * SIDE * 4];
    map(
        &readback,
        Some(D3D12_RANGE {
            Begin: 0,
            End: COPY_BYTES,
        }),
        |pointer| {
            for y in 0..SIDE {
                // SAFETY: the completed copy filled SIDE rows at ROW_PITCH.
                unsafe {
                    pointer
                        .add(y * ROW_PITCH)
                        .copy_to_nonoverlapping(actual.as_mut_ptr().add(y * SIDE * 4), SIDE * 4);
                }
            }
        },
    );
    let expected = expected_pixels();
    let result = compare_pixels(&expected, &actual);
    println!(
        "result: differing_pixels={}, expected BLAKE3={}, readback BLAKE3={}",
        result.differing_pixels, result.hash_a, result.hash_b
    );
    for ((x, y), wanted) in [
        ((8, 8), TEXELS[0]),
        ((40, 8), TEXELS[1]),
        ((8, 40), TEXELS[2]),
        ((40, 40), TEXELS[3]),
        ((31, 31), TEXELS[0]),
        ((32, 32), TEXELS[3]),
    ] {
        let offset = y * ROW_PITCH + x * 4;
        let pixel = &actual[offset..offset + 4];
        println!("pixel ({x}, {y}): {pixel:?}");
        assert_eq!(pixel, wanted, "pixel ({x}, {y})");
    }
    assert_eq!(result.differing_pixels, 0, "{result:?}");
}
