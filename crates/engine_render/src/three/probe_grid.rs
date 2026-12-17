//! 라이트 프로브 격자: 상자 안 격자점마다 주변을 구워 여섯 방향 평균색을 3D 텍스처에 담는다 (위치별 확산 간접광).

use glam::Vec3;

use super::frame::{Frame, FrameTextures, FrameUniform};
use super::probe::{CUBE_FACES, CaptureScene, ProbeTargets, capture_faces, face_view_proj};
use crate::gpu;
use crate::three::HDR_FORMAT;
use crate::three::extract::Grid3dData;

/// 한 프레임에 굽는 격자점 수.
const PER_FRAME: usize = 4;
/// 격자점 캡처 면 한 변 (텍셀)과 밉 수 (마지막 밉 = 면 평균색).
const CAPTURE_SIZE: u32 = 32;
const CAPTURE_MIPS: u32 = 6;

/// 여섯 방향 색을 x로 나란히 둔 3D 텍스처 둘 (읽는 쪽, 굽는 쪽).
struct Volume {
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    counts: [u32; 3],
}

fn volume_texture(device: &wgpu::Device, label: &str, counts: [u32; 3]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: counts[0] * CUBE_FACES_U32,
            height: counts[1],
            depth_or_array_layers: counts[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// 큐브 면 수 (텍스처 좌표 계산용).
const CUBE_FACES_U32: u32 = 6;

impl Volume {
    fn new(device: &wgpu::Device, counts: [u32; 3]) -> Self {
        let textures =
            ["probe grid a", "probe grid b"].map(|label| volume_texture(device, label, counts));
        let views =
            [0, 1].map(|i: usize| textures[i].create_view(&wgpu::TextureViewDescriptor::default()));
        Self {
            textures,
            views,
            counts,
        }
    }
}

/// 격자 굽기 상태와 구운 3D 텍스처.
pub(crate) struct ProbeGrid {
    capture: ProbeTargets,
    buffers: Vec<wgpu::Buffer>,
    groups: Vec<wgpu::BindGroup>,
    none: wgpu::TextureView,
    volume: Option<Volume>,
    /// 장면이 읽는 텍스처 번호
    front: usize,
    /// 굽고 있는 격자의 열쇠
    key: Option<u64>,
    /// 끝난 바퀴 수 (0이면 아직 읽을 것이 없다)
    passes: u32,
    /// 이번 바퀴에서 다음에 구울 격자점
    next: u32,
    /// 이번 프레임에 굽는 격자점 수
    baking: u32,
    /// 이번 프레임에 굽는 격자점의 텍스처 칸
    cells: [[u32; 3]; PER_FRAME],
    /// 읽는 텍스처가 바뀐 횟수 (묶음을 다시 만들지 정한다)
    generation: u32,
}

impl ProbeGrid {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let none = volume_texture(device, "probe grid none", [1, 1, 1])
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            capture: ProbeTargets::new(device, PER_FRAME, CAPTURE_SIZE, CAPTURE_MIPS),
            buffers: (0..PER_FRAME * CUBE_FACES)
                .map(|_| gpu::uniform_for::<FrameUniform>(device, "probe grid frame"))
                .collect(),
            groups: Vec::new(),
            none,
            volume: None,
            front: 0,
            key: None,
            passes: 0,
            next: 0,
            baking: 0,
            cells: [[0; 3]; PER_FRAME],
            generation: 0,
        }
    }

    /// 지난 프레임에 구운 만큼 나아가고, 읽을 수 있는 격자가 있으면 프레임 값에 넣는다.
    pub(crate) fn begin(&mut self, grid: Option<&Grid3dData>, uniform: &mut FrameUniform) {
        let baked = std::mem::take(&mut self.baking);
        let Some(grid) = grid else {
            self.key = None;
            return;
        };
        if self.key != Some(grid.key) {
            self.key = Some(grid.key);
            self.passes = 0;
            self.next = 0;
        } else if baked > 0 {
            self.next += baked;
            if self.next >= grid.total() {
                self.next = 0;
                self.passes += 1;
                self.front = 1 - self.front;
                self.generation += 1;
            }
        }
        let sized = self
            .volume
            .as_ref()
            .is_some_and(|v| v.counts == grid.counts);
        if self.passes > 0 && sized {
            #[expect(
                clippy::cast_precision_loss,
                reason = "축마다 격자점 수는 상한(16) 이하라 f32로 정확히 표현된다"
            )]
            let counts = grid.counts.map(|c| c as f32);
            uniform.grid_center = grid.center.extend(grid.intensity).to_array();
            uniform.grid_extent = grid.extent.extend(1.0).to_array();
            uniform.grid_counts = [counts[0], counts[1], counts[2], 0.0];
        }
    }

    /// 텍스처를 격자 크기에 맞추고, 남은 바퀴가 있으면 이번 프레임에 구울 격자점의 프레임 값을 쓴다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        grid: Option<&Grid3dData>,
        uniform: &FrameUniform,
    ) {
        let Some(grid) = grid else {
            return;
        };
        if self.volume.as_ref().is_none_or(|v| v.counts != grid.counts) {
            self.volume = Some(Volume::new(device, grid.counts));
            self.passes = 0;
            self.next = 0;
            self.generation += 1;
        }
        if self.passes >= grid.bounces {
            return;
        }
        let total = grid.total();
        let mut baking = 0;
        for slot in 0..PER_FRAME {
            let index = self.next + u32::try_from(slot).unwrap_or(u32::MAX);
            if index >= total {
                break;
            }
            let cell = grid.cell(index);
            let position = grid.position(cell);
            for face in 0..CUBE_FACES {
                let mut u = *uniform;
                let m = face_view_proj(face, position);
                u.view_proj = m.to_cols_array_2d();
                u.inv_view_proj = m.inverse().to_cols_array_2d();
                u.params[0] = 1.0;
                u.scene_params = [0.0; 4];
                queue.write_buffer(
                    &self.buffers[slot * CUBE_FACES + face],
                    0,
                    bytemuck::bytes_of(&u),
                );
            }
            self.cells[slot] = cell;
            baking += 1;
        }
        self.baking = baking;
    }

    /// 장면이 읽는 격자 텍스처 (없으면 빈 것).
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        self.volume
            .as_ref()
            .map_or(&self.none, |v| &v.views[self.front])
    }

    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// 이번 프레임에 굽는지.
    pub(crate) fn baking(&self) -> bool {
        self.baking > 0
    }

    /// 격자점 면들의 프레임 묶음을 만든다.
    pub(crate) fn face_groups(
        &self,
        device: &wgpu::Device,
        frame: &Frame,
        textures: &FrameTextures<'_>,
    ) -> Vec<wgpu::BindGroup> {
        self.buffers
            .iter()
            .map(|buffer| frame.group_with(device, buffer, textures))
            .collect()
    }

    /// 프레임 묶음이 바뀐 뒤 새로 만든 면 묶음을 넣는다.
    pub(crate) fn set_face_groups(&mut self, groups: Vec<wgpu::BindGroup>) {
        self.groups = groups;
    }

    /// 굽기 그리기 수 (이번 프레임에 굽지 않으면 0).
    pub(crate) fn draws(&self, scene: &CaptureScene<'_>) -> u32 {
        let faces = self.baking * CUBE_FACES_U32;
        faces * (u32::try_from(scene.geometry.capture_batches.len()).unwrap_or(u32::MAX) + 1)
    }

    /// 이번 프레임 격자점들을 굽는다: 면 여섯을 그리고 평균색(마지막 밉)을 굽는 쪽 텍스처의 제 칸에 복사한다.
    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &CaptureScene<'_>,
        pipelines: (&wgpu::RenderPipeline, &wgpu::RenderPipeline),
    ) {
        let Some(volume) = self.volume.as_ref().filter(|_| self.baking > 0) else {
            return;
        };
        let back = &volume.textures[1 - self.front];
        for slot in 0..self.baking as usize {
            let Some(groups) = self.groups.get(slot * CUBE_FACES..(slot + 1) * CUBE_FACES) else {
                return;
            };
            capture_faces(encoder, &self.capture, slot, groups, pipelines, scene);
            self.capture.build_mips(encoder, slot);
            let [x, y, z] = self.cells[slot];
            for face in 0..CUBE_FACES_U32 {
                let at = [face * volume.counts[0] + x, y, z];
                self.capture
                    .copy_average(encoder, slot, face as usize, back, at);
            }
        }
    }

    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self, grid: Option<&Grid3dData>) -> Option<String> {
        let (volume, grid) = (self.volume.as_ref()?, grid?);
        let [x, y, z] = volume.counts;
        let state = if self.passes >= grid.bounces {
            "끝남".to_owned()
        } else {
            format!("굽는 중 {}/{}", self.next, grid.total())
        };
        Some(format!(
            "격자 {x}×{y}×{z} ({}점), 바퀴 {}/{} ({state})",
            grid.total(),
            self.passes.min(grid.bounces),
            grid.bounces
        ))
    }
}

