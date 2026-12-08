//! 트랜스폼(로컬 위치 f64·회전·스케일)과 부모-자식 전파. 좌표계는 오른손 Y-up.

use engine_app::{App, Plugin, Stage};
use engine_ecs::{ChildOf, Component, Entity, With, Without, World};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
pub use glam::{DVec2, DVec3, Quat, Vec2, Vec3};

/// 부모 기준 위치·회전·스케일. 부모가 없으면 월드 기준.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// 위치 (f64, 월드 단위)
    pub translation: DVec3,
    /// 회전
    pub rotation: Quat,
    /// 스케일
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// 원점, 회전 없음, 크기 1.
    pub const IDENTITY: Self = Self {
        translation: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// 위치만 지정.
    #[must_use]
    pub fn from_xyz(x: f64, y: f64, z: f64) -> Self {
        Self::from_translation(DVec3::new(x, y, z))
    }

    /// 위치만 지정.
    #[must_use]
    pub fn from_translation(translation: DVec3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }

    /// 회전을 바꾼 사본.
    #[must_use]
    pub fn with_rotation(mut self, rotation: Quat) -> Self {
        self.rotation = rotation;
        self
    }

    /// `target`을 바라보게 돌린 사본 (-Z가 대상 쪽, `up`이 대략 위).
    #[must_use]
    pub fn looking_at(mut self, target: DVec3, up: Vec3) -> Self {
        let forward = (target - self.translation)
            .as_vec3()
            .normalize_or(Vec3::NEG_Z);
        let right = forward.cross(up).normalize_or(Vec3::X);
        let up = right.cross(forward);
        self.rotation = Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward)).normalize();
        self
    }

    /// 스케일을 바꾼 사본.
    #[must_use]
    pub fn with_scale(mut self, scale: Vec3) -> Self {
        self.scale = scale;
        self
    }

    /// 2D 회전 각 (z축, 라디안).
    #[must_use]
    pub fn angle_z(&self) -> f32 {
        let (_, _, z) = self.rotation.to_euler(glam::EulerRot::XYZ);
        z
    }
}

/// 월드 기준 트랜스폼. `PostUpdate`에서 계산되며 게임 코드는 읽기만 한다.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform {
    /// 월드 위치 (f64)
    pub translation: DVec3,
    /// 월드 회전
    pub rotation: Quat,
    /// 월드 스케일
    pub scale: Vec3,
}

impl Default for GlobalTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl From<Transform> for GlobalTransform {
    fn from(t: Transform) -> Self {
        Self {
            translation: t.translation,
            rotation: t.rotation,
            scale: t.scale,
        }
    }
}

impl GlobalTransform {
    /// 원점.
    pub const IDENTITY: Self = Self {
        translation: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// 부모 월드 트랜스폼에 자식 로컬 트랜스폼을 적용한다.
    #[must_use]
    pub fn mul_transform(&self, child: &Transform) -> Self {
        let offset = self.rotation.as_dquat() * (self.scale.as_dvec3() * child.translation);
        Self {
            translation: self.translation + offset,
            rotation: (self.rotation * child.rotation).normalize(),
            scale: self.scale * child.scale,
        }
    }

    /// 로컬 점을 월드 좌표로.
    #[must_use]
    pub fn transform_point(&self, local: DVec3) -> DVec3 {
        self.translation + self.rotation.as_dquat() * (self.scale.as_dvec3() * local)
    }
}

/// 고정 틱으로 움직이는 루트 엔티티를 화면에서 두 틱 사이로 보간한다 (`GlobalTransform`만 바뀌고 `Transform`은 그대로).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Interpolate {
    /// 지난 고정 틱 시작의 트랜스폼 (저장하지 않음)
    #[reflect(skip)]
    pub previous: Option<Transform>,
    /// 이번 프레임에 보간된 `GlobalTransform`을 썼다 (저장하지 않음)
    #[reflect(skip)]
    pub applied: bool,
}

impl Interpolate {
    /// 다음 틱까지 보간하지 않는다 (순간 이동 뒤에 부른다).
    pub fn teleport(&mut self) {
        self.previous = None;
    }
}

/// 자손을 따라 내려갈 때 쓰는 스택 (시스템마다 하나를 다시 쓴다).
type Stack = Vec<(Entity, GlobalTransform)>;

