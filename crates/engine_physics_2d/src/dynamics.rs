//! 강체 (M7 A2): 중력·속도 적분, 순차 충격량(Sequential Impulse) 접촉 해결, 마찰·반발, 웜 스타트, 섬 단위 잠자기.
//!
//! | 이 엔진 | UE 대응 |
//! |---|---|
//! | [`RigidBody`] `Dynamic` / `Kinematic` / `Static` | Simulate Physics / Kinematic / Static 이동성 |
//! | [`Velocity`] | `SetPhysicsLinearVelocity` / `AngularVelocity` |
//! | [`PhysicsMaterial`] (밀도·마찰·반발) | Physical Material, Mass Scale |
//! | [`SleepState`] | Sleep (Put to Sleep / Wake) |
//! | `RigidBody`가 없는 `Collider` | 움직이지 않는 벽 (Static) |
//!
//! 한 고정 틱의 순서 (`Box2D` Lite, Erin Catto GDC 2006~2009 발표):
//! ```text
//! ① 겹침 판정 (lib.rs)  ② 속도 적분 (중력·감쇠)  ③ 섬 만들기 → 깨어 있는 섬만 계산
//! ④ 접촉 준비 + 웜 스타트 (지난 틱의 충격량을 먼저 적용)  ⑤ 속도 반복 N회 (법선 ≥ 0, |마찰| ≤ μ·법선)
//! ⑥ 위치 적분  ⑦ 느린 섬은 잠재움  ⑧ Transform·Velocity에 쓴다
//! ```
//! 위치 보정은 바움가르테(속도에 `β/dt · (깊이 - 여유)`를 더함) 방식이다.
//! 강체는 엔티티 원점을 질량 중심으로 본다 (콜라이더 오프셋은 관성에만 반영). 루트 엔티티만 움직인다.

use engine_ecs::{ChildOf, Component, Entity, With, Without, World};
use engine_reflect::Reflect;
use engine_transform::Transform;
use glam::{DVec2, Quat};

use crate::geometry::{Manifold, WorldShape};

/// 강체 종류.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
    /// 힘·충돌로 움직인다
    #[default]
    Dynamic,
    /// 게임이 정한 `Velocity`로만 움직이고, 밀리지 않는다 (움직이는 발판)
    Kinematic,
    /// 움직이지 않는다 (`RigidBody` 없는 콜라이더와 같음)
    Static,
}

/// 강체. 같은 엔티티에 [`crate::Collider`]가 있어야 한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct RigidBody {
    /// 종류
    pub kind: BodyKind,
    /// 중력 배율 (0이면 중력 없음)
    pub gravity_scale: f64,
    /// 선속도 감쇠 (초당 비율)
    pub linear_damping: f64,
    /// 각속도 감쇠
    pub angular_damping: f64,
    /// 회전하지 않는다 (캐릭터)
    pub lock_rotation: bool,
}

impl Default for RigidBody {
    fn default() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            lock_rotation: false,
        }
    }
}

impl RigidBody {
    /// 움직이는 강체.
    #[must_use]
    pub fn dynamic() -> Self {
        Self::default()
    }

    /// 게임이 속도로 움직이는 강체.
    #[must_use]
    pub fn kinematic() -> Self {
        Self {
            kind: BodyKind::Kinematic,
            ..Self::default()
        }
    }

    /// 움직이지 않는 강체.
    #[must_use]
    pub fn fixed() -> Self {
        Self {
            kind: BodyKind::Static,
            ..Self::default()
        }
    }
}

/// 속도. 강체에 없으면 물리가 붙인다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Velocity {
    /// 선속도 (월드 단위/초)
    pub linear: DVec2,
    /// 각속도 (라디안/초, 반시계 +)
    pub angular: f64,
}

/// 재질: 밀도·마찰·반발. 없으면 기본값.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PhysicsMaterial {
    /// 밀도 (질량 = 밀도 × 넓이)
    pub density: f64,
    /// 마찰 계수 (두 물체는 기하 평균)
    pub friction: f64,
    /// 반발 계수 0~1 (두 물체 중 큰 값)
    pub restitution: f64,
}

impl Default for PhysicsMaterial {
    fn default() -> Self {
        Self {
            density: 1.0,
            friction: 0.5,
            restitution: 0.0,
        }
    }
}

