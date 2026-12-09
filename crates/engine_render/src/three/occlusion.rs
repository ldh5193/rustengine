//! 가림 컬링: 깊이 프리패스를 타일별 가장 먼 깊이로 줄여 CPU로 읽고, 그 뒤에 완전히 숨은 물체를 그리지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use glam::{DVec3, Mat4, Vec3};

use super::shaders;
use crate::gpu;

/// 타일 한 변 (픽셀).
const TILE: u32 = 16;
/// 한 물체가 덮는 타일이 이보다 많으면 검사하지 않고 그린다.
const MAX_TILES: usize = 256;
/// 경계 구를 이만큼 키워 검사한다 (읽기가 몇 프레임 늦는 만큼의 여유).
const MARGIN: f32 = 1.15;
const TILE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

const FREE: u8 = 0;
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;

/// 깊이를 찍은 프레임의 카메라.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    /// 투영 × 시점 (카메라 기준)
    pub projection: Mat4,
    /// 카메라 월드 위치
    pub eye: DVec3,
    /// 투영 배율 (x, y)
    pub scale: (f32, f32),
}

struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    view: Option<View>,
    tiles: (u32, u32),
}

/// 타일 텍스처와 그 뷰, 깊이를 읽는 묶음, 타일 수.
struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    size: (u32, u32),
}

/// CPU로 읽어 온 타일별 가장 먼 깊이 (reverse-Z: 가장 작은 값).
#[derive(Debug, Clone)]
pub(crate) struct Tiles {
    pub view: View,
    pub size: (u32, u32),
    pub depth: Vec<f32>,
}

impl Tiles {
    /// 지금 카메라 기준 경계 구(가운데 xyz, 반지름)가 완전히 가려졌는지.
    #[must_use]
    pub(crate) fn hides(&self, sphere: [f32; 4], eye: DVec3) -> bool {
        let radius = sphere[3] * MARGIN;
        if radius <= 0.0 {
            return false;
        }
        let center = Vec3::new(sphere[0], sphere[1], sphere[2]) + (eye - self.view.eye).as_vec3();
        let clip = self.view.projection * center.extend(1.0);
        // 가까운 평면에 걸치면 그린다.
        if clip.w <= radius {
            return false;
        }
        let (rx, ry) = (
            radius * self.view.scale.0 / clip.w,
            radius * self.view.scale.1 / clip.w,
        );
        let (cx, cy) = (clip.x / clip.w, clip.y / clip.w);
        if cx - rx < -1.0 || cx + rx > 1.0 || cy - ry < -1.0 || cy + ry > 1.0 {
            return false;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "타일 수는 f32로 정확히 표현된다"
        )]
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "화면 안(0..1)으로 확인한 좌표 × 타일 수"
        )]
        let tile = |ndc: f32, count: f32, flip: bool| {
            let unit = if flip {
                0.5 - ndc * 0.5
            } else {
                ndc * 0.5 + 0.5
            };
            ((unit * count) as usize).min(count as usize - 1)
        };
        let (x0, x1) = (tile(cx - rx, w, false), tile(cx + rx, w, false));
        let (y0, y1) = (tile(cy + ry, h, true), tile(cy - ry, h, true));
        if (x1 - x0 + 1) * (y1 - y0 + 1) > MAX_TILES {
            return false;
        }
        // 무한 reverse-Z: 깊이값 = clip.z / 시점 깊이. 구의 가장 가까운 점이 타일의 가장 먼 깊이보다 멀어야 가려진 것.
        let nearest = clip.z / (clip.w - radius);
        let stride = self.size.0 as usize;
        (y0..=y1).all(|y| (x0..=x1).all(|x| nearest < self.depth[y * stride + x]))
    }
}

/// 타일 깊이를 만드는 패스와 읽기 버퍼.
pub(crate) struct Occlusion {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    target: Option<Target>,
    readbacks: Vec<Readback>,
    /// 이번 프레임에 복사할 읽기 버퍼 번호
    armed: Option<usize>,
    /// 가장 최근에 읽은 타일
    pub tiles: Option<Tiles>,
}

