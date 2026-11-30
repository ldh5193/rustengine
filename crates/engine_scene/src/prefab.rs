//! 프리팹: 씬 안에 다른 씬(`*.prefab.ron`)을 넣고, 배치마다 바꾼 필드만 덮어쓴다 (계획 `docs/plans/prefabs.md`).
//!
//! UE 대응: 블루프린트 클래스를 레벨에 배치하고 Details에서 몇 값만 바꾸는 것. 차이점: 프리팹은 코드가 아니라
//! 씬 텍스트이고, 덮어쓰기는 씬이 이미 쓰는 **부분 값**(기본값 생략과 같은 모양)이다.
//!
//! ```text
//! 씬 SceneDoc (인스턴스 = prefab: (source: ..))
//!    └─ expand(로더) ─→ 펼친 SceneDoc (보통 엔티티만) + 엔티티별 링크(인스턴스 키, 로컬 키, 원본 값)
//!                          └─ spawn_expanded ─→ 월드 (PrefabInstance · PrefabPart)
//!                                                 └─ snapshot: 원본 값과 비교해 바뀐 필드만 다시 덮어쓰기로
//! ```
//!
//! 키: 프리팹 안 키에서 루트 접두사(`slime/`)를 뗀 것이 로컬 키(`eye`), 월드 키는 `인스턴스/로컬`(`slime_a/eye`).
//! 루트의 로컬 키는 빈 문자열이고, 루트 덮어쓰기는 인스턴스 엔티티의 `components`에 둔다.

use std::collections::HashSet;
use std::fmt::Write as _;

use engine_ecs::{Component, World};
use engine_reflect::{Value, ron};

use crate::doc::{SceneDoc, SceneEntityDoc, SceneError};

/// 프리팹 파일 이름 끝. 에셋 임포터 `prefab`, UID 접두사 `pfb_`.
pub const PREFAB_SUFFIX: &str = ".prefab.ron";

/// 펼치기 최대 깊이 (프리팹 안의 프리팹 …). 순환은 따로 잡지만, UID·경로가 섞인 순환의 마지막 방어선.
pub const MAX_DEPTH: usize = 16;

/// 프리팹 파일 참조 (`(uid: "pfb_..", path: "prefabs/slime.prefab.ron")`). UID를 먼저, 없으면 경로로 찾는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefabRef {
    /// `.meta`의 UID.
    pub uid: Option<String>,
    /// 에셋 폴더 기준 경로.
    pub path: String,
}

impl PrefabRef {
    /// 경로만으로 만든다.
    #[must_use]
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            uid: None,
            path: path.into(),
        }
    }

    /// 순환 검사에 쓰는 이름 (UID가 있으면 UID).
    fn identity(&self) -> &str {
        self.uid.as_deref().unwrap_or(&self.path)
    }

    fn to_value(&self) -> Value {
        let mut fields = Vec::new();
        if let Some(uid) = &self.uid {
            fields.push(("uid".to_owned(), Value::String(uid.clone())));
        }
        fields.push(("path".to_owned(), Value::String(self.path.clone())));
        Value::Struct(fields)
    }

    fn from_value(value: &Value, at: &str) -> Result<Self, SceneError> {
        let path = value
            .field("path")
            .and_then(Value::as_str)
            .ok_or_else(|| shape(at, "(path: \"prefabs/a.prefab.ron\") 모양이어야 합니다"))?;
        let uid = match value.field("uid") {
            None | Some(Value::Option(None)) => None,
            Some(Value::Option(Some(inner))) => inner.as_str().map(str::to_owned),
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| shape(format!("{at}.uid"), "문자열이어야 합니다"))?
                    .to_owned(),
            ),
        };
        Ok(Self {
            uid,
            path: path.to_owned(),
        })
    }
}

/// 인스턴스 안 엔티티 하나(루트 아님)에 덮어쓸 것.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrefabOverride {
    /// (컴포넌트 이름, 덮어쓸 부분 값). 이름순.
    pub components: Vec<(String, Value)>,
    /// 뺀 컴포넌트 이름.
    pub removed: Vec<String>,
}

