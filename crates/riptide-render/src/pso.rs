//! Validate pack shaders and describe D3D12 pipelines without opening a device.
//!
//! These types are not FFI structs. The device adapter maps slices to pointer/count
//! pairs and maps fields to their D3D12 counterparts. Mesh pipelines use a
//! pipeline-state stream with an `MS` subobject, not the legacy graphics API.
//! Stream output, index strip cuts, and cached PSO blobs are not used.

mod state;

pub use state::*;

use riptide_pack::{Pack, PackMiss, PipelineKey, Stage};

/// The pipeline kind and its non-shader state.
#[derive(Clone, Copy, Debug)]
pub enum PipelineKind<'a> {
    Graphics(&'a GraphicsState<'a>),
    Compute(ComputeState),
}

/// Fields for a graphics PSO. `ms` maps to the mesh shader stream subobject.
#[derive(Debug, PartialEq)]
pub struct GraphicsPipelineDesc<'a, R> {
    pub root_signature: &'a R,
    pub vs: Option<&'a [u8]>,
    pub ps: Option<&'a [u8]>,
    pub ms: Option<&'a [u8]>,
    pub input_layout: &'a [InputElementDesc<'a>],
    pub blend_state: BlendDesc,
    pub sample_mask: u32,
    pub rasterizer_state: RasterizerDesc,
    pub depth_stencil_state: DepthStencilDesc,
    pub primitive_topology_type: PrimitiveTopologyType,
    pub num_render_targets: u32,
    pub rtv_formats: [Format; MAX_RENDER_TARGETS],
    pub dsv_format: Format,
    pub sample_desc: SampleDesc,
    pub node_mask: u32,
    pub flags: u32,
}

/// Fields for `D3D12_COMPUTE_PIPELINE_STATE_DESC`.
#[derive(Debug, PartialEq)]
pub struct ComputePipelineDesc<'a, R> {
    pub root_signature: &'a R,
    pub cs: &'a [u8],
    pub node_mask: u32,
    pub flags: u32,
}

/// Creation operations. Handles own their device resources, if any.
pub trait PipelineDevice {
    type RootSignature;
    type Pipeline;
    type Error: std::error::Error;

    fn create_root_signature(
        &mut self,
        desc: &RootSignatureDesc<'_>,
    ) -> Result<Self::RootSignature, Self::Error>;

    fn create_graphics_pipeline(
        &mut self,
        desc: &GraphicsPipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error>;

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc<'_, Self::RootSignature>,
    ) -> Result<Self::Pipeline, Self::Error>;
}

/// The created pipeline and the root signature it uses.
#[derive(Debug, PartialEq)]
pub struct CreatedPipeline<R, P> {
    pub pipeline: P,
    pub root_signature: R,
}

/// The handles or typed failure from a pipeline creation request.
pub type CreatePipelineResult<D> = Result<
    CreatedPipeline<<D as PipelineDevice>::RootSignature, <D as PipelineDevice>::Pipeline>,
    PsoError<<D as PipelineDevice>::Error>,
>;

