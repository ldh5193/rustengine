//! 이미지 에셋의 GPU 텍스처: 처음 쓰이거나 버전이 바뀌면 올린다 (2D 스프라이트와 3D 머티리얼이 함께 쓴다).

use std::collections::HashMap;

use engine_asset::{AssetId, Assets, Filter, Image};

use crate::gpu;

/// GPU에 올린 이미지 하나.
pub(crate) struct GpuTexture {
    pub bind_group: wgpu::BindGroup,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub linear: bool,
}

/// 이미지 번호 → GPU 텍스처.
pub(crate) struct Textures {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    linear_sampler: wgpu::Sampler,
    white: GpuTexture,
    /// 이미지 번호 → (GPU 텍스처, 올린 버전)
    map: HashMap<u64, (GpuTexture, u32)>,
    /// 텍스처를 다시 올린 횟수 (3D 머티리얼 바인드 그룹을 새로 만들 때)
    generation: u64,
}

impl Textures {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layout = gpu::texture_layout(device, "sprite texture layout");
        let sampler = sprite_sampler(device);
        Self {
            white: upload_texture(device, queue, &layout, &sampler, (1, 1), true, &[255; 4]),
            layout,
            sampler,
            linear_sampler: gpu::linear_sampler(device, "linear sampler"),
            map: HashMap::new(),
            generation: 0,
        }
    }

    /// 텍스처 + 샘플러 묶음의 레이아웃.
    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// 가장 가까운 텍셀을 읽는 샘플러.
    pub(crate) fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// 선형 보간 샘플러.
    pub(crate) fn linear_sampler(&self) -> &wgpu::Sampler {
        &self.linear_sampler
    }

    /// 흰색 1×1 텍스처.
    pub(crate) fn white(&self) -> &GpuTexture {
        &self.white
    }

    /// 텍스처를 다시 올린 횟수.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 올라가 있는 텍스처 (0번이거나 없으면 흰색).
    pub(crate) fn get(&self, key: u64) -> &GpuTexture {
        if key == 0 {
            &self.white
        } else {
            self.map.get(&key).map_or(&self.white, |(t, _)| t)
        }
    }

    /// 올라가 있는 텍스처의 뷰 (없으면 `None`).
    pub(crate) fn view(&self, key: u64) -> Option<&wgpu::TextureView> {
        self.map.get(&key).map(|(t, _)| &t.view)
    }

    /// 이미지를 (처음이거나 버전이 바뀌었으면) 올리고 돌려준다. 0번 = 흰색, 에셋이 없으면 `None`.
    pub(crate) fn ensure(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: u64,
        images: &Assets<Image>,
    ) -> Option<&GpuTexture> {
        if key == 0 {
            return Some(&self.white);
        }
        let image = images.get(AssetId(key))?;
        let stale = self.map.get(&key).is_none_or(|(_, v)| *v != image.version);
        if stale {
            let sampler = match image.settings.filter {
                Filter::Nearest => &self.sampler,
                Filter::Linear => &self.linear_sampler,
            };
            let mut texture = upload_texture(
                device,
                queue,
                &self.layout,
                sampler,
                (image.width, image.height),
                image.settings.srgb,
                &image.rgba,
            );
            texture.linear = image.settings.filter == Filter::Linear;
            self.map.insert(key, (texture, image.version));
            self.generation += 1;
        }
        self.map.get(&key).map(|(t, _)| t)
    }
}

fn sprite_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sprite sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    (width, height): (u32, u32),
    srgb: bool,
    rgba: &[u8],
) -> GpuTexture {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let size = (width, height);
    let texture = gpu::texture(device, "sprite image", size, 1, gpu::rgba8(srgb), usage);
    gpu::write_rgba8(queue, &texture, 0, size, rgba);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = gpu::bind_group(
        device,
        "sprite image",
        layout,
        &[
            wgpu::BindingResource::TextureView(&view),
            wgpu::BindingResource::Sampler(sampler),
        ],
    );
    GpuTexture {
        bind_group,
        view,
        width,
        height,
        linear: false,
    }
}