impl PrefabOverride {
    /// 덮어쓸 것이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.components.is_empty() && self.removed.is_empty()
    }
}

/// 씬 엔티티가 프리팹 인스턴스일 때의 정보. 루트 덮어쓰기는 엔티티의 `components`에 있다.
#[derive(Debug, Clone, PartialEq)]
pub struct PrefabUse {
    /// 프리팹 파일.
    pub source: PrefabRef,
    /// 루트에서 뺀 컴포넌트.
    pub removed: Vec<String>,
    /// (로컬 키, 덮어쓰기). 프리팹 파일 순서.
    pub overrides: Vec<(String, PrefabOverride)>,
}

impl PrefabUse {
    /// 덮어쓰기 없는 인스턴스.
    #[must_use]
    pub fn new(source: PrefabRef) -> Self {
        Self {
            source,
            removed: Vec::new(),
            overrides: Vec::new(),
        }
    }

    /// 로컬 키의 덮어쓰기.
    #[must_use]
    pub fn override_of(&self, local: &str) -> Option<&PrefabOverride> {
        self.overrides
            .iter()
            .find(|(k, _)| k == local)
            .map(|(_, o)| o)
    }

    pub(crate) fn to_value(&self) -> Value {
        let mut fields = vec![("source".to_owned(), self.source.to_value())];
        if !self.removed.is_empty() {
            fields.push(("removed".to_owned(), strings(&self.removed)));
        }
        if !self.overrides.is_empty() {
            fields.push((
                "overrides".to_owned(),
                Value::Map(
                    self.overrides
                        .iter()
                        .map(|(k, o)| (Value::String(k.clone()), override_value(o)))
                        .collect(),
                ),
            ));
        }
        Value::Struct(fields)
    }

    pub(crate) fn from_value(value: &Value, at: &str) -> Result<Self, SceneError> {
        let Value::Struct(fields) = value else {
            return Err(shape(
                at,
                "(source: (path: ..), removed: [..], overrides: {..}) 모양이어야 합니다",
            ));
        };
        let mut source = None;
        let mut removed = Vec::new();
        let mut overrides = Vec::new();
        for (name, v) in fields {
            let here = format!("{at}.{name}");
            match name.as_str() {
                "source" => source = Some(PrefabRef::from_value(v, &here)?),
                "removed" => removed = string_list(v, &here)?,
                "overrides" => {
                    let Value::Map(entries) = v else {
                        return Err(shape(here, "맵 {\"로컬 키\": (..)}이어야 합니다"));
                    };
                    for (key, body) in entries {
                        let key = key
                            .as_str()
                            .ok_or_else(|| shape(&here, "키는 문자열이어야 합니다"))?;
                        let inner = format!("{here}.{key}");
                        overrides.push((key.to_owned(), override_from_value(body, &inner)?));
                    }
                }
                _ => {
                    return Err(shape(
                        here,
                        "알 수 없는 항목 (허용: source, removed, overrides)",
                    ));
                }
            }
        }
        let source = source.ok_or_else(|| shape(at, "source: (path: ..)가 필요합니다"))?;
        Ok(Self {
            source,
            removed,
            overrides,
        })
    }
}

fn shape(path: impl Into<String>, message: impl Into<String>) -> SceneError {
    SceneError::Shape {
        path: path.into(),
        message: message.into(),
    }
}

fn strings(list: &[String]) -> Value {
    Value::List(list.iter().map(|s| Value::String(s.clone())).collect())
}

fn string_list(value: &Value, at: &str) -> Result<Vec<String>, SceneError> {
    let Value::List(items) = value else {
        return Err(shape(at, "문자열 리스트 [..]여야 합니다"));
    };
    items
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| shape(at, "문자열이어야 합니다"))
        })
        .collect()
}

