//! 시간 안티에일리어싱 (TAA): 투영 흔들기와 이전 프레임 결과 섞기 패스.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};

use super::shaders;
use crate::gpu;
use crate::three::HDR_FORMAT;

/// 섞을 때 지금 프레임 색의 비율.
const CURRENT_WEIGHT: f32 = 0.1;
/// 이력이 지금 색보다 클 때(키울 때) 표본이 픽셀 한가운데에 떨어진 경우의 지금 색 비율.
const UPSCALE_WEIGHT: f32 = 0.25;
/// 흔들기 주기 (프레임).
const JITTER_PERIOD: u32 = 8;
/// 모으면서 키울 때의 흔들기 주기 (이력 픽셀마다 표본이 여러 번 떨어지도록 길게).
const UPSCALE_PERIOD: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TaaUniform {
    inv_view_proj: [[f32; 4]; 4],
    prev_view_proj: [[f32; 4]; 4],
    params: [f32; 4],
    /// xy = 지금 색 크기, zw = 이력 크기
    sizes: [f32; 4],
    /// xy = 이번 프레임 흔들기 (지금 색 텍셀 단위)
    jitter: [f32; 4],
}

/// Halton 수열 (밑 `base`, `index`번째, 0..1).
fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0;
    let mut r = 0.0;
    #[expect(
        clippy::cast_precision_loss,
        reason = "수열 번호는 흔들기 주기 이하라 f32로 정확히 표현된다"
    )]
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// `frame`번째 흔들기 (NDC 단위, `period`프레임 주기).
#[must_use]
pub(crate) fn jitter(frame: u32, (width, height): (u32, u32), period: u32) -> (f32, f32) {
    let i = frame % period + 1;
    #[expect(
        clippy::cast_precision_loss,
        reason = "화면 픽셀 수는 f32로 정확히 표현된다"
    )]
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    (
        (halton(i, 2) - 0.5) * 2.0 / w,
        (halton(i, 3) - 0.5) * 2.0 / h,
    )
}

/// 이력 텍스처 둘(번갈아 씀)과 그 뷰.
struct History {
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    size: (u32, u32),
}

/// TAA 이력과 섞기 패스.
pub(crate) struct Taa {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    history: Option<History>,
    /// `groups[i]` = 이력 `i`에 쓸 때 묶는 그룹 (다른 쪽 이력을 읽는다)
    groups: Option<[wgpu::BindGroup; 2]>,
    /// 이번 프레임에 섞기 패스를 그린다
    drawing: bool,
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
    /// 이번 프레임 흔들기 (NDC)
    shake: (f32, f32),
}