fn padded(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

impl Occlusion {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "occlusion3d",
            &[gpu::texture_entry(0, wgpu::TextureSampleType::Depth)],
        );
        let module = gpu::shader(
            device,
            "occlusion3d",
            &[crate::shaders::FULLSCREEN_VS, shaders::OCCLUSION_TILES],
        );
        let pipeline = gpu::fullscreen_pipeline(
            device,
            "occlusion3d",
            &[&layout],
            &module,
            "fs_main",
            gpu::color_target(TILE_FORMAT, None),
        );
        Self {
            layout,
            pipeline,
            target: None,
            readbacks: Vec::new(),
            armed: None,
            tiles: None,
        }
    }

    /// 끄면 읽은 타일을 버린다.
    pub(crate) fn disable(&mut self) {
        self.armed = None;
        self.tiles = None;
    }

    /// 이번 프레임 깊이를 찍을 준비를 하고, 도착한 읽기를 받는다. `depth` = 깊이 프리패스.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        screen: (u32, u32),
        camera: View,
    ) {
        // 매핑 콜백만 돌린다: 실패하면 읽기가 다음 프레임으로 밀릴 뿐이다.
        let _ = device.poll(wgpu::PollType::Poll);
        self.collect();
        let size = (
            screen.0.div_ceil(TILE).max(1),
            screen.1.div_ceil(TILE).max(1),
        );
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            let texture = gpu::texture(
                device,
                "occlusion3d tiles",
                size,
                1,
                TILE_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = gpu::bind_group(
                device,
                "occlusion3d",
                &self.layout,
                &[wgpu::BindingResource::TextureView(depth)],
            );
            let bytes = u64::from(padded(size.0)) * u64::from(size.1);
            self.readbacks = (0..3)
                .map(|_| Readback {
                    buffer: gpu::buffer(
                        device,
                        "occlusion3d readback",
                        bytes,
                        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    ),
                    state: Arc::new(AtomicU8::new(FREE)),
                    view: None,
                    tiles: size,
                })
                .collect();
            self.target = Some(Target {
                texture,
                view,
                group,
                size,
            });
            self.tiles = None;
        }
        self.armed = self
            .readbacks
            .iter()
            .position(|r| r.state.load(Ordering::Acquire) == FREE);
        if let Some(readback) = self.armed.and_then(|i| self.readbacks.get_mut(i)) {
            readback.view = Some(camera);
        }
    }

    /// 깊이 프리패스 텍스처가 새로 만들어졌으면 묶음을 버린다.
    pub(crate) fn reset(&mut self) {
        self.target = None;
        self.tiles = None;
    }

    fn collect(&mut self) {
        for readback in &mut self.readbacks {
            if readback.state.load(Ordering::Acquire) != READY {
                continue;
            }
            let (w, h) = readback.tiles;
            let row = padded(w) as usize;
            let depth: Vec<f32> = match readback.buffer.get_mapped_range(..) {
                Ok(data) => (0..h as usize)
                    .flat_map(|y| {
                        data[y * row..y * row + w as usize * 4]
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|c| f32::from_le_bytes(*c))
                            .collect::<Vec<_>>()
                    })
                    .collect(),
                Err(_) => Vec::new(),
            };
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
            if let Some(view) = readback.view.take()
                && depth.len() == (w * h) as usize
            {
                self.tiles = Some(Tiles {
                    view,
                    size: (w, h),
                    depth,
                });
            }
        }
    }

    /// 그리기 수 (찍지 않으면 0).
    pub(crate) fn draws(&self) -> u32 {
        u32::from(self.armed.is_some() && self.target.is_some())
    }

    /// 타일 깊이를 만들고 빈 읽기 버퍼에 복사한다.
    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder) {
        let (Some(readback), Some(target)) =
            (self.armed.and_then(|i| self.readbacks.get(i)), &self.target)
        else {
            return;
        };
        let size = target.size;
        gpu::fullscreen_pass(
            encoder,
            "occlusion3d pass",
            &target.view,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            &self.pipeline,
            &target.group,
        );
        encoder.copy_texture_to_buffer(
            target.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded(size.0)),
                    rows_per_image: Some(size.1),
                },
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        readback.state.store(COPIED, Ordering::Release);
    }

    /// 제출한 뒤: 복사한 버퍼를 읽기 시작한다.
    pub(crate) fn after_submit(&self) {
        for readback in &self.readbacks {
            if readback
                .state
                .compare_exchange(COPIED, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let state = Arc::clone(&readback.state);
                readback
                    .buffer
                    .map_async(wgpu::MapMode::Read, .., move |result| {
                        state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiles(depth: f32) -> Tiles {
        use glam::camera::rh::proj::directx::perspective_infinite_reverse;
        let fov = 60f32.to_radians();
        let scale = 1.0 / (fov * 0.5).tan();
        Tiles {
            view: View {
                projection: perspective_infinite_reverse(fov, 1.0, 0.1),
                eye: DVec3::ZERO,
                scale: (scale, scale),
            },
            size: (8, 8),
            depth: vec![depth; 64],
        }
    }

    #[test]
    fn sphere_behind_a_wall_is_hidden_but_not_in_front_or_off_screen() {
        // 벽이 5 m 앞에 화면을 다 덮는다: 깊이값 = 가까운 평면 0.1 / 5
        let wall = tiles(0.1 / 5.0);
        assert!(wall.hides([0.0, 0.0, -10.0, 0.5], DVec3::ZERO), "벽 뒤");
        assert!(!wall.hides([0.0, 0.0, -3.0, 0.5], DVec3::ZERO), "벽 앞");
        assert!(!wall.hides([0.0, 0.0, -5.4, 0.5], DVec3::ZERO), "벽에 걸침");
        assert!(
            !wall.hides([30.0, 0.0, -10.0, 0.5], DVec3::ZERO),
            "화면 밖은 판단하지 않음"
        );
        assert!(
            !tiles(0.0).hides([0.0, 0.0, -10.0, 0.5], DVec3::ZERO),
            "하늘 앞"
        );
        // 카메라가 옆으로 30 m 옮겨 갔어도 찍은 때의 자리로 되돌려 판단한다
        assert!(wall.hides([-30.0, 0.0, -10.0, 0.5], DVec3::new(30.0, 0.0, 0.0)));
    }
}
