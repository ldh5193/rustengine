//! 애니메이션 상태 머신 (`SpriteAnimator`·`Animator3d` 공용): 상태·전이·매개변수.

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

/// 1D 블렌드 점: 매개변수가 `at`이면 이 클립만 재생된다.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct BlendClip {
    /// 클립 이름
    pub clip: String,
    /// 이 클립이 온전히 재생되는 매개변수 값
    pub at: f32,
}

/// 2D 블렌드 점: 두 매개변수가 `at`이면 이 클립만 재생된다.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct BlendPoint2d {
    /// 클립 이름
    pub clip: String,
    /// (x 매개변수, y 매개변수) 자리
    pub at: glam::Vec2,
}

/// 상태 하나 = 클립 하나 (또는 `blend`의 1D 블렌드, `blend2d`의 2D 블렌드).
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
    /// 1D 블렌드 (비어 있지 않으면 `clip` 대신, `at` 순서): 3D는 이웃 두 클립을 섞고, 2D는 가까운 클립 하나
    pub blend: Vec<BlendClip>,
    /// 블렌드 위치를 정하는 매개변수 (2D면 x)
    pub blend_param: String,
    /// 2D 블렌드 (비어 있지 않으면 `blend`·`clip` 대신, 자유 배치 = gradient band 보간)
    pub blend2d: Vec<BlendPoint2d>,
    /// 2D 블렌드 y 매개변수
    pub blend_param_y: String,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            name: String::new(),
            clip: String::new(),
            speed: 1.0,
            speed_param: String::new(),
            blend: Vec::new(),
            blend_param: String::new(),
            blend2d: Vec::new(),
            blend_param_y: String::new(),
        }
    }
}

