//! 그림자: 깊이 배열(해 캐스케이드·스폿·점광원 큐브 면)과 층 행렬, 깊이만 그리는 파이프라인.

use glam::{Mat4, Vec3};

use super::frame::FrameUniform;
use super::geometry::{Geometry, VERTEX_FLOATS, vertex_layout};
use super::shaders;
use crate::gpu::{self, DEPTH_FORMAT};
use crate::three::extract::Frame3d;

/// 그림자 층 한 변 (텍셀).
pub(crate) const SHADOW_SIZE: u32 = 1024;
/// 그림자 층 수 (해 캐스케이드 3 + 로컬 빛).
pub(crate) const SHADOW_LAYERS: usize = 12;
/// 해 캐스케이드 수.
const CASCADES: usize = 3;
/// 캐스케이드 끝 거리 (카메라 앞, m).
pub(crate) const CASCADE_SPLITS: [f32; CASCADES] = [8.0, 25.0, 70.0];
/// 그림자 버퍼에서 층 하나가 차지하는 간격 (동적 오프셋 정렬 단위, 바이트).
const SHADOW_STRIDE: u64 = 256;
/// 4×4 행렬 하나의 크기 (바이트).
const MAT4_BYTES: u64 = 64;

/// 그림자 깊이 배열, 층 행렬 버퍼, 그리는 파이프라인.
pub(crate) struct Shadows {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    view: wgpu::TextureView,
    layers: Vec<wgpu::TextureView>,
    sampler: wgpu::Sampler,
    /// 이번 프레임에 그릴 층 수
    count: usize,
}

impl Shadows {
    pub(crate) fn new(device: &wgpu::Device, objects: &wgpu::BindGroupLayout) -> Self {
        let layout = gpu::layout(
            device,
            "shadow layout",
            &[gpu::dynamic_uniform_entry(0, wgpu::ShaderStages::VERTEX)],
        );
        let buffer = gpu::uniform_buffer(
            device,
            "shadow layers",
            SHADOW_STRIDE * (SHADOW_LAYERS as u64 + 1),
        );
        let (view, layers) = shadow_textures(device);
        Self {
            pipeline: depth_pipeline(device, &[&layout, objects], false),
            group: shadow_group(device, &layout, &buffer),
            layout,
            buffer,
            view,
            layers,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shadow sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            }),
            count: 0,
        }
    }

    /// 층 행렬 하나를 고르는 묶음의 레이아웃 (깊이만 그리는 파이프라인이 쓴다).
    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// 그림자 깊이 배열.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// 그림자 비교 샘플러.
    pub(crate) fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// 이번 프레임에 그릴 층 수.
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> String {
        format!(
            "Depth32Float {SHADOW_SIZE}×{SHADOW_SIZE} × {SHADOW_LAYERS}층 (이번 프레임 {}층)",
            self.count
        )
    }

    /// 카메라 행렬(프리패스용)을 고른 묶음을 패스에 건다.
    pub(crate) fn bind_camera(&self, pass: &mut wgpu::RenderPass<'_>) {
        let offset = u32::try_from(SHADOW_STRIDE * SHADOW_LAYERS as u64).unwrap_or(0);
        pass.set_bind_group(0, &self.group, &[offset]);
    }

    /// 그림자 층 행렬과 프리패스 카메라 행렬을 그림자 버퍼에 쓴다.
    pub(crate) fn write_views(&mut self, queue: &wgpu::Queue, uniform: &FrameUniform) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "층 수는 0 이상 정수이고 바로 아래에서 층 상한으로 자른다"
        )]
        let layers = uniform.shadow_params[3] as usize;
        queue.write_buffer(
            &self.buffer,
            SHADOW_STRIDE * SHADOW_LAYERS as u64,
            bytemuck::bytes_of(&uniform.view_proj),
        );
        self.count = layers.min(SHADOW_LAYERS);
        for (i, mat) in uniform.shadow_mats.iter().take(self.count).enumerate() {
            queue.write_buffer(
                &self.buffer,
                SHADOW_STRIDE * i as u64,
                bytemuck::bytes_of(mat),
            );
        }
    }

    /// 층마다 그림자를 드리우는 물체의 깊이를 그린다.
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, geometry: &Geometry) {
        for (layer, batches) in geometry.shadow_batches.iter().enumerate().take(self.count) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.layers[layer],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            let offset = u32::try_from(SHADOW_STRIDE * layer as u64).unwrap_or(0);
            pass.set_bind_group(0, &self.group, &[offset]);
            pass.set_bind_group(1, geometry.group(), &[]);
            for batch in batches {
                geometry.draw(&mut pass, batch);
            }
        }
    }
}

