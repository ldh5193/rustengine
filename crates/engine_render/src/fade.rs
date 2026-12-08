//! 화면 페이드: 메인 텍스처 전체에 색을 알파로 섞는다 (월드 위, 게임 UI 아래).

use crate::gpu;
use crate::renderer::alpha_target;
use crate::shaders;

pub(crate) struct Fade {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    color: Option<[f32; 4]>,
}

impl Fade {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "fade",
            &[gpu::uniform_entry(0, wgpu::ShaderStages::FRAGMENT)],
        );
        let uniform = gpu::uniform_for::<[f32; 4]>(device, "fade color");
        let group = gpu::bind_group(device, "fade", &layout, &[uniform.as_entire_binding()]);
        let module = gpu::shader(device, "fade", &[shaders::FULLSCREEN_VS, shaders::FADE]);
        let target = alpha_target();
        let pipeline =
            gpu::fullscreen_pipeline(device, "fade", &[&layout], &module, "fs_main", target);
        Self {
            pipeline,
            uniform,
            group,
            color: None,
        }
    }

    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, color: Option<[f32; 4]>) {
        self.color = color;
        if let Some(c) = color {
            queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&c));
        }
    }

    pub(crate) fn draws(&self) -> u32 {
        u32::from(self.color.is_some())
    }

    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        gpu::fullscreen_pass(
            encoder,
            "fade pass",
            target,
            wgpu::LoadOp::Load,
            &self.pipeline,
            &self.group,
            timestamps,
        );
    }
}
