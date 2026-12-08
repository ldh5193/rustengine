//! 스프라이트 애니메이션 상태 머신: 시트 파일 안의 상태·전이·매개변수.

use engine_reflect::Reflect;

/// 조건 비교.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compare {
    /// 매개변수 > 값
    #[default]
    Greater,
    /// 매개변수 < 값
    Less,
    /// 매개변수 == 값
    Equal,
    /// 매개변수 != 값
    NotEqual,
}

/// 전이 조건 하나.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Condition {
    /// 매개변수 이름
    pub param: String,
    /// 비교
    pub op: Compare,
    /// 비교할 값 (참·거짓은 1·0)
    pub value: f32,
}

impl Condition {
    /// 매개변수 값으로 판정한다.
    #[must_use]
    pub fn holds(&self, param: f32) -> bool {
        match self.op {
            Compare::Greater => param > self.value,
            Compare::Less => param < self.value,
            Compare::Equal => (param - self.value).abs() < 1e-6,
            Compare::NotEqual => (param - self.value).abs() >= 1e-6,
        }
    }
}

/// 상태 하나 = 클립 하나.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct AnimState {
    /// 이름
    pub name: String,
    /// 재생할 클립
    pub clip: String,
    /// 재생 속도 배율
    pub speed: f32,
    /// 이 매개변수를 재생 속도에 곱한다 (비우면 1)
    pub speed_param: String,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            name: String::new(),
            clip: String::new(),
            speed: 1.0,
            speed_param: String::new(),
        }
    }
}

/// 전이: 위에서부터 처음으로 맞는 것 하나만.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct AnimTransition {
    /// 출발 상태 (`*` = 아무 상태, 도착 상태 제외)
    pub from: String,
    /// 도착 상태
    pub to: String,
    /// 모두 참이어야 한다
    pub when: Vec<Condition>,
    /// 이 트리거가 켜져 있어야 한다 (전이하면 꺼짐)
    pub trigger: String,
    /// 지금 클립이 한 번 끝나야 한다 (한 번 재생은 끝, 반복은 한 바퀴)
    pub on_end: bool,
}

/// 매개변수 기본값.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct AnimParam {
    /// 이름
    pub name: String,
    /// 기본값
    pub value: f32,
}

/// 시트의 상태 머신 (`states`가 비면 없음).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct AnimMachine {
    /// 매개변수와 기본값
    pub params: Vec<AnimParam>,
    /// 트리거 이름
    pub triggers: Vec<String>,
    /// 상태
    pub states: Vec<AnimState>,
    /// 처음 상태 (비우면 첫 상태)
    pub start: String,
    /// 전이
    pub transitions: Vec<AnimTransition>,
}

impl AnimMachine {
    /// 상태가 있는지.
    #[must_use]
    pub fn is_on(&self) -> bool {
        !self.states.is_empty()
    }

    /// 이름으로 상태.
    #[must_use]
    pub fn state(&self, name: &str) -> Option<&AnimState> {
        self.states.iter().find(|s| s.name == name)
    }

    /// 처음 상태.
    #[must_use]
    pub fn start_state(&self) -> Option<&AnimState> {
        self.state(&self.start).or_else(|| self.states.first())
    }

    /// 매개변수 기본값.
    #[must_use]
    pub fn default_param(&self, name: &str) -> Option<f32> {
        self.params.iter().find(|p| p.name == name).map(|p| p.value)
    }

    /// 지금 상태에서 넘어갈 전이 (값·트리거·클립 끝으로 판정).
    #[must_use]
    pub fn next<'m>(
        &'m self,
        state: &str,
        param: impl Fn(&str) -> f32,
        triggered: impl Fn(&str) -> bool,
        clip_done: bool,
    ) -> Option<&'m AnimTransition> {
        self.transitions.iter().find(|t| {
            (t.from == state || (t.from == "*" && t.to != state))
                && (!t.on_end || clip_done)
                && (t.trigger.is_empty() || triggered(&t.trigger))
                && t.when.iter().all(|c| c.holds(param(&c.param)))
        })
    }

    /// 문제 목록 (클립 이름 확인 포함).
    #[must_use]
    pub fn check(&self, clips: &[&str]) -> Vec<String> {
        let mut problems = Vec::new();
        let known = |name: &str| {
            self.params.iter().any(|p| p.name == name) || self.triggers.iter().any(|t| t == name)
        };
        for state in &self.states {
            if !clips.contains(&state.clip.as_str()) {
                problems.push(format!(
                    "상태 `{}`: 클립 `{}`이 없습니다",
                    state.name, state.clip
                ));
            }
            if !state.speed_param.is_empty() && !known(&state.speed_param) {
                problems.push(format!(
                    "상태 `{}`: 매개변수 `{}`이 없습니다",
                    state.name, state.speed_param
                ));
            }
        }
        if !self.start.is_empty() && self.state(&self.start).is_none() {
            problems.push(format!("start 상태 `{}`이 없습니다", self.start));
        }
        for (i, t) in self.transitions.iter().enumerate() {
            if t.from != "*" && self.state(&t.from).is_none() {
                problems.push(format!(
                    "transitions[{i}]: from 상태 `{}`이 없습니다",
                    t.from
                ));
            }
            if self.state(&t.to).is_none() {
                problems.push(format!("transitions[{i}]: to 상태 `{}`이 없습니다", t.to));
            }
            for c in &t.when {
                if !known(&c.param) {
                    problems.push(format!(
                        "transitions[{i}]: 매개변수 `{}`이 없습니다",
                        c.param
                    ));
                }
            }
            if !t.trigger.is_empty() && !self.triggers.contains(&t.trigger) {
                problems.push(format!(
                    "transitions[{i}]: 트리거 `{}`가 triggers에 없습니다",
                    t.trigger
                ));
            }
        }
        problems
    }
}