fn subtree(world: &mut World, root: Entity, global: GlobalTransform, stack: &mut Stack) {
    stack.clear();
    stack.push((root, global));
    while let Some((parent, parent_global)) = stack.pop() {
        for index in 0..world.children(parent).len() {
            let child = world.children(parent)[index];
            let Some(local) = world.get::<Transform>(child).copied() else {
                continue;
            };
            let global = parent_global.mul_transform(&local);
            if let Some(slot) = world.get_mut::<GlobalTransform>(child) {
                *slot = global;
            }
            stack.push((child, global));
        }
    }
}

fn set_global(world: &mut World, entity: Entity, global: GlobalTransform, stack: &mut Stack) {
    if let Some(slot) = world.get_mut::<GlobalTransform>(entity) {
        *slot = global;
    }
    if !world.children(entity).is_empty() {
        subtree(world, entity, global, stack);
    }
}

/// 고정 틱 시작: 지난 상태를 기록하고, 보간으로 바꾼 전역 트랜스폼을 실제 값으로 되돌린다.
fn interpolation_snapshot(world: &mut World) {
    let roots: Vec<(Entity, Transform, bool)> = world
        .query_filtered::<(Entity, &Transform, &Interpolate), Without<ChildOf>>()
        .map(|(e, t, i)| (e, *t, i.applied))
        .collect();
    let mut stack = Stack::new();
    for (entity, transform, applied) in roots {
        if let Some(i) = world.get_mut::<Interpolate>(entity) {
            i.previous = Some(transform);
            i.applied = false;
        }
        if applied {
            set_global(world, entity, GlobalTransform::from(transform), &mut stack);
        }
    }
}

/// 전파 뒤: 지난 틱과 이번 틱 사이를 남은 시간 비율만큼 섞어 전역 트랜스폼에 쓴다.
fn interpolation_apply(world: &mut World) {
    let alpha = world
        .resource::<engine_time::Time>()
        .map_or(1.0, engine_time::Time::fixed_overstep);
    let roots: Vec<(Entity, Transform, Transform)> = world
        .query_filtered::<(Entity, &Transform, &Interpolate), Without<ChildOf>>()
        .filter_map(|(e, t, i)| i.previous.map(|p| (e, p, *t)))
        .collect();
    let mut stack = Stack::new();
    for (entity, from, to) in roots {
        let global = GlobalTransform {
            translation: from.translation.lerp(to.translation, f64::from(alpha)),
            rotation: from.rotation.slerp(to.rotation, alpha),
            scale: from.scale.lerp(to.scale, alpha),
        };
        set_global(world, entity, global, &mut stack);
        if let Some(i) = world.get_mut::<Interpolate>(entity) {
            i.applied = true;
        }
    }
}

/// 트랜스폼 기능: `Transform`을 씬 저장 대상으로 등록하고, `PostUpdate`에서 전역 트랜스폼을 계산한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct TransformPlugin;

impl Plugin for TransformPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Transform>()
            .register_component::<Interpolate>()
            .insert_resource(PropagateStack::default())
            .add_systems(Stage::FixedUpdate, interpolation_snapshot)
            .add_systems(Stage::PostUpdate, propagate_system)
            .add_systems(Stage::PostUpdate, interpolation_apply);
    }
}

#[derive(Default)]
struct PropagateStack(Vec<(Entity, GlobalTransform)>);

fn propagate_system(world: &mut World) {
    let mut stack = world
        .remove_resource::<PropagateStack>()
        .unwrap_or_default();
    propagate_transforms(world, &mut stack.0);
    world.insert_resource(stack);
}

/// 루트부터 내려가며 `GlobalTransform`을 계산한다. `stack`은 재사용 버퍼.
pub fn propagate_transforms(world: &mut World, stack: &mut Vec<(Entity, GlobalTransform)>) {
    let missing: Vec<Entity> = world
        .query_filtered::<Entity, (With<Transform>, Without<GlobalTransform>)>()
        .collect();
    for entity in missing {
        world.insert(entity, GlobalTransform::default());
    }

    stack.clear();
    for (entity, local, global) in
        world.query_filtered::<(Entity, &Transform, &mut GlobalTransform), Without<ChildOf>>()
    {
        *global = GlobalTransform::from(*local);
        stack.push((entity, *global));
    }
    while let Some((parent, parent_global)) = stack.pop() {
        for index in 0..world.children(parent).len() {
            let child = world.children(parent)[index];
            let Some(local) = world.get::<Transform>(child).copied() else {
                continue;
            };
            let global = parent_global.mul_transform(&local);
            if let Some(slot) = world.get_mut::<GlobalTransform>(child) {
                *slot = global;
            }
            stack.push((child, global));
        }
    }
}

