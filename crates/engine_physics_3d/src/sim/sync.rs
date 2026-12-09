//! ECS ↔ rapier 동기화와 접촉 이벤트 검출.

use crate::CharacterController3d;

use engine_ecs::{ChildOf, Entity, World};
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec3, Vec3};
use rapier3d::prelude as rp;

use crate::{
    BodyKind3d, Collider3d, Collision3d, CollisionEvents3d, PhysicsMaterial3d, RigidBody3d,
    Velocity3d,
};

use super::{
    Desc, Input, PhysicsWorld3d, TELEPORT_ANGLE, TELEPORT_DISTANCE, Tracked, ancestors_of,
    entity_of, from_r, pose, quat_from_r, shape_of, to_r,
};

impl PhysicsWorld3d {
    pub(super) fn gather(&mut self, world: &mut World) -> Vec<Input> {
        let mut found: Vec<(Entity, Collider3d, Transform)> = world
            .query::<(Entity, &Collider3d, &Transform)>()
            .map(|(e, c, t)| (e, c.clone(), *t))
            .collect();
        found.sort_by_key(|(e, ..)| e.to_bits());
        self.ancestors.clear();
        found
            .into_iter()
            .map(|(entity, collider, transform)| {
                let child = world.get::<ChildOf>(entity).is_some();
                if child {
                    self.ancestors
                        .insert(entity.to_bits(), ancestors_of(world, entity));
                }
                let (translation, rotation, scale) = match world.get::<GlobalTransform>(entity) {
                    Some(g) if child => (g.translation, g.rotation, g.scale),
                    _ => (transform.translation, transform.rotation, transform.scale),
                };
                Input {
                    entity,
                    desc: Desc {
                        collider,
                        body: world.get::<RigidBody3d>(entity).cloned(),
                        material: world
                            .get::<PhysicsMaterial3d>(entity)
                            .copied()
                            .unwrap_or_default(),
                        scale,
                        child,
                        character: world.get::<CharacterController3d>(entity).is_some(),
                    },
                    translation,
                    rotation,
                    velocity: world.get::<Velocity3d>(entity).copied(),
                }
            })
            .collect()
    }

    pub(super) fn insert(&mut self, input: &Input) -> Tracked {
        let desc = &input.desc;
        // 자식 콜라이더는 움직이기 전까지 고정 몸이다 (지형). 옮겨지면 키네마틱으로 바꾼다.
        let builder = if desc.child {
            rp::RigidBodyBuilder::fixed()
        } else if desc.character {
            rp::RigidBodyBuilder::kinematic_position_based()
        } else {
            match desc.body.as_ref().map(|b| b.kind) {
                Some(BodyKind3d::Dynamic) => rp::RigidBodyBuilder::dynamic(),
                Some(BodyKind3d::Kinematic) => rp::RigidBodyBuilder::kinematic_velocity_based(),
                Some(BodyKind3d::Static) | None => rp::RigidBodyBuilder::fixed(),
            }
        };
        let velocity = input.velocity.unwrap_or_default();
        let mut builder = builder
            .pose(pose(input.translation, input.rotation))
            .linvel(to_r(velocity.linear))
            .angvel(to_r(velocity.angular))
            .user_data(u128::from(input.entity.to_bits()));
        if let Some(body) = &desc.body {
            builder = builder
                .gravity_scale(body.gravity_scale)
                .linear_damping(body.linear_damping)
                .angular_damping(body.angular_damping)
                .ccd_enabled(body.ccd);
            if body.lock_rotation {
                builder = builder.lock_rotations();
            }
        }
        let body = self.rapier.bodies.insert(builder);
        let c = &desc.collider;
        let mut collider = rp::ColliderBuilder::new(shape_of(&c.shape, desc.scale))
            .translation(to_r(c.offset * desc.scale))
            .sensor(c.sensor)
            .density(desc.material.density)
            .friction(desc.material.friction)
            .restitution(desc.material.restitution)
            .collision_groups(rp::InteractionGroups::new(
                rp::Group::from_bits_truncate(c.layers),
                rp::Group::from_bits_truncate(c.mask),
                rp::InteractionTestMode::And,
            ))
            .user_data(u128::from(input.entity.to_bits()))
            // 키네마틱·정적끼리도 접촉을 알린다 (밀어내기는 동적 강체만).
            .active_collision_types(rp::ActiveCollisionTypes::all());
        if desc.child {
            collider = collider.active_hooks(
                rp::ActiveHooks::FILTER_CONTACT_PAIRS | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
            );
        }
        let collider =
            self.rapier
                .colliders
                .insert_with_parent(collider, body, &mut self.rapier.bodies);
        Tracked {
            entity: input.entity,
            body,
            collider,
            desc: desc.clone(),
            translation: input.translation,
            rotation: input.rotation,
            velocity,
        }
    }

