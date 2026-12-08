//! 2D 조명: 조명 텍스처(환경광 + 점광원 더하기)를 그린 뒤 메인 텍스처에 곱한다. 그림자를 켠 빛은 가림막 뒤를 스텐실로 막고, 노멀맵이 있는 픽셀은 면 방향으로 빛을 받는다.

use crate::extract::ExtractedFrame;
use crate::renderer::{MAIN_FORMAT, buffer, ensure_capacity, shader};
use crate::shaders;

const LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const STENCIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Stencil8;
const LIGHT_FLOATS: usize = 8;
/// 노멀 텍스처 (조명 패스가 픽셀 좌표로 읽는다).
pub(crate) const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct LightTexture {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    stencil: wgpu::TextureView,
    size: (u32, u32),
}

/// 빛 하나의 그리기: (그림자 정점 범위, 그림자 켬).
#[derive(Debug, Clone)]
struct LightDraw {
    shadow: std::ops::Range<u32>,
    shadows: bool,
}

pub(crate) struct Lights2d {
    accumulate: wgpu::RenderPipeline,
    shadowed: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    apply: wgpu::RenderPipeline,
    normal_layout: wgpu::BindGroupLayout,
    empty_normals: wgpu::BindGroup,
    instances: wgpu::Buffer,
    shadow_vertices: wgpu::Buffer,
    data: Vec<f32>,
    shadow_data: Vec<f32>,
    draws: Vec<LightDraw>,
    texture: Option<LightTexture>,
    ambient: Option<[f32; 4]>,
}

fn stencil_face(
    compare: wgpu::CompareFunction,
    pass: wgpu::StencilOperation,
) -> wgpu::StencilFaceState {
    wgpu::StencilFaceState {
        compare,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: pass,
    }
}

fn stencil(
    compare: wgpu::CompareFunction,
    pass: wgpu::StencilOperation,
    write: u32,
) -> wgpu::DepthStencilState {
    let face = stencil_face(compare, pass);
    wgpu::DepthStencilState {
        format: STENCIL_FORMAT,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::Always),
        stencil: wgpu::StencilState {
            front: face,
            back: face,
            read_mask: 0xff,
            write_mask: write,
        },
        bias: wgpu::DepthBiasState::default(),
    }
}

