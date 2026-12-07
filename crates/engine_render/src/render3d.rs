//! 3D 패스: 그림자 맵 → 불투명 PBR(HDR + reverse-Z 깊이) → 톤매핑(메인 텍스처에 합성).

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use engine_asset::{AssetId, Assets};
use engine_graphics::{GltfModel, MeshData};

use crate::extract::{Frame3d, MeshKey};
use crate::shaders;

pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// 그림자 맵 한 변 (텍셀).
pub(crate) const SHADOW_SIZE: u32 = 2048;
const OBJECT_STRIDE: u64 = 256;
const VERTEX_FLOATS: usize = 8;
const LINE3_FLOATS: usize = 7;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    pub view_proj: [[f32; 4]; 4],
    pub ambient: [f32; 4],
    pub params: [f32; 4],
    pub dir_dirs: [[f32; 4]; 4],
    pub dir_colors: [[f32; 4]; 4],
    pub point_pos: [[f32; 4]; 16],
    pub point_colors: [[f32; 4]; 16],
    pub shadow_view_proj: [[f32; 4]; 4],
    pub shadow_params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ObjectUniform {
    pub model: [[f32; 4]; 4],
    pub normal: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub emissive: [f32; 4],
    pub params: [f32; 4],
    pub _pad: [[f32; 4]; 5],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

pub(crate) struct Draw {
    pub mesh: MeshKey,
    pub base_texture: u64,
    pub mr_texture: u64,
}

pub(crate) struct Renderer3d {
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    tonemap_pipeline: wgpu::RenderPipeline,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    shadow_buffer: wgpu::Buffer,
    shadow_group: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    object_layout: wgpu::BindGroupLayout,
    objects: wgpu::Buffer,
    object_group: wgpu::BindGroup,
    object_data: Vec<ObjectUniform>,
    tonemap_layout: wgpu::BindGroupLayout,
    tonemap_group: Option<wgpu::BindGroup>,
    hdr: Option<(wgpu::TextureView, wgpu::TextureView, u32, u32)>,
    meshes: HashMap<MeshKey, GpuMesh>,
    pub draws: Vec<Draw>,
    pub shadows: bool,
    line_pipeline: wgpu::RenderPipeline,
    line_camera: wgpu::Buffer,
    line_group: wgpu::BindGroup,
    line_buffer: wgpu::Buffer,
    line_data: Vec<f32>,
    pub line_vertices: u32,
}

fn uniform_entry(
    binding: u32,
    dynamic: bool,
    stages: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn object_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("3d objects"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(OBJECT_STRIDE),
            }),
        }],
    })
}

fn layouts(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 4] {
    let all = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("3d frame layout"),
        entries: &[
            uniform_entry(0, false, all),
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
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
        ],
    });
    let object_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("3d object layout"),
        entries: &[uniform_entry(0, true, all)],
    });
    let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shadow layout"),
        entries: &[uniform_entry(0, false, wgpu::ShaderStages::VERTEX)],
    });
    let tonemap_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tonemap layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });

    [frame_layout, object_layout, shadow_layout, tonemap_layout]
}

