//! 파티클: `*.particle.ron` 효과를 `ParticleEmitter`가 뿜는다. 게임 시간·엔진 시드로 결정적.

mod commands;
mod effect;
mod error;
#[cfg(feature = "script")]
mod script;
mod three;
mod trail;

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use engine_app::{App, Plugin, Rng, Stage};
use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graphics::{BatchChunk, BatchSprite, Color, SpriteBatch, SpriteBatches};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::GlobalTransform;
use glam::{DVec2, DVec3, Vec2};

pub use commands::{ParticleSpawn, ParticleStatsCommand};
pub use effect::ParticleEffect;
pub use error::ParticleError;
pub use three::{Emitter3dCache, ParticleEmitter3d};
pub use trail::{Trail3d, TrailState};

/// 파티클을 뿜는 엔티티.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ParticleEmitter {
    /// 효과 (`*.particle.ron`)
    pub effect: AssetRef,
    /// 뿜는 중 (끄면 남은 입자만 산다)
    pub playing: bool,
    /// 다 뿜고 입자가 모두 사라지면 엔티티를 지운다
    pub despawn_when_done: bool,
    /// 뿜기 시작한 뒤 흐른 시간 (초)
    pub time: f32,
    /// 정렬 레이어 이름 (`SortingLayers`, 비면 "default")
    pub layer: String,
    /// 정렬 레이어 안 순서
    pub order: i32,
    /// 입자 상태 (저장하지 않음, `..Default::default()`로 채운다)
    #[reflect(skip)]
    pub cache: EmitterCache,
}

impl Default for ParticleEmitter {
    fn default() -> Self {
        Self {
            effect: AssetRef::default(),
            playing: true,
            despawn_when_done: false,
            time: 0.0,
            layer: String::new(),
            order: 0,
            cache: EmitterCache::default(),
        }
    }
}

impl ParticleEmitter {
    /// 계속 뿜는 이미터.
    #[must_use]
    pub fn new(effect: impl Into<String>) -> Self {
        Self {
            effect: AssetRef::path(effect),
            ..Self::default()
        }
    }

    /// 한 번 뿜고 끝나면 엔티티를 지우는 이미터 (폭발·처치 효과).
    #[must_use]
    pub fn once(effect: impl Into<String>) -> Self {
        Self {
            despawn_when_done: true,
            ..Self::new(effect)
        }
    }

    /// 살아 있는 입자 수.
    #[must_use]
    pub fn alive(&self) -> usize {
        self.cache.0.as_ref().map_or(0, |s| s.age.len())
    }
}

/// `ParticleEmitter`의 입자 상태. 내용은 엔진만 쓴다.
#[derive(Debug, Clone, Default)]
pub struct EmitterCache(Option<Box<Sim>>);

impl PartialEq for EmitterCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone)]
struct Sim {
    effect: Arc<ParticleEffect>,
    generation: u64,
    rng: Rng,
    anchor: DVec2,
    pos: Vec<Vec2>,
    vel: Vec<Vec2>,
    age: Vec<f32>,
    life: Vec<f32>,
    carry: f32,
    burst_done: bool,
    revision: u64,
}

impl Sim {
    fn new(effect: Arc<ParticleEffect>, generation: u64, seed: u64, anchor: DVec2) -> Self {
        Self {
            effect,
            generation,
            rng: Rng::new(seed),
            anchor,
            pos: Vec::new(),
            vel: Vec::new(),
            age: Vec::new(),
            life: Vec::new(),
            carry: 0.0,
            burst_done: false,
            revision: 0,
        }
    }

