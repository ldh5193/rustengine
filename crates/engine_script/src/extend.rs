//! 다른 플러그인이 Luau에 함수·엔티티 콜백·타입을 더하는 확장 지점.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use engine_app::App;
use engine_ecs::{Entity, World};

/// Rust ↔ Luau로 오가는 값.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ScriptValue {
    /// `nil`
    #[default]
    Nil,
    /// 참·거짓
    Bool(bool),
    /// 수 (Luau의 수는 모두 f64)
    Number(f64),
    /// 문자열
    String(String),
    /// 엔티티 (Luau에서는 엔티티 객체)
    Entity(Entity),
    /// 배열 `{ a, b }`
    List(Vec<ScriptValue>),
    /// 표 `{ key = value }` (순서 유지)
    Table(Vec<(String, ScriptValue)>),
}

impl ScriptValue {
    /// 수로 읽는다 (수가 아니면 `None`).
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// 엔티티로 읽는다.
    #[must_use]
    pub fn as_entity(&self) -> Option<Entity> {
        match self {
            Self::Entity(e) => Some(*e),
            _ => None,
        }
    }

    /// 표 만들기 도우미: `ScriptValue::table([("x", 1.0.into())])`.
    #[must_use]
    pub fn table<const N: usize>(fields: [(&str, ScriptValue); N]) -> Self {
        Self::Table(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
}

impl From<f64> for ScriptValue {
    fn from(n: f64) -> Self {
        Self::Number(n)
    }
}

impl From<bool> for ScriptValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<Entity> for ScriptValue {
    fn from(e: Entity) -> Self {
        Self::Entity(e)
    }
}

impl From<&str> for ScriptValue {
    fn from(s: &str) -> Self {
        Self::String(s.to_owned())
    }
}

impl<T: Into<ScriptValue>> From<Option<T>> for ScriptValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Nil, Into::into)
    }
}

/// Luau에서 부르는 Rust 함수. `Err`는 Luau 오류가 된다 (그 스크립트가 멈춤).
pub type ScriptFn =
    Arc<dyn Fn(&mut World, &[ScriptValue]) -> Result<ScriptValue, String> + Send + Sync>;

/// 등록된 함수 하나.
#[derive(Clone)]
pub(crate) struct Function {
    pub(crate) name: &'static str,
    pub(crate) signature: &'static str,
    pub(crate) call: ScriptFn,
}

impl fmt::Debug for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Function")
            .field("name", &self.name)
            .field("signature", &self.signature)
            .finish_non_exhaustive()
    }
}

/// Luau 확장 목록 리소스 (이름공간 → 함수, 콜백 이름 → 시그니처).
#[derive(Debug, Default, Clone)]
pub struct ScriptFunctions {
    pub(crate) namespaces: BTreeMap<&'static str, Vec<Function>>,
    pub(crate) callbacks: BTreeMap<&'static str, &'static str>,
    /// 추가 타입 정의 (`.d.luau`에 그대로 들어간다).
    pub(crate) types: Vec<&'static str>,
}

impl ScriptFunctions {
    /// `이름공간.이름` 함수를 찾는다.
    pub(crate) fn find(&self, full: &str) -> Option<&Function> {
        let (namespace, name) = full.split_once('.')?;
        self.namespaces
            .get(namespace)?
            .iter()
            .find(|f| f.name == name)
    }

    /// 등록된 함수 수.
    pub(crate) fn len(&self) -> usize {
        self.namespaces.values().map(Vec::len).sum()
    }
}

/// 다음 스크립트 실행 때 엔티티 스크립트의 콜백을 부르도록 쌓아 두는 큐 (쌓인 순서대로).
///
/// ```ignore
/// if let Some(queue) = world.resource_mut::<ScriptCallbacks>() {
///     queue.push(entity, "on_collision_start", vec![other.into()]);
/// }
/// ```
#[derive(Debug, Default)]
pub struct ScriptCallbacks {
    pub(crate) pending: Vec<(Entity, &'static str, Vec<ScriptValue>)>,
}

impl ScriptCallbacks {
    /// 콜백 하나를 쌓는다.
    pub fn push(&mut self, entity: Entity, callback: &'static str, args: Vec<ScriptValue>) {
        self.pending.push((entity, callback, args));
    }

    /// 쌓인 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

/// `App`에 Luau 확장을 등록한다.
pub trait ScriptExtendExt {
    /// Luau 함수 `namespace.name(...)`을 더한다. `signature`는 `.d.luau` 타입.
    fn add_script_function(
        &mut self,
        namespace: &'static str,
        name: &'static str,
        signature: &'static str,
        call: impl Fn(&mut World, &[ScriptValue]) -> Result<ScriptValue, String> + Send + Sync + 'static,
    ) -> &mut Self;

