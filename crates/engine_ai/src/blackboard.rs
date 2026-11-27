//! 블랙보드: 엔티티마다 비헤이비어 트리가 읽고 쓰는 이름 붙은 값들.
//!
//! UE 대응: `UBlackboardComponent`. 키 목록(UE의 Blackboard 에셋)은 그래프 파일의 `variables`.
//! 게임 시스템(감지 등)이 쓰고, 트리의 조건 데코레이터와 액션이 읽는다.

use std::collections::BTreeMap;
use std::fmt;

use engine_ecs::{Component, Entity};
use engine_graph::{KeyBool, KeyEntity, KeyFloat, KeyInt, KeyVec2};
use glam::DVec2;

/// 블랙보드 값.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BbValue {
    /// 참/거짓.
    Bool(bool),
    /// 정수.
    Int(i64),
    /// 실수.
    Float(f64),
    /// 2D 위치·방향.
    Vec2(DVec2),
    /// 엔티티.
    Entity(Entity),
}

impl BbValue {
    /// 그래프 변수 타입 이름 (`Float`).
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => engine_graph::var_types::BOOL,
            Self::Int(_) => engine_graph::var_types::INT,
            Self::Float(_) => engine_graph::var_types::FLOAT,
            Self::Vec2(_) => engine_graph::var_types::VEC2,
            Self::Entity(_) => engine_graph::var_types::ENTITY,
        }
    }

    /// JSON (조사 명령용).
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Bool(v) => serde_json::json!(v),
            Self::Int(v) => serde_json::json!(v),
            Self::Float(v) => serde_json::json!(v),
            Self::Vec2(v) => serde_json::json!([v.x, v.y]),
            Self::Entity(e) => serde_json::json!(e.to_string()),
        }
    }
}

impl fmt::Display for BbValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(v) => write!(f, "{v}"),
            Self::Int(v) => write!(f, "{v}"),
            Self::Float(v) => write!(f, "{v:.2}"),
            Self::Vec2(v) => write!(f, "({:.1}, {:.1})", v.x, v.y),
            Self::Entity(e) => write!(f, "{e}"),
        }
    }
}

/// 엔티티의 블랙보드. `BehaviorTree`가 붙은 엔티티에 없으면 자동으로 붙는다.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Blackboard {
    values: BTreeMap<String, BbValue>,
}

impl Blackboard {
    /// 값 (없으면 `None` = "설정 안 됨").
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&BbValue> {
        self.values.get(key)
    }

    /// 값이 있는지 (UE `Is Set`).
    #[must_use]
    pub fn is_set(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    /// 값을 넣는다.
    pub fn set(&mut self, key: &str, value: BbValue) {
        if let Some(slot) = self.values.get_mut(key) {
            *slot = value;
        } else {
            self.values.insert(key.to_owned(), value);
        }
    }

    /// 값을 지운다 (UE `Clear Value`).
    pub fn clear(&mut self, key: &str) {
        self.values.remove(key);
    }

    /// 모든 값 (이름순).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &BbValue)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// `Bool` 값.
    #[must_use]
    pub fn bool(&self, key: &KeyBool) -> Option<bool> {
        match self.get(key.name()) {
            Some(BbValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    /// `Int` 값.
    #[must_use]
    pub fn int(&self, key: &KeyInt) -> Option<i64> {
        match self.get(key.name()) {
            Some(BbValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    /// `Float` 값 (`Int`도 실수로 읽는다).
    #[must_use]
    pub fn float(&self, key: &KeyFloat) -> Option<f64> {
        self.float_named(key.name())
    }

    /// 이름으로 `Float` 값.
    #[must_use]
    pub fn float_named(&self, key: &str) -> Option<f64> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "블랙보드 정수는 작은 수 (횟수 등)"
        )]
        match self.get(key) {
            Some(BbValue::Float(v)) => Some(*v),
            Some(BbValue::Int(v)) => Some(*v as f64),
            _ => None,
        }
    }

    /// `Vec2` 값.
    #[must_use]
    pub fn vec2(&self, key: &KeyVec2) -> Option<DVec2> {
        match self.get(key.name()) {
            Some(BbValue::Vec2(v)) => Some(*v),
            _ => None,
        }
    }

    /// `Entity` 값.
    #[must_use]
    pub fn entity(&self, key: &KeyEntity) -> Option<Entity> {
        match self.get(key.name()) {
            Some(BbValue::Entity(e)) => Some(*e),
            _ => None,
        }
    }

    /// JSON (조사 명령용).
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        self.values
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json()))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}