/// 잠자기 상태 (물리가 붙이고 관리한다). 잠든 강체는 계산에서 빠지고, 깨어 있는 물체가 닿거나
/// 게임이 `Velocity`를 바꾸면 깬다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SleepState {
    /// 느리게 움직인 시간 (초)
    pub idle: f64,
    /// 잠들었는지
    pub asleep: bool,
}

/// 강체 계산 설정 (`PhysicsSettings` 안).
#[derive(Debug, Clone, PartialEq)]
pub struct SolverSettings {
    /// 중력 (월드 단위/초²)
    pub gravity: DVec2,
    /// 속도 반복 횟수 (많을수록 쌓기가 단단하지만 느림)
    pub velocity_iterations: u32,
    /// 위치 보정 비율 β (0~1)
    pub baumgarte: f64,
    /// 이만큼은 파묻혀도 보정하지 않는다 (떨림 방지, 월드 단위)
    pub slop: f64,
    /// 이보다 느리게 부딪히면 튕기지 않는다 (월드 단위/초)
    pub restitution_threshold: f64,
    /// 이보다 느리면 "멈춤"으로 센다 (월드 단위/초)
    pub sleep_linear: f64,
    /// 이보다 느리게 돌면 "멈춤" (라디안/초)
    pub sleep_angular: f64,
    /// 섬 전체가 이만큼 멈춰 있으면 잠든다 (초, 음수면 잠들지 않음)
    pub time_to_sleep: f64,
}

impl Default for SolverSettings {
    fn default() -> Self {
        Self {
            gravity: DVec2::new(0.0, -980.0),
            velocity_iterations: 10,
            // 0.2(Box2D Lite)는 10단 쌓기가 천천히 출렁이며 잠들지 못했다 → 0.1 (측정: 100프레임 안에 잠듦)
            baumgarte: 0.1,
            slop: 0.2,
            restitution_threshold: 30.0,
            sleep_linear: 4.0,
            sleep_angular: 0.05,
            time_to_sleep: 0.5,
        }
    }
}

/// 계산용 강체 상태 (물체 목록과 같은 순서).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Motion {
    pub(crate) kind: Option<BodyKind>,
    pub(crate) inv_mass: f64,
    pub(crate) inv_inertia: f64,
    pub(crate) position: DVec2,
    /// z축 회전 사원수의 (z, w) — 삼각함수 없이 적분한다
    pub(crate) rotation: (f64, f64),
    pub(crate) velocity: DVec2,
    pub(crate) angular: f64,
    pub(crate) gravity_scale: f64,
    pub(crate) linear_damping: f64,
    pub(crate) angular_damping: f64,
    pub(crate) friction: f64,
    pub(crate) restitution: f64,
    pub(crate) sleep: SleepState,
    /// 이번 틱에 계산하는지 (움직이는 강체이고 깨어 있음)
    pub(crate) awake: bool,
}

impl Motion {
    fn moves(&self) -> bool {
        matches!(self.kind, Some(BodyKind::Dynamic | BodyKind::Kinematic))
    }

