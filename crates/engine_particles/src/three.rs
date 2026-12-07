//! 3D 파티클: 같은 `*.particle.ron` 효과를 3D로 (로컬 +Y 원뿔로 뿜기), 카메라를 보는 빌보드로 그린다.

use std::sync::Arc;

use engine_app::Rng;
use engine_asset::{AssetRef, AssetServer};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Billboard3d, Billboards3d};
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
    carry: f32,
    burst_done: bool,
}

impl Sim3d {
    fn emit(&mut self, count: u32, at: Vec3, up: Quat, scale: f32) {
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
        }
    }

    fn step(
        &mut self,
        dt: f32,
        (playing, time): (bool, &mut f32),
        at: Vec3,
        (up, scale): (Quat, f32),
    ) {
        let e = Arc::clone(&self.effect);
        let gravity = Vec3::new(e.gravity.x, e.gravity.y, 0.0) * scale;
        let damp = (1.0 - e.drag * dt).max(0.0);
        let mut i = 0;
        while i < self.age.len() {
            self.age[i] += dt;
            if self.age[i] >= self.life[i] {
                self.pos.swap_remove(i);
                self.vel.swap_remove(i);
                self.age.swap_remove(i);
                self.life.swap_remove(i);
                continue;
            }
            self.vel[i] = (self.vel[i] + gravity * dt) * damp;
            self.pos[i] += self.vel[i] * dt;
            i += 1;
        }
        if !playing || (e.duration > 0.0 && *time >= e.duration) {
            return;
        }
        if !self.burst_done {
            self.emit(e.burst, at, up, scale);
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
        self.emit(whole as u32, at, up, scale);
        *time += dt;
    }

    fn finished(&self, time: f32) -> bool {
        let e = &self.effect;
        self.burst_done
            && self.age.is_empty()
            && (e.rate == 0.0 || (e.duration > 0.0 && time >= e.duration))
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
            let base = world.resource::<Rng>().map_or(0, |r| r.clone().next_u64());
            base ^ entity.to_bits().wrapping_mul(0x9E37_79B9_7F4A_7C15)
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
        sim.step(
            dt,
            (emitter.playing, &mut emitter.time),
            at,
            (global.rotation, scale),
        );
        alive += sim.age.len();
        if sim.finished(emitter.time) && emitter.despawn_when_done {
            finished.push(entity);
            continue;
        }
        let e = &sim.effect;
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
    }
    for entity in finished {
        world.despawn_recursive(entity);
    }
    alive
}
