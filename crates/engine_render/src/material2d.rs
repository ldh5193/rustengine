//! 2D 스프라이트 효과·사용자 머티리얼·마스크: 효과 인스턴스 버퍼, 셰이더별 파이프라인, 스텐실.

use std::collections::HashMap;

use engine_graphics::MaterialReport;

use crate::extract::{ExtractedFrame, FxData, ShaderData};
use crate::renderer::{INSTANCE_FLOATS, alpha_target, buffer, ensure_capacity, shader};
use crate::shaders;

/// 효과 인스턴스 하나의 f32 수 (기본 16 + 효과 24).
pub(crate) const FX_FLOATS: usize = INSTANCE_FLOATS + 24;
/// 마스크용 스텐실.
pub(crate) const STENCIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Stencil8;

/// 마스크와 겹침: 0 무시, 1 안, 2 밖.
pub(crate) type MaskMode = u8;

/// 파이프라인 열쇠: (셰이더 에셋 번호, 0 = 내장), 마스크 모드.
pub(crate) type FxKey = (u64, MaskMode);

/// 2D 파이프라인의 스텐실 상태 (`write`면 마스크를 쓴다).
pub(crate) fn stencil_state(mode: MaskMode, write: bool) -> wgpu::DepthStencilState {
    let compare = match mode {
        1 => wgpu::CompareFunction::Equal,
        2 => wgpu::CompareFunction::NotEqual,
        _ => wgpu::CompareFunction::Always,
    };
    let face = wgpu::StencilFaceState {
        compare,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: if write {
            wgpu::StencilOperation::Replace
        } else {
            wgpu::StencilOperation::Keep
        },
    };
    wgpu::DepthStencilState {
        format: STENCIL_FORMAT,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::Always),
        stencil: wgpu::StencilState {
            front: face,
            back: face,
            read_mask: 0xff,
            write_mask: if write { 0xff } else { 0 },
        },
        bias: wgpu::DepthBiasState::default(),
    }
}

struct Compiled {
    revision: u64,
    path: String,
    error: Option<String>,
    pipelines: HashMap<MaskMode, wgpu::RenderPipeline>,
}

/// 효과·머티리얼·마스크 자원.
pub(crate) struct Materials2d {
    layout: wgpu::PipelineLayout,
    builtin: HashMap<MaskMode, wgpu::RenderPipeline>,
    shaders: HashMap<u64, Compiled>,
    mask: wgpu::RenderPipeline,
    pub instances: wgpu::Buffer,
    pub data: Vec<f32>,
    pub masks: wgpu::Buffer,
    pub mask_data: Vec<f32>,
    /// 마스크 그리기: (텍스처, 시작, 끝)
    pub mask_draws: Vec<(u64, u32, u32)>,
    stencil: Option<(wgpu::TextureView, (u32, u32))>,
}

