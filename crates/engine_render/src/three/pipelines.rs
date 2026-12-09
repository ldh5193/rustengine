//! 장면 색 패스의 PBR 파이프라인 셋 (불투명·양면·반투명).

use super::geometry::{PbrKind, vertex_layout};
use super::shaders;
use super::targets::HDR_FORMAT;
use crate::gpu::{self, DEPTH_FORMAT};

/// PBR 파이프라인 셋.
pub(crate) struct ScenePipelines {
    opaque: wgpu::RenderPipeline,
    double: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
}

impl ScenePipelines {
    /// `layouts` = 프레임·물체·머티리얼.
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &[&wgpu::BindGroupLayout],
        samples: u32,
    ) -> Self {
        let pbr = |kind| pbr_pipeline(device, layouts, kind, samples);
        Self {
            opaque: pbr(PbrKind::Opaque),
            double: pbr(PbrKind::DoubleSided),
            blend: pbr(PbrKind::Blend),
        }
    }

    pub(crate) fn get(&self, kind: PbrKind) -> &wgpu::RenderPipeline {
        match kind {
            PbrKind::Blend => &self.blend,
            PbrKind::DoubleSided => &self.double,
            PbrKind::Opaque => &self.opaque,
        }
    }
}

pub(crate) fn pbr_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    kind: PbrKind,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(
        device,
        "pbr",
        &[
            shaders::FRAME3D,
            shaders::PBR_LIGHT,
            shaders::OBJECT3D,
            shaders::PBR,
        ],
    );
    let layout = gpu::pipeline_layout(device, "pbr", layouts);
    let attributes = vertex_layout();
    let blend = kind == PbrKind::Blend;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("pbr"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(gpu::packed_vertices(
                &attributes,
                wgpu::VertexStepMode::Vertex,
            ))],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: (kind == PbrKind::Opaque).then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!blend),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(
                HDR_FORMAT,
                blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
            ))],
        }),
        multiview_mask: None,
        cache: None,
    })
}
