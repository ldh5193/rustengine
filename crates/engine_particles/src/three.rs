//! 3D 파티클: 같은 `*.particle.ron` 효과를 3D로 (로컬 +Y 원뿔로 뿜기), 카메라를 보는 빌보드로 그린다.

use std::sync::Arc;

use engine_app::Rng;
use engine_asset::{AssetRef, AssetServer};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Billboard3d, Billboards3d, Material3d, MeshParticle3d, MeshSource};
use engine_reflect::Reflect;
use engine_time::Time;
use engine_transform::GlobalTransform;
use glam::{DVec3, Quat, Vec3};

use crate::{ParticleEffect, ParticleEffects, mix};

/// 3D 공간에 파티클을 뿜는 엔티티. 효과의 픽셀 단위 값(속도·크기·중력·반지름)에 `scale`을 곱해 m로 쓴다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct ParticleEmitter3d {
    /// 효과 (`*.particle.ron`)
    pub effect: AssetRef,
    /// 뿜는 중
    pub playing: bool,
    /// 다 뿜고 입자가 모두 사라지면 엔티티를 지운다
    pub despawn_when_done: bool,
    /// 뿜기 시작한 뒤 흐른 시간 (초)
    pub time: f32,
    /// 효과 값 → m 배율
    pub scale: f32,
    /// 입자 밝기 (cd/m², 조명 없이 스스로 빛남)
    pub brightness: f32,
    /// 빌보드 대신 이 메시를 조명 받는 입자로 (파편·돌 조각). 크기 = 효과 크기 × `scale` 배율
    pub mesh: Option<MeshSource>,
    /// 메시 입자 머티리얼 (기본색에 입자 색을 곱함)
    pub material: Material3d,
    /// 메시 입자 최대 회전 속도 (도/초, 입자마다 무작위 축)
    pub spin: f32,
    /// 이미터 기준 이 높이(m)에 닿으면 튄다 (없으면 그대로 떨어짐)
    pub floor: Option<f32>,
    /// 바닥에서 튀는 정도 (0 = 멈춤, 1 = 그대로)
    pub bounce: f32,
    /// 입자 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: Emitter3dCache,
}

impl Default for ParticleEmitter3d {
    fn default() -> Self {
        Self {
            effect: AssetRef::default(),
            playing: true,
            despawn_when_done: false,
            time: 0.0,
            scale: 0.02,
            brightness: 3000.0,
            mesh: None,
            material: Material3d::default(),
            spin: 0.0,
            floor: None,
            bounce: 0.3,
            cache: Emitter3dCache::default(),
        }
    }
}

impl ParticleEmitter3d {
    /// 한 번 뿜고 끝나면 엔티티를 지우는 이미터.
    #[must_use]
    pub fn once(effect: impl Into<String>) -> Self {
        Self {
            effect: AssetRef::path(effect),
            despawn_when_done: true,
            ..Self::default()
        }
    }

    /// 살아 있는 입자 수.
    #[must_use]
    pub fn alive(&self) -> usize {
        self.cache.0.as_ref().map_or(0, |s| s.age.len())
    }

    /// 가장 낮은 입자의 월드 높이 (입자가 없으면 `None`).
    #[must_use]
    pub fn lowest(&self) -> Option<f64> {
        let sim = self.cache.0.as_ref()?;
        sim.pos
            .iter()
            .map(|p| sim.anchor.y + f64::from(p.y))
            .min_by(f64::total_cmp)
    }
}

/// `ParticleEmitter3d`의 입자 상태. 내용은 엔진만 쓴다.
#[derive(Debug, Clone, Default)]
pub struct Emitter3dCache(Option<Box<Sim3d>>);

impl PartialEq for Emitter3dCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone)]
pub struct Sim3d {
    effect: Arc<ParticleEffect>,
    generation: u64,
    rng: Rng,
    anchor: DVec3,
    pos: Vec<Vec3>,
    vel: Vec<Vec3>,
    age: Vec<f32>,
    life: Vec<f32>,
    /// (회전축, 초당 각도 rad) — 회전이 없으면 비어 있다
    spin: Vec<(Vec3, f32)>,
    carry: f32,
    burst_done: bool,
}