    fn dynamic(&self) -> bool {
        self.kind == Some(BodyKind::Dynamic)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PointState {
    r_a: DVec2,
    r_b: DVec2,
    normal_mass: f64,
    tangent_mass: f64,
    bias: f64,
    normal_impulse: f64,
    tangent_impulse: f64,
}

/// 해결할 접촉 하나 (두 물체, 접촉점 1~2개).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SolverContact {
    key: (u64, u64),
    a: usize,
    b: usize,
    normal: DVec2,
    friction: f64,
    restitution: f64,
    points: [PointState; 2],
    contact_points: [DVec2; 2],
    depths: [f64; 2],
    count: usize,
    /// 접촉점 2개를 한 번에 푸는 2×2 행렬 K와 역행렬 (블록 해법, `count == 2`일 때)
    k: [f64; 3],
    k_inv: [f64; 4],
}

/// 강체 계산 상태 (`PhysicsWorld` 안). 틱 사이에 버퍼와 웜 스타트 충격량을 유지한다.
#[derive(Debug, Default)]
pub(crate) struct Solver {
    pub(crate) motions: Vec<Motion>,
    contacts: Vec<SolverContact>,
    previous: Vec<SolverContact>,
    parent: Vec<usize>,
    island_idle: Vec<f64>,
    island_awake: Vec<bool>,
}

/// 원·상자의 (넓이, 원점 기준 관성/질량). 원점에서 떨어진 도형은 평행축 정리.
fn area_and_inertia(shape: &WorldShape, origin: DVec2) -> (f64, f64) {
    let offset2 = (shape.center() - origin).length_squared();
    match *shape {
        WorldShape::Circle { radius, .. } => {
            let r2 = radius * radius;
            (std::f64::consts::PI * r2, r2 * 0.5 + offset2)
        }
        WorldShape::Box { half, .. } => (
            4.0 * half.x * half.y,
            (half.x * half.x + half.y * half.y) / 3.0 + offset2,
        ),
    }
}

/// 두 물체의 마찰 결합 (기하 평균).
fn mix_friction(a: f64, b: f64) -> f64 {
    (a * b).max(0.0).sqrt()
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// 스칼라 × 벡터의 외적 (각속도 × 반지름 = 접선 속도).
fn cross_sv(s: f64, v: DVec2) -> DVec2 {
    DVec2::new(-s * v.y, s * v.x)
}

impl Solver {
    /// 강체에 `Velocity`·`SleepState`가 없으면 붙인다 (처음 한 번).
    pub(crate) fn prepare(world: &mut World) {
        let missing: Vec<Entity> = world
            .query_filtered::<Entity, (With<RigidBody>, Without<Velocity>)>()
            .collect();
        for entity in missing {
            world.insert(entity, Velocity::default());
        }
        let missing: Vec<Entity> = world
            .query_filtered::<Entity, (With<RigidBody>, Without<SleepState>)>()
            .collect();
        for entity in missing {
            world.insert(entity, SleepState::default());
        }
    }

    /// 물체 목록(엔티티 번호순)에 맞춰 강체 상태를 읽는다.
    pub(crate) fn gather(&mut self, world: &World, bodies: &[crate::Body]) {
        self.motions.clear();
        for body in bodies {
            let mut m = Motion::default();
            let (Some(rigid), Some(transform)) = (
                world.get::<RigidBody>(body.entity),
                world.get::<Transform>(body.entity),
            ) else {
                self.motions.push(m);
                continue;
            };
            if world.get::<ChildOf>(body.entity).is_some() {
                // 자식 강체는 지원하지 않는다: 부모를 따라가는 콜라이더로 본다
                self.motions.push(m);
                continue;
            }
            let material = world
                .get::<PhysicsMaterial>(body.entity)
                .copied()
                .unwrap_or_default();
            let velocity = world
                .get::<Velocity>(body.entity)
                .copied()
                .unwrap_or_default();
            m.kind = Some(rigid.kind);
            m.position = transform.translation.truncate();
            let q = transform.rotation;
            m.rotation = (f64::from(q.z), f64::from(q.w));
            m.velocity = velocity.linear;
            m.angular = velocity.angular;
            m.gravity_scale = rigid.gravity_scale;
            m.linear_damping = rigid.linear_damping;
            m.angular_damping = rigid.angular_damping;
            m.friction = material.friction;
            m.restitution = material.restitution;
            m.sleep = world
                .get::<SleepState>(body.entity)
                .copied()
                .unwrap_or_default();
            // 게임이 잠든 강체에 속도를 주면 깬다
            if m.sleep.asleep && (m.velocity != DVec2::ZERO || m.angular != 0.0) {
                m.sleep = SleepState::default();
            }
            if rigid.kind == BodyKind::Dynamic {
                let (area, inertia_per_mass) = area_and_inertia(&body.shape, m.position);
                let mass = material.density * area;
                if mass > 0.0 {
                    m.inv_mass = 1.0 / mass;
                    if !rigid.lock_rotation && inertia_per_mass > 0.0 {
                        m.inv_inertia = 1.0 / (mass * inertia_per_mass);
                    }
                }
            }
            if !m.dynamic() {
                // 마찰·반발은 정적 물체·키네마틱도 재질을 쓴다
                m.sleep = SleepState::default();
            }
            self.motions.push(m);
        }
        // 강체가 아닌 콜라이더의 재질 (벽의 마찰·반발)
        for (m, body) in self.motions.iter_mut().zip(bodies) {
            if m.kind.is_none() {
                let material = world
                    .get::<PhysicsMaterial>(body.entity)
                    .copied()
                    .unwrap_or_default();
                m.friction = material.friction;
                m.restitution = material.restitution;
            }
        }
    }

    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut node = i;
        while self.parent[node] != root {
            let next = self.parent[node];
            self.parent[node] = root;
            node = next;
        }
        root
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            // 작은 번호를 뿌리로 (결정성)
            let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
            self.parent[hi] = lo;
        }
    }

