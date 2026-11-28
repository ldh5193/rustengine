//! 게임 스키마(`.engine/*.schema.json`)를 에디터가 쓰기 좋게 감싼 것: 기본값, 타입 모양, 새 값 만들기.
//!
//! 에디터는 게임 코드를 링크하지 않는다. 게임 컴포넌트(`Player`, `Collider`..)의 필드는 이 스키마로만 안다 —
//! UE 에디터가 게임 모듈 DLL을 로드해 리플렉션을 읽는 것 대신.

use std::collections::BTreeMap;

use engine_reflect::{Value, ron};
use engine_scene::schema::{FieldSchema, KindSchema, TypeSchema};
use engine_scene::{Schema, fill_defaults, strip_defaults};

/// 스키마 + 컴포넌트 기본값 캐시.
#[derive(Debug, Clone)]
pub struct EditorSchema {
    /// 원본.
    pub schema: Schema,
    defaults: BTreeMap<String, Value>,
    /// 어디서 읽었는지 (표시용).
    pub source: String,
}

impl Default for EditorSchema {
    fn default() -> Self {
        Self::new(empty_schema(), "")
    }
}

/// 컴포넌트가 하나도 없는 스키마.
#[must_use]
pub fn empty_schema() -> Schema {
    Schema {
        format: engine_scene::schema::SCHEMA_FORMAT,
        components: BTreeMap::new(),
        types: BTreeMap::new(),
    }
}

impl EditorSchema {
    /// 스키마에서 만든다. 기본값 RON을 미리 읽어 둔다.
    #[must_use]
    pub fn new(schema: Schema, source: impl Into<String>) -> Self {
        let defaults = schema
            .components
            .iter()
            .filter_map(|(name, c)| ron::from_str(&c.default).ok().map(|v| (name.clone(), v)))
            .collect();
        Self {
            schema,
            defaults,
            source: source.into(),
        }
    }

    /// JSON 텍스트에서 읽는다.
    ///
    /// # Errors
    /// JSON이 스키마 모양이 아니면.
    pub fn parse(text: &str, source: impl Into<String>) -> Result<Self, String> {
        let schema: Schema = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Ok(Self::new(schema, source))
    }

    /// 다른 스키마의 컴포넌트·타입을 더한다 (이미 있으면 이쪽 것을 유지).
    pub fn merge(&mut self, other: &Schema) {
        for (name, c) in &other.components {
            if !self.schema.components.contains_key(name) {
                self.schema.components.insert(name.clone(), c.clone());
                if let Ok(v) = ron::from_str(&c.default) {
                    self.defaults.insert(name.clone(), v);
                }
            }
        }
        for (key, t) in &other.types {
            self.schema
                .types
                .entry(key.clone())
                .or_insert_with(|| t.clone());
        }
    }

    /// 컴포넌트 이름들 (이름순).
    pub fn component_names(&self) -> impl Iterator<Item = &str> {
        self.schema.components.keys().map(String::as_str)
    }

    /// 컴포넌트를 아는지.
    #[must_use]
    pub fn knows(&self, component: &str) -> bool {
        self.schema.components.contains_key(component)
    }

    /// 컴포넌트의 타입 키.
    #[must_use]
    pub fn component_type(&self, component: &str) -> Option<&str> {
        self.schema
            .components
            .get(component)
            .map(|c| c.type_key.as_str())
    }

    /// 타입 모양.
    #[must_use]
    pub fn type_schema(&self, key: &str) -> Option<&TypeSchema> {
        self.schema.types.get(key)
    }

    /// 컴포넌트 기본값.
    #[must_use]
    pub fn default_of(&self, component: &str) -> Option<&Value> {
        self.defaults.get(component)
    }

    /// 파일 모양 → 모든 필드가 채워진 값.
    #[must_use]
    pub fn filled(&self, component: &str, stored: &Value) -> Value {
        let stored = normalize(stored);
        match self.default_of(component) {
            Some(default) => fill_defaults(default, &stored, component, &mut Vec::new()),
            None => stored,
        }
    }

    /// 채워진 값 → 파일 모양 (기본값과 같은 필드를 뺌).
    #[must_use]
    ///
    /// 일부 필드만 준 값도 받는다 (빠진 필드 = 기본값).
    pub fn stored(&self, component: &str, full: &Value) -> Value {
        let full = self.filled(component, full);
        match self.default_of(component) {
            Some(default) => strip_defaults(&full, default),
            None => full,
        }
    }

    /// 새 컴포넌트를 붙일 때의 파일 모양 값 (= 기본값을 뺀 빈 값).
    #[must_use]
    pub fn new_component(&self, component: &str) -> Value {
        self.default_of(component)
            .map_or(Value::Unit, |d| self.stored(component, d))
    }