/// 이미터가 뿜는 자리와 모양.
#[derive(Debug, Clone, Copy)]
struct Spout {
    /// 기준점에서 본 위치
    at: Vec3,
    /// 뿜는 방향 (로컬 +Y를 돌린다)
    up: Quat,
    scale: f32,
    /// 최대 회전 속도 (도/초, 0 = 회전 없음)
    max_spin: f32,
}

impl Sim3d {
    fn emit(&mut self, count: u32, spout: Spout) {
        let Spout {
            at,
            up,
            scale,
            max_spin,
        } = spout;
        let e = Arc::clone(&self.effect);
        let half = (e.spread * 0.5).clamp(0.0, 180.0).to_radians();
        for _ in 0..count {
            if self.age.len() >= e.max as usize {
                break;
            }
            let around = self.rng.next_f32() * std::f32::consts::TAU;
            let cos = 1.0 - self.rng.next_f32() * (1.0 - half.cos());
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            let dir = up * Vec3::new(sin * around.cos(), cos, sin * around.sin());
            let speed = self.rng.range_f32(e.speed.x, e.speed.y) * scale;
            let offset = Vec3::new(
                self.rng.range_f32(-1.0, 1.0),
                self.rng.range_f32(-1.0, 1.0),
                self.rng.range_f32(-1.0, 1.0),
            ) * e.radius
                * scale;
            self.pos.push(at + offset);
            self.vel.push(dir * speed);
            self.age.push(0.0);
            self.life
                .push(self.rng.range_f32(e.lifetime.x, e.lifetime.y));
            if max_spin > 0.0 {
                let axis = Vec3::new(
                    self.rng.range_f32(-1.0, 1.0),
                    self.rng.range_f32(-1.0, 1.0),
                    self.rng.range_f32(-1.0, 1.0),
                )
                .try_normalize()
                .unwrap_or(Vec3::Y);
                let speed = self.rng.range_f32(-max_spin, max_spin).to_radians();
                self.spin.push((axis, speed));
            }
        }
    }

    fn step(
        &mut self,
        dt: f32,
        playing: bool,
        time: &mut f32,
        spout: Spout,
        floor: Option<(f32, f32)>,
    ) {
        let e = Arc::clone(&self.effect);
        let gravity = Vec3::new(e.gravity.x, e.gravity.y, 0.0) * spout.scale;
        let damp = (1.0 - e.drag * dt).max(0.0);
        let mut i = 0;
        while i < self.age.len() {
            self.age[i] += dt;
            if self.age[i] >= self.life[i] {
                self.pos.swap_remove(i);
                self.vel.swap_remove(i);
                self.age.swap_remove(i);
                self.life.swap_remove(i);
                if i < self.spin.len() {
                    self.spin.swap_remove(i);
                }
                continue;
            }
            self.vel[i] = (self.vel[i] + gravity * dt) * damp;
            self.pos[i] += self.vel[i] * dt;
            if let Some((height, bounce)) = floor
                && self.pos[i].y < height
            {
                self.pos[i].y = height;
                if self.vel[i].y < 0.0 {
                    self.vel[i].y *= -bounce;
                    self.vel[i].x *= 0.7;
                    self.vel[i].z *= 0.7;
                    if let Some(s) = self.spin.get_mut(i) {
                        s.1 *= 0.5;
                    }
                }
            }
            i += 1;
        }
        if !playing || (e.duration > 0.0 && *time >= e.duration) {
            return;
        }
        if !self.burst_done {
            self.emit(e.burst, spout);
            self.burst_done = true;
        }
        self.carry += e.rate * dt;
        let whole = self.carry.floor();
        self.carry -= whole;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "한 프레임에 뿜는 수 (0 이상, 작다)"
        )]
        self.emit(whole as u32, spout);
        *time += dt;
    }

    fn finished(&self, time: f32) -> bool {
        let e = &self.effect;
        self.burst_done
            && self.age.is_empty()
            && (e.rate == 0.0 || (e.duration > 0.0 && time >= e.duration))
    }
}