    /// 한 틱 계산. `manifolds`는 (물체 a, 물체 b, 접촉, 키) — 센서가 아닌 쌍만, 키 순서.
    /// `disturbed`(물체 목록과 같은 순서)가 켜진 물체는 자기 섬과 닿은 상대의 섬을 깨운다.
    pub(crate) fn step(
        &mut self,
        dt: f64,
        settings: &SolverSettings,
        manifolds: &[(usize, usize, Manifold, (u64, u64))],
        disturbed: &[bool],
    ) {
        if dt <= 0.0 {
            return;
        }
        self.build_islands(manifolds, disturbed);
        self.integrate_velocities(dt, settings);
        self.prepare_contacts(dt, settings, manifolds);
        self.warm_start();
        for _ in 0..settings.velocity_iterations {
            self.iterate();
        }
        self.integrate_positions(dt);
        self.update_sleep(dt, settings);
        // 다음 틱 웜 스타트용으로 키 순서 유지 (manifolds가 키 순서라 이미 정렬돼 있다)
        engine_diag::engine_debug_check!(
            self.contacts.is_sorted_by_key(|c| c.key),
            "접촉 목록은 키 순서여야 웜 스타트가 맞는다"
        );
    }

    /// ③ 섬: 동적 강체끼리 닿아 있으면 같은 섬. 섬 안에 깨어 있는 강체가 하나라도 있으면 모두 깬다.
    /// 밖에서 옮겼거나 움직이는 키네마틱·사라진 상대 등으로 `disturbed`인 물체는 자기 섬과,
    /// 닿아 있는 동적 강체의 섬을 깨운다 (UE의 `WakeRigidBody`가 닿은 물체에 전파되는 것과 같다).
    fn build_islands(
        &mut self,
        manifolds: &[(usize, usize, Manifold, (u64, u64))],
        disturbed: &[bool],
    ) {
        let n = self.motions.len();
        self.parent.clear();
        self.parent.extend(0..n);
        for &(a, b, ..) in manifolds {
            if self.motions[a].dynamic() && self.motions[b].dynamic() {
                self.union(a, b);
            }
        }
        self.island_awake.clear();
        self.island_awake.resize(n, false);
        for i in 0..n {
            if self.motions[i].dynamic() && !self.motions[i].sleep.asleep {
                let root = self.find(i);
                self.island_awake[root] = true;
            }
        }
        let is_disturbed = |i: usize| disturbed.get(i).copied().unwrap_or(false);
        for i in 0..n {
            if is_disturbed(i) && self.motions[i].dynamic() {
                let root = self.find(i);
                self.island_awake[root] = true;
            }
        }
        for &(a, b, ..) in manifolds {
            for (from, to) in [(a, b), (b, a)] {
                if is_disturbed(from) && self.motions[to].dynamic() {
                    let root = self.find(to);
                    self.island_awake[root] = true;
                }
            }
        }
        for i in 0..n {
            let root = self.find(i);
            let m = &mut self.motions[i];
            m.awake = match m.kind {
                Some(BodyKind::Dynamic) => self.island_awake[root],
                Some(BodyKind::Kinematic) => true,
                _ => false,
            };
            if m.dynamic() && m.awake && m.sleep.asleep {
                m.sleep = SleepState::default();
            }
        }
    }

    /// ② 속도 적분 (중력·감쇠).
    fn integrate_velocities(&mut self, dt: f64, settings: &SolverSettings) {
        for m in &mut self.motions {
            if !(m.dynamic() && m.awake) {
                continue;
            }
            m.velocity += settings.gravity * (m.gravity_scale * dt);
            m.velocity *= 1.0 / (1.0 + dt * m.linear_damping);
            m.angular *= 1.0 / (1.0 + dt * m.angular_damping);
        }
    }

