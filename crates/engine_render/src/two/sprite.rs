//! 스프라이트 인스턴스: 한 줄의 배치와 9-슬라이스·UV 계산, 그리는 파이프라인.

use super::shaders;
use crate::gpu;
use crate::output::alpha_target;
use crate::two::extract::SpriteData;

/// 스프라이트 인스턴스 하나의 f32 개수.
pub(crate) const INSTANCE_FLOATS: usize = 16;
/// 스프라이트 인스턴스 속성 (`INSTANCE_FLOATS`개 값).
pub(crate) const SPRITE_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
    4 => Float32x4, 5 => Float32x2, 6 => Float32x2
];

pub(crate) fn sprite_pipeline(
    device: &wgpu::Device,
    camera: &wgpu::BindGroupLayout,
    texture: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let module = gpu::shader(device, "sprite", &[shaders::SPRITE_INPUT, shaders::SPRITE]);
    let layout = gpu::pipeline_layout(device, "sprite", &[camera, texture]);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sprite"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(gpu::packed_vertices(
                &SPRITE_ATTRIBUTES,
                wgpu::VertexStepMode::Instance,
            ))],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(crate::two::material2d::stencil_state(0, false)),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(alpha_target())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// 인스턴스 한 줄 (`INSTANCE_FLOATS`개).
pub(crate) fn instance(
    sprite: &SpriteData,
    size: [f32; 2],
    color: [f32; 4],
    uv: [f32; 4],
    anchor: [f32; 2],
) -> [f32; INSTANCE_FLOATS] {
    let (u0, u1) = if sprite.flip_x {
        (uv[2], uv[0])
    } else {
        (uv[0], uv[2])
    };
    [
        sprite.center[0],
        sprite.center[1],
        size[0],
        size[1],
        sprite.axis[0],
        sprite.axis[1],
        anchor[0],
        anchor[1],
        color[0],
        color[1],
        color[2],
        color[3],
        u0,
        uv[1],
        u1,
        uv[3],
    ]
}

/// 9-슬라이스: 테두리는 이미지 픽셀 크기(× 스케일) 그대로, 가운데만 늘린 조각 최대 9개.
pub(crate) fn nine_slice(
    sprite: &SpriteData,
    size: [f32; 2],
    rect: [f32; 4],
    image: [f32; 2],
    linear: bool,
) -> Vec<[f32; INSTANCE_FLOATS]> {
    let [left, right, top, bottom] = sprite.slice;
    let [rx, ry, rw, rh] = rect;
    let (sx, sy) = (sprite.scale[0], sprite.scale[1]);
    let fit = |a: f32, b: f32, total: f32| {
        let k = if a + b > total && a + b > 0.0 {
            total / (a + b)
        } else {
            1.0
        };
        (a * k, b * k)
    };
    let (wl, wr) = fit(left * sx, right * sx, size[0]);
    let (hb, ht) = fit(bottom * sy, top * sy, size[1]);
    let widths = [wl, size[0] - wl - wr, wr];
    let heights = [hb, size[1] - hb - ht, ht];
    let px_cols = [
        (rx, left),
        (rx + left, rw - left - right),
        (rx + rw - right, right),
    ];
    let px_rows = [
        (ry + rh - bottom, bottom),
        (ry + top, rh - top - bottom),
        (ry, top),
    ];
    let mut out = Vec::with_capacity(9);
    let mut y0 = 0.0;
    for (row, &h) in heights.iter().enumerate() {
        let mut x0 = 0.0;
        for (col, &w) in widths.iter().enumerate() {
            let src = if sprite.flip_x { 2 - col } else { col };
            let (px, pw) = px_cols[src];
            let (py, ph) = px_rows[row];
            if w > 0.0 && h > 0.0 && pw > 0.0 && ph > 0.0 {
                let (_, uv) = sprite_uv([px, py, pw, ph], image, linear);
                let anchor = [
                    (sprite.anchor[0] * size[0] - x0) / w,
                    (sprite.anchor[1] * size[1] - y0) / h,
                ];
                out.push(instance(sprite, [w, h], sprite.color, uv, anchor));
            }
            x0 += w;
        }
        y0 += h;
    }
    out
}

/// 영역의 크기와 UV `[u0, v0, u1, v1]`. 선형 필터는 이웃 프레임이 번지지 않게 반 텍셀 안쪽으로.
pub(crate) fn sprite_uv(rect: [f32; 4], image: [f32; 2], linear: bool) -> ([f32; 2], [f32; 4]) {
    let [x, y, w, h] = rect;
    if w <= 0.0 || h <= 0.0 {
        return (image, [0.0, 0.0, 1.0, 1.0]);
    }
    let inset = if linear { 0.5 } else { 0.0 };
    (
        [w, h],
        [
            (x + inset) / image[0],
            (y + inset) / image[1],
            (x + w - inset) / image[0],
            (y + h - inset) / image[1],
        ],
    )
}
