//! `live.*` 명령.

use std::path::PathBuf;

use engine_app::SystemStats;
use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;
use engine_scene::{TypeRegistry, snapshot};

use crate::{DEFAULT_SNAPSHOT, LiveState, write_snapshot};

/// 월드를 라이브 스냅샷으로 저장한다 (재시작 뒤 `--restore`로 되살림). `rengine live`가 재시작 직전에 부른다.
#[derive(Reflect, Default)]
pub struct LiveSnapshot {
    /// 저장 경로 (기본 .engine/live/snapshot.scene.ron)
    path: Option<String>,
}

impl Command for LiveSnapshot {
    const NAME: &'static str = "live.snapshot";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let path = PathBuf::from(self.path.as_deref().unwrap_or(DEFAULT_SNAPSHOT));
        let summary =
            write_snapshot(ctx.world, &path).map_err(|e| CommandError::new(codes::IO, e))?;
        Ok(json!({
            "path": path.display().to_string(),
            "entities": summary.entities,
            "unsaved_entities": summary.total - summary.entities,
            "frame": summary.frame,
        }))
    }
}

/// 라이브 코딩 상태: 이번 실행이 스냅샷에서 복원됐는지(바뀐 컴포넌트 모양), 핫패치 수, dirty-schema.
#[derive(Reflect, Default)]
pub struct LiveStatus {}

impl Command for LiveStatus {
    const NAME: &'static str = "live.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = ctx
            .world
            .resource::<LiveState>()
            .ok_or_else(|| CommandError::new(codes::UNSUPPORTED, "LivePlugin이 없습니다"))?;
        Ok(json!({
            "restored": state.restored.as_ref().map(crate::RestoreReport::to_json),
            "hotpatch": {
                "compiled": cfg!(feature = "hotpatch"),
                "connected": state.connected,
                "patches": state.patches,
                "dirty_schema": state.dirty_schema,
            },
            "frame": ctx.frame(),
        }))
    }
}

/// 라이브 코딩 점검: 핫패치 가능 여부, 핫패치가 안 되는 시스템(캡처 클로저), 재시작 때 사라질 엔티티.
#[derive(Reflect, Default)]
pub struct LiveDoctor {}

impl Command for LiveDoctor {
    const NAME: &'static str = "live.doctor";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut checks = Vec::new();
        let compiled = cfg!(feature = "hotpatch");
        let under_dx = std::env::var_os("DIOXUS_CLI_ENABLED").is_some();
        checks.push(json!({
            "check": "핫패치 (1단)",
            "ok": compiled && under_dx,
            "detail": match (compiled, under_dx) {
                (true, true) => "dx 개발 서버에서 실행 중 — 함수 본문 수정이 바로 반영됩니다".to_owned(),
                (true, false) => "hotpatch로 빌드됐지만 dx 밖에서 실행 중: `dx serve --hot-patch -p <패키지> --features hotpatch`".to_owned(),
                (false, _) => "이 빌드에는 hotpatch feature가 없습니다 — 2단(rengine live 재시작)만 가능".to_owned(),
            },
        }));
        let cold: Vec<&str> = ctx
            .world
            .resource::<SystemStats>()
            .map_or_else(Vec::new, |s| {
                s.systems
                    .iter()
                    .filter(|t| !t.hot_patchable)
                    .map(|t| t.name)
                    .collect()
            });
        checks.push(json!({
            "check": "핫패치 대상 시스템",
            "ok": cold.is_empty(),
            "detail": if cold.is_empty() {
                "모든 시스템이 함수 아이템 (패치 가능)".to_owned()
            } else {
                format!("값을 캡처한 클로저 시스템은 핫패치가 조용히 무시됩니다 → fn으로 바꾸세요: {}", cold.join(", "))
            },
        }));
        let saved = ctx
            .world
            .resource::<TypeRegistry>()
            .map_or(0, |r| snapshot(ctx.world, r).entities.len());
        let total = ctx.world.entity_count();
        checks.push(json!({
            "check": "재시작 때 유지되는 엔티티",
            "ok": saved == total,
            "detail": format!(
                "{saved}/{total}개 유지. 나머지 {}개는 등록된 컴포넌트가 없어 재시작 때 사라집니다 (상태는 register_component한 컴포넌트에 두세요)",
                total - saved
            ),
        }));
        let scripted = ctx
            .world
            .resource::<TypeRegistry>()
            .map_or(0, |r| crate::scripted_entities(ctx.world, r));
        if scripted > 0 {
            checks.push(json!({
                "check": "Luau 스크립트 상태",
                "ok": false,
                "detail": crate::script_state_warning(scripted),
            }));
        }
        if let Some(dirty) = ctx
            .world
            .resource::<LiveState>()
            .and_then(|s| s.dirty_schema.clone())
        {
            checks.push(json!({
                "check": "dirty-schema",
                "ok": false,
                "detail": format!("핫패치가 컴포넌트 모양을 바꿨습니다 ({}) — 재시작 전까지 씬 저장이 막힙니다", dirty.join("; ")),
            }));
        }
        Ok(json!({ "checks": checks }))
    }
}
