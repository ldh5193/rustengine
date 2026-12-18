//! 반사 프로브가 굽는 큐브 배열 텍스처와 그 밉 만들기 패스.

use glam::{Mat4, Vec3};

use super::frame::{Frame, FrameTextures, FrameUniform};
use super::geometry::{Geometry, PbrKind};
use super::materials::Materials;
use super::pipelines::pbr_pipeline;
use super::sky::sky_pipeline;
use super::targets::HDR_FORMAT;
use crate::gpu::{self, DEPTH_FORMAT};
use crate::three::extract::Probe3dData;

/// 프로브 칸 수.
pub(crate) const PROBES: usize = 4;
/// 큐브 면 수.
pub(crate) const CUBE_FACES: usize = 6;
/// 면 한 변 (텍셀).
pub(crate) const PROBE_SIZE: u32 = 128;
/// 밉 수.
pub(crate) const PROBE_MIPS: u32 = 8;

/// 큐브 면 (+X, -X, +Y, -Y, +Z, -Z): 보는 방향과 위.
const FACES: [(Vec3, Vec3); CUBE_FACES] = [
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
    texture: wgpu::Texture,
    mips: u32,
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

fn cube_array(
    device: &wgpu::Device,
    label: &str,
    (size, mips, layers): (u32, u32, u32),
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn cube_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::CubeArray),
        ..Default::default()
    })
}

impl ProbeTargets {
    /// `slots`칸, 면 한 변 `size` 텍셀, 밉 `mips`단.
    pub(crate) fn new(device: &wgpu::Device, slots: usize, size: u32, mips: u32) -> Self {
        let layers = u32::try_from(slots * CUBE_FACES).unwrap_or(u32::MAX);
        let texture = cube_array(device, "probe3d", (size, mips, layers));
        let dummy = cube_view(&cube_array(device, "probe3d none", (1, 1, 24)));
        let layout = gpu::texture_layout(device, "probe3d mip");
        let sampler = gpu::linear_sampler(device, "probe3d mip");
        let faces: Vec<Vec<wgpu::TextureView>> = (0..layers)
            .map(|layer| {
                (0..mips)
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
                    .take(mips.len() - 1)
                    .map(|view| {
                        gpu::bind_group(
                            device,
                            "probe3d mip",
                            &layout,
                            &[
                                wgpu::BindingResource::TextureView(view),
                                wgpu::BindingResource::Sampler(&sampler),
                            ],
                        )
                    })
                    .collect()
            })
            .collect();
        let module = gpu::shader(
            device,
            "probe3d mip",
            &[crate::shaders::FULLSCREEN_UV_VS, crate::shaders::BLIT],
        );
        let mip_pipeline = gpu::fullscreen_pipeline(
            device,
            "probe3d mip",
            &[&layout],
            &module,
            "fs_main",
            gpu::color_target(HDR_FORMAT, None),
        );
        let depth = gpu::texture(
            device,
            "probe3d depth",
            (size, size),
            1,
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            array: cube_view(&texture),
            texture,
            mips,
            dummy,
            faces,
            reads,
            depth,
            mip_pipeline,
        }
    }

    /// 칸 `slot`의 면 `face` 밉 0 뷰 (캡처 대상).
    pub(crate) fn face(&self, slot: usize, face: usize) -> &wgpu::TextureView {
        &self.faces[slot * CUBE_FACES + face][0]
    }

    /// 칸 `slot`의 밉을 차례로 줄여 만든다 (면마다 위 밉을 쌍선형으로).
    pub(crate) fn build_mips(&self, encoder: &mut wgpu::CommandEncoder, slot: usize) {
        for face in 0..CUBE_FACES {
            let layer = slot * CUBE_FACES + face;
            for mip in 1..self.mips as usize {
                gpu::fullscreen_pass(
                    encoder,
                    "probe3d mip pass",
                    &self.faces[layer][mip],
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    &self.mip_pipeline,
                    &self.reads[layer][mip - 1],
                );
            }
        }
    }
}