fn override_value(o: &PrefabOverride) -> Value {
    let mut fields = Vec::new();
    if !o.components.is_empty() {
        fields.push((
            "components".to_owned(),
            Value::Map(
                o.components
                    .iter()
                    .map(|(n, v)| (Value::String(n.clone()), v.clone()))
                    .collect(),
            ),
        ));
    }
    if !o.removed.is_empty() {
        fields.push(("removed".to_owned(), strings(&o.removed)));
    }
    Value::Struct(fields)
}

fn override_from_value(value: &Value, at: &str) -> Result<PrefabOverride, SceneError> {
    if *value == Value::Unit {
        return Ok(PrefabOverride::default());
    }
    let Value::Struct(fields) = value else {
        return Err(shape(
            at,
            "(components: {..}, removed: [..]) 모양이어야 합니다",
        ));
    };
    let mut out = PrefabOverride::default();
    for (name, v) in fields {
        let here = format!("{at}.{name}");
        match name.as_str() {
            "components" => {
                let Value::Map(entries) = v else {
                    return Err(shape(here, "맵 {..}이어야 합니다"));
                };
                for (component, value) in entries {
                    let component = component
                        .as_str()
                        .ok_or_else(|| shape(&here, "키는 문자열이어야 합니다"))?;
                    out.components.push((component.to_owned(), value.clone()));
                }
                out.components.sort_by(|a, b| a.0.cmp(&b.0));
            }
            "removed" => out.removed = string_list(v, &here)?,
            _ => {
                return Err(shape(here, "알 수 없는 항목 (허용: components, removed)"));
            }
        }
    }
    Ok(out)
}

/// RON 텍스트로 쓴다 (`to_ron` 배치 규칙: 항목 한 줄에 하나, `indent` = 여는 줄의 들여쓰기 칸 수).
pub(crate) fn write_ron(out: &mut String, prefab: &PrefabUse, indent: usize) {
    // String에 쓰는 writeln!은 실패하지 않으므로 결과를 버린다.
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 4);
    let item = " ".repeat(indent + 8);
    let field = " ".repeat(indent + 12);
    let entry = " ".repeat(indent + 16);
    out.push_str(
        "prefab: (
",
    );
    let _ = writeln!(
        out,
        "{inner}source: {},",
        ron::to_string(&prefab.source.to_value())
    );
    if !prefab.removed.is_empty() {
        let _ = writeln!(
            out,
            "{inner}removed: {},",
            ron::to_string(&strings(&prefab.removed))
        );
    }
    if !prefab.overrides.is_empty() {
        let _ = writeln!(out, "{inner}overrides: {{");
        for (key, o) in &prefab.overrides {
            let _ = writeln!(
                out,
                "{item}{}: (",
                ron::to_string(&Value::String(key.clone()))
            );
            if !o.components.is_empty() {
                let _ = writeln!(out, "{field}components: {{");
                for (name, value) in &o.components {
                    let quoted = ron::to_string(&Value::String(name.clone()));
                    let at = indent + 16 + quoted.chars().count() + 2;
                    let _ = writeln!(out, "{entry}{quoted}: {},", ron::to_string_at(value, at));
                }
                let _ = writeln!(out, "{field}}},");
            }
            if !o.removed.is_empty() {
                let _ = writeln!(
                    out,
                    "{field}removed: {},",
                    ron::to_string(&strings(&o.removed))
                );
            }
            let _ = writeln!(out, "{item}),");
        }
        let _ = writeln!(out, "{inner}}},");
    }
    let _ = writeln!(out, "{pad}),");
}

// ── 값 병합·차이 ──────────────────────────────────────────────────────────

