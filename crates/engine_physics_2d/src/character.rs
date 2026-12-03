//! 키네마틱 2D 캐릭터 컨트롤러: 미끄러지기 이동, 바닥·벽·천장 판정, 경사 한계, 바닥 붙기, 움직이는 발판 따라가기.

use engine_command::{Access, Command, CommandContext, CommandError, Json, json};
use engine_ecs::{ChildOf, Component, Entity, Name, World};
use engine_reflect::Reflect;
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec2, DVec3};

use crate::dynamics::{BodyKind, RigidBody, Velocity};
use crate::geometry::{self, Manifold, WorldShape};
use crate::{Body, Collider, PhysicsWorld, one_way_blocks};

/// 게임이 `velocity`를 정하면 고정 틱마다 콜라이더로 미끄러지며 옮기는 캐릭터. 부모 없는 루트에 `Collider`와 함께 둔다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CharacterController2d {
    /// 속도 (초당). 막힌 방향 성분은 엔진이 0으로 만든다
    pub velocity: DVec2,
    /// 중력 가속도 (초당², 0이면 게임이 직접 더한다)
    pub gravity: DVec2,
    /// 걸을 수 있는 가장 가파른 경사 (도)
    pub max_slope: f64,
    /// 바닥에 있던 캐릭터를 이 거리 아래의 바닥에 붙인다 (내리막·계단)
    pub snap: f64,
    /// 마지막 이동 결과 (저장하지 않음)
    #[reflect(skip)]
    pub state: CharacterState,
}

impl Default for CharacterController2d {
    fn default() -> Self {
        Self {
            velocity: DVec2::ZERO,
            gravity: DVec2::new(0.0, -900.0),
            max_slope: 50.0,
            snap: 4.0,
            state: CharacterState::default(),
        }
    }
}

/// 마지막 고정 틱의 이동 결과.
#[expect(clippy::struct_excessive_bools, reason = "독립된 접촉 판정 플래그")]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterState {
    /// 걸을 수 있는 바닥에 서 있다
    pub grounded: bool,
    /// 이번 틱에 바닥에 닿았다
    pub just_landed: bool,
    /// 벽(또는 너무 가파른 경사)에 닿았다
    pub on_wall: bool,
    /// 천장에 닿았다
    pub on_ceiling: bool,
    /// 바닥 법선
    pub ground_normal: DVec2,
    /// 밟고 있는 엔티티
    pub ground: Option<Entity>,
    /// 벽 법선 (벽에서 캐릭터 쪽)
    pub wall_normal: DVec2,
}

impl CharacterController2d {
    /// 속도로 만든다 (중력 기본값).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 바닥에 서 있는지.
    #[must_use]
    pub fn grounded(&self) -> bool {
        self.state.grounded
    }

    /// 위로 뛴다: 세로 속도를 정하고 바닥 붙기를 이번 틱 끈다.
    pub fn jump(&mut self, speed: f64) {
        self.velocity.y = speed;
        self.state.grounded = false;
    }
}

struct Solid {
    entity: Entity,
    shape: WorldShape,
    body: Body,
}

/// 이 캐릭터가 부딪힐 물체들 (움직이는 강체는 지금 위치로 다시 계산).
fn solids(world: &World, physics: &PhysicsWorld, me: Entity, collider: &Collider) -> Vec<Solid> {
    physics
        .bodies()
        .iter()
        .filter(|b| {
            b.entity != me
                && !b.sensor
                && b.layers & collider.mask != 0
                && collider.layers & b.mask != 0
                && world.parent(b.entity) != Some(me)
        })
        .map(|b| {
            let moving = world
                .get::<RigidBody>(b.entity)
                .is_some_and(|r| r.kind != BodyKind::Static);
            let shape = match (
                moving,
                world.get::<Collider>(b.entity),
                world.get::<Transform>(b.entity),
            ) {
                (true, Some(c), Some(t)) if world.get::<ChildOf>(b.entity).is_none() => {
                    c.world_shape(t.translation, t.rotation, t.scale)
                }
                _ => b.shape,
            };
            let mut body = *b;
            body.shape = shape;
            Solid {
                entity: b.entity,
                shape,
                body,
            }
        })
        .collect()
}

struct Mover<'a> {
    collider: &'a Collider,
    rotation: glam::Quat,
    scale: glam::Vec3,
    z: f64,
    cos_slope: f64,
}

impl Mover<'_> {
    fn shape(&self, at: DVec2) -> WorldShape {
        self.collider
            .world_shape(DVec3::new(at.x, at.y, self.z), self.rotation, self.scale)
    }

    /// 겹침을 풀어 `at`을 옮기고 속도·상태를 고친다. 한쪽 발판은 `before`에서 이미 겹쳐 있었으면 지나간다.
    fn resolve(
        &self,
        solids: &[Solid],
        before: DVec2,
        at: &mut DVec2,
        velocity: &mut DVec2,
        state: &mut CharacterState,
    ) {
        for _ in 0..6 {
            let shape = self.shape(*at);
            let deepest = solids
                .iter()
                .filter_map(|s| {
                    let m: Manifold = geometry::collide(&s.shape, &shape)?;
                    if s.body.one_way {
                        let was_inside = geometry::collide(&s.shape, &self.shape(before))
                            .is_some_and(|p| p.depth() > 0.05);
                        if was_inside || !one_way_blocks(&s.body, m.normal) {
                            return None;
                        }
                    }
                    (m.depth() > 1e-9).then_some((s.entity, m))
                })
                .max_by(|a, b| a.1.depth().total_cmp(&b.1.depth()));
            let Some((entity, m)) = deepest else {
                return;
            };
            let n = m.normal;
            let depth = m.depth();
            if n.y >= self.cos_slope {
                at.y += depth / n.y;
                velocity.y = velocity.y.max(0.0);
                state.grounded = true;
                state.ground_normal = n;
                state.ground = Some(entity);
            } else if n.y <= -0.7 {
                *at += n * depth;
                velocity.y = velocity.y.min(0.0);
                state.on_ceiling = true;
            } else {
                let side = n.x.signum();
                *at += DVec2::new(side * depth / n.x.abs().max(1e-6), 0.0);
                if velocity.x * side < 0.0 {
                    velocity.x = 0.0;
                }
                state.on_wall = true;
                state.wall_normal = n;
            }
        }
    }
}

