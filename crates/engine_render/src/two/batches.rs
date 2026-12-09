//! 스프라이트 묶음 (타일맵 청크): 내용이 바뀔 때만 GPU 버퍼를 만들고, 매 프레임 원점만 쓴다.

use std::collections::HashMap;

use crate::gpu;
use crate::two::extract::BatchData;

/// GPU에 올린 묶음 하나.
pub(crate) struct GpuBatch {
    revision: u64,
    image: u64,
    image_version: u32,
    pub buffer: wgpu::Buffer,
    pub count: u32,
    camera: wgpu::Buffer,
    pub group: wgpu::BindGroup,
}

/// 묶음 열쇠 → GPU 묶음. 이번 프레임 목록에 없는 열쇠는 지운다.
#[derive(Default)]
pub(crate) struct BatchCache {
    pub gpu: HashMap<u64, GpuBatch>,
    /// 올린 횟수 (`render.graph` 보고용).
    pub uploads: u64,
}

/// 새 묶음 버퍼의 최소 크기 (바이트).
const MIN_BATCH_BYTES: u64 = 256;

/// 이미지 정보: (너비, 높이, 선형 필터, 버전).
pub(crate) type ImageInfo = ([f32; 2], bool, u32);

impl BatchCache {
    /// 묶음을 맞춘다: 바뀐 것만 다시 올리고 원점 유니폼을 쓴다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        scale: [f32; 2],
        batch: &BatchData,
        image: ImageInfo,
    ) {
        let (size, linear, version) = image;
        let outdated = self.gpu.get(&batch.key).is_none_or(|g| {
            g.revision != batch.revision || g.image != batch.image || g.image_version != version
        });
        if outdated {
            let data = instances(batch, size, linear);
            let bytes: &[u8] = bytemuck::cast_slice(&data);
            let count = u32::try_from(batch.sprites.len()).unwrap_or(u32::MAX);
            match self.gpu.get_mut(&batch.key) {
                Some(gpu) if gpu.buffer.size() >= bytes.len() as u64 => {
                    queue.write_buffer(&gpu.buffer, 0, bytes);
                    gpu.revision = batch.revision;
                    gpu.image = batch.image;
                    gpu.image_version = version;
                    gpu.count = count;
                }
                _ => {
                    let buffer = gpu::buffer(
                        device,
                        "sprite batch",
                        (bytes.len() as u64)
                            .next_power_of_two()
                            .max(MIN_BATCH_BYTES),
                        wgpu::BufferUsages::VERTEX,
                    );
                    queue.write_buffer(&buffer, 0, bytes);
                    let camera = gpu::uniform_for::<[f32; 4]>(device, "sprite batch camera");
                    let group = gpu::bind_group(
                        device,
                        "sprite batch camera",
                        layout,
                        &[camera.as_entire_binding()],
                    );
                    self.gpu.insert(
                        batch.key,
                        GpuBatch {
                            revision: batch.revision,
                            image: batch.image,
                            image_version: version,
                            buffer,
                            count,
                            camera,
                            group,
                        },
                    );
                }
            }
            self.uploads += 1;
        }
        if let Some(gpu) = self.gpu.get(&batch.key) {
            let uniform = [scale[0], scale[1], batch.origin[0], batch.origin[1]];
            queue.write_buffer(&gpu.camera, 0, bytemuck::cast_slice(&uniform));
        }
    }

    /// 이번 프레임에 없는 묶음을 버린다.
    pub(crate) fn retain(&mut self, batches: &[BatchData]) {
        if self.gpu.len() > batches.len() {
            self.gpu
                .retain(|key, _| batches.iter().any(|b| b.key == *key));
        }
    }
}

/// 화면(카메라 기준 반 크기) 안에 묶음 경계가 걸치는지.
pub(crate) fn visible(batch: &BatchData, half: [f32; 2]) -> bool {
    let [x0, y0, x1, y1] = batch.bounds;
    let [ox, oy] = batch.origin;
    ox + x1 >= -half[0] && ox + x0 <= half[0] && oy + y1 >= -half[1] && oy + y0 <= half[1]
}

fn instances(batch: &BatchData, image: [f32; 2], linear: bool) -> Vec<f32> {
    let mut out = Vec::with_capacity(batch.sprites.len() * super::sprite::INSTANCE_FLOATS);
    for s in batch.sprites.iter() {
        let rect = [s.rect.x, s.rect.y, s.rect.w, s.rect.h];
        let (_, uv) = super::sprite::sprite_uv(rect, image, linear);
        out.extend_from_slice(&[
            s.center.x, s.center.y, s.size.x, s.size.y, 1.0, 0.0, 0.5, 0.5, s.color.r, s.color.g,
            s.color.b, s.color.a, uv[0], uv[1], uv[2], uv[3],
        ]);
    }
    out
}
