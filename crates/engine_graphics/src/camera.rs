//! 2D 카메라 따라가기·흔들림·픽셀 스냅과 이번 프레임의 화면 카메라(`CameraView2d`).

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::{Component, Entity, Name, Query, Res, ResMut, Without};
use engine_reflect::Reflect;
use engine_time::Time;
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec2, DVec3, Vec2};

use crate::Camera2d;

/// 렌더 대상 크기 리소스 (물리 픽셀)와 화면 배율. 렌더러가 매 프레임 채운다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// 너비
    pub width: u32,
    /// 높이
    pub height: u32,
    /// 화면 배율 (물리 픽셀 / 논리 픽셀, Retina 창 = 2, 오프스크린 = 1)
    pub scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            scale: 1.0,
        }
    }
}

impl Viewport {
    /// 크기 (픽셀).
    #[must_use]
    #[expect(clippy::cast_precision_loss, reason = "화면 크기는 f32로 정확하다")]
    pub fn size(self) -> Vec2 {
        Vec2::new(self.width.max(1) as f32, self.height.max(1) as f32)
    }
}

/// 대상을 따라가는 2D 카메라. `Camera2d`와 같은 엔티티에, 부모 없이 둔다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CameraFollow {
    /// 따라갈 엔티티 이름 (`Name`)
    pub target: String,
    /// 대상 기준 카메라 중심 위치
    pub offset: Vec2,
    /// 대상이 화면 중심에서 이 거리(월드 단위, 가로·세로 반폭) 안이면 카메라가 움직이지 않는다
    pub deadzone: Vec2,
    /// 따라잡는 시간 상수 (초, 0 = 즉시)
    pub smoothing: f32,
    /// 보여 줄 월드 영역 최솟값 (축마다 `bounds_max`가 더 클 때만 제한)
    pub bounds_min: Vec2,
    /// 보여 줄 월드 영역 최댓값
    pub bounds_max: Vec2,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: FollowCache,
}

impl Default for CameraFollow {
    fn default() -> Self {
        Self {
            target: String::new(),
            offset: Vec2::ZERO,
            deadzone: Vec2::ZERO,
            smoothing: 0.15,
            bounds_min: Vec2::ZERO,
            bounds_max: Vec2::ZERO,
            cache: FollowCache::default(),
        }
    }
}

/// `CameraFollow`의 실행 중 상태.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FollowCache {
    target: Option<Entity>,
    started: bool,
}

impl CameraFollow {
    /// 이름이 `target`인 엔티티를 따라간다.
    #[must_use]
    pub fn new(target: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            ..Self::default()
        }
    }

    /// 지금 따라가는 엔티티.
    #[must_use]
    pub fn target_entity(&self) -> Option<Entity> {
        self.cache.target
    }
}

/// 카메라 흔들림 (트라우마 방식): 트라우마² × 진폭만큼 매끄러운 잡음으로 흔들고, 트라우마는 시간에 따라 준다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CameraShake {
    /// 지금 트라우마 0~1
    pub trauma: f32,
    /// 초당 줄어드는 트라우마
    pub decay: f32,
    /// 최대 흔들림 (월드 단위)
    pub amplitude: Vec2,
    /// 초당 흔들림 횟수
    pub frequency: f32,
    /// 이번 프레임 흔들림 (저장하지 않음)
    #[reflect(skip)]
    pub offset: Vec2,
}

impl Default for CameraShake {
    fn default() -> Self {
        Self {
            trauma: 0.0,
            decay: 1.5,
            amplitude: Vec2::new(8.0, 8.0),
            frequency: 18.0,
            offset: Vec2::ZERO,
        }
    }
}

impl CameraShake {
    /// 트라우마를 더한다 (최대 1).
    pub fn add_trauma(&mut self, amount: f32) {
        self.trauma = (self.trauma + amount).clamp(0.0, 1.0);
    }
}

/// 이번 프레임에 그릴 2D 카메라: 우선순위가 가장 높은 `Camera2d` + 흔들림 + 픽셀 스냅.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraView2d {
    /// 카메라 엔티티 (없으면 원점·배율 1)
    pub entity: Option<Entity>,
    /// 화면 중심의 월드 위치
    pub position: DVec3,
    /// 확대 배율
    pub zoom: f32,
    /// 픽셀 퍼펙트: 스프라이트 위치를 월드 1단위에 맞춘다
    pub pixel_perfect: bool,
}

impl Default for CameraView2d {
    fn default() -> Self {
        Self {
            entity: None,
            position: DVec3::ZERO,
            zoom: 1.0,
            pixel_perfect: false,
        }
    }
}

