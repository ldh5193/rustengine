//! M12 잡 시스템 시연: 2만 에이전트가 움직이는 끌개와 흐름장을 따라 흐르고, 지나간 자리에 열이 남는다.
//!
//! 시스템은 모두 매개변수 함수라 접근 범위를 엔진이 안다 → 겹치지 않는 것끼리 한 배치로 동시에 돈다.
//!
//! ```text
//! Update 배치 (stats.schedule):
//!   [move_attractors]                 Flow 쓰기
//!   [steer, diffuse_heat]             steer: Motion 쓰기 (par_for_each_mut) ‖ diffuse_heat: HeatField 쓰기   ← 동시에
//!   [integrate, tint]                 integrate: Transform 쓰기 (par) ‖ tint: Sprite 쓰기 + GlobalTransform·HeatField 읽기   ← 동시에
//!   [deposit_heat]                    HeatField 쓰기 + Transform 읽기
//! ```
//! UE로 치면 Mass 프로세서 여섯 개가 프래그먼트 요구(읽기/쓰기)에 따라 병렬로 도는 장면이다.

use engine::prelude::*;

/// 화면 반폭·반높이 (월드 단위 = 픽셀).
pub const HALF: Vec2 = Vec2::new(640.0, 360.0);
/// 열 격자 칸 크기 (픽셀).
pub const CELL: f32 = 8.0;
/// 끌개 수.
pub const ATTRACTORS: usize = 6;

/// 에이전트 고유 성질.
#[derive(Component, Debug, Clone, Copy)]
pub struct Agent {
    /// 끌개에 끌리는 세기.
    pub pull: f32,
    /// 최고 속도 (픽셀/초).
    pub max_speed: f32,
    /// 흐름장 위상 (에이전트마다 조금씩 다르게).
    pub phase: f32,
}

/// 속도 (픽셀/초).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Motion(pub Vec2);

/// 움직이는 끌개와 시간.
#[derive(Debug, Clone)]
pub struct Flow {
    /// 경과 시간 (초).
    pub time: f32,
    /// 끌개 위치.
    pub attractors: [Vec2; ATTRACTORS],
}

/// 열 격자: 에이전트가 지나가면 쌓이고, 퍼지며 식는다.
#[derive(Debug, Clone)]
pub struct HeatField {
    /// 가로 칸 수.
    pub width: usize,
    /// 세로 칸 수.
    pub height: usize,
    /// 칸 값 (행 우선).
    pub cells: Vec<f32>,
    scratch: Vec<f32>,
}

impl HeatField {
    fn new() -> Self {
        let width = cells_of(HALF.x * 2.0);
        let height = cells_of(HALF.y * 2.0);
        Self {
            width,
            height,
            cells: vec![0.0; width * height],
            scratch: vec![0.0; width * height],
        }
    }

    /// 위치의 칸 번호.
    #[must_use]
    pub fn index(&self, p: Vec2) -> usize {
        let x = cells_of(p.x + HALF.x).min(self.width - 1);
        let y = cells_of(p.y + HALF.y).min(self.height - 1);
        y * self.width + x
    }

    /// 전체 열의 합 (테스트·조사용).
    #[must_use]
    pub fn total(&self) -> f64 {
        self.cells.iter().map(|&c| f64::from(c)).sum()
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 안 좌표 → 칸 번호 (음수는 0으로)"
)]
fn cells_of(pixels: f32) -> usize {
    (pixels.max(0.0) / CELL) as usize
}

#[expect(clippy::cast_possible_truncation, reason = "화면 좌표는 f32로 충분")]
fn to_f32(v: f64) -> f32 {
    v as f32
}

/// 크라우드 플러그인.
pub struct CrowdPlugin {
    /// 에이전트 수.
    pub agents: u32,
}

impl Default for CrowdPlugin {
    fn default() -> Self {
        Self { agents: 20_000 }
    }
}

/// 에이전트 수 리소스 (스폰 시스템이 읽는다).
#[derive(Debug, Clone, Copy)]
pub struct CrowdSize(pub u32);

