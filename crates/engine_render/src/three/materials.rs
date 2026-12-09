//! 3D 머티리얼: 텍스처 다섯 장을 묶은 바인드 그룹을 열쇠별로 만들어 둔다.

use std::collections::HashMap;

use super::geometry::MaterialKey;
use crate::gpu;

/// 노멀 맵 자리 (기본값이 흰색이 아니라 평평한 노멀이다).
const NORMAL_SLOT: usize = 2;

/// 머티리얼 바인드 그룹 모음.
pub(crate) struct Materials {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    groups: HashMap<MaterialKey, wgpu::BindGroup>,
    generation: u64,
    flat_normal: wgpu::TextureView,
}

impl Materials {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let float = gpu::FILTERABLE;
        let layout = gpu::layout(
            device,
            "3d material layout",
            &[
                gpu::texture_entry(0, float),
                gpu::texture_entry(1, float),
                gpu::texture_entry(2, float),
                gpu::texture_entry(3, float),
                gpu::texture_entry(4, float),
                gpu::sampler_entry(5, wgpu::SamplerBindingType::Filtering),
            ],
        );
        Self {
            layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("3d material sampler"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            groups: HashMap::new(),
            generation: 0,
            flat_normal: gpu::solid_texture(device, queue, "flat normal", [128, 128, 255, 255]),
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// 반복·밉 샘플러 (하늘·프로브·데칼도 쓴다).
    pub(crate) fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    pub(crate) fn get(&self, key: &MaterialKey) -> Option<&wgpu::BindGroup> {
        self.groups.get(key)
    }

    /// 만들어 둔 바인드 그룹 수.
    pub(crate) fn len(&self) -> usize {
        self.groups.len()
    }

    /// `keys`의 바인드 그룹을 만든다 (`generation`이 바뀌면 = 텍스처를 다시 올렸으면 비운다).
    pub(crate) fn prepare<'a>(
        &mut self,
        device: &wgpu::Device,
        generation: u64,
        keys: impl Iterator<Item = MaterialKey>,
        view: impl Fn(u64) -> Option<&'a wgpu::TextureView>,
        white: &wgpu::TextureView,
    ) {
        if generation != self.generation {
            self.groups.clear();
            self.generation = generation;
        }
        for key in keys {
            if self.groups.contains_key(&key) {
                continue;
            }
            let pick = |slot: usize| {
                let fallback = if slot == NORMAL_SLOT {
                    &self.flat_normal
                } else {
                    white
                };
                match key[slot] {
                    0 => fallback,
                    image => view(image).unwrap_or(fallback),
                }
            };
            let mut resources: Vec<wgpu::BindingResource<'_>> = (0..key.len())
                .map(|slot| wgpu::BindingResource::TextureView(pick(slot)))
                .collect();
            resources.push(wgpu::BindingResource::Sampler(&self.sampler));
            let group = gpu::bind_group(device, "3d material", &self.layout, &resources);
            self.groups.insert(key, group);
        }
    }
}
