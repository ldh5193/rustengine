//! 3D 스켈레탈 애니메이션: glTF 클립 재생·크로스페이드·상태 머신(`AnimMachine` 공유), 뼈에 붙이기.

use engine_ecs::Component;
use engine_reflect::Reflect;
use engine_transform::{Quat, Vec3};

use crate::{AnimMachine, AnimParam};

mod commands;
mod machine;
mod pose;
mod sample;
#[cfg(test)]
mod tests;

pub use commands::{Anim3dPlay, Anim3dSet, Anim3dStatus};
pub(crate) use machine::animate_3d;
pub(crate) use pose::attach_to_bones;

/// glTF 모델(`GltfScene`과 같은 엔티티)의 뼈를 클립대로 움직인다. 상태 머신이 있으면 상태가 클립을 정한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Animator3d {
    /// 재생할 클립 (glTF 애니메이션 이름). 바꾸면 `fade`초 동안 섞으며 넘어간다
    pub clip: String,
    /// 재생 속도 배율
    pub speed: f32,
    /// 재생 중
    pub playing: bool,
    /// 끝나면 처음부터
    pub looping: bool,
    /// 클립을 바꿀 때 섞는 시간 (초)
    pub fade: f32,
    /// 상태 머신 (상태의 `clip` = glTF 애니메이션 이름, 비면 `clip`만 재생)
    pub machine: AnimMachine,
    /// 상태 머신의 지금 상태 (비우면 처음 상태)
    pub state: String,
    /// 매개변수 값 (없는 것은 머신 기본값)
    pub params: Vec<AnimParam>,
    /// 루트 모션: `root_bone`의 수평 이동을 엔티티(맨 위 부모) 이동으로 옮긴다 (뼈는 제자리)
    pub root_motion: bool,
    /// 루트 모션 뼈 이름 (골반 등)
    pub root_bone: String,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: Animator3dCache,
}

impl Default for Animator3d {
    fn default() -> Self {
        Self {
            clip: String::new(),
            speed: 1.0,
            playing: true,
            looping: true,
            fade: 0.2,
            machine: AnimMachine::default(),
            state: String::new(),
            params: Vec::new(),
            root_motion: false,
            root_bone: String::new(),
            cache: Animator3dCache::default(),
        }
    }
}

/// `Animator3d`의 실행 중 상태.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Animator3dCache {
    /// 지금 재생 중인 클립 이름
    pub playing: String,
    /// 지금 클립 시간 (초)
    pub time: f32,
    /// 섞여 나가는 이전 클립과 그 시간
    pub previous: Option<(String, f32)>,
    /// 섞기 남은 시간
    pub fade_left: f32,
    /// 섞기 전체 시간
    pub fade_total: f32,
    /// 이번 프레임까지 한 바퀴 이상 돌았거나 끝났다
    pub cycled: bool,
    /// 켜진 트리거
    pub triggers: Vec<String>,
    /// 마지막 전이 (출발, 도착)
    pub last_transition: Option<(String, String)>,
    /// 루트 모션: 지난 프레임 뿌리 뼈 위치 (클립 기준)
    pub root_last: Option<Vec3>,
    /// 루트 모션: 이번 프레임 월드 이동
    pub root_delta: Vec3,
}

impl Animator3d {
    /// 클립을 재생한다 (`fade`초 동안 섞음).
    #[must_use]
    pub fn playing(clip: &str) -> Self {
        Self {
            clip: clip.to_owned(),
            ..Self::default()
        }
    }

    /// 다른 클립으로 바꾼다 (같으면 그대로).
    pub fn play(&mut self, clip: &str) {
        if self.clip != clip {
            clip.clone_into(&mut self.clip);
        }
    }

    /// 매개변수를 정한다.
    pub fn set(&mut self, name: &str, value: f32) {
        crate::machine::set_param(&mut self.params, name, value);
    }

    /// 매개변수 값 (없으면 머신 기본값, 그것도 없으면 0).
    #[must_use]
    pub fn get(&self, name: &str) -> f32 {
        self.params
            .iter()
            .find(|p| p.name == name)
            .map(|p| p.value)
            .or_else(|| self.machine.default_param(name))
            .unwrap_or(0.0)
    }

    /// 트리거를 켠다 (전이에 쓰이면 꺼진다).
    pub fn trigger(&mut self, name: &str) {
        crate::machine::set_trigger(&mut self.cache.triggers, name);
    }

    /// 지금 클립의 섞기 가중치 (1 = 지금 클립만).
    #[must_use]
    pub fn weight(&self) -> f32 {
        if self.cache.previous.is_none() || self.cache.fade_total <= 0.0 {
            1.0
        } else {
            1.0 - self.cache.fade_left / self.cache.fade_total
        }
    }
}

/// 이 엔티티를 glTF 모델(이름 `model`인 엔티티, 비면 부모)의 뼈 `bone`의 자식으로 붙인다 (손에 든 무기 등).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct BoneAttachment {
    /// `GltfScene`이 붙은 엔티티의 이름 (비면 부모)
    pub model: String,
    /// 뼈(노드) 이름
    pub bone: String,
}

type Pose = (Vec3, Quat, Vec3);