    /// ④ 접촉 준비: 접촉점별 유효 질량·목표 속도(위치 보정·반발), 지난 틱 충격량(웜 스타트) 가져오기.
    fn prepare_contacts(
        &mut self,
        dt: f64,
        settings: &SolverSettings,
        manifolds: &[(usize, usize, Manifold, (u64, u64))],
    ) {
        std::mem::swap(&mut self.previous, &mut self.contacts);
        self.contacts.clear();
        for &(a, b, manifold, key) in manifolds {
            let (ma, mb) = (self.motions[a], self.motions[b]);
            if !(ma.awake && ma.dynamic() || mb.awake && mb.dynamic()) {
                continue;
            }
            let mut contact = SolverContact {
                key,
                a,
                b,
                normal: manifold.normal,
                friction: mix_friction(ma.friction, mb.friction),
                restitution: ma.restitution.max(mb.restitution),
                points: [PointState::default(); 2],
                k: [0.0; 3],
                k_inv: [0.0; 4],
                contact_points: [manifold.points[0].point, manifold.points[1].point],
                depths: [manifold.points[0].depth, manifold.points[1].depth],
                count: manifold.count,
            };
            let previous = self
                .previous
                .binary_search_by(|c| c.key.cmp(&key))
                .ok()
                .map(|i| self.previous[i]);
            let matched = previous.map(|prev| match_points(&prev, &contact));
            for k in 0..contact.count {
                let mut point = prepare_point(&ma, &mb, &contact, k, dt, settings);
                if let (Some(prev), Some(Some(old))) = (previous, matched.map(|m| m[k])) {
                    point.normal_impulse = prev.points[old].normal_impulse;
                    point.tangent_impulse = prev.points[old].tangent_impulse;
                }
                contact.points[k] = point;
            }
            if contact.count == 2 {
                prepare_block(&ma, &mb, &mut contact);
            }
            self.contacts.push(contact);
        }
    }

    /// 지난 틱의 충격량을 먼저 적용한다 (반복이 0이 아닌 답에서 시작 → 쌓기가 빨리 안정).
    fn warm_start(&mut self) {
        for c in &self.contacts {
            let tangent = DVec2::new(-c.normal.y, c.normal.x);
            for p in &c.points[..c.count] {
                let impulse = c.normal * p.normal_impulse + tangent * p.tangent_impulse;
                apply(&mut self.motions, c.a, c.b, p.r_a, p.r_b, impulse);
            }
        }
    }

    /// ⑤ 속도 반복 한 번: 마찰 먼저, 그다음 법선 (점 2개는 블록 해법으로 한 번에).
    fn iterate(&mut self) {
        for c in &mut self.contacts {
            solve_friction(&mut self.motions, c);
            if c.count == 2 {
                solve_block(&mut self.motions, c);
            } else {
                solve_normal(&mut self.motions, c);
            }
        }
    }

    /// ⑥ 위치 적분. 회전은 dq/dt = ½ ω q (z축)를 삼각함수 없이 적분한 뒤 정규화.
    fn integrate_positions(&mut self, dt: f64) {
        for m in &mut self.motions {
            if !(m.moves() && m.awake) {
                continue;
            }
            m.position += m.velocity * dt;
            if m.angular != 0.0 {
                let (z, w) = m.rotation;
                let half = 0.5 * dt * m.angular;
                let (z, w) = (z + half * w, w - half * z);
                let length = (z * z + w * w).sqrt();
                m.rotation = if length > 0.0 {
                    (z / length, w / length)
                } else {
                    (0.0, 1.0)
                };
            }
        }
    }

    /// ⑦ 잠자기: 섬의 모든 강체가 `time_to_sleep` 동안 느렸으면 섬째로 잠든다.
    fn update_sleep(&mut self, dt: f64, settings: &SolverSettings) {
        let n = self.motions.len();
        self.island_idle.clear();
        self.island_idle.resize(n, f64::INFINITY);
        let linear2 = settings.sleep_linear * settings.sleep_linear;
        let angular2 = settings.sleep_angular * settings.sleep_angular;
        for i in 0..n {
            let m = &mut self.motions[i];
            if !(m.dynamic() && m.awake) {
                continue;
            }
            if m.velocity.length_squared() > linear2 || m.angular * m.angular > angular2 {
                m.sleep.idle = 0.0;
            } else {
                m.sleep.idle += dt;
            }
            let idle = m.sleep.idle;
            let root = self.find(i);
            self.island_idle[root] = self.island_idle[root].min(idle);
        }
        if settings.time_to_sleep < 0.0 {
            return;
        }
        for i in 0..n {
            if !(self.motions[i].dynamic() && self.motions[i].awake) {
                continue;
            }
            let root = self.find(i);
            if self.island_idle[root] >= settings.time_to_sleep {
                let m = &mut self.motions[i];
                m.sleep.asleep = true;
                m.velocity = DVec2::ZERO;
                m.angular = 0.0;
            }
        }
    }

