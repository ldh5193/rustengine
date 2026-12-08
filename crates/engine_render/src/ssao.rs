//! 화면 공간 주변광 차폐 (SSAO): 깊이 프리패스 → 반구 표본 → 깊이 인식 흐림. 결과는 PBR 환경광·하늘빛에 곱한다.

use bytemuck::{Pod, Zeroable};

use crate::shaders;

const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct AoUniform {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    params: [f32; 4],
}

struct Targets {
    depth: wgpu::TextureView,
    raw: wgpu::TextureView,
    out: wgpu::TextureView,
    ao_group: wgpu::BindGroup,
    blur_group: wgpu::BindGroup,
    size: (u32, u32),
}

/// 깊이 프리패스 텍스처와 SSAO 패스 둘.
pub(crate) struct Ssao {
    layout: wgpu::BindGroupLayout,
    ao_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    white: wgpu::TextureView,
    targets: Option<Targets>,
    /// 이번 프레임에 차폐를 계산한다
    pub on: bool,
}

impl Ssao {
    pub(crate) fn new(device: &wgpu::Device, white: wgpu::TextureView) -> Self {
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao layout"),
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
                texture(1, wgpu::TextureSampleType::Depth),
                texture(2, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssao"),
            source: wgpu::ShaderSource::Wgsl(shaders::SSAO.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssao"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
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
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: AO_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            ao_pipeline: pipeline("fs_ao"),
            blur_pipeline: pipeline("fs_blur"),
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ssao"),
                size: std::mem::size_of::<AoUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            white,
            targets: None,
            on: false,
        }
    }

    /// 화면 크기의 프리패스 깊이·차폐 텍스처를 만든다. 반환: 새로 만들었는지.
    pub(crate) fn ensure(&mut self, device: &wgpu::Device, size: (u32, u32)) -> bool {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return false;
        }
        let make = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let depth = make("scene depth", DEPTH_FORMAT);
        let raw = make("ssao raw", AO_FORMAT);
        let out = make("ssao", AO_FORMAT);
        let group = |read: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssao"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(read),
                    },
                ],
            })
        };
        // 차폐 패스는 `out`을 읽는 척만 한다 (쓰는 `raw`와 겹치면 안 됨).
        let ao_group = group(&out);
        let blur_group = group(&raw);
        self.targets = Some(Targets {
            depth,
            raw,
            out,
            ao_group,
            blur_group,
            size,
        });
        true
    }

    /// 프리패스 깊이 (만들어져 있으면).
    pub(crate) fn depth(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.depth)
    }

    /// PBR이 읽을 차폐 텍스처 (꺼져 있으면 1×1 흰색).
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        match &self.targets {
            Some(t) if self.on => &t.out,
            _ => &self.white,
        }
    }

    pub(crate) fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_proj: [[f32; 4]; 4],
        inv_view_proj: [[f32; 4]; 4],
        (radius, intensity): (f32, f32),
    ) {
        let Some(t) = &self.targets else {
            return;
        };
        #[expect(clippy::cast_precision_loss, reason = "화면 크기")]
        let uniform = AoUniform {
            view_proj,
            inv_view_proj,
            params: [
                radius.max(0.01),
                intensity,
                t.size.0 as f32,
                t.size.1 as f32,
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// 그리기 수 (차폐 + 흐림).
    pub(crate) fn draws(&self) -> u32 {
        if self.on && self.targets.is_some() {
            2
        } else {
            0
        }
    }

    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(t) = self.targets.as_ref().filter(|_| self.on) else {
            return;
        };
        for (target, pipeline, group) in [
            (&t.raw, &self.ao_pipeline, &t.ao_group),
            (&t.out, &self.blur_pipeline, &t.blur_group),
        ] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssao3d pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
