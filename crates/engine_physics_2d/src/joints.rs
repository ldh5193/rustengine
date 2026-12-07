//! 관절: 거리(막대)·밧줄(최대 거리)·회전(핀)·용수철. 접촉과 같은 순차 충격량 반복 안에서 푼다.

use engine_ecs::{Component, Entity, World};
use engine_reflect::Reflect;
use glam::DVec2;

use crate::dynamics::Motion;

/// 관절 종류.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    /// 두 고정점 거리를 그대로 (0 = 처음 거리)
    Distance {
        /// 거리
        length: f64,
    },
    /// 두 고정점이 이 거리보다 멀어지지 않는다 (0 = 처음 거리)
    Rope {
        /// 최대 거리
        length: f64,
    },
    /// 두 고정점을 한 점에 묶고 돌게 둔다 (경첩·핀)
    Revolute,
    /// 거리를 용수철처럼 (0 = 처음 거리)
    Spring {
        /// 쉬는 거리
        length: f64,
        /// 진동수 (Hz)
        frequency: f64,
        /// 감쇠비 (1 = 임계)
        damping: f64,
    },
}

impl Default for JointKind {
    fn default() -> Self {
        Self::Distance { length: 0.0 }
    }
}

/// 이 엔티티(A)와 `other`(B)를 잇는 관절. `other`가 비면 월드의 `anchor_b` 점에 잇는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Joint2d {
    /// 이어질 엔티티 (이름·씬 키, 비면 월드)
    pub other: String,
    /// 종류
    pub kind: JointKind,
    /// A의 고정점 (A 로컬)
    pub anchor_a: DVec2,
    /// B의 고정점 (B 로컬, `other`가 비면 월드 좌표)
    pub anchor_b: DVec2,
    /// 풀이 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: JointCache,
}

/// 관절 풀이 상태.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct JointCache {
    /// 처음 거리 (길이 0일 때 쓴다)
    pub rest: Option<f64>,
    /// 지난 틱 거리 오차
    pub error: f64,
}

impl Joint2d {
    /// `other`와 고정점 둘로 만든다.
    #[must_use]
    pub fn new(other: &str, kind: JointKind, anchor_a: DVec2, anchor_b: DVec2) -> Self {
        Self {
            other: other.to_owned(),
            kind,
            anchor_a,
            anchor_b,
            cache: JointCache::default(),
        }
    }
}

/// 풀 관절 하나.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SolverJoint {
    pub entity: Entity,
    pub a: usize,
    pub b: Option<usize>,
    kind: JointKind,
    local_a: DVec2,
    local_b: DVec2,
    rest: f64,
    r_a: DVec2,
    r_b: DVec2,
    normal: DVec2,
    mass: f64,
    k_inv: [f64; 4],
    bias: DVec2,
    gamma: f64,
    accumulated: f64,
    active: bool,
    pub error: f64,
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn rotate((qz, qw): (f64, f64), v: DVec2) -> DVec2 {
    let (sin, cos) = (2.0 * qz * qw, qw * qw - qz * qz);
    DVec2::new(cos * v.x - sin * v.y, sin * v.x + cos * v.y)
}

fn anchor(m: Option<&Motion>, local: DVec2) -> (DVec2, DVec2) {
    match m {
        Some(m) => {
            let r = rotate(m.rotation, local);
            (m.position + r, r)
        }
        None => (local, DVec2::ZERO),
    }
}