/// 그림자 깊이 배열과 층마다의 렌더 대상 뷰.
fn shadow_textures(device: &wgpu::Device) -> (wgpu::TextureView, Vec<wgpu::TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow layers"),
        size: wgpu::Extent3d {
            width: SHADOW_SIZE,
            height: SHADOW_SIZE,
            depth_or_array_layers: u32::try_from(SHADOW_LAYERS).unwrap_or(1),
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let array = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let layers = (0..SHADOW_LAYERS)
        .map(|i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: u32::try_from(i).unwrap_or(0),
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (array, layers)
}

/// 그림자 층·프리패스 카메라 행렬 (동적 오프셋으로 행렬 하나를 고른다).
fn shadow_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let matrix = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: 0,
        size: wgpu::BufferSize::new(MAT4_BYTES),
    });
    gpu::bind_group(device, "shadow layers", layout, &[matrix])
}

/// 깊이만 쓰는 파이프라인: 그림자 층(`prepass` 거짓) 또는 카메라 깊이 프리패스(reverse-Z).
pub(crate) fn depth_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    prepass: bool,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(device, "shadow", &[shaders::OBJECT3D, shaders::SHADOW]);
    let layout = gpu::pipeline_layout(device, "shadow", layouts);
    let attributes = vertex_layout();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (VERTEX_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes[..1],
            })],
        },
        // 그림자는 뒷면으로 그려 여드름(acne)을 줄인다.
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(if prepass {
                wgpu::Face::Back
            } else {
                wgpu::Face::Front
            }),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(if prepass {
                wgpu::CompareFunction::Greater
            } else {
                wgpu::CompareFunction::LessEqual
            }),
            stencil: wgpu::StencilState::default(),
            bias: if prepass {
                wgpu::DepthBiasState::default()
            } else {
                wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                }
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

/// 해 그림자의 법선 바이어스 (m, 캐스케이드마다 배).
pub(crate) const SUN_BIAS: f32 = 0.03;

/// 카메라 앞 `near`..`far` 조각을 감싸는 해 시점 직교 투영 (텍셀 단위로 맞춰 흔들림 방지).
pub(crate) fn cascade(frame: &Frame3d, aspect: f32, toward: Vec3, (near, far): (f32, f32)) -> Mat4 {
    use glam::camera::rh::proj::directx::orthographic;
    use glam::camera::rh::view::look_at_mat4;
    let inverse = frame.view.inverse();
    let ty = (frame.fov * 0.5).tan();
    let tx = ty * aspect;
    let mut corners = Vec::with_capacity(8);
    for d in [near, far] {
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            corners.push(inverse.transform_point3(Vec3::new(sx * tx * d, sy * ty * d, -d)));
        }
    }
    let center = corners.iter().copied().sum::<Vec3>() / 8.0;
    let radius = corners
        .iter()
        .map(|c| c.distance(center))
        .fold(0.0, f32::max)
        .ceil();
    let up = if toward.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let depth = radius * 2.0 + 100.0;
    let view = look_at_mat4(center + toward * (radius + 100.0), center, up);
    #[expect(
        clippy::cast_precision_loss,
        reason = "그림자 맵 한 변(1024)은 f32로 정확히 표현된다"
    )]
    let texel = radius * 2.0 / SHADOW_SIZE as f32;
    let origin = view.transform_point3(Vec3::ZERO);
    let snapped = (origin / texel).round() * texel;
    orthographic(-radius, radius, -radius, radius, 0.0, depth)
        * Mat4::from_translation(snapped - origin)
        * view
}

/// 점·스폿 빛의 그림자 투영 (스폿 1개, 점광원은 +X −X +Y −Y +Z −Z 6개).
pub(crate) fn local_shadow_mats(pos: Vec3, dir: Vec3, outer: Option<f32>, range: f32) -> Vec<Mat4> {
    use glam::camera::rh::proj::directx::perspective;
    use glam::camera::rh::view::look_at_mat4;
    let near = 0.05;
    if let Some(angle) = outer {
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let fov = (angle * 2.0 + 0.1).clamp(0.1, 3.0);
        return vec![perspective(fov, 1.0, near, range) * look_at_mat4(pos, pos + dir, up)];
    }
    [
        (Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::NEG_Y),
        (Vec3::Y, Vec3::Z),
        (Vec3::NEG_Y, Vec3::NEG_Z),
        (Vec3::Z, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_Y),
    ]
    .into_iter()
    .map(|(face, up)| {
        perspective(std::f32::consts::FRAC_PI_2 + 0.02, 1.0, near, range)
            * look_at_mat4(pos, pos + face, up)
    })
    .collect()
}
