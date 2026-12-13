//! 값 위젯: 슬라이더·토글·드롭다운. `bind`로 게임 값과 양쪽으로 묶이고, 값이 바뀌면 명령을 실행한다.

use engine_ecs::{Component, Entity, World};
use engine_graphics::Color;
use engine_reflect::{Reflect, Value};

use engine_command::CommandRegistry;

use crate::{UiError, UiState, bind, label_of, run_command_in};

/// 슬라이더. 끌기·클릭, 포커스 중 왼쪽·오른쪽으로 값을 바꾼다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiSlider {
    /// 지금 값
    pub value: f32,
    /// 최솟값
    pub min: f32,
    /// 최댓값
    pub max: f32,
    /// 눈금 (0 = 연속, 키·패드는 범위의 1/20씩)
    pub step: f32,
    /// 묶을 값 `엔티티:컴포넌트.필드` (비면 묶지 않음)
    pub bind: String,
    /// 값이 바뀌면 실행할 명령
    pub command: String,
    /// 명령 인자 (JSON 글자, `{value}`가 값으로 바뀐다)
    pub args: String,
    /// 홈 색
    pub track: Color,
    /// 채운 부분 색
    pub fill: Color,
    /// 손잡이 색
    pub knob: Color,
}

impl Default for UiSlider {
    fn default() -> Self {
        Self {
            value: 0.0,
            min: 0.0,
            max: 1.0,
            step: 0.0,
            bind: String::new(),
            command: String::new(),
            args: String::new(),
            track: Color::rgba(0.12, 0.13, 0.2, 1.0),
            fill: Color::rgba(0.35, 0.55, 1.0, 1.0),
            knob: Color::WHITE,
        }
    }
}

impl UiSlider {
    /// 값의 0~1 위치.
    #[must_use]
    pub fn ratio(&self) -> f32 {
        let span = self.max - self.min;
        if span.abs() < f32::EPSILON {
            0.0
        } else {
            ((self.value - self.min) / span).clamp(0.0, 1.0)
        }
    }

    /// 범위 안으로 맞추고 눈금에 붙인 값.
    #[must_use]
    pub fn snap(&self, value: f32) -> f32 {
        let (lo, hi) = (self.min.min(self.max), self.min.max(self.max));
        let mut v = value.clamp(lo, hi);
        if self.step > 0.0 {
            v = (((v - self.min) / self.step).round() * self.step + self.min).clamp(lo, hi);
        }
        v
    }

    /// 키·패드 한 번에 움직일 양.
    #[must_use]
    pub fn nudge(&self) -> f32 {
        if self.step > 0.0 {
            self.step
        } else {
            (self.max - self.min) / 20.0
        }
    }
}

/// 켜고 끄는 상자. 클릭·확정(Enter·Space·South)으로 바뀐다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiToggle {
    /// 켜짐
    pub on: bool,
    /// 묶을 값 (bool 또는 수)
    pub bind: String,
    /// 바뀌면 실행할 명령
    pub command: String,
    /// 명령 인자 (`{value}` = true/false)
    pub args: String,
    /// 상자 색
    pub background: Color,
    /// 체크 색
    pub color: Color,
}

impl Default for UiToggle {
    fn default() -> Self {
        Self {
            on: false,
            bind: String::new(),
            command: String::new(),
            args: String::new(),
            background: Color::rgba(0.12, 0.13, 0.2, 1.0),
            color: Color::rgba(0.4, 0.9, 0.5, 1.0),
        }
    }
}

/// 목록에서 하나 고르기. 클릭·확정으로 열고, 위·아래와 확정으로 고른다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiDropdown {
    /// 고를 수 있는 글자
    pub options: Vec<String>,
    /// 고른 번호
    pub selected: u32,
    /// 묶을 값 (정수 = 번호, 글자 = 고른 글자, 값 없는 enum = 변형 이름)
    pub bind: String,
    /// 바뀌면 실행할 명령
    pub command: String,
    /// 명령 인자 (`{value}` = 고른 글자, `{index}` = 번호)
    pub args: String,
    /// 글자 크기
    pub size: f32,
    /// 글자 색
    pub color: Color,
    /// 펼친 목록 배경
    pub background: Color,
}

impl Default for UiDropdown {
    fn default() -> Self {
        Self {
            options: Vec::new(),
            selected: 0,
            bind: String::new(),
            command: String::new(),
            args: String::new(),
            size: 16.0,
            color: Color::WHITE,
            background: Color::rgba(0.05, 0.06, 0.12, 0.97),
        }
    }
}

