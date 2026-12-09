//! 되감기용 상태 저장·복원.

use rapier3d::prelude as rp;

use super::{PhysicsState3d, PhysicsWorld3d};

impl PhysicsWorld3d {
    /// 되감기용 내부 상태를 저장한다.
    #[must_use]
    pub fn save_state(&self) -> PhysicsState3d {
        let r = &self.rapier;
        PhysicsState3d {
            islands: r.islands.clone(),
            broad_phase: r.broad_phase.clone(),
            narrow_phase: r.narrow_phase.clone(),
            bodies: r.bodies.clone(),
            colliders: r.colliders.clone(),
            impulse_joints: r.impulse_joints.clone(),
            multibody_joints: r.multibody_joints.clone(),
            soft_bodies: r.soft_bodies.clone(),
            tracked: self.tracked.clone(),
            contacts: self.contacts.clone(),
            steps: self.steps,
        }
    }

    /// 저장한 내부 상태로 되돌린다.
    pub fn restore_state(&mut self, state: &PhysicsState3d) {
        let r = &mut self.rapier;
        r.islands.clone_from(&state.islands);
        r.broad_phase.clone_from(&state.broad_phase);
        r.narrow_phase.clone_from(&state.narrow_phase);
        r.bodies.clone_from(&state.bodies);
        r.colliders.clone_from(&state.colliders);
        r.impulse_joints.clone_from(&state.impulse_joints);
        r.multibody_joints.clone_from(&state.multibody_joints);
        r.soft_bodies.clone_from(&state.soft_bodies);
        r.physics_pipeline = rp::PhysicsPipeline::new();
        r.ccd_solver = rp::CCDSolver::new();
        self.tracked.clone_from(&state.tracked);
        self.contacts.clone_from(&state.contacts);
        self.previous.clear();
        self.steps = state.steps;
    }
}