    /// ⑧ 결과를 컴포넌트에 쓴다 (움직이는 강체만).
    pub(crate) fn write_back(&self, world: &mut World, bodies: &[crate::Body]) {
        for (m, body) in self.motions.iter().zip(bodies) {
            if !m.moves() {
                continue;
            }
            if m.awake {
                if let Some(transform) = world.get_mut::<Transform>(body.entity) {
                    transform.translation.x = m.position.x;
                    transform.translation.y = m.position.y;
                    if m.angular != 0.0 {
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "Transform 회전은 f32 (설계 §4.13)"
                        )]
                        let rotation =
                            Quat::from_xyzw(0.0, 0.0, m.rotation.0 as f32, m.rotation.1 as f32);
                        transform.rotation = rotation;
                    }
                }
                if let Some(velocity) = world.get_mut::<Velocity>(body.entity) {
                    velocity.linear = m.velocity;
                    velocity.angular = m.angular;
                }
            }
            if let Some(sleep) = world.get_mut::<SleepState>(body.entity) {
                *sleep = m.sleep;
            }
        }
    }

    /// 되감기용: 웜 스타트 충격량을 담은 지난 틱 접촉 목록.
    pub(crate) fn saved_contacts(&self) -> Vec<SolverContact> {
        self.contacts.clone()
    }

    /// 되감기: 지난 틱 접촉 목록을 되돌린다.
    pub(crate) fn restore_contacts(&mut self, contacts: &[SolverContact]) {
        self.contacts.clear();
        self.contacts.extend_from_slice(contacts);
    }

    /// 깨어 있는 동적 강체 수 (통계).
    pub(crate) fn awake_count(&self) -> usize {
        self.motions
            .iter()
            .filter(|m| m.dynamic() && m.awake && !m.sleep.asleep)
            .count()
    }

    /// 해결한 접촉 수 (통계).
    pub(crate) fn contact_count(&self) -> usize {
        self.contacts.len()
    }
}

/// 웜 스타트: 이번 접촉점 k가 이어받을 지난 틱 접촉점 번호. 번호가 아니라 위치로 짝짓는다
/// (접촉점 순서는 도형 판정에 따라 바뀔 수 있다 — `Box2D`의 특징 ID 대신 가장 가까운 점).
/// 점이 둘씩이면 그대로/엇갈림 중 거리 합이 작은 쪽 (같으면 그대로 → 결정성), 한쪽이 하나면 가장 가까운 점.
fn match_points(prev: &SolverContact, now: &SolverContact) -> [Option<usize>; 2] {
    let d = |k: usize, old: usize| now.contact_points[k].distance_squared(prev.contact_points[old]);
    match (now.count, prev.count) {
        (2, 2) => {
            if d(0, 1) + d(1, 0) < d(0, 0) + d(1, 1) {
                [Some(1), Some(0)]
            } else {
                [Some(0), Some(1)]
            }
        }
        (_, 2) => [Some(usize::from(d(0, 1) < d(0, 0))), None],
        (2, 1) => {
            // 지난 점 하나는 더 가까운 쪽 한 점만 이어받는다 (충격량을 두 배로 주지 않게)
            if d(1, 0) < d(0, 0) {
                [None, Some(0)]
            } else {
                [Some(0), None]
            }
        }
        (1, 1) => [Some(0), None],
        _ => [None, None],
    }
}

/// 1 / k (k가 0이면 0: 둘 다 무한 질량).
fn inverse(k: f64) -> f64 {
    if k > 0.0 { 1.0 / k } else { 0.0 }
}

/// 방향 `dir`으로 충격량을 줄 때의 유효 질량의 역수 (두 물체의 질량 + 회전 관성).
fn effective(ma: &Motion, mb: &Motion, arm_a: DVec2, arm_b: DVec2, dir: DVec2) -> f64 {
    let (turn_a, turn_b) = (cross(arm_a, dir), cross(arm_b, dir));
    ma.inv_mass + mb.inv_mass + ma.inv_inertia * turn_a * turn_a + mb.inv_inertia * turn_b * turn_b
}

