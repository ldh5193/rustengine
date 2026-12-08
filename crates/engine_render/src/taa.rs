//! 시간 안티에일리어싱 (TAA): 프레임마다 투영을 서브픽셀만큼 흔들고, 깊이 프리패스로 이전 프레임 위치를 찾아 이전 결과(이웃 색 범위로 자름)와 섞는다.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};

use crate::render3d::HDR_FORMAT;
use crate::shaders;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TaaUniform {
    inv_view_proj: [[f32; 4]; 4],
    prev_view_proj: [[f32; 4]; 4],
    params: [f32; 4],
}

/// Halton 수열 (밑 `base`, `index`번째, 0..1).
fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0;
    let mut r = 0.0;
    #[expect(clippy::cast_precision_loss, reason = "작은 정수")]
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// `frame`번째 흔들기 (NDC 단위, 8프레임 주기).
#[must_use]
pub(crate) fn jitter(frame: u32, (width, height): (u32, u32)) -> (f32, f32) {
    let i = frame % 8 + 1;
    #[expect(clippy::cast_precision_loss, reason = "화면 크기")]
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    (
        (halton(i, 2) - 0.5) * 2.0 / w,
        (halton(i, 3) - 0.5) * 2.0 / h,
    )
}

/// 이력 텍스처 둘, 그 뷰, 크기.
type History = ([wgpu::Texture; 2], [wgpu::TextureView; 2], (u32, u32));

/// TAA 이력 텍스처 둘(번갈아 씀)과 섞기 패스.
pub(crate) struct Taa {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    history: Option<History>,
    group: Option<wgpu::BindGroup>,
    /// 이번 프레임에 쓸 이력 번호
    current: usize,
    /// 이력이 유효한지 (처음·크기 바뀜·꺼졌다 켬이면 거짓)
    valid: bool,
    /// 이번 프레임 켬
    pub on: bool,
    /// 이번 프레임 흔들지 않은 투영 × 시점과 카메라 위치 (`jitter`가 채움)
    pending: Option<(Mat4, DVec3)>,
    /// 지난 프레임 것
    previous: Option<(Mat4, DVec3)>,
    /// 흔들기 번호
    frame: u32,
}

impl Taa {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("taa3d layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(1, float),
                texture(2, float),
                texture(3, wgpu::TextureSampleType::Depth),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("taa3d"),
            source: wgpu::ShaderSource::Wgsl(shaders::TAA.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("taa3d"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("taa3d"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout,
            pipeline,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("taa3d"),
                size: std::mem::size_of::<TaaUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("taa3d"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            history: None,
            group: None,
            current: 0,
            valid: false,
            on: false,
            pending: None,
            previous: None,
            frame: 0,
        }
    }

    /// 켜져 있으면 투영을 흔들고(`view_proj`·`inv_view_proj`) 흔들지 않은 것을 기억한다.
    pub(crate) fn jitter(
        &mut self,
        on: bool,
        eye: DVec3,
        (view_proj, inv_view_proj): (&mut [[f32; 4]; 4], &mut [[f32; 4]; 4]),
        size: (u32, u32),
    ) {
        if !on {
            self.on = false;
            self.valid = false;
            self.previous = None;
            self.pending = None;
            return;
        }
        let plain = Mat4::from_cols_array_2d(view_proj);
        let (dx, dy) = jitter(self.frame, size);
        self.frame = self.frame.wrapping_add(1);
        let shaken = Mat4::from_translation(Vec3::new(dx, dy, 0.0)) * plain;
        *view_proj = shaken.to_cols_array_2d();
        *inv_view_proj = shaken.inverse().to_cols_array_2d();
        self.pending = Some((plain, eye));
        self.on = true;
    }

    /// 이력 텍스처와 이번 프레임 바인드 그룹. `hdr` = 섞을 지금 색, `depth` = 깊이 프리패스.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (hdr, depth): (&wgpu::TextureView, &wgpu::TextureView),
        inv_view_proj: [[f32; 4]; 4],
        size: (u32, u32),
    ) {
        if self.group.take().is_some() {
            // 지난 프레임에 그렸다: 그 이력이 이제 "이전"
            self.current = 1 - self.current;
            self.valid = true;
        }
        let Some((plain, eye)) = self.pending.take().filter(|_| self.on) else {
            return;
        };
        if self.history.as_ref().is_none_or(|h| h.2 != size) {
            let make = |label| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let textures = [make("taa3d history a"), make("taa3d history b")];
            let views = [
                textures[0].create_view(&wgpu::TextureViewDescriptor::default()),
                textures[1].create_view(&wgpu::TextureViewDescriptor::default()),
            ];
            self.history = Some((textures, views, size));
            self.valid = false;
        }
        let previous = self.previous.replace((plain, eye));
        let prev_view_proj = previous.map_or(plain, |(m, at)| {
            m * Mat4::from_translation((eye - at).as_vec3())
        });
        #[expect(clippy::cast_precision_loss, reason = "화면 크기")]
        let uniform = TaaUniform {
            inv_view_proj,
            prev_view_proj: prev_view_proj.to_cols_array_2d(),
            params: [
                0.1,
                if self.valid && previous.is_some() {
                    1.0
                } else {
                    0.0
                },
                size.0 as f32,
                size.1 as f32,
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let Some((_, views, _)) = &self.history else {
            return;
        };
        let history = &views[1 - self.current];
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("taa3d"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(history),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }));
    }

    /// 그리기 수 (섞기 + 복사).
    pub(crate) fn draws(&self) -> u32 {
        if self.group.is_some() { 2 } else { 0 }
    }

    /// 섞은 결과를 이력에 쓰고 HDR 텍스처로 복사한다 (이력 바꾸기는 다음 `prepare`).
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::Texture) {
        let (Some(group), Some((textures, views, size))) = (&self.group, &self.history) else {
            return;
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("taa3d pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &views[self.current],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_texture(
            textures[self.current].as_image_copy(),
            hdr.as_image_copy(),
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_stays_inside_one_pixel_and_covers_both_sides() {
        let offsets: Vec<(f32, f32)> = (0..8).map(|i| jitter(i, (100, 50))).collect();
        assert!(
            offsets
                .iter()
                .all(|(x, y)| x.abs() <= 0.01 && y.abs() <= 0.02),
            "픽셀 하나 안"
        );
        assert!(offsets.iter().any(|o| o.0 > 0.0) && offsets.iter().any(|o| o.0 < 0.0));
        assert_eq!(jitter(3, (100, 50)), jitter(11, (100, 50)), "8프레임 주기");
    }
}