    fn integrate(&mut self, dt: f32) {
        let e = &self.effect;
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
            self.vel[i] = (self.vel[i] + e.gravity * dt) * damp;
            self.pos[i] += self.vel[i] * dt;
            i += 1;
        }
    }

    fn emit(&mut self, count: u32, at: Vec2) {
        let e = Arc::clone(&self.effect);
        for _ in 0..count {
            if self.age.len() >= e.max as usize {
                break;
            }
            let angle =
                (e.angle + self.rng.range_f32(-e.spread / 2.0, e.spread / 2.0)).to_radians();
            let speed = self.rng.range_f32(e.speed.x, e.speed.y);
            let r = e.radius * self.rng.next_f32().sqrt();
            let around = self.rng.next_f32() * std::f32::consts::TAU;
            self.pos
                .push(at + Vec2::new(around.cos(), around.sin()) * r);
            self.vel.push(Vec2::new(angle.cos(), angle.sin()) * speed);
            self.age.push(0.0);
            self.life
                .push(self.rng.range_f32(e.lifetime.x, e.lifetime.y));
        }
    }

    /// 한 프레임: 나이를 먹이고, 뿜는 중이면 뿜는다. `time`은 뿜은 시간.
    fn step(&mut self, dt: f32, playing: bool, time: &mut f32, at: Vec2) {
        self.integrate(dt);
        let e = Arc::clone(&self.effect);
        if !playing || (e.duration > 0.0 && *time >= e.duration) {
            return;
        }
        if !self.burst_done {
            self.emit(e.burst, at);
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
        self.emit(whole as u32, at);
        *time += dt;
    }

    /// 다 뿜었고 남은 입자도 없다.
    fn finished(&self, time: f32) -> bool {
        let e = &self.effect;
        self.burst_done
            && self.age.is_empty()
            && (e.rate == 0.0 || (e.duration > 0.0 && time >= e.duration))
    }

    fn sprites(&self) -> (Vec<BatchSprite>, [Vec2; 2]) {
        let e = &self.effect;
        let mut lo = Vec2::splat(f32::MAX);
        let mut hi = Vec2::splat(f32::MIN);
        let sprites = (0..self.age.len())
            .map(|i| {
                let t = (self.age[i] / self.life[i]).clamp(0.0, 1.0);
                let size = Vec2::splat(e.size.x + (e.size.y - e.size.x) * t);
                lo = lo.min(self.pos[i] - size / 2.0);
                hi = hi.max(self.pos[i] + size / 2.0);
                BatchSprite {
                    center: self.pos[i],
                    size,
                    rect: e.rect,
                    color: mix(e.start_color, e.end_color, t),
                }
            })
            .collect();
        (sprites, [lo, hi])
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

/// 읽은 효과 (에셋 ID별). 오류도 남긴다.
#[derive(Debug, Default)]
pub struct ParticleEffects {
    effects: HashMap<AssetId, Result<Arc<ParticleEffect>, ParticleError>>,
    ids: HashMap<AssetRef, AssetId>,
    generation: u64,
}

impl ParticleEffects {
    /// 참조로 효과를 찾는다 (아직 안 읽었으면 `None`).
    #[must_use]
    pub fn get(&self, reference: &AssetRef) -> Option<&Result<Arc<ParticleEffect>, ParticleError>> {
        self.effects.get(self.ids.get(reference)?)
    }

    fn load(
        &mut self,
        server: &mut AssetServer,
        reference: &AssetRef,
    ) -> Option<Arc<ParticleEffect>> {
        let id = if let Some(id) = self.ids.get(reference) {
            *id
        } else {
            let id = server.resolve(reference)?;
            self.ids.insert(reference.clone(), id);
            id
        };
        if let Entry::Vacant(slot) = self.effects.entry(id) {
            let loaded = server
                .read_text(id)
                .map_err(ParticleError::from)
                .and_then(|t| ParticleEffect::parse(&t))
                .map(Arc::new);
            if let Err(error) = &loaded {
                tracing::error!(path = %reference.path, %error, "파티클 효과 읽기 실패");
            }
            slot.insert(loaded);
        }
        self.effects.get(&id)?.as_ref().ok().cloned()
    }

    fn reload(&mut self, server: &mut AssetServer) {
        for id in server.take_changed("particle") {
            let Some(slot) = self.effects.get_mut(&id) else {
                continue;
            };
            let read = server.read_text(id).map_err(ParticleError::from);
            match read.and_then(|t| ParticleEffect::parse(&t)) {
                Ok(effect) => *slot = Ok(Arc::new(effect)),
                Err(error) => {
                    tracing::error!(%error, "파티클 효과 다시 읽기 실패 (이전 효과를 계속 씀)");
                    if slot.is_err() {
                        *slot = Err(error);
                    }
                }
            }
            self.generation += 1;
        }
    }
}

/// 마지막 프레임 집계.
#[derive(Debug, Default, Clone, Copy)]
pub struct ParticleStats {
    /// 이미터 수
    pub emitters: usize,
    /// 살아 있는 입자 수
    pub alive: usize,
    /// 시뮬레이션·묶음 만들기 시간 (µs)
    pub micros: u64,
}

/// 파티클 기능: `ParticleEmitter` 등록, 효과 읽기·핫 리로드, `particle.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParticlesPlugin;

impl Plugin for ParticlesPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<ParticleEmitter>()
            .register_component::<ParticleEmitter3d>()
            .register_component::<Trail3d>()
            .insert_resource(ParticleEffects::default())
            .insert_resource(ParticleStats::default())
            .register_command::<ParticleSpawn>()
            .register_command::<ParticleStatsCommand>()
            .add_systems(Stage::PostUpdate, update_particles)
            .add_systems(Stage::PostUpdate, update_particles_3d)
            .add_systems(Stage::PostUpdate, trail::update_trails);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn batch_key(entity: Entity) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("particles", entity.to_bits()).hash(&mut h);
    h.finish()
}

/// 이미터마다 다른 시드 (게임 난수는 읽기만 해서 게임플레이가 바뀌지 않는다).
pub(crate) fn emitter_seed(world: &World, entity: Entity) -> u64 {
    let base = world.resource::<Rng>().map_or(0, |r| r.clone().next_u64());
    base ^ entity.to_bits().wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// 이미터 하나: 엔티티, 효과, 위치, 처음인지, 정렬 (레이어, 순서).
type EmitterRow = (Entity, AssetRef, GlobalTransform, bool, (String, i32));

fn update_particles(world: &mut World) {
    engine_diag::profile_scope!("particles");
    let started = engine_platform::time::Instant::now();
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let Some(mut effects) = world.remove_resource::<ParticleEffects>() else {
        return;
    };
    if let Some(server) = world.resource_mut::<AssetServer>() {
        effects.reload(server);
    }
    let emitters: Vec<EmitterRow> = world
        .query::<(Entity, &ParticleEmitter, &GlobalTransform)>()
        .map(|(e, p, g)| {
            (
                e,
                p.effect.clone(),
                *g,
                p.cache.0.is_none(),
                (p.layer.clone(), p.order),
            )
        })
        .collect();
    let mut batches = Vec::new();
    let mut finished = Vec::new();
    let mut alive = 0;
    for (entity, reference, global, fresh, (layer, order)) in emitters {
        let Some(effect) = world
            .resource_mut::<AssetServer>()
            .and_then(|server| effects.load(server, &reference))
        else {
            continue;
        };
        let seed = if fresh {
            emitter_seed(world, entity)
        } else {
            0
        };
        let Some(emitter) = world.get_mut::<ParticleEmitter>(entity) else {
            continue;
        };
        let here = global.translation.truncate();
        let sim = emitter.cache.0.get_or_insert_with(|| {
            Box::new(Sim::new(
                Arc::clone(&effect),
                effects.generation,
                seed,
                here,
            ))
        });
        if sim.generation != effects.generation {
            sim.effect = Arc::clone(&effect);
            sim.generation = effects.generation;
        }
        let local = sim.effect.local;
        let spawn_at = if local {
            Vec2::ZERO
        } else {
            (here - sim.anchor).as_vec2()
        };
        let playing = emitter.playing;
        sim.step(dt, playing, &mut emitter.time, spawn_at);
        alive += sim.age.len();
        if sim.finished(emitter.time) && emitter.despawn_when_done {
            finished.push(entity);
            continue;
        }
        if sim.age.is_empty() {
            continue;
        }
        sim.revision += 1;
        let (sprites, bounds) = sim.sprites();
        let origin = if local { here } else { sim.anchor };
        batches.push(SpriteBatch {
            origin: DVec3::new(origin.x, origin.y, global.translation.z),
            image: sim.effect.image.clone(),
            chunks: Arc::new([BatchChunk {
                key: batch_key(entity),
                revision: sim.revision,
                sprites: sprites.into(),
                bounds,
            }]),
            layer,
            order,
        });
    }
    let count = batches.len();
    if let Some(out) = world.resource_mut::<SpriteBatches>() {
        out.batches.extend(batches);
    }
    for entity in finished {
        world.despawn_recursive(entity);
    }
    world.insert_resource(effects);
    if let Some(stats) = world.resource_mut::<ParticleStats>() {
        *stats = ParticleStats {
            emitters: count,
            alive,
            micros: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        };
    }
}

/// 3D 이미터 (2D 다음, 집계에 입자 수를 더한다).
fn update_particles_3d(world: &mut World) {
    let Some(mut effects) = world.remove_resource::<ParticleEffects>() else {
        return;
    };
    let alive = three::update_particles_3d(world, &mut effects);
    world.insert_resource(effects);
    if let Some(stats) = world.resource_mut::<ParticleStats>() {
        stats.alive += alive;
    }
}

#[cfg(test)]
mod tests;
