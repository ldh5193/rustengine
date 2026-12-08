//! 노멀맵 스프라이트 → 노멀 텍스처 (2D 조명이 픽셀마다 읽는다).

use crate::gpu;
use crate::light2d::{Lights2d, NORMAL_FORMAT};
use crate::renderer::SPRITE_ATTRIBUTES;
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
        let module = gpu::shader(
            device,
            "normals2d",
            &[shaders::SPRITE_INPUT, shaders::NORMALS2D],
        );
        let layout = gpu::pipeline_layout(device, "normals2d", &[camera, texture]);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("normals2d"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(gpu::packed_vertices(
                    &SPRITE_ATTRIBUTES,
                    wgpu::VertexStepMode::Instance,
                ))],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(gpu::color_target(NORMAL_FORMAT, None))],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            instances: gpu::buffer(device, "normal sprites", 1024, wgpu::BufferUsages::VERTEX),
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
            let size_px = (size.0.max(1), size.1.max(1));
            let view = gpu::target_view(device, "2d normals", size_px, NORMAL_FORMAT);
            let group = lights.normal_group(device, &view);
            self.target = Some((view, group, size));
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.data);
        gpu::ensure_capacity(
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
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let mut pass = gpu::color_pass(encoder, "normals2d pass", view, clear, timestamps);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for &(key, start, end) in &self.draws {
            pass.set_bind_group(1, texture(key), &[]);
            pass.draw(0..6, start..end);
        }
    }
}
