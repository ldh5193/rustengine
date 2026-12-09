//! 질의: 접촉, 몸체 정보, 광선·겹침, 디버그 선.

use engine_ecs::Entity;
use glam::{DVec3, Quat, Vec3};
use rapier3d::prelude as rp;

use crate::{BodyKind3d, Collision3d};

use super::{
    PhysicsWorld3d, RVec, RayHit3d, Tracked, WireShape, entity_of, from_r, pose, quat_from_r,
    scaled, to_r,
};

impl PhysicsWorld3d {
    /// 지금 닿아 있는 쌍 전체 (엔티티 번호순).
    #[must_use]
    pub fn contacts(&self) -> &[Collision3d] {
        &self.contacts
    }

    /// `entity`와 지금 닿아 있는 상대들.
    pub fn touching(&self, entity: Entity) -> impl Iterator<Item = (Entity, &Collision3d)> + '_ {
        self.contacts
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }

    /// 물리에 들어간 엔티티 수.
    #[must_use]
    pub fn body_count(&self) -> usize {
        self.tracked.len()
    }

    /// 깨어 있는 동적 강체 수.
    #[must_use]
    pub fn awake_bodies(&self) -> usize {
        self.tracked
            .values()
            .filter(|t| {
                t.kind() == BodyKind3d::Dynamic
                    && self
                        .rapier
                        .bodies
                        .get(t.body)
                        .is_some_and(|b| !b.is_sleeping())
            })
            .count()
    }

    /// 지금까지 돈 물리 틱 수.
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// 고정 몸 집합의 지문 (고정 콜라이더가 생기거나 사라지면 바뀐다).
    #[must_use]
    pub fn fixed_signature(&self) -> u64 {
        self.tracked
            .values()
            .filter(|t| t.kind() == BodyKind3d::Static)
            .fold(0xcbf2_9ce4_8422_2325, |h, t| {
                (h ^ t.entity.to_bits()).wrapping_mul(0x0100_0000_01b3)
            })
    }

    /// 엔티티가 물리에 들어가 있는지와 종류.
    #[must_use]
    pub fn kind_of(&self, entity: Entity) -> Option<BodyKind3d> {
        self.tracked.get(&entity.to_bits()).map(Tracked::kind)
    }

    /// 엔티티의 강체가 잠들었는지.
    #[must_use]
    pub fn is_sleeping(&self, entity: Entity) -> bool {
        self.tracked
            .get(&entity.to_bits())
            .and_then(|t| self.rapier.bodies.get(t.body))
            .is_some_and(rp::RigidBody::is_sleeping)
    }

    /// 엔티티의 질량 (kg). 정적이면 0.
    #[must_use]
    pub fn mass(&self, entity: Entity) -> f32 {
        self.tracked
            .get(&entity.to_bits())
            .and_then(|t| self.rapier.bodies.get(t.body))
            .map_or(0.0, rp::RigidBody::mass)
    }

    pub(super) fn filter(mask: u32) -> rp::QueryFilter<'static> {
        rp::QueryFilter::default().groups(rp::InteractionGroups::new(
            rp::Group::ALL,
            rp::Group::from_bits_truncate(mask),
            rp::InteractionTestMode::And,
        ))
    }

    /// 광선을 쏴서 가장 가까운 물체 (센서도 맞는다).
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "rapier는 f32 (원점에서 수 km 안은 충분)"
    )]
    pub fn raycast(&self, origin: DVec3, dir: Vec3, max: f32, mask: u32) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let (handle, hit) =
            self.rapier
                .cast_ray_and_get_normal(&ray, max, true, Self::filter(mask))?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 센서와 `except`(그 몸)를 빼고 광선을 쏜다 (카메라·캐릭터 시야).
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "rapier는 f32 (원점에서 수 km 안은 충분)"
    )]
    pub fn raycast_except(
        &self,
        origin: DVec3,
        dir: Vec3,
        max: f32,
        except: Entity,
    ) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let mut filter = rp::QueryFilter::default().exclude_sensors();
        if let Some(t) = self.tracked.get(&except.to_bits()) {
            filter = filter.exclude_rigid_body(t.body);
        }
        let (handle, hit) = self
            .rapier
            .cast_ray_and_get_normal(&ray, max, true, filter)?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 고정 몸만 맞는 광선 (센서·동적·키네마틱 제외, 안에서 쏘면 빠져나가는 면). 내비메시 굽기용.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "rapier는 f32 (원점에서 수 km 안은 충분)"
    )]
    pub fn raycast_static(&self, origin: DVec3, dir: Vec3, max: f32) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let filter = rp::QueryFilter::only_fixed().exclude_sensors();
        let (handle, hit) = self
            .rapier
            .cast_ray_and_get_normal(&ray, max, false, filter)?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 구와 겹치는 물체들 (엔티티 번호순).
    #[must_use]
    pub fn overlap_sphere(&self, center: DVec3, radius: f32, mask: u32) -> Vec<Entity> {
        let ball = rp::Ball::new(radius);
        let mut found: Vec<Entity> = self
            .rapier
            .intersect_shape(pose(center, Quat::IDENTITY), &ball, Self::filter(mask))
            .map(|(_, c)| entity_of(c.user_data))
            .collect();
        found.sort_by_key(|e| e.to_bits());
        found.dedup();
        found
    }

    /// 디버그 선용 콜라이더 목록.
    #[must_use]
    pub fn wires(&self) -> Vec<WireShape> {
        self.tracked
            .values()
            .filter_map(|t| {
                let collider = self.rapier.colliders.get(t.collider)?;
                let at = collider.position();
                let body = self.rapier.bodies.get(t.body);
                Some(WireShape {
                    entity: t.entity,
                    shape: scaled(&t.desc.collider.shape, t.desc.scale),
                    center: from_r(at.translation).as_dvec3(),
                    rotation: quat_from_r(at.rotation),
                    sensor: t.desc.collider.sensor,
                    sleeping: t.kind() == BodyKind3d::Dynamic
                        && body.is_some_and(rp::RigidBody::is_sleeping),
                })
            })
            .collect()
    }
}
