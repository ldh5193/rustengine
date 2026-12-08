//! 데칼 패스: 불투명 물체 뒤, 반투명 앞에서 상자마다 이미지를 표면에 투영한다 (깊이 프리패스 사용).

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use crate::extract::Decal3dData;
use crate::shaders;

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
    let source = format!(
        "{}{}{}",
        shaders::FRAME3D,
        shaders::PBR_LIGHT,
        shaders::DECAL
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("decal3d"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("decal3d"),
        bind_group_layouts: &[Some(layouts[0]), Some(layouts[1]), Some(layouts[2])],
        immediate_size: 0,
    });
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
            targets: &[Some(wgpu::ColorTargetState {
                format: crate::render3d::HDR_FORMAT,
                blend: Some(wgpu::BlendState {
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
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Decals {
    pub(crate) fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> Self {
        let fragment = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let data_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("decal3d data"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fragment,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("decal3d image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline = pipeline(device, [frame_layout, &data_layout, &image_layout], 1);
        Self {
            data_layout,
            image_layout,
            pipeline,
            samples: 1,
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("decal3d"),
                size: 160 * 16,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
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

    /// 이번 프레임 데칼을 버퍼에 쓴다. `depth` = 깊이 프리패스.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (decals, depth): (&[Decal3dData], Option<&wgpu::TextureView>),
        (frame_layout, samples): (&wgpu::BindGroupLayout, u32),
    ) {
        self.list.clear();
        self.data_group = None;
        let Some(depth) = depth.filter(|_| !decals.is_empty()) else {
            return;
        };
        if samples != self.samples {
            self.pipeline = pipeline(
                device,
                [frame_layout, &self.data_layout, &self.image_layout],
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
            self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("decal3d"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        self.data_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("decal3d data"),
            layout: &self.data_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
            ],
        }));
        self.list = decals.iter().map(|d| d.image).collect();
    }

    /// 이미지 바인드 그룹 (`generation`이 바뀌면 = 텍스처를 다시 올렸으면 비운다).
    pub(crate) fn prepare_images<'a>(
        &mut self,
        device: &wgpu::Device,
        (generation, sampler): (u64, &wgpu::Sampler),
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
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("decal3d image"),
                layout: &self.image_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(texture),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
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
        frame_group: &wgpu::BindGroup,
    ) {
        let Some(data) = &self.data_group else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("decal3d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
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