impl CameraView2d {
    /// 화면 픽셀(왼쪽 위 0,0, 아래로 +y) → 월드 위치.
    #[must_use]
    pub fn screen_to_world(&self, screen: Vec2, viewport: Viewport) -> DVec2 {
        let d = (screen - viewport.size() * 0.5) / self.zoom;
        self.position.truncate() + DVec2::new(f64::from(d.x), -f64::from(d.y))
    }

    /// 월드 위치 → 화면 픽셀.
    #[must_use]
    pub fn world_to_screen(&self, world: DVec2, viewport: Viewport) -> Vec2 {
        let d = (world - self.position.truncate()).as_vec2() * self.zoom;
        viewport.size() * 0.5 + Vec2::new(d.x, -d.y)
    }

    /// 화면에 보이는 월드 영역 `[최소, 최대]`.
    #[must_use]
    pub fn visible(&self, viewport: Viewport) -> [DVec2; 2] {
        let half = (viewport.size() * 0.5 / self.zoom).as_dvec2();
        let center = self.position.truncate();
        [center - half, center + half]
    }
}

fn clamp_axis(center: f64, half: f64, min: f32, max: f32) -> f64 {
    let (min, max) = (f64::from(min), f64::from(max));
    if max <= min {
        center
    } else if max - min <= 2.0 * half {
        f64::midpoint(min, max)
    } else {
        center.clamp(min + half, max - half)
    }
}

pub(crate) fn follow_cameras(
    time: Res<Time>,
    viewport: Res<Viewport>,
    mut targets: Query<(Entity, &Name, &GlobalTransform), Without<Camera2d>>,
    mut cameras: Query<(
        &mut CameraFollow,
        &Camera2d,
        &mut Transform,
        &mut GlobalTransform,
    )>,
) {
    let dt = f64::from(time.delta_secs());
    for (follow, camera, transform, global) in &mut cameras {
        let cached = follow
            .cache
            .target
            .and_then(|e| targets.get_mut(e))
            .filter(|(_, name, _)| name.as_str() == follow.target)
            .map(|(e, _, g)| (e, g.translation));
        let found = cached.or_else(|| {
            targets
                .iter_mut()
                .find(|(_, name, _)| name.as_str() == follow.target)
                .map(|(e, _, g)| (e, g.translation))
        });
        let Some((entity, at)) = found else {
            follow.cache.target = None;
            continue;
        };
        follow.cache.target = Some(entity);
        let current = transform.translation.truncate();
        let goal = at.truncate() + follow.offset.as_dvec2();
        let dz = follow.deadzone.as_dvec2();
        let d = goal - current;
        let pull = DVec2::new(d.x - d.x.clamp(-dz.x, dz.x), d.y - d.y.clamp(-dz.y, dz.y));
        let mut next = if !follow.cache.started || follow.smoothing <= 0.0 {
            goal
        } else {
            current + pull * (1.0 - (-dt / f64::from(follow.smoothing)).exp())
        };
        follow.cache.started = true;
        let half = (viewport.size() * 0.5 / camera.effective_zoom(*viewport)).as_dvec2();
        next.x = clamp_axis(next.x, half.x, follow.bounds_min.x, follow.bounds_max.x);
        next.y = clamp_axis(next.y, half.y, follow.bounds_min.y, follow.bounds_max.y);
        transform.translation.x = next.x;
        transform.translation.y = next.y;
        global.translation.x = next.x;
        global.translation.y = next.y;
    }
}

/// -1~1 매끄러운 1차원 잡음 (정수 격자 값 + 부드러운 보간).
fn noise(seed: u32, t: f64) -> f32 {
    let hash = |i: i64| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "해시 비트"
        )]
        let mut x = (i as u32) ^ seed.wrapping_mul(0x9E37_79B9);
        x = (x ^ (x >> 16)).wrapping_mul(0x7FEB_352D);
        x = (x ^ (x >> 15)).wrapping_mul(0x846C_A68B);
        x ^= x >> 16;
        #[expect(clippy::cast_possible_truncation, reason = "0~1 값")]
        let unit = (f64::from(x) / f64::from(u32::MAX)) as f32;
        unit * 2.0 - 1.0
    };
    let floor = t.floor();
    #[expect(clippy::cast_possible_truncation, reason = "잡음 격자 번호")]
    let i = floor as i64;
    #[expect(clippy::cast_possible_truncation, reason = "0~1 보간 계수")]
    let f = (t - floor) as f32;
    let s = f * f * (3.0 - 2.0 * f);
    hash(i) + (hash(i + 1) - hash(i)) * s
}

