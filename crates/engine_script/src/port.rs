//! 스크립트 → Rust 승격: 골격 생성과 승격된 스크립트 교체.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use engine_app::App;
use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_ecs::{Component, Entity, World};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, TypeRegistry};

/// 엔티티에 Rust 버전 컴포넌트를 붙이는 함수.
type Inserter = fn(&mut World, Entity);

/// 승격된 스크립트 하나.
struct Port {
    path: String,
    component: &'static str,
    insert: Inserter,
}

/// 승격된 스크립트 목록 리소스.
pub struct ScriptPorts {
    /// `true`(기본)면 승격된 스크립트 대신 Rust 컴포넌트를 붙인다.
    pub use_rust: bool,
    ports: Vec<Port>,
}

impl Default for ScriptPorts {
    fn default() -> Self {
        Self {
            use_rust: true,
            ports: Vec::new(),
        }
    }
}

impl ScriptPorts {
    /// 승격된 (스크립트 경로, Rust 컴포넌트 이름).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &'static str)> {
        self.ports.iter().map(|p| (p.path.as_str(), p.component))
    }
}

/// `App`에 승격을 등록하는 확장.
pub trait ScriptAppExt {
    /// `path` 스크립트가 붙은 엔티티를 Rust로 돌린다: `Script`를 떼고 `C::default()`를 붙인다.
    fn port_script<C: Component + Reflect + Default>(&mut self, path: &str) -> &mut Self;
}

impl ScriptAppExt for App {
    fn port_script<C: Component + Reflect + Default>(&mut self, path: &str) -> &mut Self {
        self.register_component::<C>();
        if !self.world().contains_resource::<ScriptPorts>() {
            self.insert_resource(ScriptPorts::default());
        }
        if let Some(ports) = self.world_mut().resource_mut::<ScriptPorts>() {
            ports.ports.push(Port {
                path: path.to_owned(),
                component: C::type_info().name,
                insert: |world, entity| {
                    world.insert(entity, C::default());
                },
            });
        }
        self
    }
}

/// 승격된 스크립트가 붙은 엔티티를 Rust 컴포넌트로 바꾼다. 바뀐 엔티티는 `targets`에서 빠진다.
pub(crate) fn swap_ported(world: &mut World, targets: &mut Vec<(Entity, AssetId)>) {
    let Some(ports) = world.remove_resource::<ScriptPorts>() else {
        return;
    };
    if ports.use_rust && !ports.ports.is_empty() {
        let resolved: Vec<(AssetId, Inserter)> =
            world
                .resource_mut::<AssetServer>()
                .map_or_else(Vec::new, |server| {
                    ports
                        .ports
                        .iter()
                        .filter_map(|p| {
                            server
                                .resolve(&AssetRef::path(p.path.as_str()))
                                .map(|id| (id, p.insert))
                        })
                        .collect()
                });
        targets.retain(|&(entity, id)| {
            let Some(&(_, insert)) = resolved.iter().find(|(port, _)| *port == id) else {
                return true;
            };
            world.remove::<crate::Script>(entity);
            insert(world, entity);
            false
        });
    }
    world.insert_resource(ports);
}

/// `port.skeleton` 결과.
#[derive(Debug, Clone, Default)]
pub struct Skeleton {
    /// 생성한 Rust 코드.
    pub rust: String,
    /// 읽기만 하는 컴포넌트.
    pub reads: Vec<String>,
    /// 쓰는 컴포넌트.
    pub writes: Vec<String>,
    /// 엔티티별 상태 (`self.x`).
    pub state: Vec<String>,
    /// 사람·AI가 챙겨야 할 것.
    pub notes: Vec<String>,
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `text`에서 `prefix` 바로 뒤에 오는 식별자들과 그 뒤 문자열.
fn after<'a>(text: &'a str, prefix: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let before_ok = at == 0 || !rest[..at].ends_with(is_ident);
        let tail = &rest[at + prefix.len()..];
        let len = tail.find(|c: char| !is_ident(c)).unwrap_or(tail.len());
        if before_ok && len > 0 {
            out.push((&tail[..len], &tail[len..]));
        }
        rest = &tail[len..];
    }
    out
}