    /// 스크립트 모듈이 가질 수 있는 콜백을 알린다 (`.d.luau`의 `Behavior` 타입).
    fn add_script_callback(&mut self, name: &'static str, signature: &'static str) -> &mut Self;

    /// `.d.luau`에 타입 정의를 더한다.
    fn add_script_type(&mut self, definition: &'static str) -> &mut Self;
}

fn functions(app: &mut App) -> &mut ScriptFunctions {
    if !app.world().contains_resource::<ScriptFunctions>() {
        app.insert_resource(ScriptFunctions::default());
    }
    if !app.world().contains_resource::<ScriptCallbacks>() {
        app.insert_resource(ScriptCallbacks::default());
    }
    let Some(functions) = app.world_mut().resource_mut::<ScriptFunctions>() else {
        engine_diag::engine_check_no_entry!("방금 넣은 ScriptFunctions가 없습니다");
    };
    functions
}

impl ScriptExtendExt for App {
    fn add_script_function(
        &mut self,
        namespace: &'static str,
        name: &'static str,
        signature: &'static str,
        call: impl Fn(&mut World, &[ScriptValue]) -> Result<ScriptValue, String> + Send + Sync + 'static,
    ) -> &mut Self {
        functions(self)
            .namespaces
            .entry(namespace)
            .or_default()
            .push(Function {
                name,
                signature,
                call: Arc::new(call),
            });
        self
    }

    fn add_script_callback(&mut self, name: &'static str, signature: &'static str) -> &mut Self {
        functions(self).callbacks.insert(name, signature);
        self
    }

    fn add_script_type(&mut self, definition: &'static str) -> &mut Self {
        functions(self).types.push(definition);
        self
    }
}

/// 표 중첩 한도 (순환 참조 방지).
const MAX_DEPTH: usize = 16;

/// Luau 값 → [`ScriptValue`].
pub(crate) fn from_lua(value: &mlua::Value, depth: usize) -> Result<ScriptValue, String> {
    use mlua::Value;
    if depth > MAX_DEPTH {
        return Err("표가 너무 깊게 중첩됨".to_owned());
    }
    Ok(match value {
        Value::Nil => ScriptValue::Nil,
        Value::Boolean(b) => ScriptValue::Bool(*b),
        #[expect(
            clippy::cast_precision_loss,
            reason = "Luau 정수는 f64로 표현 가능한 범위"
        )]
        Value::Integer(i) => ScriptValue::Number(*i as f64),
        Value::Number(n) => ScriptValue::Number(*n),
        Value::String(s) => ScriptValue::String(s.to_string_lossy()),
        Value::Table(table) => {
            if let Ok(Some(id)) = table.raw_get::<Option<f64>>("__entity") {
                return Ok(ScriptValue::Entity(crate::entity_of(id)));
            }
            let len = table.raw_len();
            if len > 0 {
                let mut items = Vec::with_capacity(len);
                for n in 1..=len {
                    let item: mlua::Value = table.raw_get(n).map_err(|e| e.to_string())?;
                    items.push(from_lua(&item, depth + 1)?);
                }
                ScriptValue::List(items)
            } else {
                let mut fields = Vec::new();
                for pair in table.pairs::<mlua::Value, mlua::Value>() {
                    let (key, item) = pair.map_err(|e| e.to_string())?;
                    let mlua::Value::String(key) = key else {
                        return Err("표의 키는 문자열이어야 합니다".to_owned());
                    };
                    fields.push((key.to_string_lossy(), from_lua(&item, depth + 1)?));
                }
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                ScriptValue::Table(fields)
            }
        }
        other => return Err(format!("넘길 수 없는 값: {}", other.type_name())),
    })
}

/// [`ScriptValue`] → Luau 값. 엔티티는 `proxy`로 만든다.
pub(crate) fn to_lua(
    lua: &mlua::Lua,
    proxy: &mlua::Function,
    value: &ScriptValue,
) -> mlua::Result<mlua::Value> {
    use mlua::Value;
    Ok(match value {
        ScriptValue::Nil => Value::Nil,
        ScriptValue::Bool(b) => Value::Boolean(*b),
        ScriptValue::Number(n) => Value::Number(*n),
        ScriptValue::String(s) => Value::String(lua.create_string(s)?),
        ScriptValue::Entity(e) => proxy.call(crate::id_of(*e))?,
        ScriptValue::List(items) => {
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for (n, item) in items.iter().enumerate() {
                table.raw_set(n + 1, to_lua(lua, proxy, item)?)?;
            }
            Value::Table(table)
        }
        ScriptValue::Table(fields) => {
            let table = lua.create_table_with_capacity(0, fields.len())?;
            for (key, item) in fields {
                table.raw_set(key.as_str(), to_lua(lua, proxy, item)?)?;
            }
            Value::Table(table)
        }
    })
}