/// 관절을 모은다 (`bodies` 번호로). 처음 거리를 기억한다.
pub(crate) fn gather(
    world: &mut World,
    index_of: &dyn Fn(Entity) -> Option<usize>,
    motions: &[Motion],
) -> Vec<SolverJoint> {
    let found: Vec<(Entity, Joint2d)> = world
        .query::<(Entity, &Joint2d)>()
        .map(|(e, j)| (e, j.clone()))
        .collect();
    let mut joints = Vec::with_capacity(found.len());
    for (entity, joint) in found {
        let Some(a) = index_of(entity) else {
            continue;
        };
        let b = if joint.other.is_empty() {
            None
        } else {
            match engine_command::resolve_entity(world, &joint.other)
                .ok()
                .and_then(index_of)
            {
                Some(b) => Some(b),
                None => continue,
            }
        };
        let (pa, _) = anchor(motions.get(a), joint.anchor_a);
        let (pb, _) = anchor(b.and_then(|b| motions.get(b)), joint.anchor_b);
        let rest = joint.cache.rest.unwrap_or_else(|| (pb - pa).length());
        if joint.cache.rest.is_none()
            && let Some(j) = world.get_mut::<Joint2d>(entity)
        {
            j.cache.rest = Some(rest);
        }
        joints.push(SolverJoint {
            entity,
            a,
            b,
            kind: joint.kind,
            local_a: joint.anchor_a,
            local_b: joint.anchor_b,
            rest,
            r_a: DVec2::ZERO,
            r_b: DVec2::ZERO,
            normal: DVec2::X,
            mass: 0.0,
            k_inv: [0.0; 4],
            bias: DVec2::ZERO,
            gamma: 0.0,
            accumulated: 0.0,
            active: false,
            error: 0.0,
        });
    }
    joints
}

fn length_of(kind: JointKind, rest: f64) -> f64 {
    let pick = |l: f64| if l > 0.0 { l } else { rest };
    match kind {
        JointKind::Distance { length }
        | JointKind::Rope { length }
        | JointKind::Spring { length, .. } => pick(length),
        JointKind::Revolute => 0.0,
    }
}

/// 틱마다 고정점·유효 질량·위치 보정을 준비한다.
pub(crate) fn prepare(joints: &mut [SolverJoint], motions: &[Motion], dt: f64, baumgarte: f64) {
    for j in joints {
        let ma = motions[j.a];
        let mb = j.b.map(|b| motions[b]);
        let (pa, r_a) = anchor(Some(&ma), j.local_a);
        let (pb, r_b) = anchor(mb.as_ref(), j.local_b);
        j.r_a = r_a;
        j.r_b = r_b;
        j.accumulated = 0.0;
        let (b_mass, b_inertia) = mb.map_or((0.0, 0.0), |m| (m.inv_mass, m.inv_inertia));
        let d = pb - pa;
        if let JointKind::Revolute = j.kind {
            let k11 =
                ma.inv_mass + b_mass + ma.inv_inertia * r_a.y * r_a.y + b_inertia * r_b.y * r_b.y;
            let k12 = -ma.inv_inertia * r_a.x * r_a.y - b_inertia * r_b.x * r_b.y;
            let k22 =
                ma.inv_mass + b_mass + ma.inv_inertia * r_a.x * r_a.x + b_inertia * r_b.x * r_b.x;
            let det = k11 * k22 - k12 * k12;
            j.k_inv = if det.abs() > 1e-12 {
                [k22 / det, -k12 / det, -k12 / det, k11 / det]
            } else {
                [0.0; 4]
            };
            j.bias = d * (baumgarte / dt);
            j.error = d.length();
            j.active = true;
            continue;
        }
        let len = d.length();
        j.normal = if len > 1e-9 { d / len } else { DVec2::X };
        let target = length_of(j.kind, j.rest);
        let c = len - target;
        j.error = c;
        let k = ma.inv_mass
            + b_mass
            + ma.inv_inertia * cross(r_a, j.normal).powi(2)
            + b_inertia * cross(r_b, j.normal).powi(2);
        j.active = !matches!(j.kind, JointKind::Rope { .. }) || c > 0.0;
        match j.kind {
            JointKind::Spring {
                frequency, damping, ..
            } if k > 0.0 => {
                let m = 1.0 / k;
                let omega = std::f64::consts::TAU * frequency.max(0.0);
                let spring = m * omega * omega;
                let damper = 2.0 * m * damping.max(0.0) * omega;
                let gamma = dt * (damper + dt * spring);
                j.gamma = if gamma > 0.0 { 1.0 / gamma } else { 0.0 };
                j.bias = DVec2::new(c * dt * spring * j.gamma, 0.0);
                j.mass = 1.0 / (k + j.gamma);
            }
            _ => {
                j.gamma = 0.0;
                j.mass = if k > 0.0 { 1.0 / k } else { 0.0 };
                j.bias = DVec2::new(c * baumgarte / dt, 0.0);
            }
        }
    }
}

fn velocity_at(m: &Motion, r: DVec2) -> DVec2 {
    m.velocity + DVec2::new(-m.angular * r.y, m.angular * r.x)
}

