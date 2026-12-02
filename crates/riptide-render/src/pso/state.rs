//! Root signature and fixed-function pipeline state.

use std::ffi::CStr;

/// Root signature 1.1 description. Flags use D3D12 bit values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RootSignatureDesc<'a> {
    pub parameters: &'a [RootParameter<'a>],
    pub static_samplers: &'a [StaticSamplerDesc],
    pub flags: u32,
}

/// `D3D12_SHADER_VISIBILITY` values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ShaderVisibility {
    All = 0,
    Vertex = 1,
    Hull = 2,
    Domain = 3,
    Geometry = 4,
    Pixel = 5,
    Amplification = 6,
    Mesh = 7,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootParameter<'a> {
    pub parameter: RootParameterKind<'a>,
    pub shader_visibility: ShaderVisibility,
}

/// The D3D12 root parameter tag and associated data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RootParameterKind<'a> {
    DescriptorTable(&'a [DescriptorRange]),
    Constants {
        shader_register: u32,
        register_space: u32,
        num_32_bit_values: u32,
    },
    Cbv(RootDescriptor),
    Srv(RootDescriptor),
    Uav(RootDescriptor),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootDescriptor {
    pub shader_register: u32,
    pub register_space: u32,
    pub flags: u32,
}

/// `D3D12_DESCRIPTOR_RANGE_TYPE` values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DescriptorRangeType {
    Srv = 0,
    Uav = 1,
    Cbv = 2,
    Sampler = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DescriptorRange {
    pub range_type: DescriptorRangeType,
    pub num_descriptors: u32,
    pub base_shader_register: u32,
    pub register_space: u32,
    pub flags: u32,
    /// Use `u32::MAX` to append after the previous range.
    pub offset_in_descriptors_from_table_start: u32,
}

/// `D3D12_STATIC_SAMPLER_DESC`; enum fields use their D3D12 numeric values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticSamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: u32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub shader_register: u32,
    pub register_space: u32,
    pub shader_visibility: ShaderVisibility,
}

/// A `DXGI_FORMAT` numeric value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format(pub u32);

impl Format {
    pub const UNKNOWN: Self = Self(0);
}

/// `D3D12_INPUT_ELEMENT_DESC`. Slot class uses the D3D12 numeric value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputElementDesc<'a> {
    pub semantic_name: &'a CStr,
    pub semantic_index: u32,
    pub format: Format,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub input_slot_class: u32,
    pub instance_data_step_rate: u32,
}

/// `D3D12_PRIMITIVE_TOPOLOGY_TYPE` values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PrimitiveTopologyType {
    Undefined = 0,
    Point = 1,
    Line = 2,
    Triangle = 3,
    Patch = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SampleDesc {
    pub count: u32,
    pub quality: u32,
}

pub const MAX_RENDER_TARGETS: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlendDesc {
    pub alpha_to_coverage_enable: bool,
    pub independent_blend_enable: bool,
    pub render_target: [RenderTargetBlendDesc; MAX_RENDER_TARGETS],
}

/// D3D12 render target blend state. Enum fields use D3D12 numeric values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderTargetBlendDesc {
    pub blend_enable: bool,
    pub logic_op_enable: bool,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub logic_op: u32,
    pub render_target_write_mask: u8,
}

/// D3D12 rasterizer state. Enum fields use D3D12 numeric values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerDesc {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: bool,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: bool,
    pub multisample_enable: bool,
    pub antialiased_line_enable: bool,
    pub forced_sample_count: u32,
    pub conservative_raster: u32,
}

/// D3D12 depth/stencil state. Enum fields use D3D12 numeric values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DepthStencilDesc {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: StencilOpDesc,
    pub back_face: StencilOpDesc,
}

/// D3D12 stencil operations and comparison function, as numeric enum values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StencilOpDesc {
    pub stencil_fail_op: u32,
    pub stencil_depth_fail_op: u32,
    pub stencil_pass_op: u32,
    pub stencil_func: u32,
}

/// Caller-supplied fixed-function graphics state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphicsState<'a> {
    pub input_layout: &'a [InputElementDesc<'a>],
    pub blend_state: BlendDesc,
    pub sample_mask: u32,
    pub rasterizer_state: RasterizerDesc,
    pub depth_stencil_state: DepthStencilDesc,
    pub primitive_topology_type: PrimitiveTopologyType,
    /// The number of formats gives `NumRenderTargets`. Unused slots are `UNKNOWN`.
    pub rtv_formats: &'a [Format],
    pub dsv_format: Format,
    pub sample_desc: SampleDesc,
    pub node_mask: u32,
    pub flags: u32,
}

impl Default for GraphicsState<'_> {
    /// Solid fill, back cull, clockwise front, depth clipping, and no depth
    /// bias. Blending and logic ops are off; all color channels can be written.
    /// Depth and stencil tests and depth writes are off because no DSV is bound.
    /// Triangle topology, one sample at quality zero, all samples enabled.
    /// Empty layout, no RTVs, unknown DSV format, and zero node mask and flags.
    fn default() -> Self {
        let stencil = StencilOpDesc {
            stencil_fail_op: 1, // KEEP
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8, // ALWAYS
        };
        Self {
            input_layout: &[],
            blend_state: BlendDesc {
                alpha_to_coverage_enable: false,
                independent_blend_enable: false,
                render_target: [RenderTargetBlendDesc {
                    blend_enable: false,
                    logic_op_enable: false,
                    src_blend: 2,  // ONE
                    dest_blend: 1, // ZERO
                    blend_op: 1,   // ADD
                    src_blend_alpha: 2,
                    dest_blend_alpha: 1,
                    blend_op_alpha: 1,
                    logic_op: 4, // NOOP
                    render_target_write_mask: 0x0f,
                }; MAX_RENDER_TARGETS],
            },
            sample_mask: u32::MAX,
            rasterizer_state: RasterizerDesc {
                fill_mode: 3, // SOLID
                cull_mode: 3, // BACK
                front_counter_clockwise: false,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_scaled_depth_bias: 0.0,
                depth_clip_enable: true,
                multisample_enable: false,
                antialiased_line_enable: false,
                forced_sample_count: 0,
                conservative_raster: 0, // OFF
            },
            depth_stencil_state: DepthStencilDesc {
                depth_enable: false,
                depth_write_mask: 0, // ZERO
                depth_func: 2,       // LESS
                stencil_enable: false,
                stencil_read_mask: 0xff,
                stencil_write_mask: 0xff,
                front_face: stencil,
                back_face: stencil,
            },
            primitive_topology_type: PrimitiveTopologyType::Triangle,
            rtv_formats: &[],
            dsv_format: Format::UNKNOWN,
            sample_desc: SampleDesc {
                count: 1,
                quality: 0,
            },
            node_mask: 0,
            flags: 0,
        }
    }
}

/// Compute state beyond the shader and root signature. Defaults to zero for both
/// fields (single-adapter node mask, no PSO flags).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ComputeState {
    pub node_mask: u32,
    pub flags: u32,
}
