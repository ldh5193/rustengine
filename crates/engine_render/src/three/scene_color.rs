//! 장면 색 복사본: 화면 공간 반사가 읽는 지난 프레임 색(과 그때의 카메라), 물 굴절이 읽는 이번 프레임 불투명 색.

use glam::{DVec3, Mat4};

use super::frame::FrameUniform;
use crate::gpu::{self, DEPTH_FORMAT};
use crate::three::HDR_FORMAT;

/// 한 프레임의 카메라: 흔들지 않은 투영 × 시점, 월드 위치, 노출.
type Camera = (Mat4, DVec3, f32);

/// 복사 대상 하나: 텍스처, 뷰, 크기.
type Target = (wgpu::Texture, wgpu::TextureView, (u32, u32));

fn target(device: &wgpu::Device, label: &str, size: (u32, u32)) -> Target {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let texture = gpu::texture(device, label, size, 1, HDR_FORMAT, usage);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view, size)
}

fn copy(encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, to: &Target) {
    encoder.copy_texture_to_texture(
        from.as_image_copy(),
        to.0.as_image_copy(),
        wgpu::Extent3d {
            width: to.2.0,
            height: to.2.1,
            depth_or_array_layers: 1,
        },
    );
}

/// 지난 프레임 장면 색(과 그 프레임의 카메라), 이번 프레임 불투명 색.
pub(crate) struct SceneColor {
    target: Option<Target>,
    /// 반투명을 그리기 전의 색 (굴절하는 물이 있을 때만 있다)
    opaque: Option<Target>,
    none: wgpu::TextureView,
    no_depth: wgpu::TextureView,
    /// 이번 프레임에 쓴다
    on: bool,
    /// 이번 프레임 끝에 복사한다
    copying: bool,
    /// 텍스처에 지난 프레임이 들어 있다
    valid: bool,
    previous: Option<Camera>,
    pending: Option<Camera>,
    /// 텍스처를 새로 만든 횟수 (묶음을 다시 만들지 정한다)
    generation: u32,
}

impl SceneColor {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING;
        let no_depth = gpu::texture(device, "scene depth none", (1, 1), 1, DEPTH_FORMAT, usage)
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            target: None,
            opaque: None,
            none: gpu::solid_texture(device, queue, "scene color none", [0; 4]),
            no_depth,
            on: false,
            copying: false,
            valid: false,
            previous: None,
            pending: None,
            generation: 0,
        }
    }

    /// 프레임 값에 지난 프레임 카메라를 넣고 이번 프레임 카메라를 기억한다 (투영을 흔들기 전에).
    /// `on` = 이번 프레임에 반사가 지난 프레임 색을 읽는다, `reflections` = 화면 공간 반사 세기.
    pub(crate) fn begin(
        &mut self,
        on: bool,
        eye: DVec3,
        size: (u32, u32),
        reflections: f32,
        uniform: &mut FrameUniform,
    ) {
        let copied = std::mem::take(&mut self.copying);
        self.valid = copied && on;
        self.previous = self.pending.take().filter(|_| self.valid);
        self.on = on;
        if !on {
            return;
        }
        let sized = self.target.as_ref().is_some_and(|t| t.2 == size);
        if let (true, Some((view_proj, at, exposure))) = (sized, self.previous) {
            let moved = Mat4::from_translation((eye - at).as_vec3());
            uniform.prev_view_proj = (view_proj * moved).to_cols_array_2d();
            uniform.scene_params = [1.0, 1.0 / exposure.max(1e-12), reflections.max(0.0), 0.0];
        }
        self.pending = Some((
            Mat4::from_cols_array_2d(&uniform.view_proj),
            eye,
            uniform.params[0],
        ));
    }

    /// 화면 크기의 텍스처를 준비한다 (꺼져 있으면 버린다). `refracting` = 굴절하는 물이 있다.
    pub(crate) fn ensure(&mut self, device: &wgpu::Device, size: (u32, u32), refracting: bool) {
        if !refracting {
            self.opaque = None;
        } else if self.opaque.as_ref().is_none_or(|t| t.2 != size) {
            self.opaque = Some(target(device, "opaque color", size));
        }
        if !self.on {
            if self.target.take().is_some() {
                self.generation += 1;
            }
            return;
        }
        if self.target.as_ref().is_none_or(|t| t.2 != size) {
            self.target = Some(target(device, "scene color", size));
            self.generation += 1;
        }
        self.copying = true;
    }

    /// 굴절이 읽는 이번 프레임 불투명 색 (없으면 1×1 검정).
    pub(crate) fn opaque(&self) -> &wgpu::TextureView {
        self.opaque.as_ref().map_or(&self.none, |t| &t.1)
    }

    /// 이번 프레임에 불투명 색을 복사한다 (불투명과 반투명 패스를 나눠야 한다).
    pub(crate) fn refracting(&self) -> bool {
        self.opaque.is_some()
    }

    /// 불투명(·데칼)까지 그린 HDR 색을 굴절이 읽도록 복사한다.
    pub(crate) fn copy_opaque(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::Texture) {
        if let Some(to) = &self.opaque {
            copy(encoder, hdr, to);
        }
    }

    /// 표면 셰이더가 읽는 지난 프레임 장면 색 (없으면 1×1 검정).
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        self.target.as_ref().map_or(&self.none, |t| &t.1)
    }

    /// 깊이 프리패스가 없을 때 묶는 빈 깊이.
    pub(crate) fn no_depth(&self) -> &wgpu::TextureView {
        &self.no_depth
    }

    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// 그리기 수 (복사 한 번, 꺼져 있으면 0).
    pub(crate) fn draws(&self) -> u32 {
        u32::from(self.copying && self.target.is_some())
    }

    /// 다 그린 HDR 색을 다음 프레임이 읽도록 복사한다.
    pub(crate) fn copy(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::Texture) {
        if let Some(to) = self.target.as_ref().filter(|_| self.copying) {
            copy(encoder, hdr, to);
        }
    }

    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> Option<String> {
        self.target.as_ref().map(|(_, _, (w, h))| {
            format!(
                "Rgba16Float {w}×{h} (지난 프레임, {})",
                if self.valid {
                    "읽는 중"
                } else {
                    "채우는 중"
                }
            )
        })
    }
}