impl Plugin for CrowdPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(CrowdSize(self.agents))
            .insert_resource(Flow {
                time: 0.0,
                attractors: [Vec2::ZERO; ATTRACTORS],
            })
            .insert_resource(HeatField::new())
            .insert_resource(ClearColor(Color::srgb(0.03, 0.03, 0.06)))
            .add_startup_system(spawn_crowd)
            .add_systems(Stage::Update, toggle_threads)
            .add_systems(Stage::Update, move_attractors)
            .add_systems(Stage::Update, steer)
            .add_systems(Stage::Update, diffuse_heat)
            .add_systems(Stage::Update, integrate)
            .add_systems(Stage::Update, tint)
            .add_systems(Stage::Update, deposit_heat)
            .add_systems(Stage::PostUpdate, hud);
    }
}

fn spawn_crowd(world: &mut World) {
    let count = world.resource::<CrowdSize>().map_or(0, |s| s.0);
    world.spawn((
        Name::new("Camera"),
        Camera2d::default(),
        Transform::default(),
    ));
    let Some(mut rng) = world.resource::<Rng>().cloned() else {
        return;
    };
    for _ in 0..count {
        let x = rng.range_f32(-HALF.x, HALF.x);
        let y = rng.range_f32(-HALF.y, HALF.y);
        world.spawn((
            Transform::from_xyz(f64::from(x), f64::from(y), 0.0),
            Agent {
                pull: rng.range_f32(0.6, 1.4),
                max_speed: rng.range_f32(80.0, 160.0),
                phase: rng.range_f32(0.0, std::f32::consts::TAU),
            },
            Motion::default(),
            Sprite::color(Color::WHITE, Vec2::splat(3.0)),
        ));
    }
    if let Some(stored) = world.resource_mut::<Rng>() {
        *stored = rng;
    }
}

/// T: 스레드 1 ↔ 코어 수 (같은 장면에서 차이를 눈으로 본다).
fn toggle_threads(keys: Res<Keys>, mut jobs: ResMut<JobSettings>) {
    if keys.just_pressed(KeyCode::T) {
        // 1 스레드 ↔ 0(코어 수)
        jobs.threads = usize::from(jobs.threads != 1);
    }
}

/// 끌개가 리사주 곡선을 따라 돈다.
pub fn move_attractors(time: Res<Time>, mut flow: ResMut<Flow>) {
    flow.time += time.delta_secs();
    let t = flow.time;
    for (i, a) in flow.attractors.iter_mut().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "끌개 번호 0..6")]
        let k = i as f32;
        *a = Vec2::new(
            (t * (0.21 + k * 0.05) + k * 1.7).sin() * HALF.x * 0.8,
            (t * (0.17 + k * 0.04) + k * 2.3).cos() * HALF.y * 0.8,
        );
    }
}

/// 조향: 끌개마다 끌림 + 흐름장(사인 소용돌이) → 속도. 에이전트마다 독립이라 조각으로 나눠 여러 워커가 처리한다.
pub fn steer(time: Res<Time>, flow: Res<Flow>, mut q: Query<(&Transform, &mut Motion, &Agent)>) {
    let dt = time.delta_secs();
    let flow = &*flow;
    q.par_for_each_mut(|(transform, motion, agent)| {
        let p = Vec2::new(
            to_f32(transform.translation.x),
            to_f32(transform.translation.y),
        );
        let mut force = Vec2::ZERO;
        for a in &flow.attractors {
            let d = *a - p;
            let r2 = d.length_squared() + 900.0;
            force += d * (agent.pull * 9000.0 / (r2 * r2.sqrt()).max(1.0)) * 60.0;
        }
        // 흐름장: 세 겹의 사인 소용돌이 (무겁게: 진짜 군중 시뮬레이션의 이웃 탐색 대신)
        let t = flow.time + agent.phase;
        let mut swirl = Vec2::ZERO;
        for octave in 1..=3 {
            #[expect(clippy::cast_precision_loss, reason = "1..=3")]
            let f = octave as f32 * 0.006;
            swirl += Vec2::new(
                (p.y * f + t * 0.5).sin() * (p.x * f * 0.7 - t * 0.3).cos(),
                -(p.x * f - t * 0.4).sin() * (p.y * f * 0.9 + t * 0.2).cos(),
            ) / f.sqrt();
        }
        force += swirl * 12.0;
        let v = motion.0 + force * dt;
        let speed = v.length();
        motion.0 = if speed > agent.max_speed {
            v * (agent.max_speed / speed)
        } else {
            v * (1.0 - 0.3 * dt)
        };
    });
}