/// 접촉점 하나의 준비: 팔 길이, 법선·접선 유효 질량, 목표 속도 (바움가르테 위치 보정 또는 반발).
fn prepare_point(
    ma: &Motion,
    mb: &Motion,
    contact: &SolverContact,
    k: usize,
    dt: f64,
    settings: &SolverSettings,
) -> PointState {
    let normal = contact.normal;
    let tangent = DVec2::new(-normal.y, normal.x);
    let arm_a = contact.contact_points[k] - ma.position;
    let arm_b = contact.contact_points[k] - mb.position;
    let relative =
        mb.velocity + cross_sv(mb.angular, arm_b) - ma.velocity - cross_sv(ma.angular, arm_a);
    let approach = relative.dot(normal);
    let mut bias = -settings.baumgarte / dt * (contact.depths[k] - settings.slop).max(0.0);
    if approach < -settings.restitution_threshold {
        bias = bias.min(contact.restitution * approach);
    }
    PointState {
        r_a: arm_a,
        r_b: arm_b,
        normal_mass: inverse(effective(ma, mb, arm_a, arm_b, normal)),
        tangent_mass: inverse(effective(ma, mb, arm_a, arm_b, tangent)),
        bias,
        ..PointState::default()
    }
}

/// 접촉점 2개의 블록 해법 행렬 K = [k11 k12; k12 k22]와 역행렬. 나쁜 행렬이면 한 점만 쓴다.
fn prepare_block(ma: &Motion, mb: &Motion, contact: &mut SolverContact) {
    let normal = contact.normal;
    let (first, second) = (contact.points[0], contact.points[1]);
    let (first_a, first_b) = (cross(first.r_a, normal), cross(first.r_b, normal));
    let (second_a, second_b) = (cross(second.r_a, normal), cross(second.r_b, normal));
    let mass = ma.inv_mass + mb.inv_mass;
    let k11 = mass + ma.inv_inertia * first_a * first_a + mb.inv_inertia * first_b * first_b;
    let k22 = mass + ma.inv_inertia * second_a * second_a + mb.inv_inertia * second_b * second_b;
    let k12 = mass + ma.inv_inertia * first_a * second_a + mb.inv_inertia * first_b * second_b;
    let det = k11 * k22 - k12 * k12;
    // 두 점이 거의 같은 곳이면 행렬이 나빠진다 → 한 점만 쓴다 (Box2D와 같은 기준)
    if k11 * k11 < 1000.0 * det {
        contact.k = [k11, k12, k22];
        let inv = 1.0 / det;
        contact.k_inv = [k22 * inv, -k12 * inv, -k12 * inv, k11 * inv];
    } else {
        contact.count = 1;
    }
}

fn relative_velocity(motions: &[Motion], c: &SolverContact, p: &PointState) -> DVec2 {
    let (ma, mb) = (&motions[c.a], &motions[c.b]);
    mb.velocity + cross_sv(mb.angular, p.r_b) - ma.velocity - cross_sv(ma.angular, p.r_a)
}

/// 마찰: |누적 접선 충격량| ≤ μ · 법선 충격량.
fn solve_friction(motions: &mut [Motion], c: &mut SolverContact) {
    let tangent = DVec2::new(-c.normal.y, c.normal.x);
    for k in 0..c.count {
        let p = c.points[k];
        let vt = relative_velocity(motions, c, &p).dot(tangent);
        let limit = c.friction * p.normal_impulse;
        let total = (p.tangent_impulse + p.tangent_mass * -vt).clamp(-limit, limit);
        let delta = total - p.tangent_impulse;
        c.points[k].tangent_impulse = total;
        apply(motions, c.a, c.b, p.r_a, p.r_b, tangent * delta);
    }
}

/// 법선 (점 하나씩): 누적 충격량 ≥ 0 (당기지 않음).
fn solve_normal(motions: &mut [Motion], c: &mut SolverContact) {
    for k in 0..c.count {
        let p = c.points[k];
        let vn = relative_velocity(motions, c, &p).dot(c.normal);
        let total = (p.normal_impulse + p.normal_mass * -(vn + p.bias)).max(0.0);
        let delta = total - p.normal_impulse;
        c.points[k].normal_impulse = total;
        apply(motions, c.a, c.b, p.r_a, p.r_b, c.normal * delta);
    }
}