impl ProbeTargets {
    /// 칸 `slot` 면 `face`의 평균색(마지막 밉, 1텍셀)을 3D 텍스처 `to`의 `at` 칸에 복사한다.
    pub(crate) fn copy_average(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        face: usize,
        to: &wgpu::Texture,
        at: [u32; 3],
    ) {
        let layer = u32::try_from(slot * CUBE_FACES + face).unwrap_or(u32::MAX);
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: self.mips - 1,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: to,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: at[0],
                    y: at[1],
                    z: at[2],
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// 칸 `slot`의 면 여섯에 불투명·하늘을 그린다. `groups` = 면마다의 프레임 묶음, `pipelines` = (PBR, 하늘).
pub(crate) fn capture_faces(
    encoder: &mut wgpu::CommandEncoder,
    targets: &ProbeTargets,
    slot: usize,
    groups: &[wgpu::BindGroup],
    (pbr, sky): (&wgpu::RenderPipeline, &wgpu::RenderPipeline),
    scene: &CaptureScene<'_>,
) {
    for (face, group) in groups.iter().enumerate().take(CUBE_FACES) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe3d pass"),
            color_attachments: &[Some(gpu::color_attachment(
                targets.face(slot, face),
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            ))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, group, &[]);
        pass.set_bind_group(1, scene.geometry.group(), &[]);
        pass.set_pipeline(pbr);
        for batch in &scene.geometry.capture_batches {
            let Some(material) = scene
                .materials
                .get(&batch.material)
                .filter(|_| scene.geometry.has_mesh(&batch.mesh))
            else {
                continue;
            };
            pass.set_bind_group(2, material, &[]);
            scene.geometry.draw(&mut pass, batch);
        }
        if scene.sky {
            pass.set_pipeline(sky);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// 프로브 굽기: 면 여섯의 프레임 값·그룹, 표본 1개 파이프라인, 칸마다 구운 열쇠.
pub(crate) struct Probes {
    targets: ProbeTargets,
    buffers: Vec<wgpu::Buffer>,
    groups: Vec<wgpu::BindGroup>,
    pbr: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    baked: [Option<u64>; PROBES],
    /// 이번 프레임에 굽는 칸
    slot: Option<usize>,
    /// 지금까지 구운 수
    bakes: u32,
}

/// 프로브 면에 그릴 장면.
pub(crate) struct CaptureScene<'a> {
    pub geometry: &'a Geometry,
    pub materials: &'a Materials,
    pub sky: bool,
}

impl Probes {
    /// `layouts` = 프레임·물체·머티리얼.
    pub(crate) fn new(device: &wgpu::Device, layouts: &[&wgpu::BindGroupLayout; 3]) -> Self {
        Self {
            targets: ProbeTargets::new(device, PROBES, PROBE_SIZE, PROBE_MIPS),
            buffers: (0..CUBE_FACES)
                .map(|_| gpu::uniform_for::<FrameUniform>(device, "probe3d frame"))
                .collect(),
            groups: Vec::new(),
            pbr: pbr_pipeline(device, layouts, PbrKind::DoubleSided, 1, None),
            sky: sky_pipeline(device, layouts[0], 1),
            baked: [None; PROBES],
            slot: None,
            bakes: 0,
        }
    }

    /// 장면이 읽는 프로브 큐브 배열.
    pub(crate) fn array(&self) -> &wgpu::TextureView {
        &self.targets.array
    }

    /// 이번 프레임에 굽는지.
    pub(crate) fn baking(&self) -> bool {
        self.slot.is_some()
    }

    /// 캡처 파이프라인 (PBR, 하늘).
    pub(crate) fn pipelines(&self) -> (&wgpu::RenderPipeline, &wgpu::RenderPipeline) {
        (&self.pbr, &self.sky)
    }

    /// 면 여섯의 프레임 묶음을 만든다 (굽는 중에는 빈 프로브를 읽는다).
    pub(crate) fn face_groups(
        &self,
        device: &wgpu::Device,
        frame: &Frame,
        textures: &FrameTextures<'_>,
    ) -> Vec<wgpu::BindGroup> {
        let face = FrameTextures {
            probes: &self.targets.dummy,
            ..*textures
        };
        self.buffers
            .iter()
            .map(|buffer| frame.group_with(device, buffer, &face))
            .collect()
    }

    /// 프레임 묶음이 바뀐 뒤 새로 만든 면 묶음을 넣는다.
    pub(crate) fn set_face_groups(&mut self, groups: Vec<wgpu::BindGroup>) {
        self.groups = groups;
    }

    /// 다시 구울 프로브를 하나 골라 면 여섯의 프레임 값을 쓴다 (한 프레임에 하나).
    pub(crate) fn choose(
        &mut self,
        queue: &wgpu::Queue,
        probes: &[Probe3dData],
        uniform: &FrameUniform,
    ) {
        self.slot = None;
        for (slot, probe) in probes.iter().enumerate().take(PROBES) {
            if self.baked[slot] == Some(probe.key) {
                continue;
            }
            for (face, buffer) in self.buffers.iter().enumerate() {
                let mut u = *uniform;
                let m = face_view_proj(face, probe.position);
                u.view_proj = m.to_cols_array_2d();
                u.inv_view_proj = m.inverse().to_cols_array_2d();
                u.params[0] = 1.0;
                u.probes = [[0.0; 4]; 8];
                u.scene_params = [0.0; 4];
                queue.write_buffer(buffer, 0, bytemuck::bytes_of(&u));
            }
            self.baked[slot] = Some(probe.key);
            self.slot = Some(slot);
            self.bakes += 1;
            break;
        }
    }

    /// 굽기 그리기 수 (이번 프레임에 굽지 않으면 0).
    pub(crate) fn draws(&self, geometry: &Geometry) -> u32 {
        if self.slot.is_some() {
            u32::try_from(CUBE_FACES * (geometry.capture_batches.len() + 1)).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    /// 프로브 하나를 굽는다: 면 여섯에 불투명·하늘을 그리고 밉을 만든다.
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, scene: &CaptureScene<'_>) {
        let Some(slot) = self.slot else {
            return;
        };
        capture_faces(
            encoder,
            &self.targets,
            slot,
            &self.groups,
            (&self.pbr, &self.sky),
            scene,
        );
        self.targets.build_mips(encoder, slot);
    }

    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> String {
        format!(
            "큐브 배열 {PROBE_SIZE}×{PROBE_SIZE} × {PROBES}칸, 밉 {PROBE_MIPS} (구움 {}번, 굽힌 칸 {})",
            self.bakes,
            self.baked.iter().filter(|b| b.is_some()).count()
        )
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