impl UiDropdown {
    /// 고른 글자 (없으면 빈 글자).
    #[must_use]
    pub fn current(&self) -> &str {
        usize::try_from(self.selected)
            .ok()
            .and_then(|i| self.options.get(i))
            .map_or("", String::as_str)
    }
}

/// 위젯에 넣을 값.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlValue {
    /// 슬라이더 값
    Number(f32),
    /// 토글
    Bool(bool),
    /// 드롭다운 번호
    Choice(u32),
}

/// 위젯의 지금 값 (JSON).
#[must_use]
pub fn value_json(world: &World, entity: Entity) -> Option<serde_json::Value> {
    if let Some(s) = world.get::<UiSlider>(entity) {
        return Some(serde_json::json!(s.value));
    }
    if let Some(t) = world.get::<UiToggle>(entity) {
        return Some(serde_json::json!(t.on));
    }
    world
        .get::<UiDropdown>(entity)
        .map(|d| serde_json::json!({ "index": d.selected, "text": d.current() }))
}

fn read_bound(world: &mut World, text: &str) -> Result<Option<Value>, UiError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let binding = bind::parse_binding(text)?;
    bind::read(world, &binding).map(Some)
}

/// 묶인 게임 값을 위젯으로 읽어 온다 (매 프레임, 배치 전).
pub(crate) fn sync(world: &mut World, errors: &mut Vec<String>) {
    let sliders: Vec<(Entity, String)> = world
        .query::<(Entity, &UiSlider)>()
        .filter(|(_, s)| !s.bind.is_empty())
        .map(|(e, s)| (e, s.bind.clone()))
        .collect();
    for (entity, text) in sliders {
        match read_bound(world, &text) {
            Ok(Some(v)) => match bind::number(&v) {
                #[expect(clippy::cast_possible_truncation, reason = "UI 값")]
                Some(n) => {
                    if let Some(s) = world.get_mut::<UiSlider>(entity) {
                        s.value = n as f32;
                    }
                }
                None => errors.push(format!("`{text}`: 수가 아닙니다")),
            },
            Ok(None) => {}
            Err(e) => errors.push(e.to_string()),
        }
    }
    let toggles: Vec<(Entity, String)> = world
        .query::<(Entity, &UiToggle)>()
        .filter(|(_, t)| !t.bind.is_empty())
        .map(|(e, t)| (e, t.bind.clone()))
        .collect();
    for (entity, text) in toggles {
        match read_bound(world, &text) {
            Ok(Some(v)) => match bind::number(&v) {
                Some(n) => {
                    if let Some(t) = world.get_mut::<UiToggle>(entity) {
                        t.on = n != 0.0;
                    }
                }
                None => errors.push(format!("`{text}`: bool·수가 아닙니다")),
            },
            Ok(None) => {}
            Err(e) => errors.push(e.to_string()),
        }
    }
    let drops: Vec<(Entity, String, Vec<String>)> = world
        .query::<(Entity, &UiDropdown)>()
        .filter(|(_, d)| !d.bind.is_empty())
        .map(|(e, d)| (e, d.bind.clone(), d.options.clone()))
        .collect();
    for (entity, text, options) in drops {
        let index = match read_bound(world, &text) {
            Ok(Some(v)) => choice_of(&v, &options),
            Ok(None) => continue,
            Err(e) => {
                errors.push(e.to_string());
                continue;
            }
        };
        match index {
            Some(i) => {
                if let Some(d) = world.get_mut::<UiDropdown>(entity) {
                    d.selected = i;
                }
            }
            None => errors.push(format!("`{text}`: 목록에 없는 값입니다")),
        }
    }
}

fn choice_of(value: &Value, options: &[String]) -> Option<u32> {
    let position = |name: &str| {
        options
            .iter()
            .position(|o| o == name)
            .and_then(|i| u32::try_from(i).ok())
    };
    match value {
        Value::Int(i) => u32::try_from(*i)
            .ok()
            .filter(|i| usize::try_from(*i).is_ok_and(|i| i < options.len())),
        Value::String(s) => position(s),
        Value::Enum { variant, data } if matches!(**data, Value::Unit) => position(variant),
        _ => None,
    }
}