impl Lights2d {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera: &wgpu::BindGroupLayout,
        texture: &wgpu::BindGroupLayout,
    ) -> Self {
        let normal_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("2d light normals"),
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
        let empty = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("no normals"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: NORMAL_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let empty_normals = normal_group(
            device,
            &normal_layout,
            &empty.create_view(&wgpu::TextureViewDescriptor::default()),
        );
        let accumulate_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("light2d"),
            bind_group_layouts: &[Some(camera), Some(&normal_layout)],
            immediate_size: 0,
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("light2d shadow"),
            bind_group_layouts: &[Some(camera)],
            immediate_size: 0,
        });
        Self {
            accumulate: accumulate_pipeline(
                device,
                &accumulate_layout,
                stencil(
                    wgpu::CompareFunction::Always,
                    wgpu::StencilOperation::Keep,
                    0,
                ),
            ),
            shadowed: accumulate_pipeline(
                device,
                &accumulate_layout,
                stencil(
                    wgpu::CompareFunction::NotEqual,
                    wgpu::StencilOperation::Keep,
                    0,
                ),
            ),
            shadow: shadow_pipeline(device, &shadow_layout),
            apply: apply_pipeline(device, texture),
            normal_layout,
            empty_normals,
            instances: buffer(device, "2d lights", 1024, wgpu::BufferUsages::VERTEX),
            shadow_vertices: buffer(device, "2d shadows", 1024, wgpu::BufferUsages::VERTEX),
            data: Vec::new(),
            shadow_data: Vec::new(),
            draws: Vec::new(),
            texture: None,
            ambient: None,
        }
    }

    /// 노멀 텍스처를 읽는 바인딩.
    pub(crate) fn normal_group(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        normal_group(device, &self.normal_layout, view)
    }

    /// 켜져 있으면 (점광원 수 + 그림자 빛 수 + 1), 아니면 0 — 렌더 그래프의 그리기 수.
    pub(crate) fn draws(&self) -> u32 {
        if self.ambient.is_some() {
            let shadows = self.draws.iter().filter(|d| d.shadows).count();
            u32::try_from(self.draws.len() + shadows + 1).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &ExtractedFrame,
        size: (u32, u32),
        (layout, sampler): (&wgpu::BindGroupLayout, &wgpu::Sampler),
    ) {
        self.ambient = frame.ambient2d;
        self.draws.clear();
        if self.ambient.is_none() {
            return;
        }
        if self.texture.as_ref().is_none_or(|t| t.size != size) {
            self.texture = Some(light_texture(device, size, layout, sampler));
        }
        self.data.clear();
        self.shadow_data.clear();
        for light in &frame.lights2d {
            self.data.extend_from_slice(&[
                light.center[0],
                light.center[1],
                light.radius,
                light.height,
                light.color[0],
                light.color[1],
                light.color[2],
                light.color[3],
            ]);
            let start = u32::try_from(self.shadow_data.len() / 2).unwrap_or(u32::MAX);
            if light.shadows {
                shadow_volumes(
                    light.center,
                    light.radius,
                    (&frame.occluder_points, &frame.occluders),
                    &mut self.shadow_data,
                );
            }
            let end = u32::try_from(self.shadow_data.len() / 2).unwrap_or(u32::MAX);
            self.draws.push(LightDraw {
                shadow: start..end,
                shadows: light.shadows && end > start,
            });
        }
        for (buf, data, label) in [
            (&mut self.instances, &self.data, "2d lights"),
            (&mut self.shadow_vertices, &self.shadow_data, "2d shadows"),
        ] {
            let bytes: &[u8] = bytemuck::cast_slice(data);
            ensure_capacity(device, buf, bytes.len(), label, wgpu::BufferUsages::VERTEX);
            queue.write_buffer(buf, 0, bytes);
        }
    }

    pub(crate) fn draw_lights(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::BindGroup,
        normals: Option<&wgpu::BindGroup>,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let (Some(texture), Some(a)) = (&self.texture, self.ambient) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lights2d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &texture.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(a[0]),
                        g: f64::from(a[1]),
                        b: f64::from(a[2]),
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &texture.stencil,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, normals.unwrap_or(&self.empty_normals), &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        let mut reference = 0u32;
        for (i, draw) in self.draws.iter().enumerate() {
            let index = u32::try_from(i).unwrap_or(u32::MAX);
            if draw.shadows {
                reference = reference % 255 + 1;
                pass.set_stencil_reference(reference);
                pass.set_pipeline(&self.shadow);
                pass.set_vertex_buffer(0, self.shadow_vertices.slice(..));
                pass.draw(draw.shadow.clone(), 0..1);
                pass.set_pipeline(&self.shadowed);
                pass.set_bind_group(1, normals.unwrap_or(&self.empty_normals), &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
            } else {
                pass.set_pipeline(&self.accumulate);
            }
            pass.draw(0..6, index..index + 1);
        }
    }

    pub(crate) fn draw_apply(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(texture) = &self.texture else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("light2d apply pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: main,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(&self.apply);
        pass.set_bind_group(0, &texture.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// 빛에서 등을 돌린 가림막 변마다 바깥으로 늘린 사각형(삼각형 둘)을 정점으로 넣는다.
fn shadow_volumes(
    light: [f32; 2],
    radius: f32,
    (points, occluders): (&[[f32; 2]], &[(u32, u32)]),
    out: &mut Vec<f32>,
) {
    let far = radius * 4.0 + 1.0;
    for &(start, count) in occluders {
        let corners = &points[start as usize..(start + count) as usize];
        if corners.len() < 3 {
            continue;
        }
        #[expect(clippy::cast_precision_loss, reason = "꼭짓점 수는 작다")]
        let n = corners.len() as f32;
        let center = [
            corners.iter().map(|c| c[0]).sum::<f32>() / n,
            corners.iter().map(|c| c[1]).sum::<f32>() / n,
        ];
        let reach = corners
            .iter()
            .map(|c| (c[0] - center[0]).hypot(c[1] - center[1]))
            .fold(0.0_f32, f32::max);
        if (center[0] - light[0]).hypot(center[1] - light[1]) > radius + reach {
            continue;
        }
        for i in 0..corners.len() {
            let a = corners[i];
            let b = corners[(i + 1) % corners.len()];
            let edge = [b[0] - a[0], b[1] - a[1]];
            let normal = [edge[1], -edge[0]];
            let mid = [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])];
            let outward = (mid[0] - center[0]) * normal[0] + (mid[1] - center[1]) * normal[1];
            let to_light = (light[0] - mid[0]) * normal[0] + (light[1] - mid[1]) * normal[1];
            if outward * to_light >= 0.0 {
                continue;
            }
            let push = |p: [f32; 2]| {
                let d = [p[0] - light[0], p[1] - light[1]];
                let len = d[0].hypot(d[1]).max(1e-4);
                [p[0] + d[0] / len * far, p[1] + d[1] / len * far]
            };
            let (fa, fb) = (push(a), push(b));
            for p in [a, b, fb, a, fb, fa] {
                out.extend_from_slice(&p);
            }
        }
    }
}

fn normal_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("2d light normals"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    })
}

fn light_texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
) -> LightTexture {
    let extent = wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("2d light"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: LIGHT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let stencil = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("2d light stencil"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: STENCIL_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("2d light source"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    LightTexture {
        view,
        group,
        stencil: stencil.create_view(&wgpu::TextureViewDescriptor::default()),
        size: (width, height),
    }
}

fn accumulate_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    stencil: wgpu::DepthStencilState,
) -> wgpu::RenderPipeline {
    let module = shader(device, "light2d", shaders::LIGHT2D);
    let attributes =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32, 2 => Float32, 3 => Float32x4];
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("light2d"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (LIGHT_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(stencil),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: LIGHT_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn shadow_pipeline(device: &wgpu::Device, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    let module = shader(device, "light2d shadow", shaders::LIGHT2D_SHADOW);
    let attributes = wgpu::vertex_attr_array![0 => Float32x2];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("light2d shadow"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(stencil(
            wgpu::CompareFunction::Always,
            wgpu::StencilOperation::Replace,
            0xff,
        )),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: LIGHT_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn apply_pipeline(device: &wgpu::Device, texture: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = shader(device, "light2d apply", shaders::LIGHT2D_APPLY);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("light2d apply"),
        bind_group_layouts: &[Some(texture)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("light2d apply"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: MAIN_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Dst,
                        dst_factor: wgpu::BlendFactor::Zero,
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

#[cfg(test)]
mod tests {
    use super::shadow_volumes;

    #[test]
    fn triangle_occluder_casts_shadow_away_from_the_light() {
        let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let mut out = Vec::new();
        shadow_volumes([-20.0, 5.0], 100.0, (&points, &[(0, 3)]), &mut out);
        assert!(!out.is_empty() && out.len() % 12 == 0, "변마다 삼각형 둘");
        let xs: Vec<f32> = out.chunks(2).map(|p| p[0]).collect();
        assert!(xs.iter().all(|x| *x >= 0.0), "그림자는 빛 반대쪽: {xs:?}");
        assert!(xs.iter().any(|x| *x > 100.0), "멀리 늘어남");
    }
}