#[cfg(test)]
mod tests {
    use engine_ecs::World;
    use glam::{DVec3, Quat, Vec3};

    #[test]
    fn looking_at_points_minus_z_at_target() {
        let t = super::Transform::from_xyz(3.0, 4.0, 5.0).looking_at(DVec3::ZERO, Vec3::Y);
        let forward = t.rotation * Vec3::NEG_Z;
        let expected = (-DVec3::new(3.0, 4.0, 5.0)).normalize().as_vec3();
        assert!(
            (forward - expected).length() < 1e-5,
            "{forward} vs {expected}"
        );
        let up = t.rotation * Vec3::Y;
        assert!(up.y > 0.0, "위는 위");
    }

    use super::{GlobalTransform, Transform, propagate_transforms};

    fn close(a: DVec3, b: DVec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn children_follow_parents_rotation_and_scale() {
        let mut world = World::new();
        let parent = world.spawn(
            Transform::from_xyz(10.0, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::splat(2.0)),
        );
        let child = world.spawn(Transform::from_xyz(1.0, 0.0, 0.0));
        let grandchild = world.spawn(Transform::from_xyz(1.0, 0.0, 0.0));
        world.set_parent(child, parent).unwrap();
        world.set_parent(grandchild, child).unwrap();
        let mut stack = Vec::new();
        propagate_transforms(&mut world, &mut stack);

        let c = world.get::<GlobalTransform>(child).unwrap();
        assert!(
            close(c.translation, DVec3::new(10.0, 2.0, 0.0)),
            "{:?}",
            c.translation
        );
        let g = world.get::<GlobalTransform>(grandchild).unwrap();
        assert!(
            close(g.translation, DVec3::new(10.0, 4.0, 0.0)),
            "{:?}",
            g.translation
        );
        assert_eq!(g.scale, Vec3::splat(2.0));
    }

    #[test]
    fn interpolation_draws_between_last_two_ticks_and_keeps_simulation_state() {
        use engine_app::{App, ClockMode, Stage};
        use engine_time::Time;

        use super::{Interpolate, TransformPlugin};

        #[derive(engine_ecs::Component)]
        struct Mover;
        let mut app = App::new();
        app.set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP * 3 / 2))
            .add_plugins(TransformPlugin)
            .add_systems(Stage::FixedUpdate, |w: &mut World| {
                let movers: Vec<_> = w
                    .query_filtered::<engine_ecs::Entity, engine_ecs::With<Mover>>()
                    .collect();
                for e in movers {
                    w.get_mut::<Transform>(e).unwrap().translation.x += 10.0;
                }
            });
        let root = app
            .world_mut()
            .spawn((Transform::default(), Interpolate::default(), Mover));
        let child = app.world_mut().spawn(Transform::from_xyz(1.0, 0.0, 0.0));
        app.world_mut().set_parent(child, root).unwrap();
        let x = |app: &App, e| app.world().get::<GlobalTransform>(e).unwrap().translation.x;

        app.update();
        assert!((x(&app, root) - 5.0).abs() < 1e-3, "{}", x(&app, root));
        assert!((x(&app, child) - 6.0).abs() < 1e-3);
        app.update();
        assert!((x(&app, root) - 20.0).abs() < 1e-3, "{}", x(&app, root));
        assert!((x(&app, child) - 21.0).abs() < 1e-3);
        let actual = app.world().get::<Transform>(root).unwrap().translation.x;
        assert!((actual - 30.0).abs() < 1e-9);
    }

    #[test]
    fn far_positions_keep_millimeters() {
        let mut world = World::new();
        let far = 10_000_000_000.0;
        let parent = world.spawn(Transform::from_xyz(far, 0.0, 0.0));
        let child = world.spawn(Transform::from_xyz(0.001, 0.0, 0.0));
        world.set_parent(child, parent).unwrap();
        propagate_transforms(&mut world, &mut Vec::new());
        let g = world.get::<GlobalTransform>(child).unwrap();
        assert!((g.translation.x - far - 0.001).abs() < 1e-5);
    }
}