fn push(motions: &mut [Motion], index: usize, r: DVec2, impulse: DVec2) {
    let m = &mut motions[index];
    if m.dynamic() {
        m.velocity += impulse * m.inv_mass;
        m.angular += m.inv_inertia * cross(r, impulse);
    }
}

/// 속도 반복 한 번.
pub(crate) fn solve(joints: &mut [SolverJoint], motions: &mut [Motion]) {
    for j in joints.iter_mut().filter(|j| j.active) {
        let va = velocity_at(&motions[j.a], j.r_a);
        let vb = j.b.map_or(DVec2::ZERO, |b| velocity_at(&motions[b], j.r_b));
        let dv = vb - va;
        let impulse = if let JointKind::Revolute = j.kind {
            let rhs = -(dv + j.bias);
            DVec2::new(
                j.k_inv[0] * rhs.x + j.k_inv[1] * rhs.y,
                j.k_inv[2] * rhs.x + j.k_inv[3] * rhs.y,
            )
        } else {
            let lambda = -j.mass * (dv.dot(j.normal) + j.bias.x + j.gamma * j.accumulated);
            let lambda = if let JointKind::Rope { .. } = j.kind {
                let old = j.accumulated;
                j.accumulated = (old + lambda).min(0.0);
                j.accumulated - old
            } else {
                j.accumulated += lambda;
                lambda
            };
            j.normal * lambda
        };
        push(motions, j.a, j.r_a, -impulse);
        if let Some(b) = j.b {
            push(motions, b, j.r_b, impulse);
        }
    }
}

fn shift(motions: &mut [Motion], index: usize, r: DVec2, impulse: DVec2) {
    let m = &mut motions[index];
    if m.dynamic() {
        m.position += impulse * m.inv_mass;
        let angle = 2.0 * m.rotation.0.atan2(m.rotation.1) + m.inv_inertia * cross(r, impulse);
        m.rotation = ((angle * 0.5).sin(), (angle * 0.5).cos());
    }
}

/// 위치 적분 뒤 남은 관절 오차를 위치로 직접 줄인다 (막대·밧줄·핀).
pub(crate) fn project_positions(joints: &[SolverJoint], motions: &mut [Motion], iterations: usize) {
    for _ in 0..iterations {
        for j in joints
            .iter()
            .filter(|j| !matches!(j.kind, JointKind::Spring { .. }))
        {
            let ma = motions[j.a];
            let mb = j.b.map(|b| motions[b]);
            let (pa, r_a) = anchor(Some(&ma), j.local_a);
            let (pb, r_b) = anchor(mb.as_ref(), j.local_b);
            let (b_mass, b_inertia) = mb.map_or((0.0, 0.0), |m| (m.inv_mass, m.inv_inertia));
            let d = pb - pa;
            let impulse = if let JointKind::Revolute = j.kind {
                let k11 = ma.inv_mass
                    + b_mass
                    + ma.inv_inertia * r_a.y * r_a.y
                    + b_inertia * r_b.y * r_b.y;
                let k12 = -ma.inv_inertia * r_a.x * r_a.y - b_inertia * r_b.x * r_b.y;
                let k22 = ma.inv_mass
                    + b_mass
                    + ma.inv_inertia * r_a.x * r_a.x
                    + b_inertia * r_b.x * r_b.x;
                let det = k11 * k22 - k12 * k12;
                if det.abs() < 1e-12 {
                    continue;
                }
                DVec2::new(k22 * d.x - k12 * d.y, k11 * d.y - k12 * d.x) / det
            } else {
                let len = d.length();
                let c = len - length_of(j.kind, j.rest);
                if len < 1e-9 || (matches!(j.kind, JointKind::Rope { .. }) && c <= 0.0) {
                    continue;
                }
                let n = d / len;
                let k = ma.inv_mass
                    + b_mass
                    + ma.inv_inertia * cross(r_a, n).powi(2)
                    + b_inertia * cross(r_b, n).powi(2);
                if k <= 0.0 {
                    continue;
                }
                n * (c / k)
            };
            shift(motions, j.a, r_a, impulse);
            if let Some(b) = j.b {
                shift(motions, b, r_b, -impulse);
            }
        }
    }
}
