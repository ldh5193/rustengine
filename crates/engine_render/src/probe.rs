//! 반사 프로브: 프로브 위치에서 큐브맵 6면을 그려(불투명·하늘, 노출 1) 밉을 만들고, PBR이 상자 안에서 하늘 대신 정반사·확산에 쓴다 (큐브 배열 4칸).

use glam::{Mat4, Vec3};

use crate::render3d::HDR_FORMAT;
use crate::shaders;
use crate::ssao::DEPTH_FORMAT;

/// 프로브 칸 수.
pub(crate) const PROBES: usize = 4;
/// 큐브 배열 층 수 (칸 × 6면).
const LAYERS: u32 = 24;
/// 면 한 변 (텍셀).
pub(crate) const PROBE_SIZE: u32 = 128;
/// 밉 수.
pub(crate) const PROBE_MIPS: u32 = 8;

/// 큐브 면 (+X, -X, +Y, -Y, +Z, -Z): 보는 방향과 위.
const FACES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

/// 프로브 위치(카메라 기준)에서 면 하나를 보는 투영 × 시점 (reverse-Z, 90°). 큐브맵은 왼손 좌표 규칙이라 x를 뒤집는다.
#[must_use]
pub(crate) fn face_view_proj(face: usize, probe: Vec3) -> Mat4 {
    use glam::camera::rh::proj::directx::perspective_infinite_reverse;
    let (dir, up) = FACES[face];
    let proj = perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, 1.0, 0.05);
    let view = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, dir, up);
    Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * proj * view * Mat4::from_translation(-probe)
}

/// 큐브 배열 텍스처, 면·밉별 뷰, 캡처 깊이, 밉 만들기 파이프라인.
pub(crate) struct ProbeTargets {
    /// PBR이 읽는 큐브 배열 뷰
    pub array: wgpu::TextureView,
    /// 캡처 때 프레임 그룹에 묶는 1×1 빈 큐브 배열 (그리는 텍스처를 읽지 않게)
    pub dummy: wgpu::TextureView,
    /// [칸 × 6 + 면][밉] 2D 뷰
    faces: Vec<Vec<wgpu::TextureView>>,
    /// [칸 × 6 + 면][밉 - 1] 아래 밉을 읽는 그룹
    reads: Vec<Vec<wgpu::BindGroup>>,
    pub depth: wgpu::TextureView,
    mip_pipeline: wgpu::RenderPipeline,
}

fn cube_array(device: &wgpu::Device, label: &str, size: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: LAYERS,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn cube_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::CubeArray),
        ..Default::default()
    })
}

/// 위 밉을 쌍선형으로 읽어 아래 밉에 쓰는 파이프라인.
fn mip_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("probe3d mip"),
        source: wgpu::ShaderSource::Wgsl(shaders::BLIT.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("probe3d mip"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("probe3d mip"),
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

impl ProbeTargets {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = cube_array(device, "probe3d", PROBE_SIZE, PROBE_MIPS);
        let dummy = cube_view(&cube_array(device, "probe3d none", 1, 1));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe3d mip"),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("probe3d mip"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let faces: Vec<Vec<wgpu::TextureView>> = (0..LAYERS)
            .map(|layer| {
                (0..PROBE_MIPS)
                    .map(|mip| {
                        texture.create_view(&wgpu::TextureViewDescriptor {
                            dimension: Some(wgpu::TextureViewDimension::D2),
                            base_array_layer: layer,
                            array_layer_count: Some(1),
                            base_mip_level: mip,
                            mip_level_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .collect();
        let reads = faces
            .iter()
            .map(|mips| {
                mips.iter()
                    .take(PROBE_MIPS as usize - 1)
                    .map(|view| {
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("probe3d mip"),
                            layout: &layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(&sampler),
                                },
                            ],
                        })
                    })
                    .collect()
            })
            .collect();
        let mip_pipeline = mip_pipeline(device, &layout);
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("probe3d depth"),
                size: wgpu::Extent3d {
                    width: PROBE_SIZE,
                    height: PROBE_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            array: cube_view(&texture),
            dummy,
            faces,
            reads,
            depth,
            mip_pipeline,
        }
    }

    /// 칸 `slot`의 면 `face` 밉 0 뷰 (캡처 대상).
    pub(crate) fn face(&self, slot: usize, face: usize) -> &wgpu::TextureView {
        &self.faces[slot * 6 + face][0]
    }

    /// 칸 `slot`의 밉을 차례로 줄여 만든다 (면마다 위 밉을 쌍선형으로).
    pub(crate) fn build_mips(&self, encoder: &mut wgpu::CommandEncoder, slot: usize) {
        for face in 0..6 {
            let layer = slot * 6 + face;
            for mip in 1..PROBE_MIPS as usize {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("probe3d mip pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.faces[layer][mip],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.mip_pipeline);
                pass.set_bind_group(0, &self.reads[layer][mip - 1], &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WebGPU(D3D) 큐브맵 표본 규칙: 방향 → (면, u, v).
    fn sample(d: Vec3) -> (usize, f32, f32) {
        let a = d.abs();
        let (face, sc, tc, ma) = if a.x >= a.y && a.x >= a.z {
            if d.x > 0.0 {
                (0, -d.z, -d.y, a.x)
            } else {
                (1, d.z, -d.y, a.x)
            }
        } else if a.y >= a.z {
            if d.y > 0.0 {
                (2, d.x, d.z, a.y)
            } else {
                (3, d.x, -d.z, a.y)
            }
        } else if d.z > 0.0 {
            (4, d.x, -d.y, a.z)
        } else {
            (5, -d.x, -d.y, a.z)
        };
        (
            face,
            f32::midpoint(sc / ma, 1.0),
            f32::midpoint(tc / ma, 1.0),
        )
    }

    #[test]
    fn captured_faces_match_cube_sampling() {
        let probe = Vec3::new(1.0, 2.0, 3.0);
        for d in [
            Vec3::new(1.0, 0.3, -0.2),
            Vec3::new(-1.0, -0.4, 0.5),
            Vec3::new(0.2, 1.0, 0.6),
            Vec3::new(-0.3, -1.0, -0.4),
            Vec3::new(0.5, 0.2, 1.0),
            Vec3::new(-0.6, -0.1, -1.0),
        ] {
            let (face, u, v) = sample(d);
            let clip = face_view_proj(face, probe) * (probe + d * 5.0).extend(1.0);
            let ndc = clip.truncate() / clip.w;
            let (pu, pv) = (ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            assert!(
                clip.w > 0.0 && (pu - u).abs() < 1e-4 && (pv - v).abs() < 1e-4,
                "면 {face} 방향 {d}: 그린 자리 ({pu}, {pv}) / 읽는 자리 ({u}, {v})"
            );
        }
    }
}
