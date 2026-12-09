//! GPU 파티클: 이미터마다 입자 버퍼를 컴퓨트 패스로 갱신하고 반투명 패스에서 그린다.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use super::shaders;
use crate::gpu::{self, DEPTH_FORMAT};
use crate::three::HDR_FORMAT;
use crate::three::extract::GpuEmitterData;

/// 입자 하나 (위치·나이, 속도·수명) 32바이트.
const PARTICLE_BYTES: u64 = 32;
/// 이미터 하나의 입자 수 상한.
const MAX_CAPACITY: u32 = 1 << 20;
/// 컴퓨트 작업 그룹 하나가 맡는 입자 수 (셰이더의 `@workgroup_size`와 같다).
const WORKGROUP: u32 = 64;
/// 색은 알파만큼 더하고 대상의 알파는 그대로 둔다.
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::One,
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
struct EmitterUniform {
    /// 뿜는 자리 (이미터 기준점에서), 시드
    origin: [f32; 4],
    /// 이미터 기준점 (카메라 기준)
    anchor: [f32; 4],
    /// 위 방향(뿜는 축), 퍼짐 cos
    axis: [f32; 4],
    /// 중력 xyz, 끌림
    gravity: [f32; 4],
    /// 수명 최소·최대, 속도 최소·최대
    ranges: [f32; 4],
    /// 크기 시작·끝, 밝기, 반지름
    look: [f32; 4],
    start_color: [f32; 4],
    end_color: [f32; 4],
    /// dt, 뿜기 시작 번호, 뿜을 수, 용량
    step: [u32; 4],
    /// 카메라 오른쪽·위 (빌보드)
    right: [f32; 4],
    up: [f32; 4],
    view_proj: [[f32; 4]; 4],
}

struct Emitter {
    uniform: wgpu::Buffer,
    compute_group: wgpu::BindGroup,
    draw_group: wgpu::BindGroup,
    capacity: u32,
    /// 다음에 뿜을 번호, 뿜기 소수 나머지
    head: u32,
    carry: f32,
    /// 이번 프레임에 쓰였는지
    live: bool,
    /// 지금까지 뿜은 수
    emitted: u64,
    /// 기준점 (월드)
    anchor: glam::DVec3,
}

impl Emitter {
    /// 이번 프레임에 뿜을 수를 정해 고리 버퍼 머리를 옮기고 셰이더 값을 만든다.
    fn step(&mut self, data: &GpuEmitterData, view: &ParticleView) -> EmitterUniform {
        self.carry += if data.playing {
            data.rate * view.dt
        } else {
            0.0
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "뿜을 수는 0 이상이고 바로 용량으로 자른다"
        )]
        let count = (self.carry.floor() as u32).min(self.capacity);
        #[expect(
            clippy::cast_precision_loss,
            reason = "뿜을 수는 용량(2^20) 이하라 f32로 정확히 표현된다"
        )]
        {
            self.carry -= count as f32;
        }
        let origin = (data.world - self.anchor).as_vec3();
        let anchor = (self.anchor - view.eye).as_vec3();
        let uniform = EmitterUniform {
            origin: origin
                .extend(f32::from_bits(data.seed ^ self.head))
                .to_array(),
            anchor: anchor.extend(0.0).to_array(),
            axis: data.axis.extend(data.spread_cos).to_array(),
            gravity: data.gravity.extend(data.drag).to_array(),
            ranges: [
                data.lifetime[0],
                data.lifetime[1],
                data.speed[0],
                data.speed[1],
            ],
            look: [data.size[0], data.size[1], data.brightness, data.radius],
            start_color: data.start_color,
            end_color: data.end_color,
            step: [view.dt.to_bits(), self.head, count, self.capacity],
            right: view.right.extend(view.exposure).to_array(),
            up: view.up.extend(0.0).to_array(),
            view_proj: view.view_proj,
        };
        self.head = (self.head + count) % self.capacity;
        self.emitted += u64::from(count);
        uniform
    }
}

/// 이번 프레임 카메라와 시간 (이미터 공통).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParticleView {
    /// 카메라 위치 (월드)
    pub eye: glam::DVec3,
    /// 지난 시간 (초)
    pub dt: f32,
    pub view_proj: [[f32; 4]; 4],
    /// 카메라 오른쪽·위 (카메라 기준 월드 방향)
    pub right: glam::Vec3,
    pub up: glam::Vec3,
    pub exposure: f32,
}

/// GPU 이미터 (엔티티 열쇠별)와 시뮬레이션·그리기 파이프라인.
pub(crate) struct GpuParticles {
    layout: wgpu::BindGroupLayout,
    draw_layout: wgpu::BindGroupLayout,
    simulate: wgpu::ComputePipeline,
    draw: Option<(wgpu::RenderPipeline, u32)>,
    emitters: HashMap<u64, Emitter>,
    /// 이번 프레임 그릴 순서
    order: Vec<u64>,
}

/// 이미터 상태 (`render.graph`용): 용량, 지금까지 뿜은 수.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GpuEmitterStat {
    pub capacity: u32,
    pub emitted: u64,
}

