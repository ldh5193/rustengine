//! 3D 캐릭터 컨트롤러: 캡슐을 쓸어 움직이며 미끄러지기·계단·경사 한계·바닥 붙기·점프·움직이는 발판.

use engine_ecs::{Component, Entity};
use engine_reflect::Reflect;
use glam::Vec3;

/// 키네마틱 캐릭터 (UE `CharacterMovement`·Unity `CharacterController`). 강체 없이 `Collider3d`(보통 캡슐)와 함께, 부모 없는 엔티티에.
/// 게임은 `velocity`의 x·z를 정하고 `request_jump`를 부른다. y는 엔진이 중력·점프로 바꾼다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct CharacterController3d {
    /// 속도 (m/s)
    pub velocity: Vec3,
    /// 중력 배율 (`PhysicsSettings3d.gravity`에 곱함)
    pub gravity_scale: f32,
    /// 걸어 오를 수 있는 가장 가파른 경사 (도)
    pub max_slope: f32,
    /// 걸어 오를 수 있는 계단 높이 (m, 0 = 끔)
    pub step_height: f32,
    /// 내려갈 때 바닥에 붙는 거리 (m)
    pub snap: f32,
    /// 바닥을 떠난 뒤에도 점프를 받는 시간 (초)
    pub coyote_time: f32,
    /// 땅에 닿기 전에 누른 점프를 기억하는 시간 (초)
    pub jump_buffer: f32,
    /// 마지막 고정 틱의 이동 결과 (저장하지 않음)
    #[reflect(skip)]
    pub state: CharacterState3d,
    /// 점프 타이머 (저장하지 않음)
    #[reflect(skip)]
    pub timers: CharacterTimers3d,
}

impl Default for CharacterController3d {
    fn default() -> Self {
        Self {
            velocity: Vec3::ZERO,
            gravity_scale: 2.0,
            max_slope: 45.0,
            step_height: 0.35,
            snap: 0.25,
            coyote_time: 0.1,
            jump_buffer: 0.12,
            state: CharacterState3d::default(),
            timers: CharacterTimers3d::default(),
        }
    }
}

/// 마지막 고정 틱의 이동 결과.
#[expect(clippy::struct_excessive_bools, reason = "독립된 접촉 판정 플래그")]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterState3d {
    /// 걸을 수 있는 바닥에 서 있다
    pub grounded: bool,
    /// 이번 틱에 바닥에 닿았다
    pub just_landed: bool,
    /// 벽에 닿았다
    pub on_wall: bool,
    /// 천장에 닿았다
    pub on_ceiling: bool,
    /// 너무 가파른 경사에서 미끄러진다
    pub sliding: bool,
    /// 밟고 있는 엔티티
    pub ground: Option<Entity>,
    /// 바닥 법선
    pub ground_normal: Vec3,
    /// 벽 법선 (벽에서 캐릭터 쪽)
    pub wall_normal: Vec3,
}

/// 점프 타이머.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterTimers3d {
    /// 바닥을 떠난 뒤 흐른 시간
    pub since_ground: f32,
    /// 기다리는 점프 (속도, 남은 시간)
    pub jump: Option<(f32, f32)>,
}

impl CharacterController3d {
    /// 바닥에 서 있는지.
    #[must_use]
    pub fn grounded(&self) -> bool {
        self.state.grounded
    }

    /// 지금 바로 위로 `speed` m/s (바닥 확인 없이).
    pub fn jump(&mut self, speed: f32) {
        self.velocity.y = speed;
        self.timers.jump = None;
        self.timers.since_ground = f32::MAX;
    }

    /// 점프를 요청한다: 바닥(또는 코요테 시간 안)이면 다음 틱, 아니면 `jump_buffer` 동안 착지를 기다린다.
    pub fn request_jump(&mut self, speed: f32) {
        self.timers.jump = Some((speed, self.jump_buffer));
    }

    /// 올라가는 중이면 속도를 `factor`배로 (점프 키를 일찍 떼면 낮게).
    pub fn cut_jump(&mut self, factor: f32) {
        if self.velocity.y > 0.0 {
            self.velocity.y *= factor;
        }
    }

    /// 한 틱 전 처리: 중력, 기다리는 점프. 반환값은 이번 틱 원하는 이동 (발판 이동 제외).
    pub(crate) fn begin_tick(&mut self, gravity: Vec3, dt: f32) -> Vec3 {
        if let Some((speed, left)) = self.timers.jump {
            if self.state.grounded || self.timers.since_ground <= self.coyote_time {
                self.jump(speed);
            } else if left - dt <= 0.0 {
                self.timers.jump = None;
            } else {
                self.timers.jump = Some((speed, left - dt));
            }
        }
        let rising = self.velocity.y > 0.0;
        if !self.state.grounded || rising {
            self.velocity += gravity * self.gravity_scale * dt;
        }
        self.velocity * dt
    }

    /// 한 틱 뒤 처리: 바닥·천장에 맞춘 속도, 타이머.
    pub(crate) fn end_tick(&mut self, state: CharacterState3d, dt: f32) {
        let was = self.state.grounded;
        self.state = CharacterState3d {
            just_landed: state.grounded && !was,
            ..state
        };
        if state.grounded && self.velocity.y <= 0.0 {
            self.velocity.y = 0.0;
        }
        if state.on_ceiling && self.velocity.y > 0.0 {
            self.velocity.y = 0.0;
        }
        self.timers.since_ground = if state.grounded {
            0.0
        } else {
            self.timers.since_ground + dt
        };
    }
}
