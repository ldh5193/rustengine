//! 관절 동기화와 조사.

use crate::{Joint3d, Joint3dKind};

use engine_ecs::{Entity, World};
use glam::Vec3;
use rapier3d::prelude as rp;

use super::{JointTrack, PhysicsWorld3d, entity_of, from_r, to_r};

impl PhysicsWorld3d {
    /// `Joint3d`를 rapier 관절로 맞춘다 (새것·바뀐 것·몸이 다시 만들어진 것은 다시 넣는다).
    pub(super) fn sync_joints(&mut self, world: &mut World) {
        let wanted: Vec<(u64, Joint3d, Option<Entity>)> = world
            .query::<(Entity, &Joint3d)>()
            .map(|(e, j)| (e.to_bits(), j.clone()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(key, j)| {
                let other = (!j.other.is_empty())
                    .then(|| world.find_named(&j.other))
                    .flatten();
                (key, j, other)
            })
            .collect();
        let live: std::collections::BTreeSet<u64> = wanted.iter().map(|w| w.0).collect();
        let gone: Vec<u64> = self
            .joints
            .keys()
            .filter(|k| !live.contains(k))
            .copied()
            .collect();
        for key in gone {
            if let Some(old) = self.joints.remove(&key) {
                self.rapier.impulse_joints.remove(old.handle, true);
            }
        }
        for (key, joint, other) in wanted {
            let Some(a) = self.tracked.get(&key).map(|t| t.body) else {
                continue;
            };
            let b = match other {
                Some(e) => match self.tracked.get(&e.to_bits()) {
                    Some(t) => t.body,
                    None => continue,
                },
                None => self.world_anchor(),
            };
            if self
                .joints
                .get(&key)
                .is_some_and(|j| j.joint == joint && j.bodies == (a, b))
            {
                continue;
            }
            if let Some(old) = self.joints.remove(&key) {
                self.rapier.impulse_joints.remove(old.handle, true);
            }
            let (pa, pb) = (to_r(joint.anchor_a), to_r(joint.anchor_b));
            let data: rp::GenericJoint = match joint.kind {
                Joint3dKind::Fixed => rp::FixedJointBuilder::new()
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
                Joint3dKind::Hinge { axis, limits } => {
                    let mut hinge = rp::RevoluteJointBuilder::new(to_r(axis.normalize_or(Vec3::Y)))
                        .local_anchor1(pa)
                        .local_anchor2(pb);
                    if limits[0] < limits[1] {
                        hinge = hinge.limits([limits[0].to_radians(), limits[1].to_radians()]);
                    }
                    hinge.into()
                }
                Joint3dKind::Ball => rp::SphericalJointBuilder::new()
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
                Joint3dKind::Rope { length } => rp::RopeJointBuilder::new(length.max(0.0))
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
            };
            let handle = self.rapier.impulse_joints.insert(a, b, data, true);
            self.joints.insert(
                key,
                JointTrack {
                    joint,
                    bodies: (a, b),
                    handle,
                },
            );
        }
    }

    /// 월드 점에 잇는 관절의 상대 (원점의 고정 몸 하나).
    pub(super) fn world_anchor(&mut self) -> rp::RigidBodyHandle {
        if let Some(h) = self.anchor
            && self.rapier.bodies.get(h).is_some()
        {
            return h;
        }
        let h = self.rapier.bodies.insert(rp::RigidBodyBuilder::fixed());
        self.anchor = Some(h);
        h
    }

    /// 지금 관절들: (엔티티, 종류 이름, 두 고정점 사이 거리 m).
    #[must_use]
    pub fn joint_report(&self) -> Vec<(Entity, String, f32)> {
        self.joints
            .iter()
            .filter_map(|(key, j)| {
                let a = self.rapier.bodies.get(j.bodies.0)?;
                let b = self.rapier.bodies.get(j.bodies.1)?;
                let pa = a.position().transform_point(to_r(j.joint.anchor_a));
                let pb = b.position().transform_point(to_r(j.joint.anchor_b));
                let kind = format!("{:?}", j.joint.kind);
                Some((entity_of(u128::from(*key)), kind, from_r(pa - pb).length()))
            })
            .collect()
    }
}