fn smallest_extent(shape: &WorldShape) -> f64 {
    match *shape {
        WorldShape::Circle { radius, .. } | WorldShape::Capsule { radius, .. } => radius,
        WorldShape::Box { half, .. } => half.x.min(half.y),
    }
}

/// `FixedUpdate` (물리 틱 뒤): 캐릭터를 옮긴다.
pub(crate) fn move_characters(world: &mut World) {
    let Some(physics) = world.remove_resource::<PhysicsWorld>() else {
        return;
    };
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(0.0, engine_time::Time::fixed_delta_secs_f64);
    let movers: Vec<Entity> = world
        .query::<(Entity, &CharacterController2d, &Collider, &Transform)>()
        .map(|(e, ..)| e)
        .collect();
    for entity in movers {
        if world.parent(entity).is_some() {
            continue;
        }
        step_one(world, &physics, entity, dt);
    }
    world.insert_resource(physics);
}

fn step_one(world: &mut World, physics: &PhysicsWorld, entity: Entity, dt: f64) {
    let (Some(controller), Some(collider), Some(transform)) = (
        world.get::<CharacterController2d>(entity).cloned(),
        world.get::<Collider>(entity).cloned(),
        world.get::<Transform>(entity).copied(),
    ) else {
        return;
    };
    let solids = solids(world, physics, entity, &collider);
    let was = controller.state;
    let carry = was
        .ground
        .filter(|_| was.grounded)
        .and_then(|g| {
            let kinematic = world
                .get::<RigidBody>(g)
                .is_some_and(|r| r.kind == BodyKind::Kinematic);
            kinematic.then(|| world.get::<Velocity>(g).map(|v| v.linear))
        })
        .flatten()
        .unwrap_or(DVec2::ZERO);
    let mover = Mover {
        collider: &collider,
        rotation: transform.rotation,
        scale: transform.scale,
        z: transform.translation.z,
        cos_slope: controller.max_slope.to_radians().cos(),
    };
    let mut velocity = controller.velocity + controller.gravity * dt;
    let motion = velocity * dt + carry * dt;
    let step = (smallest_extent(&mover.shape(DVec2::ZERO)) * 0.5).max(0.5);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "1~16 하위 단계"
    )]
    let substeps = (motion.length() / step).ceil().clamp(1.0, 16.0) as u32;
    let mut state = CharacterState::default();
    let mut at = transform.translation.truncate();
    for _ in 0..substeps {
        let before = at;
        at += motion / f64::from(substeps);
        mover.resolve(&solids, before, &mut at, &mut velocity, &mut state);
    }
    if was.grounded && !state.grounded && velocity.y <= 0.0 && controller.snap > 0.0 {
        let mut probe = at - DVec2::new(0.0, controller.snap);
        let mut probe_velocity = velocity;
        let mut probe_state = state;
        mover.resolve(
            &solids,
            at,
            &mut probe,
            &mut probe_velocity,
            &mut probe_state,
        );
        if probe_state.grounded {
            at = probe;
            velocity = probe_velocity;
            state = probe_state;
        }
    }
    state.just_landed = state.grounded && !was.grounded;
    if let Some(t) = world.get_mut::<Transform>(entity) {
        t.translation.x = at.x;
        t.translation.y = at.y;
    }
    if let Some(g) = world.get_mut::<GlobalTransform>(entity) {
        g.translation.x = at.x;
        g.translation.y = at.y;
    }
    if let Some(c) = world.get_mut::<CharacterController2d>(entity) {
        c.velocity = velocity;
        c.state = state;
    }
}

/// 캐릭터 컨트롤러 상태: 속도·바닥·벽·천장·경사 각도·밟은 엔티티.
#[derive(Reflect, Default)]
pub struct PhysicsCharacter {
    /// 이름, 씬 키, 또는 ID
    entity: String,
}

impl Command for PhysicsCharacter {
    const NAME: &'static str = "physics.character";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &*ctx.world;
        let c = world.get::<CharacterController2d>(entity).ok_or_else(|| {
            CommandError::new(
                engine_command::codes::COMPONENT_MISSING,
                "CharacterController2d가 없습니다",
            )
        })?;
        let s = c.state;
        let position = world
            .get::<Transform>(entity)
            .map(|t| [t.translation.x, t.translation.y]);
        let ground = s.ground.map(|g| {
            world
                .get::<Name>(g)
                .map_or_else(|| g.to_string(), |n| n.as_str().to_owned())
        });
        Ok(json!({
            "entity": entity.to_string(),
            "position": position,
            "velocity": [c.velocity.x, c.velocity.y],
            "grounded": s.grounded,
            "just_landed": s.just_landed,
            "on_wall": s.on_wall,
            "on_ceiling": s.on_ceiling,
            "ground": ground,
            "ground_normal": [s.ground_normal.x, s.ground_normal.y],
            "slope_degrees": if s.grounded { s.ground_normal.y.clamp(-1.0, 1.0).acos().to_degrees() } else { 0.0 },
            "wall_normal": [s.wall_normal.x, s.wall_normal.y],
        }))
    }
}
