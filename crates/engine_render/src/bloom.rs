//! 2D 블룸: 밝은 부분을 뽑아(문턱) 절반 해상도부터 줄여 가며 흐리게 한 뒤 다시 키워 더하고, 메인에 더한다.

use crate::renderer::{buffer, shader};
use crate::shaders;

const BLOOM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// 줄이는 단계 수 (1/2 ~ 1/32).
const LEVELS: usize = 5;

struct Level {
    view: wgpu::TextureView,
    /// 이 단계를 읽는 바인딩 (다음 단계로 줄이거나 위 단계로 키울 때)
    read: wgpu::BindGroup,
}

pub(crate) struct Bloom {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    prefilter: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    levels: Vec<Level>,
    main_read: Option<(wgpu::BindGroup, (u32, u32))>,
    /// (세기, 문턱)
    settings: Option<(f32, f32)>,
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    entry: &str,
    format: wgpu::TextureFormat,
    additive: bool,
) -> wgpu::RenderPipeline {
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: additive.then_some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Bloom {
    pub(crate) fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bloom"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let uniform = buffer(device, "bloom settings", 16, wgpu::BufferUsages::UNIFORM);
        let module = shader(device, "bloom", shaders::BLOOM);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        Self {
            prefilter: pipeline(
                device,
                &pipeline_layout,
                &module,
                "fs_prefilter",
                BLOOM_FORMAT,
                false,
            ),
            down: pipeline(
                device,
                &pipeline_layout,
                &module,
                "fs_down",
                BLOOM_FORMAT,
                false,
            ),
            up: pipeline(
                device,
                &pipeline_layout,
                &module,
                "fs_up",
                BLOOM_FORMAT,
                true,
            ),
            composite: pipeline(
                device,
                &pipeline_layout,
                &module,
                "fs_composite",
                target,
                true,
            ),
            layout,
            sampler,
            uniform,
            levels: Vec::new(),
            main_read: None,
            settings: None,
        }
    }

    fn group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bloom read"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// 이번 프레임 설정 (없으면 끔). 크기가 바뀌면 단계 텍스처를 다시 만든다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        main: &wgpu::TextureView,
        size: (u32, u32),
        settings: Option<(f32, f32)>,
    ) {
        self.settings = settings;
        let Some((intensity, threshold)) = settings else {
            return;
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[intensity, threshold, 0.0, 0.0]),
        );
        if self.main_read.as_ref().is_some_and(|(_, s)| *s == size) {
            return;
        }
        self.levels.clear();
        let (mut w, mut h) = size;
        for _ in 0..LEVELS {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bloom level"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: BLOOM_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let read = self.group(device, &view);
            self.levels.push(Level { view, read });
        }
        self.main_read = Some((self.group(device, main), size));
    }

    /// 켜져 있으면 그리기 수 (뽑기 + 줄이기 + 키우기 + 합치기).
    pub(crate) fn draws(&self) -> u32 {
        if self.settings.is_some() && !self.levels.is_empty() {
            u32::try_from(self.levels.len() * 2 + 1).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    fn run(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear: bool,
        pipeline: &wgpu::RenderPipeline,
        source: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bloom pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, main: &wgpu::TextureView) {
        let (Some(_), Some((main_read, _))) = (self.settings, &self.main_read) else {
            return;
        };
        let Some(first) = self.levels.first() else {
            return;
        };
        Self::run(encoder, &first.view, true, &self.prefilter, main_read);
        for pair in self.levels.windows(2) {
            Self::run(encoder, &pair[1].view, true, &self.down, &pair[0].read);
        }
        for pair in self.levels.windows(2).rev() {
            Self::run(encoder, &pair[0].view, false, &self.up, &pair[1].read);
        }
        Self::run(encoder, main, false, &self.composite, &first.read);
    }
}