pub(crate) fn shake_cameras(time: Res<Time>, mut shakes: Query<(Entity, &mut CameraShake)>) {
    let t = time.elapsed_secs();
    for (entity, shake) in &mut shakes {
        shake.trauma = (shake.trauma - shake.decay * time.delta_secs()).max(0.0);
        let power = shake.trauma * shake.trauma;
        #[expect(clippy::cast_possible_truncation, reason = "엔티티별 잡음 씨앗")]
        let seed = entity.to_bits() as u32;
        let phase = t * f64::from(shake.frequency);
        shake.offset = Vec2::new(noise(seed, phase), noise(seed ^ 0xA5A5, phase + 17.0))
            * shake.amplitude
            * power;
    }
}

pub(crate) fn update_view(
    mut cameras: Query<(Entity, &Camera2d, &GlobalTransform)>,
    mut shakes: Query<&CameraShake>,
    viewport: Res<Viewport>,
    mut view: ResMut<CameraView2d>,
) {
    let top = cameras
        .iter_mut()
        .max_by_key(|(_, c, _)| c.order)
        .map(|(e, c, g)| (e, *c, g.translation));
    let Some((entity, camera, mut position)) = top else {
        *view = CameraView2d::default();
        return;
    };
    if let Some(shake) = shakes.get_mut(entity) {
        position += shake.offset.as_dvec2().extend(0.0);
    }
    let zoom = camera.effective_zoom(*viewport);
    let pixel_perfect = camera.resolution.x > 0.0 && camera.resolution.y > 0.0;
    let step = if pixel_perfect {
        1.0
    } else {
        1.0 / f64::from(zoom)
    };
    if camera.pixel_snap || pixel_perfect {
        position.x = (position.x / step).round() * step;
        position.y = (position.y / step).round() * step;
    }
    *view = CameraView2d {
        entity: Some(entity),
        position,
        zoom,
        pixel_perfect,
    };
}

/// 2D 카메라 상태: 화면 중심·배율·보이는 월드 영역·따라가기 대상·흔들림. `x`,`y`를 주면 그 화면 픽셀의 월드 위치도.
#[derive(Reflect, Default)]
pub struct CameraStatus {
    /// 월드로 바꿀 화면 x (픽셀, 왼쪽 위 기준)
    x: Option<f32>,
    /// 화면 y
    y: Option<f32>,
}

impl Command for CameraStatus {
    const NAME: &'static str = "camera.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let view = world
            .resource::<CameraView2d>()
            .copied()
            .unwrap_or_default();
        let viewport = world.resource::<Viewport>().copied().unwrap_or_default();
        let [lo, hi] = view.visible(viewport);
        let follow = view
            .entity
            .and_then(|e| world.get::<CameraFollow>(e))
            .map(|f| {
                json!({
                    "target": f.target,
                    "found": f.cache.target.is_some(),
                    "deadzone": [f.deadzone.x, f.deadzone.y],
                    "smoothing": f.smoothing,
                })
            });
        let shake = view
            .entity
            .and_then(|e| world.get::<CameraShake>(e))
            .map(|s| json!({ "trauma": s.trauma, "offset": [s.offset.x, s.offset.y] }));
        let picked = self.x.zip(self.y).map(|(x, y)| {
            let p = view.screen_to_world(Vec2::new(x, y), viewport);
            [p.x, p.y]
        });
        Ok(json!({
            "entity": view.entity.map(|e| e.to_string()),
            "position": [view.position.x, view.position.y],
            "zoom": view.zoom,
            "pixel_perfect": view.pixel_perfect,
            "viewport": [viewport.width, viewport.height],
            "visible": { "min": [lo.x, lo.y], "max": [hi.x, hi.y] },
            "follow": follow,
            "shake": shake,
            "world_at": picked,
        }))
    }
}

/// 화면 카메라를 흔든다: 트라우마(0~1)를 더한다. 카메라에 `CameraShake`가 없으면 기본값으로 붙인다.
#[derive(Reflect, Default)]
pub struct CameraShakeCommand {
    /// 더할 트라우마 (기본 0.5)
    trauma: Option<f32>,
}

impl Command for CameraShakeCommand {
    const NAME: &'static str = "camera.shake";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx
            .world
            .resource::<CameraView2d>()
            .and_then(|v| v.entity)
            .ok_or_else(|| CommandError::new(codes::ENTITY_NOT_FOUND, "2D 카메라가 없습니다"))?;
        if !ctx.world.has::<CameraShake>(entity) {
            ctx.world.insert(entity, CameraShake::default());
        }
        let shake = ctx
            .world
            .get_mut::<CameraShake>(entity)
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "CameraShake를 붙이지 못했습니다"))?;
        shake.add_trauma(self.trauma.unwrap_or(0.5));
        Ok(json!({ "entity": entity.to_string(), "trauma": shake.trauma }))
    }
}
