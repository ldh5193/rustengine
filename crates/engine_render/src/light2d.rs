//! 2D 조명: 조명 텍스처(환경광 + 점광원 더하기)를 그린 뒤 메인 텍스처에 곱한다.

use crate::extract::ExtractedFrame;
use crate::renderer::{MAIN_FORMAT, buffer, ensure_capacity, shader};
use crate::shaders;

const LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const LIGHT_FLOATS: usize = 7;

struct LightTexture {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    size: (u32, u32),
}

pub(crate) struct Lights2d {
    accumulate: wgpu::RenderPipeline,
    apply: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    data: Vec<f32>,
    texture: Option<LightTexture>,
    ambient: Option<[f32; 4]>,
    count: u32,
}

impl Lights2d {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera: &wgpu::BindGroupLayout,
        texture: &wgpu::BindGroupLayout,
    ) -> Self {
        Self {
            accumulate: accumulate_pipeline(device, camera),
            apply: apply_pipeline(device, texture),
            instances: buffer(device, "2d lights", 1024, wgpu::BufferUsages::VERTEX),
            data: Vec::new(),
            texture: None,
            ambient: None,
            count: 0,
        }
    }

    /// 켜져 있으면 (점광원 수 + 1), 아니면 0 — 렌더 그래프의 그리기 수.
    pub(crate) fn draws(&self) -> u32 {
        if self.ambient.is_some() {
            self.count + 1
        } else {
            0
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &ExtractedFrame,
        size: (u32, u32),
        (layout, sampler): (&wgpu::BindGroupLayout, &wgpu::Sampler),
    ) {
        self.ambient = frame.ambient2d;
        if self.ambient.is_none() {
            self.count = 0;
            return;
        }
        if self.texture.as_ref().is_none_or(|t| t.size != size) {
            self.texture = Some(light_texture(device, size, layout, sampler));
        }
        self.data.clear();
        for light in &frame.lights2d {
            self.data.extend_from_slice(&[
                light.center[0],
                light.center[1],
                light.radius,
                light.color[0],
                light.color[1],
                light.color[2],
                light.color[3],
            ]);
        }
        self.count = u32::try_from(frame.lights2d.len()).unwrap_or(u32::MAX);
        let bytes: &[u8] = bytemuck::cast_slice(&self.data);
        ensure_capacity(
            device,
            &mut self.instances,
            bytes.len(),
            "2d lights",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.instances, 0, bytes);
    }

    pub(crate) fn draw_lights(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::BindGroup,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let (Some(texture), Some(a)) = (&self.texture, self.ambient) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lights2d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &texture.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(a[0]),
                        g: f64::from(a[1]),
                        b: f64::from(a[2]),
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        if self.count > 0 {
            pass.set_pipeline(&self.accumulate);
            pass.set_bind_group(0, camera, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..6, 0..self.count);
        }
    }

    pub(crate) fn draw_apply(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(texture) = &self.texture else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("light2d apply pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: main,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.apply);
        pass.set_bind_group(0, &texture.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn light_texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
) -> LightTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("2d light"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: LIGHT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("2d light source"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    LightTexture {
        view,
        group,
        size: (width, height),
    }
}

fn accumulate_pipeline(
    device: &wgpu::Device,
    camera: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let module = shader(device, "light2d", shaders::LIGHT2D);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("light2d"),
        bind_group_layouts: &[Some(camera)],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32, 2 => Float32x4];
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("light2d"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (LIGHT_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: LIGHT_FORMAT,
                blend: Some(wgpu::BlendState {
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

fn apply_pipeline(device: &wgpu::Device, texture: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = shader(device, "light2d apply", shaders::LIGHT2D_APPLY);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("light2d apply"),
        bind_group_layouts: &[Some(texture)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("light2d apply"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: MAIN_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Dst,
                        dst_factor: wgpu::BlendFactor::Zero,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