fn fx_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    label: &str,
    source: &str,
    mode: MaskMode,
) -> wgpu::RenderPipeline {
    let module = shader(device, label, source);
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
        4 => Float32x4, 5 => Float32x2, 6 => Float32x2,
        7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
        12 => Float32x4
    ];
    let targets = alpha_target();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (FX_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(stencil_state(mode, false)),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn mask_pipeline(device: &wgpu::Device, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    let module = shader(device, "sprite mask", shaders::SPRITE_MASK);
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
        4 => Float32x4, 5 => Float32x2, 6 => Float32x2
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sprite mask"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (INSTANCE_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(stencil_state(0, true)),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn source_of(material: &str) -> String {
    format!(
        "{}{}{}",
        shaders::SPRITE_FX_HEAD,
        material,
        shaders::SPRITE_FX_TAIL
    )
}

impl Materials2d {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera: &wgpu::BindGroupLayout,
        texture: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite fx"),
            bind_group_layouts: &[Some(camera), Some(texture)],
            immediate_size: 0,
        });
        let source = source_of(shaders::SPRITE_FX_DEFAULT);
        let builtin = (0..3)
            .map(|mode| {
                (
                    mode,
                    fx_pipeline(device, &layout, "sprite fx", &source, mode),
                )
            })
            .collect();
        let mask = mask_pipeline(device, &layout);
        Self {
            layout,
            builtin,
            shaders: HashMap::new(),
            mask,
            instances: buffer(
                device,
                "sprite fx instances",
                1024,
                wgpu::BufferUsages::VERTEX,
            ),
            data: Vec::new(),
            masks: buffer(device, "sprite masks", 1024, wgpu::BufferUsages::VERTEX),
            mask_data: Vec::new(),
            mask_draws: Vec::new(),
            stencil: None,
        }
    }

    /// 이번 프레임의 사용자 셰이더를 (바뀐 것만) 컴파일한다.
    pub(crate) fn prepare_shaders(&mut self, device: &wgpu::Device, frame: &ExtractedFrame) {
        for ShaderData {
            id,
            revision,
            path,
            source,
        } in &frame.shaders
        {
            if self
                .shaders
                .get(id)
                .is_some_and(|c| c.revision == *revision)
            {
                continue;
            }
            let (pipelines, error) = match source {
                Ok(source) => {
                    let full = source_of(source);
                    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                    let pipelines: HashMap<MaskMode, wgpu::RenderPipeline> = (0..3)
                        .map(|mode| (mode, fx_pipeline(device, &self.layout, path, &full, mode)))
                        .collect();
                    (
                        pipelines,
                        pollster::block_on(scope.pop()).map(|e| e.to_string()),
                    )
                }
                Err(error) => (HashMap::new(), Some(error.clone())),
            };
            if let Some(e) = &error {
                tracing::warn!(%path, error = %e, "스프라이트 셰이더 컴파일 실패 (내장 머티리얼로 그림)");
            } else {
                tracing::info!(%path, "스프라이트 셰이더 컴파일");
            }
            self.shaders.insert(
                *id,
                Compiled {
                    revision: *revision,
                    path: path.clone(),
                    pipelines: if error.is_some() {
                        HashMap::new()
                    } else {
                        pipelines
                    },
                    error,
                },
            );
        }
    }

    /// 열쇠의 파이프라인 (사용자 셰이더가 실패했거나 아직 없으면 내장).
    pub(crate) fn pipeline(&self, (shader, mode): FxKey) -> Option<&wgpu::RenderPipeline> {
        self.shaders
            .get(&shader)
            .and_then(|c| c.pipelines.get(&mode))
            .or_else(|| self.builtin.get(&mode))
    }

    pub(crate) fn mask_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.mask
    }

    /// 셰이더별 컴파일 결과 (`render.materials`).
    pub(crate) fn reports(&self) -> Vec<MaterialReport> {
        let mut out: Vec<MaterialReport> = self
            .shaders
            .values()
            .map(|c| MaterialReport {
                path: c.path.clone(),
                error: c.error.clone(),
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// 화면 크기의 스텐실을 만든다 (크기가 바뀌면 다시).
    pub(crate) fn ensure_stencil(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.stencil.as_ref().is_some_and(|(_, s)| *s == size) {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite stencil"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: STENCIL_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.stencil = Some((
            texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
        ));
    }

    /// 스텐실 뷰 (`ensure_stencil` 뒤).
    pub(crate) fn stencil_view(&self) -> Option<&wgpu::TextureView> {
        self.stencil.as_ref().map(|(v, _)| v)
    }

    /// 이번 프레임 인스턴스·마스크 목록을 비운다.
    pub(crate) fn clear(&mut self) {
        self.data.clear();
        self.mask_data.clear();
        self.mask_draws.clear();
    }

    /// 버퍼에 올린다.
    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let bytes: &[u8] = bytemuck::cast_slice(&self.data);
        ensure_capacity(
            device,
            &mut self.instances,
            bytes.len(),
            "sprite fx instances",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.instances, 0, bytes);
        let bytes: &[u8] = bytemuck::cast_slice(&self.mask_data);
        ensure_capacity(
            device,
            &mut self.masks,
            bytes.len(),
            "sprite masks",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.masks, 0, bytes);
    }
}

/// 효과 인스턴스의 뒤 24개 값.
pub(crate) fn fx_tail(fx: &FxData) -> [f32; 24] {
    let mut out = [0.0; 24];
    out[0..4].copy_from_slice(&fx.flash);
    out[4..8].copy_from_slice(&fx.outline);
    out[8..12].copy_from_slice(&fx.dissolve);
    out[12..20].copy_from_slice(&fx.params);
    out[20..24].copy_from_slice(&fx.extra);
    out
}
