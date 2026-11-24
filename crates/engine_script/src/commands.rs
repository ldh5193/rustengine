//! `script.*` 명령: 사람(콘솔)·AI(MCP)가 같은 방식으로 스크립트를 확인하고 다룬다.

use engine_asset::{AssetId, AssetServer};
use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use crate::ScriptRuntime;

fn runtime_missing() -> CommandError {
    CommandError::new(codes::UNSUPPORTED, "스크립트 기능이 없습니다")
        .hint("ScriptPlugin(또는 engine의 `script` feature)을 켜세요")
}

/// 불러온 스크립트 목록과 상태 (버전 = 리로드 횟수 + 1, 오류가 있으면 그 내용).
#[derive(Reflect, Default)]
pub struct ScriptList {}

impl Command for ScriptList {
    const NAME: &'static str = "script.list";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let runtime = ctx
            .world
            .resource::<ScriptRuntime>()
            .ok_or_else(runtime_missing)?;
        let scripts: Vec<Json> = runtime
            .modules()
            .map(|(_, path, version, error)| {
                json!({
                    "path": path,
                    "version": version,
                    "status": if error.is_some() { "error" } else { "ok" },
                    "error": error,
                })
            })
            .collect();
        Ok(json!({ "scripts": scripts, "frame": ctx.frame() }))
    }
}

/// 불러온 스크립트를 모두 파일에서 다시 불러온다 (파일 감시가 꺼진 헤드리스 실행에서 쓴다). 엔티티별 상태는 유지.
#[derive(Reflect, Default)]
pub struct ScriptReload {}

impl Command for ScriptReload {
    const NAME: &'static str = "script.reload";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut runtime = ctx
            .world
            .remove_resource::<ScriptRuntime>()
            .ok_or_else(runtime_missing)?;
        let count = runtime.reload_all(ctx.world);
        let errors: Vec<Json> = runtime
            .modules()
            .filter_map(|(_, path, _, error)| error.map(|e| json!({ "path": path, "error": e })))
            .collect();
        ctx.world.insert_resource(runtime);
        Ok(json!({ "reloaded": count, "errors": errors, "frame": ctx.frame() }))
    }
}

/// 에셋 폴더의 모든 `.luau`를 컴파일해 문법 오류를 찾는다 (실행하지 않음). 타입 검사는 luau-lsp + `script.types`.
#[derive(Reflect, Default)]
pub struct ScriptCheck {}

impl Command for ScriptCheck {
    const NAME: &'static str = "script.check";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let server = ctx
            .world
            .resource_mut::<AssetServer>()
            .ok_or_else(|| CommandError::new(codes::UNSUPPORTED, "에셋 서버가 없습니다"))?;
        let scripts: Vec<(AssetId, String)> = server
            .index()
            .iter()
            .filter(|e| e.importer == "script")
            .map(|e| (AssetId::from_uid(&e.uid), e.path.clone()))
            .collect();
        let mut errors = Vec::new();
        for (id, path) in &scripts {
            let text = server.read_text(*id);
            if let Err(message) = text.and_then(|t| crate::types::compile_check(path, &t)) {
                errors.push(json!({ "path": path, "error": message }));
            }
        }
        Ok(json!({ "checked": scripts.len(), "errors": errors }))
    }
}

/// 실행 중인 게임에서 Luau 코드를 실행하고 마지막 `return` 값을 돌려준다. 스크립트와 같은 API(world, input, time, log).
///
/// 예: `return world.find("Player").Player.coins`, `world.find("Ghost").Sprite.color.a = 1`
#[derive(Reflect, Default)]
pub struct ScriptEval {
    /// Luau 코드
    code: String,
}

impl Command for ScriptEval {
    const NAME: &'static str = "script.eval";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut runtime = ctx
            .world
            .remove_resource::<ScriptRuntime>()
            .ok_or_else(runtime_missing)?;
        let result = runtime.eval(ctx.world, &self.code);
        ctx.world.insert_resource(runtime);
        let value = result.map_err(|message| {
            CommandError::new("SCRIPT_ERROR", message)
                .hint("줄 번호는 eval:<줄>. 엔티티는 world.find(\"이름\"), 컴포넌트는 .Transform처럼 읽는다")
        })?;
        Ok(json!({ "result": value, "frame": ctx.frame() }))
    }
}

/// 등록된 컴포넌트로 Luau 타입 정의 파일(`.d.luau`, luau-lsp 정의 형식)을 쓴다. 에디터 자동완성·`--!strict` 검사에 쓴다.
#[derive(Reflect, Default)]
pub struct ScriptTypes {
    /// 쓸 경로 (기본 .engine/engine.d.luau)
    path: Option<String>,
}

impl Command for ScriptTypes {
    const NAME: &'static str = "script.types";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let path = self
            .path
            .unwrap_or_else(|| ".engine/engine.d.luau".to_owned());
        let count = crate::types::write(ctx.world, std::path::Path::new(&path))
            .map_err(|e| CommandError::new(codes::IO, e))?;
        Ok(json!({ "path": path, "components": count }))
    }
}

/// Luau 비헤이비어 스크립트를 Rust로 승격하기 위한 골격을 만든다: 상태 컴포넌트(`self.x` → 필드), 쓰는·읽는 컴포넌트로 만든
/// `Query`, 등록 줄, Luau 원본(주석). 본문은 사람·AI가 옮기고, 같은 동작인지는 `engine_test::port_difftest`로 확인한다.
#[derive(Reflect, Default)]
pub struct PortSkeleton {
    /// 스크립트 경로 (예: scripts/chaser.luau)
    script: String,
    /// 생성한 코드를 쓸 파일 (없으면 결과에만)
    out: Option<String>,
}

impl Command for PortSkeleton {
    const NAME: &'static str = "port.skeleton";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let source = ctx
            .world
            .resource_mut::<engine_asset::AssetServer>()
            .and_then(|server| {
                let id = server.resolve(&engine_asset::AssetRef::path(self.script.as_str()))?;
                server.read_text(id).ok()
            })
            .ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_ARGS,
                    format!("스크립트를 읽을 수 없습니다: {}", self.script),
                )
                .hint("assets 폴더 기준 경로 (예: scripts/chaser.luau). 목록은 script.list")
            })?;
        let registry = ctx
            .world
            .resource::<engine_scene::TypeRegistry>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "TypeRegistry가 없습니다"))?;
        let skeleton = crate::port::skeleton(&self.script, &source, registry);
        if let Some(out) = &self.out {
            engine_platform::fs::write_output_file(
                std::path::Path::new(out),
                skeleton.rust.as_bytes(),
            )
            .map_err(|e| CommandError::new(codes::IO, format!("{out}: {e}")))?;
        }
        Ok(json!({
            "script": self.script,
            "writes": skeleton.writes,
            "reads": skeleton.reads,
            "state": skeleton.state,
            "notes": skeleton.notes,
            "out": self.out,
            "rust": skeleton.rust,
        }))
    }
}