impl GpuParticles {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "gpu particles",
            &[
                gpu::uniform_entry(0, wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::VERTEX),
                gpu::storage_entry(1, wgpu::ShaderStages::COMPUTE, false),
            ],
        );
        let draw_layout = gpu::layout(
            device,
            "gpu particles draw",
            &[
                gpu::uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                gpu::storage_entry(1, wgpu::ShaderStages::VERTEX, true),
            ],
        );
        let shader = gpu::shader(
            device,
            "gpu particles",
            &[shaders::GPU_PARTICLE_TYPES, shaders::GPU_PARTICLES],
        );
        let pipeline_layout = gpu::pipeline_layout(device, "gpu particles simulate", &[&layout]);
        let simulate = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu particles simulate"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("simulate"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        Self {
            layout,
            draw_layout,
            simulate,
            draw: None,
            emitters: HashMap::new(),
            order: Vec::new(),
        }
    }

    /// 그리기 파이프라인 (MSAA 표본 수가 바뀌면 다시 만든다).
    fn ensure_draw(&mut self, device: &wgpu::Device, samples: u32) {
        if self.draw.as_ref().is_some_and(|(_, s)| *s == samples) {
            return;
        }
        let shader = gpu::shader(
            device,
            "gpu particles draw",
            &[shaders::GPU_PARTICLE_TYPES, shaders::GPU_PARTICLES_DRAW],
        );
        let pipeline_layout =
            gpu::pipeline_layout(device, "gpu particles draw", &[&self.draw_layout]);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gpu particles draw"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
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
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(gpu::color_target(HDR_FORMAT, Some(BLEND)))],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.draw = Some((pipeline, samples));
    }

    /// 이미터 하나의 입자·값 버퍼와 그룹.
    fn create(&self, device: &wgpu::Device, capacity: u32, world: glam::DVec3) -> Emitter {
        let particles = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu particles"),
            size: PARTICLE_BYTES * u64::from(capacity),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let uniform = gpu::uniform_for::<EmitterUniform>(device, "gpu particles emitter");
        let group = |layout: &wgpu::BindGroupLayout| {
            gpu::bind_group(
                device,
                "gpu particles",
                layout,
                &[uniform.as_entire_binding(), particles.as_entire_binding()],
            )
        };
        let compute_group = group(&self.layout);
        let draw_group = group(&self.draw_layout);
        Emitter {
            uniform,
            compute_group,
            draw_group,
            capacity,
            head: 0,
            carry: 0.0,
            live: true,
            emitted: 0,
            anchor: world,
        }
    }

    /// 이번 프레임 이미터 값을 쓴다 (새 이미터는 버퍼를 만들고, 사라진 것은 지운다).
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        emitters: &[GpuEmitterData],
        view: &ParticleView,
        samples: u32,
    ) {
        for e in self.emitters.values_mut() {
            e.live = false;
        }
        self.order.clear();
        if emitters.is_empty() {
            self.emitters.clear();
            return;
        }
        self.ensure_draw(device, samples);
        for data in emitters {
            let capacity = data.capacity.clamp(1, MAX_CAPACITY);
            if self
                .emitters
                .get(&data.key)
                .is_some_and(|e| e.capacity != capacity)
            {
                self.emitters.remove(&data.key);
            }
            if !self.emitters.contains_key(&data.key) {
                let created = self.create(device, capacity, data.world);
                self.emitters.insert(data.key, created);
            }
            let Some(emitter) = self.emitters.get_mut(&data.key) else {
                continue;
            };
            emitter.live = true;
            let uniform = emitter.step(data, view);
            queue.write_buffer(&emitter.uniform, 0, bytemuck::bytes_of(&uniform));
            self.order.push(data.key);
        }
        self.emitters.retain(|_, e| e.live);
    }

    /// 이미터 상태.
    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> String {
        let emitters = self.stats();
        format!(
            "이미터 {}, 용량 {}, 뿜은 수 {}",
            emitters.len(),
            emitters.iter().map(|s| u64::from(s.capacity)).sum::<u64>(),
            emitters.iter().map(|s| s.emitted).sum::<u64>()
        )
    }

    pub(crate) fn stats(&self) -> Vec<GpuEmitterStat> {
        self.order
            .iter()
            .filter_map(|k| {
                self.emitters.get(k).map(|e| GpuEmitterStat {
                    capacity: e.capacity,
                    emitted: e.emitted,
                })
            })
            .collect()
    }

    /// 컴퓨트 패스: 뿜고 움직인다.
    pub(crate) fn simulate(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.order.is_empty() {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu particles simulate"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.simulate);
        for key in &self.order {
            let Some(e) = self.emitters.get(key) else {
                continue;
            };
            pass.set_bind_group(0, &e.compute_group, &[]);
            pass.dispatch_workgroups(e.capacity.div_ceil(WORKGROUP), 1, 1);
        }
    }

    /// 그릴 입자 사각형 수 (용량 합).
    pub(crate) fn draws(&self) -> u32 {
        self.order
            .iter()
            .filter_map(|k| self.emitters.get(k).map(|e| e.capacity))
            .sum()
    }

    /// 반투명 패스 안에서 그린다 (더하기 섞기, 깊이 쓰지 않음).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some((pipeline, _)) = &self.draw else {
            return;
        };
        pass.set_pipeline(pipeline);
        for key in &self.order {
            let Some(e) = self.emitters.get(key) else {
                continue;
            };
            pass.set_bind_group(0, &e.draw_group, &[]);
            pass.draw(0..6, 0..e.capacity);
        }
    }
}
