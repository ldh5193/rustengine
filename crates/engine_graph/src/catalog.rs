//! 노드 카탈로그: 도메인마다 "어떤 노드가 있고, 핀과 매개변수가 무엇인가".
//!
//! Rust 타입의 리플렉션 정보([`TypeInfo`])에서 매개변수 목록을 자동으로 만든다 (설계 §4.10).
//! `--export-schema`가 `.engine/graphs.json`으로 내보내, 엔진 없이 `rengine graph check`가 읽는다.
//!
//! UE 대응: 그래프 에디터의 노드 팔레트 + `UPROPERTY` 세부 정보 패널. 차이: 이 목록이 파일이라 CI·AI도 읽는다.

use std::collections::BTreeMap;

use engine_reflect::{Reflect, TypeInfo, TypeKind, Value, VariantKind, ron};
use serde::{Deserialize, Serialize};

/// 카탈로그 파일 형식 버전.
pub const CATALOG_FORMAT: u32 = 1;

/// 모든 도메인의 카탈로그.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Catalog {
    /// 형식 버전.
    pub format: u32,
    /// 도메인 이름 → 도메인.
    pub domains: BTreeMap<String, DomainSpec>,
}

impl Catalog {
    /// 빈 카탈로그.
    #[must_use]
    pub fn new() -> Self {
        Self {
            format: CATALOG_FORMAT,
            domains: BTreeMap::new(),
        }
    }

    /// 도메인.
    #[must_use]
    pub fn domain(&self, name: &str) -> Option<&DomainSpec> {
        self.domains.get(name)
    }

    /// 파일 이름으로 도메인을 찾는다 (`guard.bt.ron` → `behavior_tree`).
    #[must_use]
    pub fn domain_for_path(&self, path: &str) -> Option<&DomainSpec> {
        self.domains.values().find(|d| path.ends_with(&d.extension))
    }
}

/// 도메인 하나 (비헤이비어 트리, 상태 머신 ..).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DomainSpec {
    /// 이름 (`behavior_tree`).
    pub name: String,
    /// 설명.
    pub docs: String,
    /// 파일 이름 끝 (`.bt.ron`).
    pub extension: String,
    /// 순환 금지.
    pub acyclic: bool,
    /// 이 종류의 노드가 정확히 하나 있어야 한다 (`Root`). 닿지 않는 노드 경고의 출발점.
    pub root_kind: Option<String>,
    /// 쓸 수 있는 변수 타입.
    pub variable_types: Vec<String>,
    /// 노드 종류 이름 → 노드.
    pub nodes: BTreeMap<String, NodeSpec>,
}

impl DomainSpec {
    /// 새 도메인.
    #[must_use]
    pub fn new(name: &str, extension: &str, docs: &str) -> Self {
        Self {
            name: name.to_owned(),
            docs: docs.to_owned(),
            extension: extension.to_owned(),
            ..Self::default()
        }
    }

    /// 노드 종류.
    #[must_use]
    pub fn node(&self, kind: &str) -> Option<&NodeSpec> {
        self.nodes.get(kind)
    }

    /// 노드 종류를 더한다 (같은 이름이면 바꾼다).
    pub fn add_node(&mut self, spec: NodeSpec) {
        self.nodes.insert(spec.name.clone(), spec);
    }
}

/// 노드 종류 하나.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NodeSpec {
    /// 이름 (`MoveTo`).
    pub name: String,
    /// 분류 (`composite`, `decorator`, `task`). 에디터의 메뉴·색.
    pub category: String,
    /// 문서 주석 (첫 줄 = 요약).
    pub docs: String,
    /// 입력 핀.
    pub inputs: Vec<PinSpec>,
    /// 출력 핀.
    pub outputs: Vec<PinSpec>,
    /// 매개변수.
    pub params: Vec<ParamSpec>,
}

impl NodeSpec {
    /// 매개변수 없는 노드.
    #[must_use]
    pub fn new(name: &str, category: &str, docs: &str) -> Self {
        Self {
            name: name.to_owned(),
            category: category.to_owned(),
            docs: docs.to_owned(),
            ..Self::default()
        }
    }

    /// Rust 타입 `T`(리플렉션)로 노드를 만든다: 이름 = 타입 이름, 문서 = 타입 문서 주석, 매개변수 = 필드.
    #[must_use]
    pub fn of<T: Reflect + Default>(category: &str) -> Self {
        let info = T::type_info();
        Self {
            name: info.name.to_owned(),
            category: category.to_owned(),
            docs: info.docs.trim().to_owned(),
            params: params_of(&info, &T::default().to_value()),
            ..Self::default()
        }
    }

    /// 입력 핀을 더한다 (빌더).
    #[must_use]
    pub fn input(mut self, pin: PinSpec) -> Self {
        self.inputs.push(pin);
        self
    }

    /// 출력 핀을 더한다 (빌더).
    #[must_use]
    pub fn output(mut self, pin: PinSpec) -> Self {
        self.outputs.push(pin);
        self
    }

    /// 매개변수.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&ParamSpec> {
        self.params.iter().find(|p| p.name == name)
    }

    /// 출력 핀 (가변 핀이면 번호 이름도 찾는다).
    #[must_use]
    pub fn output_pin(&self, name: &str) -> Option<&PinSpec> {
        find_pin(&self.outputs, name)
    }

    /// 입력 핀 (가변 핀이면 번호 이름도 찾는다).
    #[must_use]
    pub fn input_pin(&self, name: &str) -> Option<&PinSpec> {
        find_pin(&self.inputs, name)
    }

    /// 문서 첫 줄.
    #[must_use]
    pub fn summary(&self) -> &str {
        self.docs.lines().next().unwrap_or_default()
    }
}