fn assignment_target(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'=' {
            continue;
        }
        let prev = i.checked_sub(1).map(|j| bytes[j]);
        let next = bytes.get(i + 1);
        let compound = matches!(prev, Some(b'+' | b'-' | b'*' | b'/' | b'%' | b'^'));
        if matches!(prev, Some(b'=' | b'~' | b'<' | b'>')) || next == Some(&b'=') {
            continue;
        }
        let end = if compound { i - 1 } else { i };
        return Some(line[..end].trim());
    }
    None
}

fn pascal(stem: &str) -> String {
    stem.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut chars = s.chars();
            chars.next().map_or_else(String::new, |c| {
                c.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect()
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// 스크립트가 읽고 쓰는 컴포넌트와 엔티티별 상태 이름.
struct Usage {
    reads: Vec<String>,
    writes: Vec<String>,
    state: Vec<String>,
}

/// `self.X` 읽기·대입을 훑어 쓰임을 모은다.
fn usage(code: &[&str], registry: &TypeRegistry) -> Usage {
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut state = BTreeSet::new();
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    for line in code {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("local ")
            && let Some((name, value)) = rest.split_once('=')
        {
            let name = name.split(':').next().unwrap_or("").trim();
            if let Some((component, _)) = after(value, "self.").first()
                && registry.get(component).is_some()
            {
                aliases.insert(name.to_owned(), (*component).to_owned());
            }
        }
    }
    for line in code {
        let target = assignment_target(line).filter(|t| !t.starts_with("local "));
        for (name, _) in after(line, "self.") {
            if registry.get(name).is_some() {
                reads.insert(name.to_owned());
            }
        }
        if let Some(target) = target {
            if let Some(rest) = target.strip_prefix("self.") {
                let name = rest.split(|c: char| !is_ident(c)).next().unwrap_or("");
                if registry.get(name).is_some() {
                    writes.insert(name.to_owned());
                } else if !name.is_empty() {
                    state.insert(name.to_owned());
                }
            } else {
                let head = target.split(|c: char| !is_ident(c)).next().unwrap_or("");
                if let Some(component) = aliases.get(head)
                    && target.len() > head.len()
                {
                    writes.insert(component.clone());
                }
            }
        }
    }
    let reads: Vec<String> = reads.difference(&writes).cloned().collect();
    let writes: Vec<String> = writes.into_iter().collect();
    let state: Vec<String> = state.into_iter().collect();
    Usage {
        reads,
        writes,
        state,
    }
}

/// 그대로 옮길 수 없는 Luau 기능에 대한 안내.
fn port_notes(text: &str) -> Vec<String> {
    let mut notes = Vec::new();
    if text.contains("wait(") || text.contains("task.") {
        notes.push(
            "wait()/task.spawn: 코루틴이 없으므로 상태 컴포넌트에 타이머 필드를 두고 매 프레임 줄인다".to_owned(),
        );
    }
    if text.contains("world.find(") {
        notes.push("world.find(\"이름\"): 대상 컴포넌트로 따로 찾는다 (이름 검색은 느리다). Luau는 이번 프레임의 `Transform`을 읽는다 — `GlobalTransform`은 지난 프레임 값이라 결과가 달라진다. 쓰는 `Transform`과 같은 시스템에서 읽으려면 `fn(&mut World)` 시스템으로 (매개변수 충돌 검사가 With/Without을 보지 않음)".to_owned());
    }
    if text.contains("world.spawn(") || text.contains(":despawn(") || text.contains("world.despawn")
    {
        notes.push(
            "spawn/despawn: `commands: &mut Commands`로 (시스템이 끝난 뒤 적용 — Luau는 즉시 적용)"
                .to_owned(),
        );
    }
    if text.contains("world.each(") {
        notes.push("world.each(\"C\"): `Query<.., With<C>>`를 매개변수로".to_owned());
    }
    notes.push(
        "Luau 숫자는 f64. f32 필드로 계산하면 마지막 자리가 달라질 수 있다 — port_difftest의 허용 오차로 확인".to_owned(),
    );
    notes.push(
        "실행 순서: Luau 스크립트는 Update 맨 앞에서 돈다 → 이 시스템도 게임의 다른 Update 시스템보다 먼저 등록".to_owned(),
    );
    notes
}

/// 골격 Rust 코드: 상태 컴포넌트, 시스템 틀, 등록 예시, Luau 원본 주석.
fn emit(path: &str, source: &str, usage: &Usage, uses_input: bool, uses_world: bool) -> String {
    let Usage {
        reads,
        writes,
        state,
    } = usage;
    let stem = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".luau");
    let brain = format!("{}Brain", pascal(stem));
    let system = snake(&brain);

    let mut rust = String::new();
    let _ = writeln!(
        rust,
        "// `{path}`에서 승격 — port.skeleton이 만든 골격. 본문은 아래 Luau 원본을 보고 옮긴다.\n"
    );
    let _ = writeln!(
        rust,
        "/// `{path}`의 Rust 버전 표시 + 엔티티별 상태 (Luau `self.x`)."
    );
    let _ = writeln!(
        rust,
        "#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]\npub struct {brain} {{"
    );
    let _ = writeln!(
        rust,
        "    /// `on_start`를 실행했는지\n    pub started: bool,"
    );
    for field in state {
        let _ = writeln!(
            rust,
            "    /// Luau `self.{field}` (타입은 쓰임을 보고 정한다)\n    pub {field}: f64,"
        );
    }
    let _ = writeln!(rust, "}}\n");
    let _ = writeln!(rust, "/// `{path}`의 `on_start`·`on_update`.");
    let _ = writeln!(rust, "pub fn {system}(");
    let _ = writeln!(rust, "    time: Res<Time>,");
    if uses_input {
        let _ = writeln!(rust, "    actions: Res<Actions>,");
    }
    let mut items = vec![format!("&mut {brain}")];
    items.extend(writes.iter().map(|c| format!("&mut {c}")));
    items.extend(reads.iter().map(|c| format!("&{c}")));
    let _ = writeln!(
        rust,
        "    mut entities: Query<(Entity, {})>,",
        items.join(", ")
    );
    if uses_world {
        let _ = writeln!(
            rust,
            "    // world.* 사용 — 위 notes를 보고 Query·Commands 매개변수를 더한다"
        );
    }
    let _ = writeln!(rust, ") {{");
    let mut bindings = vec!["brain".to_owned()];
    bindings.extend(writes.iter().chain(reads.iter()).map(|c| snake(c)));
    let _ = writeln!(
        rust,
        "    let dt = time.delta_secs();\n    for (entity, {}) in &mut entities {{",
        bindings.join(", ")
    );
    let _ = writeln!(
        rust,
        "        if !brain.started {{\n            brain.started = true;\n            // on_start 이식\n        }}"
    );
    let _ = writeln!(rust, "        // on_update(self, dt) 이식");
    let _ = writeln!(rust, "        let _ = (entity, dt);");
    let _ = writeln!(rust, "    }}\n}}\n");
    let _ = writeln!(
        rust,
        "// 등록 (DefaultPlugins 뒤, 다른 Update 시스템보다 먼저):\n// app.port_script::<{brain}>(\"{path}\")\n//     .add_systems(Stage::Update, {system});\n"
    );
    let _ = writeln!(rust, "/* Luau 원본 ({path}):");
    for line in source.lines() {
        let _ = writeln!(rust, "{}", line.replace("*/", "* /"));
    }
    let _ = writeln!(rust, "*/");
    rust
}

/// Luau 비헤이비어 스크립트를 읽어 Rust 골격을 만든다 (흔한 모양만 알아보는 정적 분석).
#[must_use]
pub fn skeleton(path: &str, source: &str, registry: &TypeRegistry) -> Skeleton {
    let code: Vec<&str> = source
        .lines()
        .map(|l| l.split("--").next().unwrap_or(""))
        .collect();
    let usage = usage(&code, registry);
    let text = code.join("\n");
    let notes = port_notes(&text);
    let rust = emit(
        path,
        source,
        &usage,
        text.contains("input."),
        text.contains("world."),
    );
    Skeleton {
        rust,
        reads: usage.reads,
        writes: usage.writes,
        state: usage.state,
        notes,
    }
}
