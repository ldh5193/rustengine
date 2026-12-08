//! GPU 파티클: 입자 상태를 GPU 버퍼에 두고 컴퓨트 셰이더로 만들고 움직인다 (이미터마다 고리 버퍼). 그리기는 반투명 패스에서 카메라를 보는 사각형을 더해 그린다.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use crate::extract::GpuEmitterData;
use crate::render3d::HDR_FORMAT;
use crate::shaders;
use crate::ssao::DEPTH_FORMAT;

/// 입자 하나 (위치·나이, 속도·수명) 32바이트.
const PARTICLE_BYTES: u64 = 32;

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
    particles: wgpu::Buffer,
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

/// GPU 이미터 (엔티티 열쇠별)와 시뮬레이션·그리기 파이프라인.
pub(crate) struct GpuParticles {
    layout: wgpu::BindGroupLayout,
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu particles"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu particles"),
            source: wgpu::ShaderSource::Wgsl(shaders::GPU_PARTICLES.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu particles simulate"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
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
            simulate,
            draw: None,
            emitters: HashMap::new(),
            order: Vec::new(),
        }
    }

    fn draw_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu particles draw"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        })
    }

    /// 그리기 파이프라인 (MSAA 표본 수가 바뀌면 다시 만든다).
    fn ensure_draw(&mut self, device: &wgpu::Device, samples: u32) {
        if self.draw.as_ref().is_some_and(|(_, s)| *s == samples) {
            return;
        }
        let layout = Self::draw_layout(device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu particles draw"),
            source: wgpu::ShaderSource::Wgsl(shaders::GPU_PARTICLES_DRAW.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu particles draw"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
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
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState {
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
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // 그리기 그룹은 이 레이아웃으로 다시 만들어야 한다.
        for e in self.emitters.values_mut() {
            e.draw_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gpu particles draw"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: e.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: e.particles.as_entire_binding(),
                    },
                ],
            });
        }
        self.draw = Some((pipeline, samples));
    }

    /// 이미터 하나의 입자·값 버퍼와 그룹.
    fn create(
        &self,
        device: &wgpu::Device,
        draw_layout: &wgpu::BindGroupLayout,
        capacity: u32,
        world: glam::DVec3,
    ) -> Emitter {
        let particles = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu particles"),
            size: PARTICLE_BYTES * u64::from(capacity),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu particles emitter"),
            size: std::mem::size_of::<EmitterUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = |layout: &wgpu::BindGroupLayout| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gpu particles"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: particles.as_entire_binding(),
                    },
                ],
            })
        };
        let compute_group = group(&self.layout);
        let draw_group = group(draw_layout);
        Emitter {
            particles,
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

    /// 이번 프레임 이미터 값을 쓰고 (새 이미터는 버퍼를 만들고, 사라진 것은 지운다).
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (emitters, eye, dt): (&[GpuEmitterData], glam::DVec3, f32),
        (view_proj, right, up, exposure): ([[f32; 4]; 4], glam::Vec3, glam::Vec3, f32),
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
        let draw_layout = Self::draw_layout(device);
        for data in emitters {
            let capacity = data.capacity.clamp(1, 1 << 20);
            if self
                .emitters
                .get(&data.key)
                .is_some_and(|e| e.capacity != capacity)
            {
                self.emitters.remove(&data.key);
            }
            if !self.emitters.contains_key(&data.key) {
                let created = self.create(device, &draw_layout, capacity, data.world);
                self.emitters.insert(data.key, created);
            }
            let Some(emitter) = self.emitters.get_mut(&data.key) else {
                continue;
            };
            emitter.live = true;
            emitter.carry += if data.playing { data.rate * dt } else { 0.0 };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "한 프레임 뿜는 수"
            )]
            let count = (emitter.carry.floor() as u32).min(capacity);
            #[expect(clippy::cast_precision_loss, reason = "작은 수")]
            {
                emitter.carry -= count as f32;
            }
            let origin = (data.world - emitter.anchor).as_vec3();
            let anchor = (emitter.anchor - eye).as_vec3();
            let uniform = EmitterUniform {
                origin: origin
                    .extend(f32::from_bits(data.seed ^ emitter.head))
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
                step: [dt.to_bits(), emitter.head, count, capacity],
                right: right.extend(exposure).to_array(),
                up: up.extend(0.0).to_array(),
                view_proj,
            };
            queue.write_buffer(&emitter.uniform, 0, bytemuck::bytes_of(&uniform));
            emitter.head = (emitter.head + count) % capacity;
            emitter.emitted += u64::from(count);
            self.order.push(data.key);
        }
        self.emitters.retain(|_, e| e.live);
    }

    /// 이미터 상태.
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
            pass.dispatch_workgroups(e.capacity.div_ceil(64), 1, 1);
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
