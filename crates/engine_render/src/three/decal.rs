//! 데칼 패스: 불투명 물체 위에 상자마다 이미지를 투영한다.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use super::shaders;
use crate::gpu;
use crate::three::HDR_FORMAT;
use crate::three::extract::Decal3dData;

/// 처음 만드는 버퍼에 들어가는 데칼 수.
const INITIAL_DECALS: u64 = 16;
/// 색은 알파로 섞고 대상의 알파는 그대로 둔다.
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalUniform {
    model: [[f32; 4]; 4],
    inv_model: [[f32; 4]; 4],
    color: [f32; 4],
    params: [f32; 4],
}

/// 데칼 파이프라인·버퍼·이미지 바인드 그룹.
pub(crate) struct Decals {
    frame_layout: wgpu::BindGroupLayout,
    data_layout: wgpu::BindGroupLayout,
    image_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    samples: u32,
    buffer: wgpu::Buffer,
    data_group: Option<wgpu::BindGroup>,
    images: HashMap<u64, wgpu::BindGroup>,
    generation: u64,
    /// 이번 프레임 데칼마다 이미지 번호
    list: Vec<u64>,
}

fn pipeline(
    device: &wgpu::Device,
    layouts: [&wgpu::BindGroupLayout; 3],
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(
        device,
        "decal3d",
        &[
            shaders::FRAME3D,
            shaders::PBR_LIGHT,
            shaders::DEPTH_POSITION,
            shaders::DECAL,
        ],
    );
    let layout = gpu::pipeline_layout(device, "decal3d", &layouts);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("decal3d"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        // 뒷면을 그려 카메라가 상자 안에 있어도 보인다.
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Front),
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(HDR_FORMAT, Some(BLEND)))],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Decals {
    pub(crate) fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> Self {
        let data_layout = gpu::layout(
            device,
            "decal3d data",
            &[
                gpu::storage_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, true),
                gpu::texture_entry(1, wgpu::TextureSampleType::Depth),
            ],
        );
        let image_layout = gpu::texture_layout(device, "decal3d image");
        let pipeline = pipeline(device, [frame_layout, &data_layout, &image_layout], 1);
        Self {
            frame_layout: frame_layout.clone(),
            data_layout,
            image_layout,
            pipeline,
            samples: 1,
            buffer: gpu::buffer(
                device,
                "decal3d",
                std::mem::size_of::<DecalUniform>() as u64 * INITIAL_DECALS,
                wgpu::BufferUsages::STORAGE,
            ),
            data_group: None,
            images: HashMap::new(),
            generation: 0,
            list: Vec::new(),
        }
    }

    /// 데칼 수.
    pub(crate) fn count(&self) -> u32 {
        u32::try_from(self.list.len()).unwrap_or(u32::MAX)
    }

    /// 이번 프레임 데칼을 버퍼에 쓴다. `depth` = 깊이 프리패스, `samples` = 그릴 대상의 MSAA 표본 수.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        decals: &[Decal3dData],
        depth: Option<&wgpu::TextureView>,
        samples: u32,
    ) {
        self.list.clear();
        self.data_group = None;
        let Some(depth) = depth.filter(|_| !decals.is_empty()) else {
            return;
        };
        if samples != self.samples {
            self.pipeline = pipeline(
                device,
                [&self.frame_layout, &self.data_layout, &self.image_layout],
                samples,
            );
            self.samples = samples;
        }
        let data: Vec<DecalUniform> = decals
            .iter()
            .map(|d| DecalUniform {
                model: d.model.to_cols_array_2d(),
                inv_model: d.model.inverse().to_cols_array_2d(),
                color: d.color,
                params: [d.params[0], d.params[1], 0.0, 0.0],
            })
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        if self.buffer.size() < bytes.len() as u64 {
            self.buffer = gpu::buffer(
                device,
                "decal3d",
                (bytes.len() as u64).next_power_of_two(),
                wgpu::BufferUsages::STORAGE,
            );
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        self.data_group = Some(gpu::bind_group(
            device,
            "decal3d data",
            &self.data_layout,
            &[
                self.buffer.as_entire_binding(),
                wgpu::BindingResource::TextureView(depth),
            ],
        ));
        self.list.extend(decals.iter().map(|d| d.image));
    }

    /// 이미지 바인드 그룹 (`generation`이 바뀌면 = 텍스처를 다시 올렸으면 비운다).
    pub(crate) fn prepare_images<'a>(
        &mut self,
        device: &wgpu::Device,
        generation: u64,
        sampler: &wgpu::Sampler,
        view: impl Fn(u64) -> Option<&'a wgpu::TextureView>,
        white: &wgpu::TextureView,
    ) {
        if generation != self.generation {
            self.images.clear();
            self.generation = generation;
        }
        for key in &self.list {
            if self.images.contains_key(key) {
                continue;
            }
            let texture = if *key == 0 {
                white
            } else {
                view(*key).unwrap_or(white)
            };
            let group = gpu::bind_group(
                device,
                "decal3d image",
                &self.image_layout,
                &[
                    wgpu::BindingResource::TextureView(texture),
                    wgpu::BindingResource::Sampler(sampler),
                ],
            );
            self.images.insert(*key, group);
        }
    }

    /// 이번 프레임 데칼 이미지 번호들.
    pub(crate) fn image_keys(&self) -> &[u64] {
        &self.list
    }

    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        resolve: Option<&wgpu::TextureView>,
        frame_group: &wgpu::BindGroup,
    ) {
        let Some(data) = &self.data_group else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("decal3d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                resolve_target: resolve,
                ..gpu::color_attachment(target, wgpu::LoadOp::Load)
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_group, &[]);
        pass.set_bind_group(1, data, &[]);
        for (i, key) in (0u32..).zip(&self.list) {
            let Some(image) = self.images.get(key) else {
                continue;
            };
            pass.set_bind_group(2, image, &[]);
            pass.draw(0..36, i..i + 1);
        }
    }
}
