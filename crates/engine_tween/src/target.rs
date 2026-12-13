//! 트윈 대상 경로: 자주 쓰는 필드는 직접, 나머지는 리플렉션으로 읽고 쓴다.

use engine_ecs::{Entity, World};
use engine_graphics::Sprite;
use engine_reflect::Value;
use engine_scene::TypeRegistry;
use engine_transform::Transform;
use glam::Quat;

/// 트윈 대상 경로가 잘못된 까닭.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    /// 성분 이름이 허용 목록에 없다.
    #[error("`{part}`: {allowed} 중 하나여야 합니다")]
    UnknownPart {
        /// 적힌 성분.
        part: String,
        /// 허용하는 성분 (`·`로 이음).
        allowed: String,
    },
    /// 성분 뒤에 경로가 더 있다.
    #[error("경로가 너무 깁니다")]
    TooLong,
    /// 등록되지 않은 컴포넌트.
    #[error("등록되지 않은 컴포넌트 `{0}`")]
    UnknownComponent(String),
    /// 수가 아닌 필드.
    #[error("`{0}`는 수 필드가 아닙니다")]
    NotNumber(String),
    /// `컴포넌트.필드` 모양이 아니다.
    #[error("`컴포넌트.필드` 형식이어야 합니다 (예: Transform.translation.x)")]
    Format,
}

/// 풀어 둔 대상 경로.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// `Transform.translation` 성분들
    Translation(Vec<usize>),
    /// `Transform.scale` 성분들
    Scale(Vec<usize>),
    /// `Transform.angle`: z 회전 (도)
    Angle,
    /// `Sprite.color` 성분들 (r, g, b, a)
    Color(Vec<usize>),
    /// `Sprite.size` 성분들
    Size(Vec<usize>),
    /// 등록된 컴포넌트의 수 필드 (리플렉션)
    Field {
        /// 컴포넌트 이름
        component: String,
        /// 필드 경로
        path: Vec<String>,
    },
}

fn parts(rest: &[&str], names: &[&str]) -> Result<Vec<usize>, TargetError> {
    match rest {
        [] => Ok((0..names.len()).collect()),
        [one] => names
            .iter()
            .position(|n| n == one)
            .map(|i| vec![i])
            .ok_or_else(|| TargetError::UnknownPart {
                part: (*one).to_owned(),
                allowed: names.join("·"),
            }),
        _ => Err(TargetError::TooLong),
    }
}

fn numbers(value: &Value) -> Option<Vec<f64>> {
    match value {
        Value::F32(v) => Some(vec![f64::from(*v)]),
        Value::F64(v) => Some(vec![*v]),
        #[expect(clippy::cast_precision_loss, reason = "트윈은 실수로 다룬다")]
        Value::Int(v) => Some(vec![*v as f64]),
        Value::Struct(fields) => fields.iter().map(|(_, v)| scalar(v)).collect(),
        Value::Tuple(items) | Value::List(items) => items.iter().map(scalar).collect(),
        _ => None,
    }
}

fn scalar(value: &Value) -> Option<f64> {
    match numbers(value)?.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

fn set_numbers(value: &mut Value, new: &mut dyn Iterator<Item = f64>) {
    match value {
        #[expect(clippy::cast_possible_truncation, reason = "f32 필드")]
        Value::F32(v) => *v = new.next().unwrap_or(f64::from(*v)) as f32,
        Value::F64(v) => *v = new.next().unwrap_or(*v),
        #[expect(clippy::cast_possible_truncation, reason = "정수 필드는 반올림")]
        Value::Int(v) => {
            if let Some(n) = new.next() {
                *v = n.round() as i128;
            }
        }
        Value::Struct(fields) => {
            for (_, v) in fields {
                set_numbers(v, new);
            }
        }
        Value::Tuple(items) | Value::List(items) => {
            for v in items {
                set_numbers(v, new);
            }
        }
        _ => {}
    }
}

fn field<'v>(value: &'v Value, path: &[String]) -> Option<&'v Value> {
    path.iter().try_fold(value, |v, name| match v {
        Value::Struct(fields) => fields.iter().find(|(k, _)| k == name).map(|(_, v)| v),
        _ => None,
    })
}

fn field_mut<'v>(value: &'v mut Value, path: &[String]) -> Option<&'v mut Value> {
    path.iter().try_fold(value, |v, name| match v {
        Value::Struct(fields) => fields.iter_mut().find(|(k, _)| k == name).map(|(_, v)| v),
        _ => None,
    })
}

fn angle(rotation: Quat) -> f64 {
    f64::from(2.0 * rotation.z.atan2(rotation.w)).to_degrees()
}