/// 입자마다 메시 입자 하나 (회전·크기·색은 수명에 따라).
fn push_meshes(
    sim: &Sim3d,
    (source, material): &(MeshSource, Material3d),
    scale: f32,
    out: &mut Vec<MeshParticle3d>,
) {
    let e = &sim.effect;
    for i in 0..sim.age.len() {
        let t = (sim.age[i] / sim.life[i]).clamp(0.0, 1.0);
        let rotation = sim.spin.get(i).map_or(Quat::IDENTITY, |(axis, speed)| {
            Quat::from_axis_angle(*axis, speed * sim.age[i])
        });
        let tint = mix(e.start_color, e.end_color, t);
        let mut material = material.clone();
        material.base_color = engine_graphics::Color::rgba(
            material.base_color.r * tint.r,
            material.base_color.g * tint.g,
            material.base_color.b * tint.b,
            material.base_color.a * tint.a,
        );
        out.push(MeshParticle3d {
            position: sim.anchor + sim.pos[i].as_dvec3(),
            rotation,
            size: (e.size.x + (e.size.y - e.size.x) * t) * scale,
            source: source.clone(),
            material,
        });
    }
}

/// 3D 이미터를 진행하고 빌보드를 `Billboards3d`에 넣는다. 반환: 살아 있는 입자 수.
pub(crate) fn update_particles_3d(world: &mut World, effects: &mut ParticleEffects) -> usize {
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let emitters: Vec<(Entity, AssetRef, GlobalTransform, bool)> = world
        .query::<(Entity, &ParticleEmitter3d, &GlobalTransform)>()
        .map(|(e, p, g)| (e, p.effect.clone(), *g, p.cache.0.is_none()))
        .collect();
    let mut out = Vec::new();
    let mut meshes = Vec::new();
    let mut finished = Vec::new();
    let mut alive = 0;
    for (entity, reference, global, fresh) in emitters {
        let Some(effect) = world
            .resource_mut::<AssetServer>()
            .and_then(|server| effects.load(server, &reference))
        else {
            continue;
        };
        let seed = if fresh {
            crate::emitter_seed(world, entity)
        } else {
            0
        };
        let Some(emitter) = world.get_mut::<ParticleEmitter3d>(entity) else {
            continue;
        };
        let sim = emitter.cache.0.get_or_insert_with(|| {
            Box::new(Sim3d {
                effect: Arc::clone(&effect),
                generation: effects.generation,
                rng: Rng::new(seed),
                anchor: global.translation,
                pos: Vec::new(),
                vel: Vec::new(),
                age: Vec::new(),
                life: Vec::new(),
                spin: Vec::new(),
                carry: 0.0,
                burst_done: false,
            })
        });
        if sim.generation != effects.generation {
            sim.effect = Arc::clone(&effect);
            sim.generation = effects.generation;
        }
        let at = (global.translation - sim.anchor).as_vec3();
        let (scale, brightness) = (emitter.scale, emitter.brightness);
        let mesh = emitter.mesh.clone().map(|m| (m, emitter.material.clone()));
        let floor = emitter.floor.map(|f| (at.y + f, emitter.bounce));
        let spout = Spout {
            at,
            up: global.rotation,
            scale,
            max_spin: if mesh.is_some() { emitter.spin } else { 0.0 },
        };
        sim.step(dt, emitter.playing, &mut emitter.time, spout, floor);
        alive += sim.age.len();
        if sim.finished(emitter.time) && emitter.despawn_when_done {
            finished.push(entity);
            continue;
        }
        let e = &sim.effect;
        if let Some(mesh) = &mesh {
            push_meshes(sim, mesh, scale, &mut meshes);
            continue;
        }
        for i in 0..sim.age.len() {
            let t = (sim.age[i] / sim.life[i]).clamp(0.0, 1.0);
            out.push(Billboard3d {
                position: sim.anchor + sim.pos[i].as_dvec3(),
                size: (e.size.x + (e.size.y - e.size.x) * t) * scale,
                color: mix(e.start_color, e.end_color, t),
                brightness,
                image: e.image.clone().unwrap_or_default(),
            });
        }
    }
    if let Some(board) = world.resource_mut::<Billboards3d>() {
        board.items.extend(out);
        board.meshes.extend(meshes);
    }
    for entity in finished {
        world.despawn_recursive(entity);
    }
    alive
}