/// 부분 값 `over`를 `base` 위에 덮는다. 구조체는 필드별로(재귀), 그 밖의 값은 통째로 바꾼다.
#[must_use]
pub fn merge(base: &Value, over: &Value) -> Value {
    match (base, over) {
        (Value::Struct(b), Value::Struct(o)) => {
            let mut fields: Vec<(String, Value)> = b
                .iter()
                .map(|(name, bv)| match o.iter().find(|(n, _)| n == name) {
                    Some((_, ov)) => (name.clone(), merge(bv, ov)),
                    None => (name.clone(), bv.clone()),
                })
                .collect();
            for (name, ov) in o {
                if !b.iter().any(|(n, _)| n == name) {
                    fields.push((name.clone(), ov.clone()));
                }
            }
            Value::Struct(fields)
        }
        _ => over.clone(),
    }
}

/// `base`에서 `current`로 바뀐 부분만 (같으면 `None`). [`merge`]`(base, delta) == current`.
#[must_use]
pub fn delta(current: &Value, base: &Value) -> Option<Value> {
    if current == base {
        return None;
    }
    match (current, base) {
        (Value::Struct(c), Value::Struct(b)) => {
            let fields: Vec<(String, Value)> = c
                .iter()
                .filter_map(|(name, cv)| match b.iter().find(|(n, _)| n == name) {
                    Some((_, bv)) => delta(cv, bv).map(|d| (name.clone(), d)),
                    None => Some((name.clone(), cv.clone())),
                })
                .collect();
            // 필드 순서만 다르면 같은 값이다.
            (!fields.is_empty()).then_some(Value::Struct(fields))
        }
        _ => Some(current.clone()),
    }
}

/// 숫자 모양(F32/F64)을 맞춘다 (RON 텍스트를 한 번 거침). 타입을 모를 때(엔진 없는 CLI) 비교 전에 쓴다.
#[must_use]
pub fn normalize(value: &Value) -> Value {
    ron::from_str(&ron::to_string(value)).unwrap_or_else(|_| value.clone())
}

// ── 펼치기 ────────────────────────────────────────────────────────────────

/// 펼친 엔티티가 어느 인스턴스에서 왔는지.
#[derive(Debug, Clone, PartialEq)]
pub struct PrefabLink {
    /// 이 문서 안의 인스턴스 엔티티 키 (가장 바깥 인스턴스).
    pub instance: String,
    /// 인스턴스 안 로컬 키 (루트면 빈 문자열).
    pub local: String,
    /// 덮어쓰기 전 프리팹의 값 (부분 값, 이름순). 안쪽 프리팹은 이미 펼쳐 반영됨.
    pub base: Vec<(String, Value)>,
    /// 덮어쓰기 전 프리팹의 부모 로컬 키 (루트면 `None`).
    pub base_parent: Option<String>,
}

/// [`expand`] 결과.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Expanded {
    /// 프리팹 인스턴스를 모두 펼친 문서 (`prefab` 없는 엔티티만).
    pub doc: SceneDoc,
    /// `doc.entities`와 같은 순서: 프리팹에서 온 엔티티의 링크.
    pub links: Vec<Option<PrefabLink>>,
    /// (인스턴스 키, 원본 참조).
    pub instances: Vec<(String, PrefabRef)>,
}

impl Expanded {
    /// 펼친 키의 링크.
    #[must_use]
    pub fn link(&self, key: &str) -> Option<&PrefabLink> {
        let i = self.doc.entities.iter().position(|e| e.key == key)?;
        self.links.get(i)?.as_ref()
    }
}

/// 프리팹 텍스트를 읽는 함수: 참조 → (파일 텍스트).
pub type LoadFn<'a> = dyn FnMut(&PrefabRef) -> Result<String, String> + 'a;

/// 프리팹 안 키 → 로컬 키 (루트 접두사를 뗌).
#[must_use]
pub fn local_key(root: &str, key: &str) -> String {
    if key == root {
        return String::new();
    }
    key.strip_prefix(root)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(key)
        .to_owned()
}

/// 인스턴스 키 + 로컬 키 → 월드(펼친) 키.
#[must_use]
pub fn world_key(instance: &str, local: &str) -> String {
    if local.is_empty() {
        instance.to_owned()
    } else {
        format!("{instance}/{local}")
    }
}

