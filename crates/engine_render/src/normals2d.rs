//! 노멀맵 스프라이트 → 노멀 텍스처 (2D 조명이 픽셀마다 읽는다).

use crate::light2d::{Lights2d, NORMAL_FORMAT};
use crate::renderer::{INSTANCE_FLOATS, buffer, ensure_capacity, shader};
use crate::shaders;

pub(crate) struct Normals2d {
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    /// 인스턴스 (스프라이트와 같은 16개 값)
    pub data: Vec<f32>,
    /// (노멀맵 텍스처, 시작, 끝)
    pub draws: Vec<(u64, u32, u32)>,
    target: Option<(wgpu::TextureView, wgpu::BindGroup, (u32, u32))>,
}

impl Normals2d {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera: &wgpu::BindGroupLayout,
        texture: &wgpu::BindGroupLayout,
    ) -> Self {
        let module = shader(device, "normals2d", shaders::NORMALS2D);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("normals2d"),
            bind_group_layouts: &[Some(camera), Some(texture)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
            4 => Float32x4, 5 => Float32x2, 6 => Float32x2
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("normals2d"),
            layout: Some(&layout),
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
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: NORMAL_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            instances: buffer(device, "normal sprites", 1024, wgpu::BufferUsages::VERTEX),
            data: Vec::new(),
            draws: Vec::new(),
            target: None,
        }
    }

    /// 화면 크기 노멀 텍스처를 만들고 인스턴스를 올린다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        lights: &Lights2d,
    ) {
        if self.draws.is_empty() {
            return;
        }
        if self.target.as_ref().is_none_or(|t| t.2 != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("2d normals"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: NORMAL_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = lights.normal_group(device, &view);
            self.target = Some((view, group, size));
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.data);
        ensure_capacity(
            device,
            &mut self.instances,
            bytes.len(),
            "normal sprites",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.instances, 0, bytes);
    }

    pub(crate) fn draws(&self) -> u32 {
        u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
    }

    /// 조명 패스가 읽을 노멀 텍스처 (노멀맵이 없으면 `None`).
    pub(crate) fn group(&self) -> Option<&wgpu::BindGroup> {
        (!self.draws.is_empty())
            .then_some(self.target.as_ref().map(|t| &t.1))
            .flatten()
    }

    pub(crate) fn draw<'a>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::BindGroup,
        texture: impl Fn(u64) -> &'a wgpu::BindGroup,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some((view, ..)) = &self.target else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("normals2d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for &(key, start, end) in &self.draws {
            pass.set_bind_group(1, texture(key), &[]);
            pass.draw(0..6, start..end);
        }
    }
}
