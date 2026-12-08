//! 물 표면과 체적 안개: 물은 반투명 패스 안에서 그리는 물결 평면, 체적 안개는 해 그림자를 따라 빛이 흩어지는 양을 화면에 더한다.

use bytemuck::{Pod, Zeroable};

use crate::extract::{Volumetric3dData, Water3dData};
use crate::render3d::HDR_FORMAT;
use crate::{gpu, shaders};

/// 처음 잡아 두는 물 개수.
const INITIAL_WATERS: u64 = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaterUniform {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    /// 물결 세기, 파장 (m), 빠르기, 물가 옅어짐 깊이 (m)
    waves: [f32; 4],
    /// 시간 (초), 물결 기준 x·z (카메라 월드 위치의 소수 부분)
    clock: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VolumetricUniform {
    /// 세기, 거리 (m), 치우침 (g), 0
    params: [f32; 4],
}

/// 물과 체적 안개.
pub(crate) struct WaterFog {
    pub water: Water,
    pub fog: Volumetric,
}

impl WaterFog {
    pub(crate) fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> Self {
        Self {
            water: Water::new(device),
            fog: Volumetric::new(device, frame_layout),
        }
    }
}

/// 물 파이프라인과 버퍼.
pub(crate) struct Water {
    layout: wgpu::BindGroupLayout,
    pipeline: Option<(wgpu::RenderPipeline, u32)>,
    buffer: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
    count: u32,
}

impl Water {
    fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "water3d",
            &[
                gpu::storage_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, true),
                gpu::texture_entry(1, wgpu::TextureSampleType::Depth),
            ],
        );
        Self {
            layout,
            pipeline: None,
            buffer: gpu::buffer(
                device,
                "water3d",
                std::mem::size_of::<WaterUniform>() as u64 * INITIAL_WATERS,
                wgpu::BufferUsages::STORAGE,
            ),
            group: None,
            count: 0,
        }
    }

    /// 물 개수.
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    /// 이번 프레임 물을 버퍼에 쓴다. `depth` = 깊이 프리패스 (물가 옅어짐).
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        waters: &[Water3dData],
        depth: Option<&wgpu::TextureView>,
        target: &WaterTarget<'_>,
    ) {
        self.count = 0;
        self.group = None;
        let Some(depth) = depth.filter(|_| !waters.is_empty()) else {
            return;
        };
        if self
            .pipeline
            .as_ref()
            .is_none_or(|(_, s)| *s != target.samples)
        {
            self.pipeline = Some((
                water_pipeline(device, &[target.frame_layout, &self.layout], target.samples),
                target.samples,
            ));
        }
        let data: Vec<WaterUniform> = waters
            .iter()
            .map(|w| WaterUniform {
                model: w.model.to_cols_array_2d(),
                color: w.color,
                waves: w.waves,
                clock: [target.time, target.anchor.0, target.anchor.1, 0.0],
            })
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        gpu::ensure_capacity(
            device,
            &mut self.buffer,
            bytes.len(),
            "water3d",
            wgpu::BufferUsages::STORAGE,
        );
        queue.write_buffer(&self.buffer, 0, bytes);
        self.group = Some(gpu::bind_group(
            device,
            "water3d",
            &self.layout,
            &[
                self.buffer.as_entire_binding(),
                wgpu::BindingResource::TextureView(depth),
            ],
        ));
        self.count = u32::try_from(waters.len()).unwrap_or(u32::MAX);
    }

    /// 반투명 패스 안에서 그린다 (깊이 검사, 깊이는 쓰지 않음).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_group: &wgpu::BindGroup) {
        let (Some((pipeline, _)), Some(group)) = (&self.pipeline, &self.group) else {
            return;
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, frame_group, &[]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..6, 0..self.count);
    }
}

/// 물을 그릴 대상의 설정.
pub(crate) struct WaterTarget<'a> {
    pub frame_layout: &'a wgpu::BindGroupLayout,
    pub samples: u32,
    /// 지난 시간 (초)
    pub time: f32,
    /// 물결 기준 x·z
    pub anchor: (f32, f32),
}

fn water_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    samples: u32,
) -> wgpu::RenderPipeline {
    let module = gpu::shader(
        device,
        "water3d",
        &[shaders::FRAME3D, shaders::PBR_LIGHT, shaders::WATER],
    );
    let layout = gpu::pipeline_layout(device, "water3d", layouts);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("water3d"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: gpu::DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(
                HDR_FORMAT,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ))],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// 체적 안개 패스 (해상된 HDR에 더한다).
pub(crate) struct Volumetric {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
    on: bool,
}

impl Volumetric {
    fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> Self {
        let layout = gpu::layout(
            device,
            "volumetric3d",
            &[
                gpu::uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                gpu::texture_entry(1, wgpu::TextureSampleType::Depth),
            ],
        );
        let module = gpu::shader(
            device,
            "volumetric3d",
            &[
                shaders::FRAME3D,
                shaders::PBR_LIGHT,
                shaders::FULLSCREEN_VS,
                shaders::DEPTH_POSITION,
                shaders::VOLUMETRIC,
            ],
        );
        let pipeline = gpu::fullscreen_pipeline(
            device,
            "volumetric3d",
            &[frame_layout, &layout],
            &module,
            "fs_main",
            gpu::color_target(HDR_FORMAT, Some(gpu::ADDITIVE)),
        );
        Self {
            layout,
            pipeline,
            uniform: gpu::uniform_for::<VolumetricUniform>(device, "volumetric3d"),
            group: None,
            on: false,
        }
    }

    /// 깊이 프리패스가 새로 만들어졌으면 묶음을 버린다.
    pub(crate) fn reset(&mut self) {
        self.group = None;
    }

    /// 이번 프레임 설정을 쓴다. `depth` = 깊이 프리패스.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fog: Option<Volumetric3dData>,
        depth: Option<&wgpu::TextureView>,
    ) {
        let (Some(fog), Some(depth)) = (fog, depth) else {
            self.on = false;
            return;
        };
        let uniform = VolumetricUniform {
            params: [fog.strength, fog.range, fog.anisotropy, 0.0],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        if self.group.is_none() {
            self.group = Some(gpu::bind_group(
                device,
                "volumetric3d",
                &self.layout,
                &[
                    self.uniform.as_entire_binding(),
                    wgpu::BindingResource::TextureView(depth),
                ],
            ));
        }
        self.on = true;
    }

    /// 그리기 수 (꺼져 있으면 0).
    pub(crate) fn draws(&self) -> u32 {
        u32::from(self.on && self.group.is_some())
    }

    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::TextureView,
        frame_group: &wgpu::BindGroup,
    ) {
        let Some(group) = self.group.as_ref().filter(|_| self.on) else {
            return;
        };
        let mut pass = gpu::color_pass(encoder, "volumetric3d pass", hdr, wgpu::LoadOp::Load);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_group, &[]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..3, 0..1);
    }
}
