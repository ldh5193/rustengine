//! 깊이 프리패스 텍스처와 화면 공간 주변광 차폐(SSAO) 패스.

use bytemuck::{Pod, Zeroable};

use super::shaders;
use crate::gpu::{self, DEPTH_FORMAT};

const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// 차폐 반지름 하한 (m).
const MIN_RADIUS: f32 = 0.01;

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
    ao_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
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
        let stage = wgpu::ShaderStages::FRAGMENT;
        let depth = wgpu::TextureSampleType::Depth;
        let ao_layout = gpu::layout(
            device,
            "ssao layout",
            &[gpu::uniform_entry(0, stage), gpu::texture_entry(1, depth)],
        );
        let blur_layout = gpu::layout(
            device,
            "ssao blur layout",
            &[
                gpu::uniform_entry(0, stage),
                gpu::texture_entry(1, depth),
                gpu::texture_entry(2, gpu::UNFILTERABLE),
            ],
        );
        let module = gpu::shader(
            device,
            "ssao",
            &[
                crate::shaders::FULLSCREEN_VS,
                shaders::DEPTH_POSITION,
                shaders::SSAO,
            ],
        );
        let pipeline = |entry: &str, layout: &wgpu::BindGroupLayout| {
            let target = gpu::color_target(AO_FORMAT, None);
            gpu::fullscreen_pipeline(device, entry, &[layout], &module, entry, target)
        };
        Self {
            ao_pipeline: pipeline("fs_ao", &ao_layout),
            blur_pipeline: pipeline("fs_blur", &blur_layout),
            uniform: gpu::uniform_for::<AoUniform>(device, "ssao"),
            ao_layout,
            blur_layout,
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
        let depth = gpu::target_view(device, "scene depth", size, DEPTH_FORMAT);
        let raw = gpu::target_view(device, "ssao raw", size, AO_FORMAT);
        let out = gpu::target_view(device, "ssao", size, AO_FORMAT);
        let uniform = self.uniform.as_entire_binding();
        let ao_group = gpu::bind_group(
            device,
            "ssao",
            &self.ao_layout,
            &[uniform.clone(), wgpu::BindingResource::TextureView(&depth)],
        );
        let blur_group = gpu::bind_group(
            device,
            "ssao blur",
            &self.blur_layout,
            &[
                uniform,
                wgpu::BindingResource::TextureView(&depth),
                wgpu::BindingResource::TextureView(&raw),
            ],
        );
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

    /// 프리패스 깊이의 크기 (만들어져 있으면).
    pub(crate) fn size(&self) -> Option<(u32, u32)> {
        self.targets.as_ref().map(|t| t.size)
    }

    /// PBR이 읽을 차폐 텍스처 (꺼져 있으면 1×1 흰색).
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        match &self.targets {
            Some(t) if self.on => &t.out,
            _ => &self.white,
        }
    }

    /// 이번 프레임 카메라 행렬과 차폐 반지름(m)·세기를 쓴다.
    pub(crate) fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_proj: [[f32; 4]; 4],
        inv_view_proj: [[f32; 4]; 4],
        radius: f32,
        intensity: f32,
    ) {
        if self.targets.is_none() {
            return;
        }
        let uniform = AoUniform {
            view_proj,
            inv_view_proj,
            params: [radius.max(MIN_RADIUS), intensity, 0.0, 0.0],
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
            let clear = wgpu::LoadOp::Clear(wgpu::Color::WHITE);
            gpu::fullscreen_pass(encoder, "ssao3d pass", target, clear, pipeline, group);
        }
    }
}
