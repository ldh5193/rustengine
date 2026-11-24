//! Luau 타입 정의(`.d.luau`) 생성: 씬에 등록된 컴포넌트(리플렉션) → luau-lsp 정의 파일.
//!
//! ```lua
//! -- 생성 결과 (일부)
//! type Transform = {
//!     --- 위치 (f64, 월드 단위)
//!     translation: DVec3,
//!     rotation: Quat,
//!     scale: Vec3,
//! }
//! type Entity = { id: string, Transform: Transform?, Player: Player?, ..., [string]: any }
//! declare world: { find: (name: string) -> Entity?, ... }
//! ```
//!
//! 에디터(VS Code + luau-lsp)에 이 파일을 정의 파일로 지정하면 `self.Transform.` 뒤에 필드가 뜨고
//! `--!strict` 스크립트의 타입 오류가 표시된다. UE의 블루프린트 핀 타입이 하는 역할.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use engine_ecs::World;
use engine_reflect::{FieldInfo, TypeInfo, TypeKind, VariantKind};
use engine_scene::TypeRegistry;

use crate::ScriptFunctions;

const NUMBERS: &[&str] = &[
    "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128",
    "usize",
];

struct Gen {
    /// 이름 → 정의 본문 (이름순 출력 = 결정적).
    named: BTreeMap<&'static str, String>,
}

fn docs_comment(docs: &str, indent: &str) -> String {
    docs.lines()
        .filter(|l| !l.trim().is_empty())
        .fold(String::new(), |mut out, l| {
            let _ = writeln!(out, "{indent}--- {}", l.trim());
            out
        })
}

impl Gen {
    fn fields(&mut self, fields: &[FieldInfo]) -> String {
        let mut body = String::from("{\n");
        for field in fields {
            let ty = self.ty(&(field.type_info)());
            body.push_str(&docs_comment(field.docs, "\t"));
            let _ = writeln!(body, "\t{}: {ty},", field.name);
        }
        body.push('}');
        body
    }

    /// 타입 표기. 이름 있는 구조체·enum은 정의를 모으고 이름을 돌려준다.
    fn ty(&mut self, info: &TypeInfo) -> String {
        match info.kind {
            TypeKind::Primitive => match info.name {
                "bool" => "boolean".to_owned(),
                "String" | "str" | "char" => "string".to_owned(),
                n if NUMBERS.contains(&n) => "number".to_owned(),
                _ => "any".to_owned(),
            },
            TypeKind::List(item) => format!("{{ {} }}", self.ty(&item())),
            TypeKind::Option(inner) => {
                let inner = self.ty(&inner());
                if inner.ends_with('?') {
                    inner
                } else {
                    format!("{inner}?")
                }
            }
            // 요소 하나인 튜플 구조체(`Name("Player")`)는 Luau에서 안쪽 값 그대로
            TypeKind::TupleStruct([only]) => self.ty(&(only.type_info)()),
            TypeKind::TupleStruct(_) => "{ any }".to_owned(),
            TypeKind::Unit => self.define(info, "{}".to_owned()),
            TypeKind::Struct(fields) => {
                if !self.named.contains_key(info.name) {
                    // 재귀 타입 대비: 먼저 자리를 잡는다
                    self.named.insert(info.name, String::new());
                    let body = self.fields(fields);
                    self.named.insert(info.name, body);
                }
                info.name.to_owned()
            }
            TypeKind::Enum(variants) => {
                let unit_only = variants.iter().all(|v| matches!(v.kind, VariantKind::Unit));
                let body = if unit_only {
                    variants
                        .iter()
                        .map(|v| format!("\"{}\"", v.name))
                        .collect::<Vec<_>>()
                        .join(" | ")
                } else {
                    "string | { [string]: any }".to_owned()
                };
                self.define(info, body)
            }
        }
    }

    fn define(&mut self, info: &TypeInfo, body: String) -> String {
        self.named.entry(info.name).or_insert(body);
        info.name.to_owned()
    }
}