    /// 타입의 "빈" 값: 숫자 0, 빈 문자열, 첫 변형, `None`, 빈 리스트. enum 변형을 바꿀 때나 리스트에 항목을 더할 때.
    #[must_use]
    pub fn zero(&self, type_key: &str) -> Value {
        self.zero_depth(type_key, 0)
    }

    fn zero_depth(&self, type_key: &str, depth: usize) -> Value {
        if depth > 16 {
            return Value::Unit;
        }
        if let Some(v) = primitive_zero(type_key) {
            return v;
        }
        let Some(t) = self.type_schema(type_key) else {
            return Value::Unit;
        };
        match &t.kind {
            KindSchema::Struct { fields } => Value::Struct(
                fields
                    .iter()
                    .map(|f| (f.name.clone(), self.zero_depth(&f.type_key, depth + 1)))
                    .collect(),
            ),
            KindSchema::TupleStruct { fields } => Value::Tuple(
                fields
                    .iter()
                    .map(|f| self.zero_depth(&f.type_key, depth + 1))
                    .collect(),
            ),
            KindSchema::Unit => Value::Unit,
            KindSchema::Enum { variants } => variants.first().map_or(Value::Unit, |v| {
                self.variant_zero(&v.name, &v.shape, &v.fields, depth)
            }),
            KindSchema::Primitive => primitive_zero(&t.path).unwrap_or(Value::Unit),
            KindSchema::List { .. } => Value::List(Vec::new()),
            KindSchema::Option { .. } => Value::Option(None),
        }
    }

    /// enum 변형 하나의 빈 값.
    #[must_use]
    pub fn variant_zero(
        &self,
        name: &str,
        shape: &str,
        fields: &[FieldSchema],
        depth: usize,
    ) -> Value {
        let data = match shape {
            "tuple" => Value::Tuple(
                fields
                    .iter()
                    .map(|f| self.zero_depth(&f.type_key, depth + 1))
                    .collect(),
            ),
            "struct" => Value::Struct(
                fields
                    .iter()
                    .map(|f| (f.name.clone(), self.zero_depth(&f.type_key, depth + 1)))
                    .collect(),
            ),
            _ => Value::Unit,
        };
        Value::Enum {
            variant: name.to_owned(),
            data: Box::new(data),
        }
    }
}

/// 값을 "파일에서 읽은 모양"으로 맞춘다: RON 텍스트로 썼다가 다시 읽는다.
///
/// 리플렉션(`to_value`)은 `f32`를 `F32`로 주지만 파일을 읽으면 `F64`다. 모양이 다르면 기본값 비교(`strip_defaults`)가
/// 같은 값을 다르다고 보고 필드를 남긴다. 텍스트를 한 번 거치면 둘이 같은 모양이 된다.
#[must_use]
pub fn normalize(value: &Value) -> Value {
    ron::from_str(&ron::to_string(value)).unwrap_or_else(|_| value.clone())
}

/// 기본 타입 키 → 빈 값.
#[must_use]
pub fn primitive_zero(type_key: &str) -> Option<Value> {
    Some(match type_key {
        "bool" => Value::Bool(false),
        "f32" => Value::F32(0.0),
        "f64" => Value::F64(0.0),
        "String" | "str" => Value::String(String::new()),
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" => Value::Int(0),
        _ => return None,
    })
}

/// 정수 타입의 범위 (UI 드래그 제한).
#[must_use]
pub fn int_range(type_key: &str) -> Option<(f64, f64)> {
    #[expect(clippy::cast_precision_loss, reason = "UI 범위 표시")]
    Some(match type_key {
        "u8" => (0.0, f64::from(u8::MAX)),
        "u16" => (0.0, f64::from(u16::MAX)),
        "u32" => (0.0, f64::from(u32::MAX)),
        "u64" | "u128" | "usize" => (0.0, u64::MAX as f64),
        "i8" => (f64::from(i8::MIN), f64::from(i8::MAX)),
        "i16" => (f64::from(i16::MIN), f64::from(i16::MAX)),
        "i32" => (f64::from(i32::MIN), f64::from(i32::MAX)),
        "i64" | "i128" | "isize" => (i64::MIN as f64, i64::MAX as f64),
        _ => return None,
    })
}

/// 엔진 자신의 레지스트리에서 스키마를 만든다 (게임 스키마가 없을 때, 또는 합칠 때).
#[must_use]
pub fn engine_schema(registry: &engine_scene::TypeRegistry) -> Schema {
    engine_scene::schema::export(registry)
}