/// 열 확산: 4번 이웃 평균 + 식힘. `steer`와 겹치지 않아 같은 배치에서 동시에 돈다.
#[expect(
    clippy::many_single_char_names,
    reason = "격자 이웃: 가운데·왼·오른·위·아래"
)]
pub fn diffuse_heat(time: Res<Time>, mut heat: ResMut<HeatField>) {
    if time.delta_secs() == 0.0 {
        return; // 일시정지
    }
    let heat = &mut *heat;
    let (w, h) = (heat.width, heat.height);
    for _ in 0..4 {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let c = heat.cells[i];
                let l = if x > 0 { heat.cells[i - 1] } else { c };
                let r = if x + 1 < w { heat.cells[i + 1] } else { c };
                let u = if y > 0 { heat.cells[i - w] } else { c };
                let d = if y + 1 < h { heat.cells[i + w] } else { c };
                heat.scratch[i] = (c * 0.6 + (l + r + u + d) * 0.1) * 0.985;
            }
        }
        std::mem::swap(&mut heat.cells, &mut heat.scratch);
    }
}

/// 위치 적분 + 화면 가장자리에서 반대편으로.
pub fn integrate(time: Res<Time>, mut q: Query<(&mut Transform, &Motion)>) {
    let dt = f64::from(time.delta_secs());
    q.par_for_each_mut(|(transform, motion)| {
        let p = &mut transform.translation;
        p.x += f64::from(motion.0.x) * dt;
        p.y += f64::from(motion.0.y) * dt;
        let (hx, hy) = (f64::from(HALF.x), f64::from(HALF.y));
        if p.x < -hx {
            p.x += hx * 2.0;
        } else if p.x > hx {
            p.x -= hx * 2.0;
        }
        if p.y < -hy {
            p.y += hy * 2.0;
        } else if p.y > hy {
            p.y -= hy * 2.0;
        }
    });
}

/// 색: 빠르면 밝은 청록, 뜨거운 곳이면 주황. `integrate`와 같은 배치: Motion은 둘 다 읽기만, 위치는
/// `Transform`(integrate가 씀) 대신 지난 프레임의 `GlobalTransform`을 읽어 겹치지 않는다.
pub fn tint(heat: Res<HeatField>, mut q: Query<(&GlobalTransform, &Motion, &mut Sprite)>) {
    let heat = &*heat;
    q.par_for_each_mut(|(transform, motion, sprite)| {
        let p = Vec2::new(
            to_f32(transform.translation.x),
            to_f32(transform.translation.y),
        );
        let warm = (heat.cells[heat.index(p)] * 0.05).min(1.0);
        let fast = (motion.0.length() / 160.0).min(1.0);
        sprite.color = Color::rgba(
            0.15 + 0.85 * warm,
            0.35 + 0.45 * fast - 0.2 * warm,
            0.9 - 0.7 * warm,
            1.0,
        );
    });
}

/// 지나간 자리에 열을 남긴다 (한 칸에 여럿이 쓰므로 순차).
pub fn deposit_heat(
    time: Res<Time>,
    mut heat: ResMut<HeatField>,
    q: Query<&Transform, With<Agent>>,
) {
    if time.delta_secs() == 0.0 {
        return; // 일시정지
    }
    for transform in &q {
        let p = Vec2::new(
            to_f32(transform.translation.x),
            to_f32(transform.translation.y),
        );
        let i = heat.index(p);
        heat.cells[i] += 0.4;
    }
}

fn hud(world: &mut World) {
    use engine::ui::{UiContext, egui};
    let Some(ui) = world.resource::<UiContext>().cloned() else {
        return;
    };
    if !ui.is_active() {
        return;
    }
    let threads = world.resource::<JobSettings>().map_or(1, |s| s.threads);
    let update_ms = world
        .resource::<engine::app::FrameStats>()
        .map_or(0.0, |s| {
            f64::from(u32::try_from(s.stage_ns[Stage::Update as usize] / 1000).unwrap_or(u32::MAX))
                / 1000.0
        });
    let agents = world.resource::<CrowdSize>().map_or(0, |s| s.0);
    egui::Area::new(egui::Id::unique("crowd-hud"))
        .fixed_pos(egui::pos2(12.0, 10.0))
        .show(&ui.0, |ui| {
            let mode = if threads == 1 {
                "1 스레드 (순차)".to_owned()
            } else {
                format!("{threads} 스레드")
            };
            ui.label(
                egui::RichText::new(format!(
                    "에이전트 {agents}   {mode}   Update {update_ms:.2} ms   [T] 전환"
                ))
                .size(18.0)
                .color(egui::Color32::WHITE),
            );
        });
}