/// 프리팹 문서의 루트 엔티티 (부모 없는 엔티티가 정확히 하나여야 한다).
///
/// # Errors
/// 루트가 없거나 둘 이상이면.
pub fn prefab_root<'d>(doc: &'d SceneDoc, at: &str) -> Result<&'d SceneEntityDoc, SceneError> {
    let mut roots = doc.entities.iter().filter(|e| e.parent.is_none());
    match (roots.next(), roots.next()) {
        (Some(root), None) => Ok(root),
        (None, _) => Err(shape(at, "프리팹에 루트 엔티티(부모 없음)가 없습니다")),
        (Some(a), Some(b)) => Err(shape(
            at,
            format!(
                "프리팹의 루트 엔티티는 하나여야 합니다 (`{}`, `{}` …)",
                a.key, b.key
            ),
        )),
    }
}

/// 씬 문서의 프리팹 인스턴스를 모두 펼친다 (안쪽 프리팹부터). 결과 문서에는 `prefab` 엔티티가 없다.
///
/// # Errors
/// 프리팹을 읽을 수 없거나, 형식이 틀렸거나, 루트가 하나가 아니거나, 순환·깊이 초과, 없는 로컬 키를 덮어쓰거나,
/// 펼친 키가 겹치면.
pub fn expand(doc: &SceneDoc, load: &mut LoadFn<'_>) -> Result<Expanded, SceneError> {
    let mut stack = Vec::new();
    let mut out = Expanded::default();
    expand_into(doc, load, &mut stack, &mut out)?;
    let mut seen = HashSet::new();
    for entity in &out.doc.entities {
        if !seen.insert(entity.key.as_str()) {
            return Err(shape(
                format!("entities.{}", entity.key),
                "프리팹을 펼친 키가 다른 엔티티와 겹칩니다 (인스턴스 키를 바꾸세요)",
            ));
        }
    }
    Ok(out)
}

/// 프리팹 하나를 읽어 펼친 문서로 (캐시 없음 — 씬 로드 때 한 번).
fn load_prefab(
    source: &PrefabRef,
    load: &mut LoadFn<'_>,
    stack: &mut Vec<String>,
    at: &str,
) -> Result<Expanded, SceneError> {
    let id = source.identity().to_owned();
    if stack.contains(&id) || stack.len() >= MAX_DEPTH {
        let mut chain = stack.clone();
        chain.push(id);
        return Err(shape(
            at,
            format!("프리팹 순환 또는 너무 깊음: {}", chain.join(" → ")),
        ));
    }
    let text = load(source).map_err(|e| shape(at, format!("프리팹 `{}`: {e}", source.path)))?;
    let parsed = SceneDoc::parse(&text).map_err(|e| shape(at, format!("{}: {e}", source.path)))?;
    stack.push(id);
    let mut inner = Expanded::default();
    let result = expand_into(&parsed, load, stack, &mut inner);
    stack.pop();
    result?;
    Ok(inner)
}