impl Grid3dData {
    /// 격자점 수.
    pub(crate) fn total(&self) -> u32 {
        self.counts.iter().product()
    }

    /// `index`번째 격자점의 칸 (x가 가장 빨리 돈다).
    pub(crate) fn cell(&self, index: u32) -> [u32; 3] {
        let [nx, ny, _] = self.counts;
        [index % nx, (index / nx) % ny, index / (nx * ny)]
    }

    /// 칸 가운데의 카메라 기준 위치.
    pub(crate) fn position(&self, cell: [u32; 3]) -> Vec3 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "칸 번호·격자점 수는 상한(16) 이하라 f32로 정확히 표현된다"
        )]
        let at = Vec3::from_array(std::array::from_fn(|i| {
            (cell[i] as f32 + 0.5) / self.counts[i] as f32
        }));
        self.center + (at * 2.0 - 1.0) * self.extent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_points_sit_at_cell_centres_and_cover_every_cell_once() {
        let grid = Grid3dData {
            center: Vec3::new(1.0, 2.0, 3.0),
            extent: Vec3::new(4.0, 1.0, 2.0),
            counts: [4, 2, 3],
            intensity: 1.0,
            bounces: 1,
            key: 0,
        };
        assert_eq!(grid.total(), 24);
        let cells: std::collections::HashSet<[u32; 3]> =
            (0..grid.total()).map(|i| grid.cell(i)).collect();
        assert_eq!(cells.len(), 24, "칸마다 한 번");
        let near = |cell, want: Vec3| grid.position(cell).distance(want) < 1e-5;
        assert!(near([0, 0, 0], Vec3::new(-2.0, 1.5, 1.0 + 2.0 / 3.0)));
        assert!(near([3, 1, 2], Vec3::new(4.0, 2.5, 5.0 - 2.0 / 3.0)));
    }
}