/// 레지스트리의 컴포넌트(+ 플러그인이 더한 Luau 확장)로 정의 파일 텍스트를 만든다.
#[must_use]
pub fn definitions(registry: &TypeRegistry, extensions: &ScriptFunctions) -> String {
    let mut generator = Gen {
        named: BTreeMap::new(),
    };
    let mut components = Vec::new();
    for registration in registry.iter() {
        let info = registration.info();
        let ty = generator.ty(info);
        components.push((info.name, ty, info.docs));
    }
    let mut out = String::from(
        "-- 생성 파일: rustengine `script.types` (등록된 컴포넌트에서 자동 생성, 직접 고치지 않는다)\n\
         -- VS Code + luau-lsp: \"luau-lsp.types.definitionFiles\"에 이 파일을 넣는다.\n\n",
    );
    for (name, body) in &generator.named {
        let _ = writeln!(out, "type {name} = {body}\n");
    }
    out.push_str("--- 엔티티: 컴포넌트는 이름으로 읽고 쓴다 (없으면 nil). 그 밖의 이름은 엔티티별 스크립트 상태.\n");
    out.push_str("type Entity = {\n\t--- 표시 ID (\"3v0\")\n\tid: string,\n");
    out.push_str("\thas: (self: Entity, component: string) -> boolean,\n");
    out.push_str("\tdespawn: (self: Entity) -> (),\n");
    for (name, ty, docs) in &components {
        out.push_str(&docs_comment(docs, "\t"));
        let _ = writeln!(out, "\t{name}: {ty}?,");
    }
    out.push_str("\t[string]: any,\n}\n\n");
    out.push_str(
        "--- 스크립트 모듈 (`return Module`)\n\
         type Behavior = {\n\
         \ton_start: ((self: Entity) -> ())?,\n\
         \ton_update: ((self: Entity, dt: number) -> ())?,\n",
    );
    for (name, signature) in &extensions.callbacks {
        let _ = writeln!(out, "\t{name}: ({signature})?,");
    }
    out.push_str(
        "\t[string]: any,\n}\n\n\
         declare world: {\n\
         \t--- 이름·씬 키·ID로 찾는다\n\
         \tfind: (name: string) -> Entity?,\n\
         \t--- 컴포넌트 표로 엔티티를 만든다\n\
         \tspawn: (components: { [string]: any }) -> Entity,\n\
         \t--- 컴포넌트를 가진 엔티티 목록\n\
         \teach: (component: string) -> { Entity },\n}\n\n\
         declare input: {\n\
         \tpressed: (action: string) -> boolean,\n\
         \tjust_pressed: (action: string) -> boolean,\n\
         \taxis: (negative: string, positive: string) -> number,\n}\n\n\
         declare time: {\n\
         \telapsed: () -> number,\n\
         \tframe: () -> number,\n}\n\n\
         declare log: {\n\
         \tinfo: (...any) -> (),\n\
         \twarn: (...any) -> (),\n\
         \terror: (...any) -> (),\n}\n\n\
         --- 게임 시간으로 기다린다 (on_start·task.spawn 안에서만)\n\
         declare function wait(seconds: number?): ()\n\n\
         declare task: {\n\
         \t--- 함수를 코루틴으로 실행 (안에서 wait 가능, 엔티티가 지워지면 끝남)\n\
         \tspawn: (fn: (...any) -> (), ...any) -> (),\n\
         \twait: (seconds: number?) -> (),\n}\n",
    );
    for definition in &extensions.types {
        let _ = writeln!(out, "\n{definition}");
    }
    for (namespace, functions) in &extensions.namespaces {
        let _ = writeln!(out, "\ndeclare {namespace}: {{");
        for function in functions {
            let _ = writeln!(out, "\t{}: {},", function.name, function.signature);
        }
        out.push_str("}\n");
    }
    out
}

/// 월드의 레지스트리로 정의 파일을 쓴다. 컴포넌트 수를 돌려준다.
///
/// # Errors
/// 레지스트리가 없거나 파일을 쓸 수 없으면.
pub fn write(world: &World, path: &Path) -> Result<usize, String> {
    let registry = world
        .resource::<TypeRegistry>()
        .ok_or_else(|| "TypeRegistry가 없습니다".to_owned())?;
    let empty = ScriptFunctions::default();
    let extensions = world.resource::<ScriptFunctions>().unwrap_or(&empty);
    let text = definitions(registry, extensions);
    engine_platform::fs::write_output_file(path, text.as_bytes()).map_err(|e| e.to_string())?;
    tracing::info!(path = %path.display(), components = registry.len(), "Luau 타입 정의를 썼습니다");
    Ok(registry.len())
}

/// 컴파일만 해 본다 (문법 오류 찾기, 실행하지 않음).
///
/// # Errors
/// `경로:줄: 원인`.
pub fn compile_check(path: &str, source: &str) -> Result<(), String> {
    mlua::chunk::Compiler::new()
        .compile(source)
        .map(|_| ())
        .map_err(|e| {
            let text = e.to_string();
            let text = text.trim().trim_start_matches("syntax error: ");
            format!("{path}{text}")
        })
}
