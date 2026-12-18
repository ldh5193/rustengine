//! 장면 색 패스의 PBR 파이프라인 셋 (불투명·양면·반투명)과 사용자 표면 셰이더.

use std::collections::HashMap;

use engine_graphics::MaterialReport;

use super::geometry::{PbrKind, vertex_layout};
use super::shaders;
use super::targets::HDR_FORMAT;
use crate::gpu::{self, DEPTH_FORMAT};
use crate::shader_source::ShaderData;

/// 사용자 표면 셰이더 하나의 컴파일 결과.
struct Compiled {
    revision: u64,
    path: String,
    error: Option<String>,
    pipelines: Option<[wgpu::RenderPipeline; 3]>,
}

/// PBR 파이프라인 셋 (내장과 사용자 표면 셰이더별).
pub(crate) struct ScenePipelines {
    builtin: [wgpu::RenderPipeline; 3],
    custom: HashMap<u64, Compiled>,
    samples: u32,
}

/// 불투명·양면·반투명 파이프라인. `surface` = 사용자 셰이더 글자 (없으면 내장).
fn kinds(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    surface: Option<&str>,
    samples: u32,
) -> [wgpu::RenderPipeline; 3] {
    [PbrKind::Opaque, PbrKind::DoubleSided, PbrKind::Blend]
        .map(|kind| pbr_pipeline(device, layouts, kind, samples, surface))
}

impl ScenePipelines {
    /// `layouts` = 프레임·물체·머티리얼.
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &[&wgpu::BindGroupLayout],
        samples: u32,
    ) -> Self {
        Self {
            builtin: kinds(device, layouts, None, samples),
            custom: HashMap::new(),
            samples,
        }
    }

    /// 이번 프레임의 사용자 표면 셰이더를 (바뀐 것만) 컴파일한다.
    pub(crate) fn prepare_shaders(
        &mut self,
        device: &wgpu::Device,
        layouts: &[&wgpu::BindGroupLayout],
        shaders: &[ShaderData],
    ) {
        for shader in shaders {
            if self
                .custom
                .get(&shader.id)
                .is_some_and(|c| c.revision == shader.revision)
            {
                continue;
            }
            let (pipelines, error) = match &shader.source {
                Ok(source) => {
                    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                    let pipelines = kinds(device, layouts, Some(source), self.samples);
                    match pollster::block_on(scope.pop()) {
                        Some(error) => (None, Some(error.to_string())),
                        None => (Some(pipelines), None),
                    }
                }
                Err(error) => (None, Some(error.clone())),
            };
            let path = &shader.path;
            if let Some(e) = &error {
                tracing::warn!(%path, error = %e, "표면 셰이더 컴파일 실패 (내장 머티리얼로 그림)");
            } else {
                tracing::info!(%path, "표면 셰이더 컴파일");
            }
            self.custom.insert(
                shader.id,
                Compiled {
                    revision: shader.revision,
                    path: path.clone(),
                    error,
                    pipelines,
                },
            );
        }
    }

    /// 묶음의 파이프라인 (사용자 셰이더가 실패했거나 아직 없으면 내장).
    pub(crate) fn get(&self, kind: PbrKind, shader: u64) -> &wgpu::RenderPipeline {
        let set = self
            .custom
            .get(&shader)
            .and_then(|c| c.pipelines.as_ref())
            .unwrap_or(&self.builtin);
        match kind {
            PbrKind::Opaque => &set[0],
            PbrKind::DoubleSided => &set[1],
            PbrKind::Blend => &set[2],
        }
    }

    /// 셰이더별 컴파일 결과 (`render.materials`).
    pub(crate) fn reports(&self) -> Vec<MaterialReport> {
        self.custom
            .values()
            .map(|c| MaterialReport {
                path: c.path.clone(),
                error: c.error.clone(),
            })
            .collect()
    }
}

/// PBR 파이프라인 하나. `surface` = `surface`·`vertex` 함수를 담은 사용자 셰이더 글자 (빠진 함수는 내장으로 채운다).
pub(crate) fn pbr_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    kind: PbrKind,
    samples: u32,
    surface: Option<&str>,
) -> wgpu::RenderPipeline {
    let user = surface.unwrap_or_default();
    let missing = |name: &str, default: &'static str| {
        if user.contains(name) { "" } else { default }
    };
    let shader = gpu::shader(
        device,
        "pbr",
        &[
            shaders::FRAME3D,
            shaders::PBR_LIGHT,
            shaders::OBJECT3D,
            shaders::PBR_HEAD,
            user,
            missing("fn surface(", shaders::SURFACE_DEFAULT),
            missing("fn vertex(", shaders::VERTEX_DEFAULT),
            shaders::PBR_TAIL,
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