    pub(super) fn remove(&mut self, tracked: &Tracked) {
        let r = &mut self.rapier;
        r.bodies.remove(
            tracked.body,
            &mut r.islands,
            &mut r.colliders,
            &mut r.impulse_joints,
            &mut r.multibody_joints,
            &mut r.soft_bodies,
            true,
        );
    }

    pub(super) fn sync_in(&mut self, world: &mut World) {
        let inputs = self.gather(world);
        let live: std::collections::BTreeSet<u64> =
            inputs.iter().map(|i| i.entity.to_bits()).collect();
        let gone: Vec<u64> = self
            .tracked
            .keys()
            .filter(|k| !live.contains(k))
            .copied()
            .collect();
        for key in gone {
            if let Some(tracked) = self.tracked.remove(&key) {
                self.remove(&tracked);
            }
        }
        for input in &inputs {
            let key = input.entity.to_bits();
            let rebuild = self.tracked.get(&key).map(|t| t.desc != input.desc);
            match rebuild {
                None => {
                    let tracked = self.insert(input);
                    self.tracked.insert(key, tracked);
                }
                Some(true) => {
                    if let Some(old) = self.tracked.remove(&key) {
                        self.remove(&old);
                    }
                    let tracked = self.insert(input);
                    self.tracked.insert(key, tracked);
                }
                Some(false) => self.update(key, input),
            }
        }
        self.before.clear();
        for (key, tracked) in &self.tracked {
            if let Some(body) = self.rapier.bodies.get(tracked.body) {
                self.before.insert(*key, from_r(body.linvel()));
            }
        }
    }

    pub(super) fn update(&mut self, key: u64, input: &Input) {
        let Some(tracked) = self.tracked.get_mut(&key) else {
            return;
        };
        let Some(body) = self.rapier.bodies.get_mut(tracked.body) else {
            return;
        };
        let moved = input.translation != tracked.translation || input.rotation != tracked.rotation;
        if tracked.desc.child {
            let jump = (input.translation - tracked.translation).length() > TELEPORT_DISTANCE
                || input.rotation.angle_between(tracked.rotation) > TELEPORT_ANGLE;
            if moved && jump {
                body.set_position(pose(input.translation, input.rotation), true);
            } else if moved {
                if body.body_type() == rp::RigidBodyType::Fixed {
                    body.set_body_type(rp::RigidBodyType::KinematicPositionBased, true);
                }
                body.set_next_kinematic_position(pose(input.translation, input.rotation));
            }
        } else if moved {
            body.set_position(pose(input.translation, input.rotation), true);
        }
        tracked.translation = input.translation;
        tracked.rotation = input.rotation;
        if let Some(velocity) = input.velocity {
            let kinematic = tracked.kind() == BodyKind3d::Kinematic && !tracked.desc.child;
            if kinematic || velocity != tracked.velocity {
                body.set_linvel(to_r(velocity.linear), true);
                body.set_angvel(to_r(velocity.angular), true);
                tracked.velocity = velocity;
            }
        }
    }