impl Renderer3d {
    pub(crate) fn new(device: &wgpu::Device, texture_layout: &wgpu::BindGroupLayout) -> Self {
        let [frame_layout, object_layout, shadow_layout, tonemap_layout] = layouts(device);
        let frame_buffer = uniform_buffer(
            device,
            "3d frame",
            std::mem::size_of::<FrameUniform>() as u64,
        );
        let shadow_buffer = uniform_buffer(device, "shadow frame", 64);
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sun shadow map"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3d frame"),
            layout: &frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let shadow_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow frame"),
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_buffer.as_entire_binding(),
            }],
        });
        let objects = uniform_buffer(device, "3d objects", OBJECT_STRIDE * 64);
        let object_group = object_group(device, &object_layout, &objects);
        let (line_pipeline, line_camera, line_group, line_buffer) =
            line_resources(device, &shadow_layout);

        Self {
            pipeline: pbr_pipeline(
                device,
                &[
                    &frame_layout,
                    &object_layout,
                    texture_layout,
                    texture_layout,
                ],
            ),
            shadow_pipeline: shadow_pipeline(device, &[&shadow_layout, &object_layout]),
            tonemap_pipeline: tonemap_pipeline(device, &tonemap_layout),
            frame_buffer,
            frame_group,
            shadow_buffer,
            shadow_group,
            shadow_view,
            object_layout,
            objects,
            object_group,
            object_data: Vec::new(),
            tonemap_layout,
            tonemap_group: None,
            hdr: None,
            meshes: HashMap::new(),
            draws: Vec::new(),
            shadows: false,
            line_pipeline,
            line_camera,
            line_group,
            line_buffer,
            line_data: Vec::new(),
            line_vertices: 0,
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self
            .hdr
            .as_ref()
            .is_some_and(|(_, _, w, h)| *w == width && *h == height)
        {
            return;
        }
        let make = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let hdr = make(
            "hdr color",
            HDR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = make(
            "depth",
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        self.tonemap_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tonemap"),
            layout: &self.tonemap_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&hdr),
            }],
        }));
        self.hdr = Some((hdr, depth, width, height));
    }

    fn ensure_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: Option<&MeshData>,
    ) -> bool {
        if self.meshes.contains_key(key) {
            return true;
        }
        let built;
        let data = match data {
            Some(d) => d,
            None => match key.primitive() {
                Some(d) => {
                    built = d;
                    &built
                }
                None => return false,
            },
        };
        if let Err(error) = data.validate() {
            tracing::warn!(?key, %error, "메시를 그릴 수 없습니다");
            return false;
        }
        let vertices = interleave(data);
        let make = |label, bytes: &[u8], usage| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (bytes.len() as u64).max(4),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let mesh = GpuMesh {
            vertices: make(
                "mesh vertices",
                bytemuck::cast_slice(&vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: make(
                "mesh indices",
                bytemuck::cast_slice(&data.indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: u32::try_from(data.indices.len()).unwrap_or(0),
        };
        evict_older_gltf(&mut self.meshes, key);
        self.meshes.insert(key.clone(), mesh);
        true
    }

    /// 휜 스킨 메시의 정점을 다시 올린다 (크기가 같으면 버퍼를 그대로 쓴다).
    fn update_skinned(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: &MeshData,
    ) {
        let vertices = interleave(data);
        let bytes: &[u8] = bytemuck::cast_slice(&vertices);
        match self.meshes.get(key) {
            Some(mesh) if mesh.vertices.size() == (bytes.len() as u64).max(4) => {
                queue.write_buffer(&mesh.vertices, 0, bytes);
            }
            _ => {
                self.meshes.remove(key);
                self.ensure_mesh(device, queue, key, Some(data));
            }
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        models: &Assets<GltfModel>,
        uniform: &FrameUniform,
        (width, height): (u32, u32),
    ) -> u32 {
        self.draws.clear();
        self.object_data.clear();
        self.line_vertices = 0;
        if !frame.active {
            return 0;
        }
        self.prepare_lines(device, queue, frame, uniform);
        self.ensure_targets(device, width, height);
        for object in &frame.objects {
            let gltf = match &object.mesh {
                MeshKey::Gltf(asset, _, mesh, primitive) => models
                    .get(AssetId(*asset))
                    .and_then(|m| m.meshes.get(*mesh as usize))
                    .and_then(|p| p.get(*primitive as usize))
                    .map(|(data, _)| data),
                _ => None,
            };
            if let Some(data) = &object.skinned {
                self.update_skinned(device, queue, &object.mesh, data);
            }
            if !self.ensure_mesh(device, queue, &object.mesh, gltf) {
                continue;
            }
            self.object_data.push(object.uniform);
            self.draws.push(Draw {
                mesh: object.mesh.clone(),
                base_texture: object.base_texture,
                mr_texture: object.mr_texture,
            });
        }
        let live: Vec<MeshKey> = frame
            .objects
            .iter()
            .filter(|o| o.skinned.is_some())
            .map(|o| o.mesh.clone())
            .collect();
        self.meshes
            .retain(|k, _| !matches!(k, MeshKey::Skinned(_)) || live.contains(k));
        let needed = OBJECT_STRIDE * self.object_data.len().max(1) as u64;
        if self.objects.size() < needed {
            self.objects = uniform_buffer(device, "3d objects", needed.next_power_of_two());
            self.object_group = object_group(device, &self.object_layout, &self.objects);
        }
        queue.write_buffer(&self.objects, 0, bytemuck::cast_slice(&self.object_data));
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(uniform));
        queue.write_buffer(
            &self.shadow_buffer,
            0,
            bytemuck::bytes_of(&uniform.shadow_view_proj),
        );
        self.shadows = uniform.shadow_params[0] > 0.5;
        u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
    }

    fn prepare_lines(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        uniform: &FrameUniform,
    ) {
        self.line_data.clear();
        for (from, to, color) in &frame.lines {
            for point in [from, to] {
                self.line_data
                    .extend_from_slice(&[point.x, point.y, point.z]);
                self.line_data.extend_from_slice(color);
            }
        }
        self.line_vertices = u32::try_from(self.line_data.len() / LINE3_FLOATS).unwrap_or(0);
        if self.line_vertices == 0 {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.line_data);
        if self.line_buffer.size() < bytes.len() as u64 {
            self.line_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("debug3d lines"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.line_buffer, 0, bytes);
        queue.write_buffer(&self.line_camera, 0, bytemuck::bytes_of(&uniform.view_proj));
    }

    pub(crate) fn draw_lines(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some((_, depth, ..)) = &self.hdr else {
            return;
        };
        if self.line_vertices == 0 {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug3d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: main,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.line_pipeline);
        pass.set_bind_group(0, &self.line_group, &[]);
        pass.set_vertex_buffer(0, self.line_buffer.slice(..));
        pass.draw(0..self.line_vertices, 0..1);
    }

    fn offset(index: usize) -> u32 {
        u32::try_from(index as u64 * OBJECT_STRIDE).unwrap_or(0)
    }

    pub(crate) fn draw_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_bind_group(0, &self.shadow_group, &[]);
        for (index, draw) in self.draws.iter().enumerate() {
            let Some(mesh) = self.meshes.get(&draw.mesh) else {
                continue;
            };
            pass.set_bind_group(1, &self.object_group, &[Self::offset(index)]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
    }

    pub(crate) fn draw_opaque<'a>(
        &'a self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        texture: impl Fn(u64) -> &'a wgpu::BindGroup,
    ) {
        let Some((hdr, depth, ..)) = &self.hdr else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("opaque3d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: hdr,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0), // reverse-Z: 0 = 먼 곳
                    store: if self.line_vertices > 0 {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.frame_group, &[]);
        for (index, draw) in self.draws.iter().enumerate() {
            let Some(mesh) = self.meshes.get(&draw.mesh) else {
                continue;
            };
            pass.set_bind_group(1, &self.object_group, &[Self::offset(index)]);
            pass.set_bind_group(2, texture(draw.base_texture), &[]);
            pass.set_bind_group(3, texture(draw.mr_texture), &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
    }

    pub(crate) fn draw_tonemap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        clear: Option<wgpu::Color>,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(group) = &self.tonemap_group else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tonemap pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: main,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.tonemap_pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn describe(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            "shadow_map".to_owned(),
            format!("Depth32Float {SHADOW_SIZE}×{SHADOW_SIZE}"),
        )];
        if let Some((_, _, w, h)) = &self.hdr {
            out.push(("hdr".to_owned(), format!("Rgba16Float {w}×{h}")));
            out.push((
                "depth".to_owned(),
                format!("Depth32Float {w}×{h} (reverse-Z)"),
            ));
        }
        out.push((
            "meshes".to_owned(),
            format!("{}개 GPU에 올라감", self.meshes.len()),
        ));
        out
    }
}

const SHADOW_RADIUS: f32 = 12.0;
const SHADOW_DEPTH: f32 = 100.0;

pub(crate) fn frame_uniform(frame: &Frame3d, aspect: f32) -> FrameUniform {
    use glam::Vec3;
    use glam::camera::rh::proj::directx::{orthographic, perspective_infinite_reverse};
    use glam::camera::rh::view::look_at_mat4;
    let proj =
        perspective_infinite_reverse(frame.fov.max(0.01), aspect.max(1e-4), frame.near.max(1e-4));
    let mut uniform = FrameUniform::zeroed();
    uniform.view_proj = (proj * frame.view).to_cols_array_2d();
    uniform.ambient = frame.ambient.extend(0.0).to_array();
    #[expect(clippy::cast_precision_loss, reason = "광원 수는 작다")]
    let counts = (
        frame.suns.len().min(4) as f32,
        frame.points.len().min(16) as f32,
    );
    uniform.params = [frame.exposure, counts.0, counts.1, 0.0];
    for (i, (toward, color, _)) in frame.suns.iter().take(4).enumerate() {
        uniform.dir_dirs[i] = toward.extend(0.0).to_array();
        uniform.dir_colors[i] = color.extend(0.0).to_array();
    }
    for (i, (pos, color, range)) in frame.points.iter().take(16).enumerate() {
        uniform.point_pos[i] = pos.extend(*range).to_array();
        uniform.point_colors[i] = color.extend(0.0).to_array();
    }
    if let Some((toward, _, true)) = frame.suns.first() {
        let forward = frame.view.inverse().transform_vector3(Vec3::NEG_Z);
        let focus = forward * (SHADOW_RADIUS * 0.5);
        let up = if toward.y.abs() > 0.99 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let eye = focus + *toward * (SHADOW_DEPTH * 0.5);
        let view = look_at_mat4(eye, focus, up);
        let r = SHADOW_RADIUS;
        let ortho = orthographic(-r, r, -r, r, 0.0, SHADOW_DEPTH);
        uniform.shadow_view_proj = (ortho * view).to_cols_array_2d();
        #[expect(clippy::cast_precision_loss, reason = "그림자 맵 크기는 작다")]
        let texel = 1.0 / SHADOW_SIZE as f32;
        uniform.shadow_params = [1.0, 0.02, texel, 0.0];
    }
    uniform
}

fn evict_older_gltf<V>(meshes: &mut HashMap<MeshKey, V>, key: &MeshKey) {
    let MeshKey::Gltf(asset, version, ..) = *key else {
        return;
    };
    meshes.retain(|k, _| !matches!(*k, MeshKey::Gltf(a, v, ..) if a == asset && v != version));
}

/// 위치·법선·텍스처 좌표를 정점 하나씩 이어 붙인다.
fn interleave(data: &MeshData) -> Vec<f32> {
    let mut vertices: Vec<f32> = Vec::with_capacity(data.vertex_count() * VERTEX_FLOATS);
    for i in 0..data.vertex_count() {
        vertices.extend_from_slice(&data.positions[i]);
        vertices.extend_from_slice(&data.normals[i]);
        vertices.extend_from_slice(&data.uvs[i]);
    }
    vertices
}

fn module(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

fn vertex_layout() -> [wgpu::VertexAttribute; 3] {
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2]
}

fn pbr_pipeline(device: &wgpu::Device, layouts: &[&wgpu::BindGroupLayout]) -> wgpu::RenderPipeline {
    let shader = module(device, "pbr", shaders::PBR);
    let groups: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(|l| Some(*l)).collect();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pbr"),
        bind_group_layouts: &groups,
        immediate_size: 0,
    });
    let attributes = vertex_layout();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("pbr"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (VERTEX_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn line_resources(
    device: &wgpu::Device,
    camera_layout: &wgpu::BindGroupLayout,
) -> (
    wgpu::RenderPipeline,
    wgpu::Buffer,
    wgpu::BindGroup,
    wgpu::Buffer,
) {
    let camera = uniform_buffer(device, "debug3d camera", 64);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("debug3d camera"),
        layout: camera_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: camera.as_entire_binding(),
        }],
    });
    let vertices = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("debug3d lines"),
        size: 1024,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    (
        line3_pipeline(device, camera_layout),
        camera,
        group,
        vertices,
    )
}

fn line3_pipeline(device: &wgpu::Device, camera: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = module(device, "debug3d", shaders::LINES3D);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("debug3d"),
        bind_group_layouts: &[Some(camera)],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
    let targets = crate::renderer::alpha_target();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("debug3d"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (LINE3_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn shadow_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
) -> wgpu::RenderPipeline {
    let shader = module(device, "shadow", shaders::SHADOW);
    let groups: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(|l| Some(*l)).collect();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("shadow"),
        bind_group_layouts: &groups,
        immediate_size: 0,
    });
    let attributes = vertex_layout();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (VERTEX_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        // 그림자는 뒷면으로 그려 여드름(acne)을 줄인다.
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Front),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

fn tonemap_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = module(device, "tonemap", shaders::TONEMAP);
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tonemap"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("tonemap"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &crate::renderer::alpha_target(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::evict_older_gltf;
    use crate::extract::MeshKey;

    #[test]
    fn reloaded_gltf_evicts_older_versions_of_the_same_model() {
        let mut meshes: HashMap<MeshKey, u8> = HashMap::new();
        for key in [
            MeshKey::Gltf(7, 1, 0, 0),
            MeshKey::Gltf(7, 1, 1, 0),
            MeshKey::Gltf(8, 1, 0, 0),
            MeshKey::Cube(1),
        ] {
            meshes.insert(key, 0);
        }
        let new = MeshKey::Gltf(7, 2, 0, 0);
        evict_older_gltf(&mut meshes, &new);
        meshes.insert(new, 0);
        let mut keys: Vec<String> = meshes.keys().map(|k| format!("{k:?}")).collect();
        keys.sort();
        assert_eq!(keys, ["Cube(1)", "Gltf(7, 2, 0, 0)", "Gltf(8, 1, 0, 0)"]);
        evict_older_gltf(&mut meshes, &MeshKey::Gltf(7, 2, 1, 0));
        assert_eq!(meshes.len(), 3);
    }
}