impl Target {
    /// 경로를 푼다.
    ///
    /// # Errors
    /// 모르는 컴포넌트·필드거나 수가 아니면 설명.
    pub fn parse(world: &World, path: &str) -> Result<Self, TargetError> {
        let split: Vec<&str> = path.split('.').collect();
        match split.as_slice() {
            ["Transform", "translation", rest @ ..] => {
                parts(rest, &["x", "y", "z"]).map(Self::Translation)
            }
            ["Transform", "scale", rest @ ..] => parts(rest, &["x", "y", "z"]).map(Self::Scale),
            ["Transform", "angle"] => Ok(Self::Angle),
            ["Sprite", "color", rest @ ..] => parts(rest, &["r", "g", "b", "a"]).map(Self::Color),
            ["Sprite", "size", rest @ ..] => parts(rest, &["x", "y"]).map(Self::Size),
            [component, rest @ ..] if !rest.is_empty() => {
                let registration = world
                    .resource::<TypeRegistry>()
                    .and_then(|t| t.get(component))
                    .ok_or_else(|| TargetError::UnknownComponent((*component).to_owned()))?;
                let path: Vec<String> = rest.iter().map(|s| (*s).to_owned()).collect();
                field(registration.default_value(), &path)
                    .and_then(numbers)
                    .ok_or_else(|| TargetError::NotNumber(rest.join(".")))?;
                Ok(Self::Field {
                    component: (*component).to_owned(),
                    path,
                })
            }
            _ => Err(TargetError::Format),
        }
    }

    /// 지금 값.
    #[must_use]
    pub fn read(&self, world: &World, entity: Entity) -> Option<Vec<f64>> {
        let pick = |all: &[f64], idx: &[usize]| idx.iter().map(|&i| all[i]).collect();
        match self {
            Self::Translation(idx) => {
                let t = world.get::<Transform>(entity)?.translation;
                Some(pick(&[t.x, t.y, t.z], idx))
            }
            Self::Scale(idx) => {
                let s = world.get::<Transform>(entity)?.scale.as_dvec3();
                Some(pick(&[s.x, s.y, s.z], idx))
            }
            Self::Angle => Some(vec![angle(world.get::<Transform>(entity)?.rotation)]),
            Self::Color(idx) => {
                let c = world.get::<Sprite>(entity)?.color;
                Some(pick(&[c.r, c.g, c.b, c.a].map(f64::from), idx))
            }
            Self::Size(idx) => {
                let s = world.get::<Sprite>(entity)?.size.as_dvec2();
                Some(pick(&[s.x, s.y], idx))
            }
            Self::Field { component, path } => {
                let value = world
                    .resource::<TypeRegistry>()?
                    .get(component)?
                    .value_of(world, entity)?;
                field(&value, path).and_then(numbers)
            }
        }
    }

    /// 값을 쓴다.
    #[expect(clippy::cast_possible_truncation, reason = "f32 필드")]
    pub fn write(&self, world: &mut World, entity: Entity, value: &[f64]) {
        match self {
            Self::Translation(idx) => {
                if let Some(t) = world.get_mut::<Transform>(entity) {
                    for (&i, &v) in idx.iter().zip(value) {
                        t.translation[i] = v;
                    }
                }
            }
            Self::Scale(idx) => {
                if let Some(t) = world.get_mut::<Transform>(entity) {
                    for (&i, &v) in idx.iter().zip(value) {
                        t.scale[i] = v as f32;
                    }
                }
            }
            Self::Angle => {
                if let (Some(t), Some(&v)) = (world.get_mut::<Transform>(entity), value.first()) {
                    t.rotation = Quat::from_rotation_z(v.to_radians() as f32);
                }
            }
            Self::Color(idx) => {
                if let Some(s) = world.get_mut::<Sprite>(entity) {
                    for (&i, &v) in idx.iter().zip(value) {
                        let c = &mut s.color;
                        *[&mut c.r, &mut c.g, &mut c.b, &mut c.a][i] = v as f32;
                    }
                }
            }
            Self::Size(idx) => {
                if let Some(s) = world.get_mut::<Sprite>(entity) {
                    for (&i, &v) in idx.iter().zip(value) {
                        s.size[i] = v as f32;
                    }
                }
            }
            Self::Field { component, path } => {
                let Some(types) = world.remove_resource::<TypeRegistry>() else {
                    return;
                };
                if let Some(registration) = types.get(component)
                    && let Some(mut current) = registration.value_of(world, entity)
                    && let Some(leaf) = field_mut(&mut current, path)
                {
                    set_numbers(leaf, &mut value.iter().copied());
                    if let Err(error) = registration.insert(world, entity, &current) {
                        tracing::warn!(%entity, %component, %error, "트윈 값 쓰기 실패");
                    }
                }
                world.insert_resource(types);
            }
        }
    }
}