fn find_pin<'a>(pins: &'a [PinSpec], name: &str) -> Option<&'a PinSpec> {
    pins.iter().find(|p| p.name == name).or_else(|| {
        name.parse::<u32>()
            .ok()
            .and_then(|_| pins.iter().find(|p| p.variadic))
    })
}

/// 핀 하나.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PinSpec {
    /// 이름 (`in`, `child`). 가변 핀은 이름 대신 번호(`0`, `1` ..)로 쓴다.
    pub name: String,
    /// 타입 (`flow`, `float` ..). 양쪽이 같거나 한쪽이 `any`여야 연결된다.
    pub ty: String,
    /// 한 핀에 연결 여럿 허용.
    pub multi: bool,
    /// 반드시 연결 (가변 핀이면 0번이 있어야 함).
    pub required: bool,
    /// 번호 핀 `0, 1, 2 ..` (순서가 의미를 가짐: 비헤이비어 트리의 자식 순서).
    pub variadic: bool,
}

impl PinSpec {
    /// 연결 하나짜리 선택 핀.
    #[must_use]
    pub fn new(name: &str, ty: &str) -> Self {
        Self {
            name: name.to_owned(),
            ty: ty.to_owned(),
            ..Self::default()
        }
    }

    /// 반드시 연결 (빌더).
    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// 연결 여럿 허용 (빌더).
    #[must_use]
    pub fn multi(mut self) -> Self {
        self.multi = true;
        self
    }

    /// 번호 핀 (빌더).
    #[must_use]
    pub fn variadic(mut self) -> Self {
        self.variadic = true;
        self
    }
}

/// 매개변수 하나.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ParamSpec {
    /// 이름.
    pub name: String,
    /// 값 종류.
    pub ty: ParamType,
    /// 문서 주석.
    pub docs: String,
    /// 기본값 (RON).
    pub default: String,
}

/// 매개변수 값 종류 (엔진 없이 검사할 수 있는 만큼).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ParamType {
    /// `true`/`false`.
    Bool,
    /// 정수.
    Int,
    /// 실수 (정수 표기도 받는다).
    Float,
    /// 문자열.
    String,
    /// 데이터 없는 enum 변형 중 하나.
    Enum(Vec<String>),
    /// 그래프 변수 이름. 타입 이름(`Entity`) 또는 아무 타입(`None`).
    Key(Option<String>),
    /// 그 밖의 타입 (엔진에서 컴파일할 때 검사). 타입 이름.
    #[default]
    Other,
}

/// 그래프 변수 타입 이름들.
pub mod var_types {
    /// 참/거짓.
    pub const BOOL: &str = "Bool";
    /// 정수.
    pub const INT: &str = "Int";
    /// 실수.
    pub const FLOAT: &str = "Float";
    /// 2D 위치·방향.
    pub const VEC2: &str = "Vec2";
    /// 엔티티.
    pub const ENTITY: &str = "Entity";
}

/// 변수 이름을 담는 매개변수 타입들. 필드를 이 타입으로 선언하면 카탈로그가 "이 타입의 변수 이름"으로 검사한다.
///
/// ```ignore
/// #[derive(Reflect, Default)]
/// struct MoveTo { target: KeyVec2, speed: f64 }   // target은 Vec2 변수 이름이어야 한다
/// ```
macro_rules! key_types {
    ($($(#[$doc:meta])* $name:ident => $ty:expr;)*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Reflect)]
        pub struct $name(pub String);

        impl $name {
            /// 변수 이름.
            #[must_use]
            pub fn name(&self) -> &str {
                &self.0
            }
        }
    )*

    fn key_type(type_name: &str) -> Option<Option<String>> {
        match type_name {
            $(stringify!($name) => Some($ty),)*
            _ => None,
        }
    }};
}

key_types! {
    /// 아무 타입 변수 이름.
    KeyAny => None;
    /// `Bool` 변수 이름.
    KeyBool => Some(var_types::BOOL.to_owned());
    /// `Int` 변수 이름.
    KeyInt => Some(var_types::INT.to_owned());
    /// `Float` 변수 이름.
    KeyFloat => Some(var_types::FLOAT.to_owned());
    /// `Vec2` 변수 이름.
    KeyVec2 => Some(var_types::VEC2.to_owned());
    /// `Entity` 변수 이름.
    KeyEntity => Some(var_types::ENTITY.to_owned());
}

/// 타입 정보에서 매개변수 종류를 정한다.
#[must_use]
pub fn param_type(info: &TypeInfo) -> ParamType {
    if let Some(key) = key_type(info.name) {
        return ParamType::Key(key);
    }
    match &info.kind {
        TypeKind::Primitive => match info.name {
            "bool" => ParamType::Bool,
            "f32" | "f64" => ParamType::Float,
            "String" => ParamType::String,
            name if name.starts_with('i') || name.starts_with('u') => ParamType::Int,
            _ => ParamType::Other,
        },
        TypeKind::Enum(variants)
            if variants.iter().all(|v| matches!(v.kind, VariantKind::Unit)) =>
        {
            ParamType::Enum(variants.iter().map(|v| v.name.to_owned()).collect())
        }
        _ => ParamType::Other,
    }
}

fn params_of(info: &TypeInfo, default: &Value) -> Vec<ParamSpec> {
    let TypeKind::Struct(fields) = info.kind else {
        return Vec::new();
    };
    fields
        .iter()
        .map(|field| ParamSpec {
            name: field.name.to_owned(),
            ty: param_type(&(field.type_info)()),
            docs: field.docs.trim().to_owned(),
            default: default
                .field(field.name)
                .map_or_else(String::new, ron::to_string),
        })
        .collect()
}