fn expand_into(
    doc: &SceneDoc,
    load: &mut LoadFn<'_>,
    stack: &mut Vec<String>,
    out: &mut Expanded,
) -> Result<(), SceneError> {
    for entity in &doc.entities {
        let Some(prefab) = &entity.prefab else {
            out.doc.entities.push(entity.clone());
            out.links.push(None);
            continue;
        };
        let at = format!("entities.{}.prefab", entity.key);
        let inner = load_prefab(&prefab.source, load, stack, &at)?;
        let root = prefab_root(&inner.doc, &format!("{at} ({})", prefab.source.path))?
            .key
            .clone();
        let locals: Vec<String> = inner
            .doc
            .entities
            .iter()
            .map(|e| local_key(&root, &e.key))
            .collect();
        for (local, _) in &prefab.overrides {
            if local.is_empty() || !locals.contains(local) {
                return Err(shape(format!("{at}.overrides.{local}"), {
                    let children: Vec<&str> = locals
                        .iter()
                        .filter(|l| !l.is_empty())
                        .map(String::as_str)
                        .collect();
                    if children.is_empty() {
                        format!(
                            "프리팹 `{}`에 없는 엔티티 (이 프리팹은 루트뿐 — 루트는 `components`에 덮어쓴다)",
                            prefab.source.path
                        )
                    } else {
                        format!(
                            "프리팹 `{}`에 없는 엔티티 (있는 것: {})",
                            prefab.source.path,
                            children.join(", ")
                        )
                    }
                }));
            }
        }
        out.instances
            .push((entity.key.clone(), prefab.source.clone()));
        for (part, local) in inner.doc.entities.iter().zip(locals) {
            let (over_components, removed): (&[(String, Value)], &[String]) = if local.is_empty() {
                (&entity.components, &prefab.removed)
            } else {
                prefab
                    .override_of(&local)
                    .map_or((&[], &[]), |o| (&o.components, &o.removed))
            };
            let mut components: Vec<(String, Value)> = part
                .components
                .iter()
                .filter(|(n, _)| !removed.contains(n))
                .map(|(n, v)| {
                    let value = over_components
                        .iter()
                        .find(|(o, _)| o == n)
                        .map_or_else(|| v.clone(), |(_, ov)| merge(v, ov));
                    (n.clone(), value)
                })
                .collect();
            for (n, v) in over_components {
                if !part.components.iter().any(|(p, _)| p == n) {
                    components.push((n.clone(), v.clone()));
                }
            }
            components.sort_by(|a, b| a.0.cmp(&b.0));
            let base_parent = part.parent.as_ref().map(|p| local_key(&root, p));
            let parent = if local.is_empty() {
                entity.parent.clone()
            } else {
                base_parent.as_ref().map(|p| world_key(&entity.key, p))
            };
            out.doc.entities.push(SceneEntityDoc {
                key: world_key(&entity.key, &local),
                parent,
                components,
                prefab: None,
            });
            out.links.push(Some(PrefabLink {
                instance: entity.key.clone(),
                local,
                base: part.components.clone(),
                base_parent,
            }));
        }
    }
    Ok(())
}

// ── 실행 시간 ──────────────────────────────────────────────────────────────

/// 프리팹 인스턴스의 루트 엔티티에 붙는다 (런타임 전용, 저장 때 `prefab: (source: ..)`로 돌아간다).
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct PrefabInstance {
    /// 원본 프리팹.
    pub source: PrefabRef,
}

/// 프리팹에서 펼쳐진 엔티티(루트 포함)에 붙는다 (런타임 전용).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PrefabPart {
    /// 인스턴스 엔티티의 키.
    pub instance: String,
    /// 인스턴스 안 로컬 키 (루트면 빈 문자열).
    pub local: String,
    /// 덮어쓰기 전 원본 값: (컴포넌트 이름, 타입을 한 번 거친 전체 값). 등록된 컴포넌트만.
    pub base: Vec<(String, Value)>,
}

/// 프리팹 텍스트를 읽는 함수 (`AssetPlugin`이 넣는다: UID → 경로 → 파일). 없으면 프리팹이 든 씬을 로드할 수 없다.
#[derive(Debug, Clone, Copy)]
pub struct PrefabLoader(pub fn(&World, &PrefabRef) -> Result<String, String>);

/// 월드의 [`PrefabLoader`]로 문서를 펼친다.
///
/// # Errors
/// [`expand`]와 같음. 로더가 없는데 프리팹이 있으면 에러.
pub fn expand_in_world(world: &World, doc: &SceneDoc) -> Result<Expanded, SceneError> {
    let loader = world.resource::<PrefabLoader>().map(|l| l.0);
    expand(doc, &mut |source| match loader {
        Some(f) => f(world, source),
        None => Err("PrefabLoader 리소스가 없습니다 (AssetPlugin 필요)".to_owned()),
    })
}