/// 묶인 값의 원래 모양에 맞춰 새 값을 만든다.
fn coerce(old: &Value, new: &ControlValue, option: &str) -> Option<Value> {
    match (old, new) {
        (Value::F32(_), ControlValue::Number(v)) => Some(Value::F32(*v)),
        (Value::F64(_), ControlValue::Number(v)) => Some(Value::F64(f64::from(*v))),
        #[expect(clippy::cast_possible_truncation, reason = "정수 필드에 반올림")]
        (Value::Int(_), ControlValue::Number(v)) => Some(Value::Int(v.round() as i128)),
        (Value::Bool(_), ControlValue::Bool(b)) => Some(Value::Bool(*b)),
        (Value::Int(_), ControlValue::Bool(b)) => Some(Value::Int(i128::from(*b))),
        (Value::F32(_), ControlValue::Bool(b)) => Some(Value::F32(if *b { 1.0 } else { 0.0 })),
        (Value::Int(_), ControlValue::Choice(i)) => Some(Value::Int(i128::from(*i))),
        (Value::String(_), ControlValue::Choice(_)) => Some(Value::String(option.to_owned())),
        (Value::Enum { data, .. }, ControlValue::Choice(_)) if matches!(**data, Value::Unit) => {
            Some(Value::Enum {
                variant: option.to_owned(),
                data: Box::new(Value::Unit),
            })
        }
        _ => None,
    }
}

/// 위젯 값을 바꾼다: 컴포넌트 → 묶인 값 → 명령. 실제로 바뀌었으면 `true`.
///
/// # Errors
/// 위젯이 아니거나 값 종류가 맞지 않거나 묶인 값을 쓰지 못했을 때.
pub fn set_value(world: &mut World, entity: Entity, value: &ControlValue) -> Result<bool, UiError> {
    set_value_in(world, None, entity, value)
}

/// [`set_value`]와 같다. 명령 안에서 부를 때 레지스트리를 준다.
pub(crate) fn set_value_in(
    world: &mut World,
    registry: Option<&CommandRegistry>,
    entity: Entity,
    value: &ControlValue,
) -> Result<bool, UiError> {
    let (changed, value, text, bound, command, args) =
        if let Some(s) = world.get_mut::<UiSlider>(entity) {
            let ControlValue::Number(v) = value else {
                return Err(UiError::SliderValue);
            };
            let v = s.snap(*v);
            let changed = (v - s.value).abs() > f32::EPSILON;
            s.value = v;
            (
                changed,
                ControlValue::Number(v),
                v.to_string(),
                s.bind.clone(),
                s.command.clone(),
                s.args.clone(),
            )
        } else if let Some(t) = world.get_mut::<UiToggle>(entity) {
            let on = match value {
                ControlValue::Bool(b) => *b,
                ControlValue::Number(n) => *n != 0.0,
                ControlValue::Choice(_) => return Err(UiError::ToggleValue),
            };
            let changed = on != t.on;
            t.on = on;
            (
                changed,
                ControlValue::Bool(on),
                on.to_string(),
                t.bind.clone(),
                t.command.clone(),
                t.args.clone(),
            )
        } else if let Some(d) = world.get_mut::<UiDropdown>(entity) {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "0 이상으로 자른 선택 번호 (범위 밖은 as가 끝값으로 자른다)"
            )]
            let index = match value {
                ControlValue::Choice(i) => *i,
                ControlValue::Number(n) if *n >= 0.0 => n.round() as u32,
                _ => return Err(UiError::DropdownValue),
            };
            if usize::try_from(index).map_or(true, |i| i >= d.options.len()) {
                return Err(UiError::OutOfRange {
                    index,
                    count: d.options.len(),
                });
            }
            let changed = index != d.selected;
            d.selected = index;
            (
                changed,
                ControlValue::Choice(index),
                d.current().to_owned(),
                d.bind.clone(),
                d.command.clone(),
                d.args.replace("{index}", &index.to_string()),
            )
        } else {
            return Err(UiError::NotControl);
        };
    if !changed {
        return Ok(false);
    }
    if !bound.trim().is_empty() {
        let binding = bind::parse_binding(&bound)?;
        bind::write_with(world, &binding, |old| coerce(old, &value, &text))?;
    }
    let label = label_of(world, entity);
    let summary = (!command.is_empty()).then(|| {
        let escaped = serde_json::to_string(&text).unwrap_or_default();
        let args = args.replace("{value}", escaped.trim_matches('"'));
        match run_command_in(world, registry, &command, &args) {
            Ok(_) => format!("{label} → {command}: ok"),
            Err(error) => {
                tracing::warn!(control = %label, %command, %error, "UI 값 명령 실패");
                format!("{label} → {command}: {error}")
            }
        }
    });
    if let Some(state) = world.resource_mut::<UiState>() {
        state.changed.push(entity);
        if summary.is_some() {
            state.last_command = summary;
        }
    }
    Ok(true)
}