impl Taa {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "taa3d layout",
            &[
                gpu::uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                gpu::texture_entry(1, gpu::FILTERABLE),
                gpu::texture_entry(2, gpu::FILTERABLE),
                gpu::texture_entry(3, wgpu::TextureSampleType::Depth),
                gpu::sampler_entry(4, wgpu::SamplerBindingType::Filtering),
            ],
        );
        let module = gpu::shader(
            device,
            "taa3d",
            &[
                crate::shaders::FULLSCREEN_VS,
                shaders::DEPTH_POSITION,
                shaders::TAA,
            ],
        );
        let target = gpu::color_target(HDR_FORMAT, None);
        Self {
            pipeline: gpu::fullscreen_pipeline(
                device,
                "taa3d",
                &[&layout],
                &module,
                "fs_main",
                target,
            ),
            layout,
            uniform: gpu::uniform_for::<TaaUniform>(device, "taa3d"),
            sampler: gpu::linear_sampler(device, "taa3d"),
            history: None,
            groups: None,
            drawing: false,
            current: 0,
            valid: false,
            on: false,
            pending: None,
            previous: None,
            frame: 0,
            shake: (0.0, 0.0),
        }
    }

    /// 켜져 있으면 투영(`view_proj`·`inv_view_proj`)을 흔들고 흔들지 않은 것을 기억한다 (`upscale` = 이력이 그리는 크기보다 크다).
    pub(crate) fn jitter(
        &mut self,
        on: bool,
        eye: DVec3,
        view_proj: &mut [[f32; 4]; 4],
        inv_view_proj: &mut [[f32; 4]; 4],
        size: (u32, u32),
        upscale: bool,
    ) {
        if !on {
            self.on = false;
            self.valid = false;
            self.previous = None;
            self.pending = None;
            return;
        }
        let plain = Mat4::from_cols_array_2d(view_proj);
        let period = if upscale {
            UPSCALE_PERIOD
        } else {
            JITTER_PERIOD
        };
        let (dx, dy) = jitter(self.frame, size, period);
        self.frame = self.frame.wrapping_add(1);
        self.shake = (dx, dy);
        let shaken = Mat4::from_translation(Vec3::new(dx, dy, 0.0)) * plain;
        *view_proj = shaken.to_cols_array_2d();
        *inv_view_proj = shaken.inverse().to_cols_array_2d();
        self.pending = Some((plain, eye));
        self.on = true;
    }

    /// `hdr`·깊이 프리패스 텍스처가 새로 만들어졌으면 부른다 (바인드 그룹을 다시 만든다).
    pub(crate) fn reset(&mut self) {
        self.groups = None;
    }

    fn history(device: &wgpu::Device, size: (u32, u32)) -> History {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let textures = ["taa3d history a", "taa3d history b"]
            .map(|label| gpu::texture(device, label, size, 1, HDR_FORMAT, usage));
        let views =
            [0, 1].map(|i: usize| textures[i].create_view(&wgpu::TextureViewDescriptor::default()));
        History {
            textures,
            views,
            size,
        }
    }

    fn groups(
        &self,
        device: &wgpu::Device,
        history: &History,
        hdr: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) -> [wgpu::BindGroup; 2] {
        [1, 0].map(|read: usize| {
            gpu::bind_group(
                device,
                "taa3d",
                &self.layout,
                &[
                    self.uniform.as_entire_binding(),
                    wgpu::BindingResource::TextureView(hdr),
                    wgpu::BindingResource::TextureView(&history.views[read]),
                    wgpu::BindingResource::TextureView(depth),
                    wgpu::BindingResource::Sampler(&self.sampler),
                ],
            )
        })
    }

    /// 이력 텍스처와 이번 프레임 값을 맞춘다. `hdr` = 섞을 지금 색, `depth` = 깊이 프리패스, `size` = 지금 색 크기, `history` = 이력 크기 (더 크면 모으면서 키운다).
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (hdr, depth): (&wgpu::TextureView, &wgpu::TextureView),
        inv_view_proj: [[f32; 4]; 4],
        (size, history): ((u32, u32), (u32, u32)),
    ) {
        if std::mem::take(&mut self.drawing) {
            self.current = 1 - self.current;
            self.valid = true;
        }
        let Some((plain, eye)) = self.pending.take().filter(|_| self.on) else {
            return;
        };
        if self.history.as_ref().is_none_or(|h| h.size != history) {
            self.history = Some(Self::history(device, history));
            self.groups = None;
            self.valid = false;
        }
        if let (None, Some(history)) = (&self.groups, &self.history) {
            self.groups = Some(self.groups(device, history, hdr, depth));
        }
        let previous = self.previous.replace((plain, eye));
        let prev_view_proj = previous.map_or(plain, |(m, at)| {
            m * Mat4::from_translation((eye - at).as_vec3())
        });
        let usable = self.valid && previous.is_some();
        #[expect(
            clippy::cast_precision_loss,
            reason = "화면 픽셀 수는 f32로 정확히 표현된다"
        )]
        let uniform = TaaUniform {
            inv_view_proj,
            prev_view_proj: prev_view_proj.to_cols_array_2d(),
            params: [
                CURRENT_WEIGHT,
                if usable { 1.0 } else { 0.0 },
                if history == size { 0.0 } else { 1.0 },
                UPSCALE_WEIGHT,
            ],
            sizes: [size.0, size.1, history.0, history.1].map(|v| v as f32),
            jitter: [
                self.shake.0 * 0.5 * size.0 as f32,
                -self.shake.1 * 0.5 * size.1 as f32,
                0.0,
                0.0,
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.drawing = true;
    }

    /// 그리기 수 (섞기 + 복사).
    pub(crate) fn draws(&self) -> u32 {
        if self.drawing { 2 } else { 0 }
    }

    /// 섞은 결과를 이력에 쓰고 이력과 같은 크기의 HDR 텍스처(`hdr`)로 복사한다.
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::Texture) {
        let (Some(history), Some(groups), true) = (&self.history, &self.groups, self.drawing)
        else {
            return;
        };
        gpu::fullscreen_pass(
            encoder,
            "taa3d pass",
            &history.views[self.current],
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            &self.pipeline,
            &groups[self.current],
        );
        encoder.copy_texture_to_texture(
            history.textures[self.current].as_image_copy(),
            hdr.as_image_copy(),
            wgpu::Extent3d {
                width: history.size.0,
                height: history.size.1,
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
        let offsets: Vec<(f32, f32)> = (0..8).map(|i| jitter(i, (100, 50), 8)).collect();
        assert!(
            offsets
                .iter()
                .all(|(x, y)| x.abs() <= 0.01 && y.abs() <= 0.02),
            "픽셀 하나 안"
        );
        assert!(offsets.iter().any(|o| o.0 > 0.0) && offsets.iter().any(|o| o.0 < 0.0));
        assert_eq!(
            jitter(3, (100, 50), 8),
            jitter(11, (100, 50), 8),
            "8프레임 주기"
        );
    }
}
