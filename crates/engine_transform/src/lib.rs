//! 트랜스폼: 위치·회전·스케일과 부모-자식 전파 (설계 §4.5, §4.13, §4.14).
//!
//! | 타입 | 뜻 | UE 대응 |
//! |---|---|---|
//! | [`Transform`] | 부모 기준 로컬 트랜스폼 (게임 코드가 쓰는 것, 씬에 저장) | `USceneComponent::RelativeLocation/Rotation/Scale` |
//! | [`GlobalTransform`] | 월드 기준 트랜스폼 (엔진이 `PostUpdate`에서 계산, 읽기 전용) | `GetComponentTransform()` |
//!
//! 정밀도 (§4.13): 위치는 **f64**(`DVec3`) — 원점에서 수십 km 떨어져도 떨림이 없다 (UE5 LWC와 같은 결론).
//! 회전(`Quat`)·스케일(`Vec3`)은 f32. GPU로 보낼 때는 카메라 기준 상대 좌표로 바꾼 뒤 f32로 줄인다.
//!
//! 좌표계: 오른손, Y-up. 2D에서는 x 오른쪽, y 위, z는 그리는 순서(클수록 앞).
//!
//! ```ignore
//! world.spawn((Name::new("Ship"), Transform::from_xyz(10.0, 0.0, 0.0)));
//! fn spin(time: Res<Time>, mut q: Query<&mut Transform, With<Spinner>>) {
//!     for t in &mut q { t.rotate_z(time.delta_secs()); }
//! }
//! ```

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

    /// `target`을 바라보게 돌린 사본 (-Z가 대상 쪽, `up`이 대략 위). 3D 카메라·해 방향 잡기 (UE `FindLookAtRotation`).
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

    /// z축(2D 화면 기준 반시계) 회전을 더한다 (라디안).
    pub fn rotate_z(&mut self, radians: f32) {
        self.rotation = (Quat::from_rotation_z(radians) * self.rotation).normalize();
    }

    /// 2D 회전 각 (z축, 라디안).
    #[must_use]
    pub fn angle_z(&self) -> f32 {
        let (_, _, z) = self.rotation.to_euler(glam::EulerRot::XYZ);
        z
    }
}

/// 월드 기준 트랜스폼. `PostUpdate`의 전파 시스템이 계산한다 — 게임 코드는 읽기만 한다.
///
/// 비균등 스케일 + 회전이 겹친 계층에서 생기는 기울임(shear)은 표현하지 않는다 (UE `FTransform`과 같음).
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

    /// 이 트랜스폼(부모)에 자식의 로컬 트랜스폼을 적용한 월드 트랜스폼.
    /// 위치 계산은 f64로 한다 (먼 위치에서도 자식 오프셋이 정확하도록).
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

/// 트랜스폼 기능: `Transform`을 씬 저장 대상으로 등록하고, `PostUpdate`에서 전역 트랜스폼을 계산한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct TransformPlugin;

impl Plugin for TransformPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Transform>()
            .insert_resource(PropagateStack::default())
            .add_systems(Stage::PostUpdate, propagate_system);
    }
}

/// 전파용 재사용 버퍼 (매 프레임 할당 금지).
#[derive(Default)]
struct PropagateStack(Vec<(Entity, GlobalTransform)>);

/// `PostUpdate`: 전역 트랜스폼 전파 (시스템 이름이 통계에 그대로 보이도록 함수로 둔다).
fn propagate_system(world: &mut World) {
    let mut stack = world
        .remove_resource::<PropagateStack>()
        .unwrap_or_default();
    propagate_transforms(world, &mut stack.0);
    world.insert_resource(stack);
}

/// 루트(부모 없는 엔티티)부터 내려가며 `GlobalTransform`을 계산한다. `stack`은 프레임 사이 재사용 버퍼.
///
/// - `Transform`이 있는데 `GlobalTransform`이 없으면 붙인다.
/// - 부모에 `Transform`이 없으면 그 아래는 갱신하지 않는다 (부모가 위치를 갖지 않는 그룹 엔티티).
/// - M3: 매 프레임 전체를 계산한다. 변경 감지로 바뀐 서브트리만 계산하는 것은 변경 감지 도입 후.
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
        assert!((t.rotation.length() - 1.0).abs() < 1e-5);
        let _ = Quat::IDENTITY;
    }

    use super::{GlobalTransform, Transform, propagate_transforms};

    fn close(a: DVec3, b: DVec3) -> bool {
        (a - b).length() < 1e-5 // 회전은 f32 쿼터니언이라 소수 일곱째 자리 오차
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

        // 부모가 90° 돌고 2배 → 자식 (1,0)은 (0,2)만큼 떨어진 (10,2)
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

    /// f64 위치: 원점에서 1만 km 떨어져도 1mm 오프셋이 그대로 남는다 (f32라면 사라짐).
    #[test]
    fn far_positions_keep_millimeters() {
        let mut world = World::new();
        let far = 10_000_000_000.0; // 1만 km (m 단위)
        let parent = world.spawn(Transform::from_xyz(far, 0.0, 0.0));
        let child = world.spawn(Transform::from_xyz(0.001, 0.0, 0.0));
        world.set_parent(child, parent).unwrap();
        propagate_transforms(&mut world, &mut Vec::new());
        let g = world.get::<GlobalTransform>(child).unwrap();
        assert!((g.translation.x - far - 0.001).abs() < 1e-5);
        let far32 = 1.0e10_f32;
        assert!(
            (far32 + 0.001 - far32).abs() < f32::EPSILON,
            "f32는 1mm를 잃는다"
        );
    }
}
