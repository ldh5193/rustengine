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
    /// 이 높이까지의 턱(계단)은 걸어서 올라간다 (0 = 끔)
    pub step_height: f64,
    /// 경사에서 바닥을 따라 움직인다 (오르막·내리막에서 가로 속도가 곧 바닥 위 속도)
    pub follow_slopes: bool,
    /// 바닥을 떠난 뒤 이 시간(초) 안에는 `request_jump`로 아직 뛸 수 있다 (코요테 타임)
    pub coyote_time: f64,
    /// 공중에서 `request_jump`를 누르면 이 시간(초) 안에 착지할 때 뛴다 (점프 버퍼)
    pub jump_buffer: f64,
    /// 마지막 이동 결과 (저장하지 않음)
    #[reflect(skip)]
    pub state: CharacterState,
    /// 점프 요청·코요테·발판 내려가기 타이머 (저장하지 않음)
    #[reflect(skip)]
    pub timers: CharacterTimers,
}

/// 조작감 타이머.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterTimers {
    /// 마지막으로 바닥에 있던 뒤 흐른 시간 (초)
    pub since_ground: f64,
    /// 기다리는 점프 (속도, 남은 시간)
    pub jump: Option<(f64, f64)>,
    /// 한쪽 발판을 무시하는 남은 시간 (초)
    pub drop: f64,
}

impl Default for CharacterController2d {
    fn default() -> Self {
        Self {
            velocity: DVec2::ZERO,
            gravity: DVec2::new(0.0, -900.0),
            max_slope: 50.0,
            snap: 4.0,
            step_height: 0.0,
            follow_slopes: false,
            coyote_time: 0.1,
            jump_buffer: 0.1,
            state: CharacterState::default(),
            timers: CharacterTimers::default(),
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

    /// 점프를 요청한다: 바닥에 있거나 코요테 타임 안이면 다음 틱에, 아니면 점프 버퍼 동안 착지를 기다렸다 뛴다.
    pub fn request_jump(&mut self, speed: f64) {
        self.timers.jump = Some((speed, self.jump_buffer.max(0.0)));
    }

    /// 올라가는 중이면 세로 속도에 `factor`를 곱한다 (점프 키를 일찍 떼면 낮게).
    pub fn cut_jump(&mut self, factor: f64) {
        if self.velocity.y > 0.0 {
            self.velocity.y *= factor;
        }
    }

    /// `seconds`초 동안 한쪽 발판을 무시해 아래로 내려간다.
    pub fn drop_through(&mut self, seconds: f64) {
        self.timers.drop = seconds.max(0.0);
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
    ignore_one_way: bool,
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
                        if self.ignore_one_way {
                            return None;
                        }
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
        WorldShape::Polygon { .. } => shape.thinnest(),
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

impl Mover<'_> {
    /// `start`에서 `motion`을 하위 단계로 나눠 옮긴다.
    fn sweep(
        &self,
        solids: &[Solid],
        start: DVec2,
        motion: DVec2,
        velocity: &mut DVec2,
        state: &mut CharacterState,
    ) -> DVec2 {
        let step = (smallest_extent(&self.shape(DVec2::ZERO)) * 0.5).max(0.5);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "1~16 하위 단계"
        )]
        let substeps = (motion.length() / step).ceil().clamp(1.0, 16.0) as u32;
        let mut at = start;
        for _ in 0..substeps {
            let before = at;
            at += motion / f64::from(substeps);
            self.resolve(solids, before, &mut at, velocity, state);
        }
        at
    }

    /// 턱 오르기: 올라가서 앞으로(둥근 바닥이 턱에 걸치도록 적어도 반지름만큼) 간 뒤 내려앉는다. 바닥에 섰고 원래보다 더 갔으면 결과를 돌려준다.
    fn step_up(
        &self,
        solids: &[Solid],
        (start, reached): (DVec2, DVec2),
        forward: f64,
        (height, snap): (f64, f64),
    ) -> Option<(DVec2, CharacterState)> {
        let mut velocity = DVec2::ZERO;
        let mut state = CharacterState::default();
        let up = self.sweep(
            solids,
            start,
            DVec2::new(0.0, height),
            &mut velocity,
            &mut state,
        );
        if state.on_ceiling {
            return None;
        }
        let reach = smallest_extent(&self.shape(DVec2::ZERO));
        let probe = forward.signum() * forward.abs().max(reach);
        let ahead = self.sweep(
            solids,
            up,
            DVec2::new(probe, 0.0),
            &mut velocity,
            &mut state,
        );
        let mut landed = CharacterState::default();
        let down = self.sweep(
            solids,
            ahead,
            DVec2::new(0.0, -(height + snap)),
            &mut velocity,
            &mut landed,
        );
        let gained = (down.x - start.x).abs() > (reached.x - start.x).abs() + 1e-3;
        (landed.grounded && gained).then_some((down, landed))
    }
}

/// 틱 시작: 타이머를 진행하고 기다리는 점프를 (바닥·코요테 안이면) 낸다. (타이머, 속도, 바닥에 있음)
fn start_tick(controller: &CharacterController2d, dt: f64) -> (CharacterTimers, DVec2, bool) {
    let was = controller.state;
    let mut timers = controller.timers;
    timers.since_ground = if was.grounded {
        0.0
    } else {
        timers.since_ground + dt
    };
    timers.drop = (timers.drop - dt).max(0.0);
    let mut velocity = controller.velocity;
    let mut grounded = was.grounded;
    if let Some((speed, left)) = timers.jump {
        if grounded || timers.since_ground <= controller.coyote_time {
            velocity.y = speed;
            grounded = false;
            timers.jump = None;
            timers.since_ground = f64::INFINITY;
        } else {
            timers.jump = (left > dt).then_some((speed, left - dt));
        }
    }
    (timers, velocity, grounded)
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
    let (timers, mut velocity, grounded) = start_tick(&controller, dt);
    let mover = Mover {
        collider: &collider,
        rotation: transform.rotation,
        scale: transform.scale,
        z: transform.translation.z,
        cos_slope: controller.max_slope.to_radians().cos(),
        ignore_one_way: timers.drop > 0.0,
    };
    velocity += controller.gravity * dt;
    let n = was.ground_normal;
    let along_slope = controller.follow_slopes && grounded && n.y > 0.0 && n.y < 0.9999;
    let walk = if along_slope {
        DVec2::new(n.y, -n.x) * velocity.x * dt + DVec2::new(0.0, velocity.y.min(0.0) * dt)
    } else {
        velocity * dt
    };
    let motion = walk + carry * dt;
    let mut state = CharacterState::default();
    let start = transform.translation.truncate();
    let mut at = mover.sweep(&solids, start, motion, &mut velocity, &mut state);
    if controller.step_height > 0.0
        && grounded
        && state.on_wall
        && motion.x.abs() > 1e-9
        && let Some((stepped, landed)) = mover.step_up(
            &solids,
            (start, at),
            motion.x,
            (controller.step_height, controller.snap),
        )
    {
        at = stepped;
        state = landed;
        velocity.y = 0.0;
    }
    if grounded
        && !state.grounded
        && velocity.y <= 0.0
        && controller.snap > 0.0
        && timers.drop <= 0.0
    {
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
        c.timers = timers;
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
            "since_ground": if c.timers.since_ground.is_finite() { Some(c.timers.since_ground) } else { None },
            "jump_pending": c.timers.jump.map(|(speed, left)| json!({ "speed": speed, "left": left })),
            "dropping": c.timers.drop > 0.0,
            "step_height": c.step_height,
        }))
    }
}