impl AnimState {
    /// 매개변수 값에서 클립별 가중치 (합 1, 0인 것은 뺌). 블렌드가 없으면 `clip` 하나.
    #[must_use]
    pub fn weights(&self, value: f32) -> Vec<(&str, f32)> {
        let mut points: Vec<&BlendClip> = self.blend.iter().collect();
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return vec![(self.clip.as_str(), 1.0)];
        };
        if value <= first.at {
            return vec![(first.clip.as_str(), 1.0)];
        }
        if value >= last.at {
            return vec![(last.clip.as_str(), 1.0)];
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if value < b.at {
                let span = b.at - a.at;
                let t = if span > 0.0 {
                    (value - a.at) / span
                } else {
                    1.0
                };
                return [(a.clip.as_str(), 1.0 - t), (b.clip.as_str(), t)]
                    .into_iter()
                    .filter(|(_, w)| *w > 0.0)
                    .collect();
            }
        }
        vec![(last.clip.as_str(), 1.0)]
    }

    /// 블렌드 상태인지 (1D 또는 2D).
    #[must_use]
    pub fn is_blend(&self) -> bool {
        !self.blend.is_empty() || !self.blend2d.is_empty()
    }

    /// 매개변수 값(x, 2D면 y도)에서 클립별 가중치. 2D는 gradient band 보간 (점 위에서는 그 클립만 1).
    #[must_use]
    pub fn weights_xy(&self, x: f32, y: f32) -> Vec<(&str, f32)> {
        if self.blend2d.is_empty() {
            return self.weights(x);
        }
        let p = glam::Vec2::new(x, y);
        let raw: Vec<f32> = self
            .blend2d
            .iter()
            .enumerate()
            .map(|(i, a)| {
                self.blend2d
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, b)| {
                        let edge = b.at - a.at;
                        let len = edge.length_squared();
                        if len <= 0.0 {
                            1.0
                        } else {
                            (1.0 - (p - a.at).dot(edge) / len).clamp(0.0, 1.0)
                        }
                    })
                    .fold(1.0, f32::min)
            })
            .collect();
        let total: f32 = raw.iter().sum();
        if total <= 0.0 {
            return vec![(self.blend2d[0].clip.as_str(), 1.0)];
        }
        self.blend2d
            .iter()
            .zip(raw)
            .filter(|(_, w)| *w > 0.0)
            .map(|(b, w)| (b.clip.as_str(), w / total))
            .collect()
    }

    /// 재생 속도 배율 (`speed` × 속도 매개변수 값, 매개변수가 없으면 `speed`).
    pub fn playback_speed(&self, param: impl FnOnce(&str) -> f32) -> f32 {
        let scale = if self.speed_param.is_empty() {
            1.0
        } else {
            param(&self.speed_param)
        };
        self.speed.max(0.0) * scale
    }

    /// 가장 많이 섞인 클립 (1D).
    #[must_use]
    pub fn primary_clip(&self, value: f32) -> &str {
        self.weights(value)
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(self.clip.as_str(), |(c, _)| c)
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

/// 매개변수 값을 정한다 (없으면 새로 넣는다).
pub(crate) fn set_param(params: &mut Vec<AnimParam>, name: &str, value: f32) {
    match params.iter_mut().find(|p| p.name == name) {
        Some(p) => p.value = value,
        None => params.push(AnimParam {
            name: name.to_owned(),
            value,
        }),
    }
}

/// 트리거를 켠다 (이미 켜져 있으면 그대로).
pub(crate) fn set_trigger(triggers: &mut Vec<String>, name: &str) {
    if !triggers.iter().any(|t| t == name) {
        triggers.push(name.to_owned());
    }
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
            let used: Vec<&str> = if !state.blend2d.is_empty() {
                state.blend2d.iter().map(|b| b.clip.as_str()).collect()
            } else if state.blend.is_empty() {
                vec![state.clip.as_str()]
            } else {
                state.blend.iter().map(|b| b.clip.as_str()).collect()
            };
            for clip in used {
                if !clips.contains(&clip) {
                    problems.push(format!("상태 `{}`: 클립 `{clip}`이 없습니다", state.name));
                }
            }
            if !state.blend2d.is_empty() && !known(&state.blend_param_y) {
                problems.push(format!(
                    "상태 `{}`: 블렌드 y 매개변수 `{}`이 없습니다",
                    state.name, state.blend_param_y
                ));
            }
            if state.is_blend() && !known(&state.blend_param) {
                problems.push(format!(
                    "상태 `{}`: 블렌드 매개변수 `{}`이 없습니다",
                    state.name, state.blend_param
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_weights_split_between_the_two_neighbors() {
        let point = |clip: &str, at| BlendClip {
            clip: clip.into(),
            at,
        };
        let state = AnimState {
            blend: vec![point("Run", 6.0), point("Idle", 0.0), point("Walk", 2.0)],
            ..AnimState::default()
        };
        assert_eq!(state.weights(-1.0), vec![("Idle", 1.0)]);
        assert_eq!(state.weights(3.0), vec![("Walk", 0.75), ("Run", 0.25)]);
        assert_eq!(state.weights(9.0), vec![("Run", 1.0)]);
        assert_eq!(state.primary_clip(4.5), "Run");
    }

    #[test]
    fn blend2d_is_exact_on_samples_and_mixes_between_them() {
        let point = |clip: &str, x, y| BlendPoint2d {
            clip: clip.into(),
            at: glam::Vec2::new(x, y),
        };
        let state = AnimState {
            blend2d: vec![
                point("Idle", 0.0, 0.0),
                point("Walk", 0.0, 1.0),
                point("StrafeR", 1.0, 0.0),
                point("StrafeL", -1.0, 0.0),
            ],
            ..AnimState::default()
        };
        assert_eq!(state.weights_xy(0.0, 1.0), vec![("Walk", 1.0)]);
        assert_eq!(state.weights_xy(1.0, 0.0), vec![("StrafeR", 1.0)]);
        let mid = state.weights_xy(0.5, 0.5);
        let sum: f32 = mid.iter().map(|(_, w)| w).sum();
        assert!((sum - 1.0).abs() < 1e-5);
        assert!(mid.iter().any(|(c, _)| *c == "Walk") && mid.iter().any(|(c, _)| *c == "StrafeR"));
        assert!(
            mid.iter().all(|(c, _)| *c != "StrafeL"),
            "반대쪽은 섞이지 않음: {mid:?}"
        );
    }
}
