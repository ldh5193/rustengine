//! 3D 디버그 선: 톤매핑 뒤 화면에 장면 깊이로 가려 그린다.

use super::shaders;
use crate::gpu::{self, DEPTH_FORMAT};

const LINE3_FLOATS: usize = 7;
/// 처음 잡아 두는 선 버퍼 (바이트).
const INITIAL_LINE_BYTES: u64 = 1024;
const MAT4_BYTES: u64 = 64;

/// 디버그 선 파이프라인과 정점 버퍼.
pub(crate) struct DebugLines {
    pipeline: wgpu::RenderPipeline,
    /// 깊이 없이 그리는 파이프라인
    overlay: wgpu::RenderPipeline,
    camera: wgpu::Buffer,
    group: wgpu::BindGroup,
    buffer: wgpu::Buffer,
    data: Vec<f32>,
    vertices: u32,
}

impl DebugLines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "debug3d camera layout",
            &[gpu::uniform_entry(0, wgpu::ShaderStages::VERTEX)],
        );
        let camera = gpu::uniform_buffer(device, "debug3d camera", MAT4_BYTES);
        let group = gpu::bind_group(
            device,
            "debug3d camera",
            &layout,
            &[camera.as_entire_binding()],
        );
        let make = |depth_stencil| {
            crate::output::line_pipeline(
                device,
                "debug3d",
                shaders::LINES3D,
                &layout,
                &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                depth_stencil,
            )
        };
        Self {
            pipeline: make(Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            })),
            overlay: make(None),
            camera,
            group,
            buffer: gpu::buffer(
                device,
                "debug3d lines",
                INITIAL_LINE_BYTES,
                wgpu::BufferUsages::VERTEX,
            ),
            data: Vec::new(),
            vertices: 0,
        }
    }

    /// 이번 프레임 선이 없다.
    pub(crate) fn clear(&mut self) {
        self.vertices = 0;
    }

    /// 정점 수.
    pub(crate) fn vertices(&self) -> u32 {
        self.vertices
    }

    /// 선(카메라 기준 시작·끝, 색)을 버퍼에 올린다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lines: &[(glam::Vec3, glam::Vec3, [f32; 4])],
        view_proj: &[[f32; 4]; 4],
    ) {
        self.data.clear();
        for (from, to, color) in lines {
            for point in [from, to] {
                self.data.extend_from_slice(&[point.x, point.y, point.z]);
                self.data.extend_from_slice(color);
            }
        }
        self.vertices = u32::try_from(self.data.len() / LINE3_FLOATS).unwrap_or(0);
        if self.vertices == 0 {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.data);
        if self.buffer.size() < bytes.len() as u64 {
            self.buffer = gpu::buffer(
                device,
                "debug3d lines",
                (bytes.len() as u64).next_power_of_two(),
                wgpu::BufferUsages::VERTEX,
            );
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(view_proj));
    }

    /// `main`에 그린다 (`depth`가 있으면 그 장면 깊이로 가린다).
    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        depth: Option<&wgpu::TextureView>,
    ) {
        if self.vertices == 0 {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug3d pass"),
            color_attachments: &[Some(gpu::color_attachment(main, wgpu::LoadOp::Load))],
            depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_pipeline(if depth.is_some() {
            &self.pipeline
        } else {
            &self.overlay
        });
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..self.vertices, 0..1);
    }
}