/// 법선 (점 2개 동시, `Box2D` 블록 해법): 선형 상보성 문제 `vn = K·x + b, x ≥ 0, vn ≥ 0, x·vn = 0`을
/// 네 경우(둘 다 누름 / 1번만 / 2번만 / 둘 다 떨어짐)로 풀어 맞는 것을 쓴다. 한 점씩 풀면 생기는
/// 비대칭 회전(쌓은 상자가 흔들리다 무너짐)이 없다.
fn solve_block(motions: &mut [Motion], c: &mut SolverContact) {
    let (p1, p2) = (c.points[0], c.points[1]);
    let [k11, k12, k22] = c.k;
    let [i11, i12, i21, i22] = c.k_inv;
    let a = DVec2::new(p1.normal_impulse, p2.normal_impulse);
    let vn1 = relative_velocity(motions, c, &p1).dot(c.normal);
    let vn2 = relative_velocity(motions, c, &p2).dot(c.normal);
    // b = vn + bias - K·a  (지금까지 준 충격량을 뺀 "충격량 0일 때"의 속도)
    let b = DVec2::new(
        vn1 + p1.bias - (k11 * a.x + k12 * a.y),
        vn2 + p2.bias - (k12 * a.x + k22 * a.y),
    );
    let candidates = [
        // ① 둘 다 누름: x = -K⁻¹ b
        DVec2::new(-(i11 * b.x + i12 * b.y), -(i21 * b.x + i22 * b.y)),
        // ② 1번만
        DVec2::new(-p1.normal_mass * b.x, 0.0),
        // ③ 2번만
        DVec2::new(0.0, -p2.normal_mass * b.y),
        // ④ 둘 다 떨어짐
        DVec2::ZERO,
    ];
    for x in candidates {
        let vn = DVec2::new(k11 * x.x + k12 * x.y + b.x, k12 * x.x + k22 * x.y + b.y);
        let pressing_ok = x.x >= 0.0 && x.y >= 0.0;
        // 누르는 점의 속도는 0 (그 식은 맞춰져 있음), 떨어진 점은 속도 ≥ 0
        let free_ok = (x.x > 0.0 || vn.x >= -1e-9) && (x.y > 0.0 || vn.y >= -1e-9);
        if pressing_ok && free_ok {
            let d = x - a;
            apply(motions, c.a, c.b, p1.r_a, p1.r_b, c.normal * d.x);
            apply(motions, c.a, c.b, p2.r_a, p2.r_b, c.normal * d.y);
            c.points[0].normal_impulse = x.x;
            c.points[1].normal_impulse = x.y;
            return;
        }
    }
    // 수치 오차로 어느 경우도 안 맞으면 한 점씩 푼다
    solve_normal(motions, c);
}

/// 두 물체에 충격량을 반대로 준다 (a는 -, b는 +).
fn apply(motions: &mut [Motion], a: usize, b: usize, r_a: DVec2, r_b: DVec2, impulse: DVec2) {
    let ma = &mut motions[a];
    if ma.awake {
        ma.velocity -= impulse * ma.inv_mass;
        ma.angular -= ma.inv_inertia * cross(r_a, impulse);
    }
    let mb = &mut motions[b];
    if mb.awake {
        mb.velocity += impulse * mb.inv_mass;
        mb.angular += mb.inv_inertia * cross(r_b, impulse);
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::{PointState, SolverContact, match_points};

    fn contact(points: &[DVec2]) -> SolverContact {
        let mut c = SolverContact {
            key: (0, 0),
            a: 0,
            b: 1,
            normal: DVec2::Y,
            friction: 0.0,
            restitution: 0.0,
            points: [PointState::default(); 2],
            contact_points: [DVec2::ZERO; 2],
            depths: [0.0; 2],
            count: points.len(),
            k: [0.0; 3],
            k_inv: [0.0; 4],
        };
        for (slot, p) in c.contact_points.iter_mut().zip(points) {
            *slot = *p;
        }
        c
    }

    /// 접촉점 순서가 바뀌어도 웜 스타트 충격량은 같은 자리의 점이 이어받는다.
    #[test]
    fn warm_start_matches_points_by_position() {
        let (left, right) = (DVec2::new(-10.0, 0.0), DVec2::new(10.0, 0.0));
        let prev = contact(&[left, right]);
        assert_eq!(
            match_points(&prev, &contact(&[left, right])),
            [Some(0), Some(1)]
        );
        assert_eq!(
            match_points(&prev, &contact(&[right, left])),
            [Some(1), Some(0)]
        );
        assert_eq!(match_points(&prev, &contact(&[right])), [Some(1), None]);
        let single = contact(&[right]);
        assert_eq!(
            match_points(&single, &contact(&[left, right])),
            [None, Some(0)]
        );
        assert_eq!(match_points(&single, &contact(&[left])), [Some(0), None]);
    }
}
