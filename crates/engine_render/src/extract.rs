//! Extract: 게임 월드 → 렌더 데이터 (설계 §4.4 "렌더 월드 분리"). UE의 `FPrimitiveSceneProxy` 생성에 해당.
//!
//! 정밀도 규칙(§4.13)을 여기서 적용한다: 위치를 **f64로 카메라 위치를 뺀 뒤** f32로 줄인다.
//! 그래서 카메라가 원점에서 아무리 멀리 있어도 화면 근처의 물체는 떨리지 않는다.

use engine_asset::{AssetServer, Assets, Image, LoadState};
use engine_ecs::{Query, Res, ResMut};
use engine_graphics::{Camera2d, ClearColor, Color, DebugDraw, Sprite};
use engine_transform::{DVec3, GlobalTransform, Vec3};

/// 렌더 스레드로 넘길 스프라이트 하나 (모두 f32, 카메라 기준).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpriteData {
    pub center: [f32; 2],
    /// 0이면 이미지 크기를 쓴다 (렌더러가 채움).
    pub size: [f32; 2],
    pub scale: [f32; 2],
    pub axis: [f32; 2],
    pub anchor: [f32; 2],
    pub color: [f32; 4],
    pub flip_x: bool,
    pub z: f32,
    /// 이미지 번호 (`AssetId`). 0 = 단색.
    pub image: u64,
    /// 이미지를 찾거나 읽지 못함 → 자홍색으로 그린다.
    pub missing: bool,
}

/// 한 프레임의 렌더 데이터. 프레임마다 내용만 바꾸고 할당은 재사용한다.
#[derive(Debug, Default)]
pub(crate) struct ExtractedFrame {
    pub zoom: f32,
    pub clear: Color,
    pub sprites: Vec<SpriteData>,
    /// (시작, 끝, 색) — 카메라 기준.
    pub lines: Vec<([f32; 2], [f32; 2], [f32; 4])>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "카메라 기준 상대 좌표라 f32로 줄여도 화면 근처는 정밀하다 (설계 §4.13)"
)]
fn relative(position: DVec3, camera: DVec3) -> [f32; 2] {
    let d = position - camera;
    [d.x as f32, d.y as f32]
}

pub(crate) fn extract(
    sprites: Query<(&Sprite, &GlobalTransform)>,
    cameras: Query<(&Camera2d, &GlobalTransform)>,
    debug: Res<DebugDraw>,
    clear: Res<ClearColor>,
    mut server: ResMut<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let (zoom, camera) = cameras
        .iter()
        .max_by_key(|(c, _)| c.order)
        .map_or((1.0, DVec3::ZERO), |(c, t)| {
            (c.zoom.max(1e-4), t.translation)
        });
    let frame = &mut *frame;
    frame.zoom = zoom;
    frame.clear = clear.0;
    frame.sprites.clear();
    for (sprite, global) in &sprites {
        // 이미지: UID(없으면 경로)로 찾아 요청한다. 읽는 중이면 이번 프레임은 그리지 않는다.
        let (image, missing) = match &sprite.image {
            None => (0, false),
            Some(reference) => match server.resolve(reference) {
                None => (0, true),
                Some(id) => {
                    server.request(id, &mut images);
                    if images.get(id).is_some() {
                        (id.0, false)
                    } else if matches!(server.state(id), Some(LoadState::Failed(_))) {
                        (0, true)
                    } else {
                        continue;
                    }
                }
            },
        };
        let x_axis = global.rotation * Vec3::X;
        let axis = glam::Vec2::new(x_axis.x, x_axis.y).normalize_or(glam::Vec2::X);
        #[expect(clippy::cast_possible_truncation, reason = "z는 그리기 순서용")]
        let z = global.translation.z as f32;
        frame.sprites.push(SpriteData {
            center: relative(global.translation, camera),
            size: sprite.size.to_array(),
            scale: [global.scale.x, global.scale.y],
            axis: axis.to_array(),
            anchor: sprite.anchor.to_array(),
            color: sprite.color.to_array(),
            flip_x: sprite.flip_x,
            z,
            image,
            missing,
        });
    }
    // 그리는 순서: z가 작은 것부터. 같은 z면 이미지끼리 모아 그리기 호출을 줄인다.
    frame
        .sprites
        .sort_by(|a, b| a.z.total_cmp(&b.z).then(a.image.cmp(&b.image)));

    frame.lines.clear();
    let camera_2d = camera.truncate();
    debug.for_each_segment(|from, to, color| {
        let rel = |p: glam::DVec2| relative((p - camera_2d).extend(0.0), DVec3::ZERO);
        frame.lines.push((rel(from), rel(to), color.to_array()));
    });
}