    pub(super) fn sync_out(&mut self, world: &mut World) {
        for tracked in self.tracked.values_mut() {
            if tracked.desc.child || tracked.kind() == BodyKind3d::Static {
                continue;
            }
            let Some(body) = self.rapier.bodies.get(tracked.body) else {
                continue;
            };
            let translation = from_r(body.translation()).as_dvec3();
            let rotation = quat_from_r(*body.rotation());
            let velocity = Velocity3d {
                linear: from_r(body.linvel()),
                angular: from_r(body.angvel()),
            };
            if let Some(transform) = world.get_mut::<Transform>(tracked.entity) {
                transform.translation = translation;
                transform.rotation = rotation;
            }
            if let Some(v) = world.get_mut::<Velocity3d>(tracked.entity) {
                *v = velocity;
            } else {
                world.insert(tracked.entity, velocity);
            }
            tracked.translation = translation;
            tracked.rotation = rotation;
            tracked.velocity = velocity;
        }
    }

    pub(super) fn detect(&mut self, events: &mut CollisionEvents3d) {
        std::mem::swap(&mut self.previous, &mut self.contacts);
        self.contacts.clear();
        let colliders = &self.rapier.colliders;
        let narrow = &self.rapier.narrow_phase;
        for pair in narrow.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let (Some(c1), Some(c2)) =
                (colliders.get(pair.collider1), colliders.get(pair.collider2))
            else {
                continue;
            };
            let (mut normal, mut point, mut depth) = (Vec3::ZERO, DVec3::ZERO, 0.0);
            if let Some((manifold, contact)) = pair.find_deepest_contact() {
                normal = from_r(manifold.data.normal);
                point = from_r(c1.position() * contact.local_p1).as_dvec3();
                depth = -contact.dist;
            }
            self.contacts.push(Collision3d {
                a: entity_of(c1.user_data),
                b: entity_of(c2.user_data),
                normal,
                point,
                depth,
                sensor: false,
                impact_speed: 0.0,
            });
        }
        for (h1, h2, intersecting) in narrow.intersection_pairs() {
            if !intersecting {
                continue;
            }
            let (Some(c1), Some(c2)) = (colliders.get(h1), colliders.get(h2)) else {
                continue;
            };
            let center = (from_r(c1.translation()) + from_r(c2.translation())) * 0.5;
            self.contacts.push(Collision3d {
                a: entity_of(c1.user_data),
                b: entity_of(c2.user_data),
                normal: Vec3::ZERO,
                point: center.as_dvec3(),
                depth: 0.0,
                sensor: true,
                impact_speed: 0.0,
            });
        }
        for c in &mut self.contacts {
            if c.a.to_bits() > c.b.to_bits() {
                std::mem::swap(&mut c.a, &mut c.b);
                c.normal = -c.normal;
            }
        }
        self.contacts.sort_by_key(Collision3d::key);
        self.contacts.dedup_by_key(|c| c.key());
        let (mut n, mut o) = (0, 0);
        while n < self.contacts.len() || o < self.previous.len() {
            let old = self.previous.get(o).copied();
            let Some(new) = self.contacts.get_mut(n) else {
                if let Some(p) = old {
                    events.ended.push((p.a, p.b));
                }
                o += 1;
                continue;
            };
            match old {
                Some(p) if p.key() == new.key() => {
                    new.impact_speed = p.impact_speed;
                    n += 1;
                    o += 1;
                }
                Some(p) if p.key() < new.key() => {
                    events.ended.push((p.a, p.b));
                    o += 1;
                }
                _ => {
                    let va = self
                        .before
                        .get(&new.a.to_bits())
                        .copied()
                        .unwrap_or(Vec3::ZERO);
                    let vb = self
                        .before
                        .get(&new.b.to_bits())
                        .copied()
                        .unwrap_or(Vec3::ZERO);
                    let relative = va - vb;
                    new.impact_speed = if new.sensor {
                        relative.length()
                    } else {
                        relative.dot(new.normal).abs()
                    };
                    events.started.push(*new);
                    n += 1;
                }
            }
        }
        self.steps += 1;
    }
}
