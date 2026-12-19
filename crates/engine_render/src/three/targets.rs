//! 3D 렌더 대상: HDR 색(해상된 것 + MSAA), 장면 깊이.

use crate::gpu::{self, DEPTH_FORMAT};

/// 3D 장면 색 형식 (선형 HDR).
pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// `ensure`가 다시 만든 것.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Changed {
    /// MSAA 표본 수가 바뀌었다
    pub samples: bool,
    /// 색·깊이 텍스처를 새로 만들었다
    pub views: bool,
}

struct Views {
    texture: wgpu::Texture,
    hdr: wgpu::TextureView,
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
    size: (u32, u32),
}

/// HDR 색과 깊이 (화면 크기·표본 수에 맞춘다).
pub(crate) struct Targets {
    samples: u32,
    views: Option<Views>,
    upscaled: Option<Upscaled>,
}

/// 화면 크기로 키운 HDR 색.
struct Upscaled {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl Targets {
    pub(crate) fn new() -> Self {
        Self {
            samples: 1,
            views: None,
            upscaled: None,
        }
    }

    /// 화면 크기로 키운 HDR 색을 `size`에 맞춘다 (`None`이면 없앤다). 반환: 바뀌었는지.
    pub(crate) fn ensure_upscaled(
        &mut self,
        device: &wgpu::Device,
        size: Option<(u32, u32)>,
    ) -> bool {
        if self.upscaled.as_ref().map(|u| u.size) == size {
            return false;
        }
        self.upscaled = size.map(|size| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST;
            let texture = gpu::texture(device, "hdr upscaled", size, 1, HDR_FORMAT, usage);
            Upscaled {
                view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
                texture,
                size,
            }
        });
        true
    }

    /// 후처리가 읽는 HDR 색과 그 크기: 키운 색이 있으면 그것, 없으면 해상된 색.
    pub(crate) fn post(&self) -> Option<(&wgpu::TextureView, (u32, u32))> {
        match &self.upscaled {
            Some(u) => Some((&u.view, u.size)),
            None => self.views.as_ref().map(|v| (&v.hdr, v.size)),
        }
    }

    /// TAA 결과를 복사해 넣을 텍스처: 키운 색이 있으면 그것, 없으면 해상된 색.
    pub(crate) fn resolved(&self) -> Option<&wgpu::Texture> {
        match &self.upscaled {
            Some(u) => Some(&u.texture),
            None => self.texture(),
        }
    }

    /// 화면 크기·표본 수에 맞는 텍스처를 준비한다.
    pub(crate) fn ensure(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        samples: u32,
    ) -> Changed {
        let mut changed = Changed {
            samples: false,
            views: false,
        };
        if samples != self.samples {
            self.samples = samples;
            self.views = None;
            changed.samples = true;
        }
        if self.views.as_ref().is_some_and(|v| v.size == size) {
            return changed;
        }
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let view = |label, format, sample_count| {
            gpu::texture(device, label, size, sample_count, format, attachment)
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let hdr_usage = attachment
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC;
        let texture = gpu::texture(device, "hdr color", size, 1, HDR_FORMAT, hdr_usage);
        self.views = Some(Views {
            hdr: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            texture,
            msaa: (samples > 1).then(|| view("hdr msaa", HDR_FORMAT, samples)),
            depth: view("depth", DEPTH_FORMAT, samples),
            size,
        });
        changed.views = true;
        changed
    }

    /// MSAA 표본 수.
    pub(crate) fn samples(&self) -> u32 {
        self.samples
    }

    /// 해상된 HDR 색.
    pub(crate) fn hdr(&self) -> Option<&wgpu::TextureView> {
        self.views.as_ref().map(|v| &v.hdr)
    }

    /// 해상된 HDR 색 텍스처 (복사 대상).
    pub(crate) fn texture(&self) -> Option<&wgpu::Texture> {
        self.views.as_ref().map(|v| &v.texture)
    }

    /// 장면 깊이 (MSAA면 여러 표본).
    pub(crate) fn depth(&self) -> Option<&wgpu::TextureView> {
        self.views.as_ref().map(|v| &v.depth)
    }

    /// MSAA 색 (표본 1개면 `None`).
    pub(crate) fn msaa(&self) -> Option<&wgpu::TextureView> {
        self.views.as_ref().and_then(|v| v.msaa.as_ref())
    }

    /// 색 패스가 그리는 곳: MSAA 색, 없으면 해상된 색.
    pub(crate) fn color(&self) -> Option<&wgpu::TextureView> {
        self.msaa().or(self.hdr())
    }

    pub(crate) fn size(&self) -> Option<(u32, u32)> {
        self.views.as_ref().map(|v| v.size)
    }
}