/// Why a PSO could not be built or created.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum PsoError<E> {
    #[error(transparent)]
    PackMiss(#[from] PackMiss),
    #[error("unsupported shader stage {stage:?} for pack key {key:02x?}")]
    UnsupportedStage { stage: Stage, key: [u8; 32] },
    #[error("empty bytecode for {stage:?} at pack key {key:02x?}")]
    EmptyBytecode { stage: Stage, key: [u8; 32] },
    #[error("multiple shaders for stage {stage:?} (pack key {key:02x?})")]
    DuplicateStage { stage: Stage, key: [u8; 32] },
    #[error("graphics requires a VS or MS shader")]
    MissingVertexOrMesh,
    #[error("compute requires a CS shader")]
    MissingCompute,
    #[error("compute and graphics shader stages cannot be mixed")]
    MixedStages,
    #[error("a graphics pipeline cannot use VS and MS together")]
    VertexAndMesh,
    #[error("a mesh pipeline cannot have an input layout")]
    MeshInputLayout,
    #[error("graphics has {count} render targets; at most 8 are supported")]
    TooManyRenderTargets { count: usize },
    #[error(
        "forced_sample_count is {forced_sample_count} but requires depth_enable and stencil_enable to be false (depth_enable={depth_enable}, stencil_enable={stencil_enable})"
    )]
    ForcedSampleCountDepthStencilConflict {
        forced_sample_count: u32,
        depth_enable: bool,
        stencil_enable: bool,
    },
    #[error(
        "render_target[0].logic_op_enable requires render_target[0].blend_enable and independent_blend_enable to be false (blend_enable={blend_enable}, independent_blend_enable={independent_blend_enable})"
    )]
    TargetZeroLogicOpBlendConflict {
        blend_enable: bool,
        independent_blend_enable: bool,
    },
    #[error(
        "input_layout[{index}] is per-vertex and requires instance_data_step_rate 0, got {instance_data_step_rate}"
    )]
    PerVertexStepRate {
        index: usize,
        instance_data_step_rate: u32,
    },
    #[error("could not create root signature: {0}")]
    RootSignature(#[source] E),
    #[error("could not create pipeline: {0}")]
    Pipeline(#[source] E),
}

/// Resolve `keys` in order and validate the pipeline before calling the device.
/// Graphics needs exactly one of VS and MS, with an optional PS. Compute needs
/// only CS. A validation or pack error makes no creation calls.
///
/// Pack v1 folds stage and canonical flags into each key. It returns the blob,
/// not those flags; `kind` supplies the PSO state explicitly. The root signature
/// description is passed to the device for serialization and validation.
pub fn build_and_create<D: PipelineDevice>(
    device: &mut D,
    pack: &mut Pack<'_>,
    keys: &[PipelineKey],
    root_desc: &RootSignatureDesc<'_>,
    kind: PipelineKind<'_>,
) -> CreatePipelineResult<D> {
    build_and_create_with(device, keys, root_desc, kind, |key| {
        pack.resolve(*key).map_err(PsoError::PackMiss)
    })
}

pub(crate) fn build_and_create_with<D, B, E>(
    device: &mut D,
    keys: &[PipelineKey],
    root_desc: &RootSignatureDesc<'_>,
    kind: PipelineKind<'_>,
    mut resolve: impl FnMut(&PipelineKey) -> Result<B, E>,
) -> Result<CreatedPipeline<D::RootSignature, D::Pipeline>, E>
where
    D: PipelineDevice,
    B: AsRef<[u8]>,
    E: From<PsoError<D::Error>>,
{
    let (mut vs, mut ps, mut ms, mut cs) = (None, None, None, None);
    for key in keys {
        let blob = resolve(key)?;
        let slot = match key.stage {
            Stage::Vs => &mut vs,
            Stage::Ps => &mut ps,
            Stage::Ms => &mut ms,
            Stage::Cs => &mut cs,
            Stage::Hs | Stage::Ds | Stage::Gs | Stage::As => {
                return Err(PsoError::UnsupportedStage {
                    stage: key.stage,
                    key: key.hash,
                }
                .into());
            }
        };
        if blob.as_ref().is_empty() {
            return Err(PsoError::EmptyBytecode {
                stage: key.stage,
                key: key.hash,
            }
            .into());
        }
        if slot.replace(blob).is_some() {
            return Err(PsoError::DuplicateStage {
                stage: key.stage,
                key: key.hash,
            }
            .into());
        }
    }

    if cs.is_some() && (vs.is_some() || ps.is_some() || ms.is_some()) {
        return Err(PsoError::MixedStages.into());
    }
    let (root_signature, pipeline) = match kind {
        PipelineKind::Graphics(state) => {
            if vs.is_none() && ms.is_none() {
                return Err(PsoError::MissingVertexOrMesh.into());
            }
            if ms.is_some() {
                if vs.is_some() {
                    return Err(PsoError::VertexAndMesh.into());
                }
                if !state.input_layout.is_empty() {
                    return Err(PsoError::MeshInputLayout.into());
                }
            }
            let mut rtv_formats = [Format::UNKNOWN; MAX_RENDER_TARGETS];
            let count = state.rtv_formats.len();
            rtv_formats
                .get_mut(..count)
                .ok_or(PsoError::TooManyRenderTargets { count })?
                .copy_from_slice(state.rtv_formats);

            let forced_sample_count = state.rasterizer_state.forced_sample_count;
            let DepthStencilDesc {
                depth_enable,
                stencil_enable,
                ..
            } = state.depth_stencil_state;
            if forced_sample_count != 0 && (depth_enable || stencil_enable) {
                return Err(PsoError::ForcedSampleCountDepthStencilConflict {
                    forced_sample_count,
                    depth_enable,
                    stencil_enable,
                }
                .into());
            }

            let target_zero = state.blend_state.render_target[0];
            let independent_blend_enable = state.blend_state.independent_blend_enable;
            if count != 0
                && target_zero.logic_op_enable
                && (target_zero.blend_enable || independent_blend_enable)
            {
                return Err(PsoError::TargetZeroLogicOpBlendConflict {
                    blend_enable: target_zero.blend_enable,
                    independent_blend_enable,
                }
                .into());
            }

            const PER_VERTEX_DATA: u32 = 0; // D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA
            for (index, element) in state.input_layout.iter().enumerate() {
                if element.input_slot_class == PER_VERTEX_DATA
                    && element.instance_data_step_rate != 0
                {
                    return Err(PsoError::PerVertexStepRate {
                        index,
                        instance_data_step_rate: element.instance_data_step_rate,
                    }
                    .into());
                }
            }

            let root_signature = device
                .create_root_signature(root_desc)
                .map_err(PsoError::RootSignature)?;
            let pipeline = device
                .create_graphics_pipeline(&GraphicsPipelineDesc {
                    root_signature: &root_signature,
                    vs: vs.as_ref().map(AsRef::as_ref),
                    ps: ps.as_ref().map(AsRef::as_ref),
                    ms: ms.as_ref().map(AsRef::as_ref),
                    input_layout: state.input_layout,
                    blend_state: state.blend_state,
                    sample_mask: state.sample_mask,
                    rasterizer_state: state.rasterizer_state,
                    depth_stencil_state: state.depth_stencil_state,
                    primitive_topology_type: state.primitive_topology_type,
                    num_render_targets: count as u32,
                    rtv_formats,
                    dsv_format: state.dsv_format,
                    sample_desc: state.sample_desc,
                    node_mask: state.node_mask,
                    flags: state.flags,
                })
                .map_err(PsoError::Pipeline)?;
            (root_signature, pipeline)
        }
        PipelineKind::Compute(state) => {
            let cs = cs.ok_or(PsoError::MissingCompute)?;
            let root_signature = device
                .create_root_signature(root_desc)
                .map_err(PsoError::RootSignature)?;
            let pipeline = device
                .create_compute_pipeline(&ComputePipelineDesc {
                    root_signature: &root_signature,
                    cs: cs.as_ref(),
                    node_mask: state.node_mask,
                    flags: state.flags,
                })
                .map_err(PsoError::Pipeline)?;
            (root_signature, pipeline)
        }
    };
    Ok(CreatedPipeline {
        pipeline,
        root_signature,
    })
}
