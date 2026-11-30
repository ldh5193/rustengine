//! 라이브 코딩 (설계 §4.8): 게임을 끄지 않고 코드 수정을 반영한다.
//!
//! | 단계 | 언제 | 어떻게 | UE 대응 |
//! |---|---|---|---|
//! | **2단: 스냅샷 재시작** | 컴포넌트 모양·시스템 시그니처·엔진 크레이트가 바뀜 | 월드를 RON으로 저장 → 새 실행 파일 시작 → **필드 이름으로** 복원 (새 필드는 기본값, 없어진 필드는 버리고 보고) | Live Coding의 Object Reinstancing을 메모리 수술 대신 데이터 변환으로 |
//! | **1단: 핫패치** (`hotpatch` feature + `dx serve --hot-patch`) | 게임 크레이트의 함수 본문만 바뀜 | subsecond 점프 테이블로 시스템 함수 교체 (프로세스 유지) | Live Coding (Live++) |
//!
//! 2단은 `rengine live <패키지>`가 몰아 준다: 소스 저장 → 게임이 도는 동안 빌드 → `live.snapshot` →
//! 종료 → 새 실행 파일을 `--restore`로 시작. 1단은 dx가 패치를 보내면 **프레임 경계**에서 적용하고,
//! 패치가 컴포넌트 모양을 바꿨으면(dirty-schema) 씬 저장을 막고 재시작을 안내한다.
//!
//! 규칙: 게임 상태는 **등록된 컴포넌트**에 둔다. 리소스·`static`·클로저 캡처에 둔 상태는 재시작 때 사라진다
//! (`live.doctor`가 등록된 컴포넌트가 없는 엔티티를 알려 준다).

mod commands;
#[cfg(feature = "hotpatch")]
mod hotpatch;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::World;
use engine_reflect::{TypeInfo, TypeKind, VariantKind};
use engine_scene::{SceneDoc, TypeRegistry, clear_scene_entities, snapshot, spawn_expanded};
use engine_time::Time;
use serde_json::{Value as Json, json};

pub use commands::{LiveDoctor, LiveSnapshot, LiveStatus as LiveStatusCommand};

/// 스냅샷 기본 경로.
pub const DEFAULT_SNAPSHOT: &str = ".engine/live/snapshot.scene.ron";

/// 컴포넌트 이름 → 필드 이름 목록 (스냅샷에 함께 저장해 재시작 뒤 무엇이 바뀌었는지 보고한다).
pub type SchemaFields = BTreeMap<String, Vec<String>>;

/// 타입의 필드(enum은 변형) 이름.
#[must_use]
pub fn fields_of(info: &TypeInfo) -> Vec<String> {
    match info.kind {
        TypeKind::Struct(fields) | TypeKind::TupleStruct(fields) => {
            fields.iter().map(|f| f.name.to_owned()).collect()
        }
        TypeKind::Enum(variants) => variants
            .iter()
            .map(|v| match v.kind {
                VariantKind::Unit => v.name.to_owned(),
                VariantKind::Tuple(f) | VariantKind::Struct(f) => format!(
                    "{}({})",
                    v.name,
                    f.iter().map(|f| f.name).collect::<Vec<_>>().join(",")
                ),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 타입 모양 전체를 따라간 서명 (핫패치 dirty-schema 비교용): 중첩 구조체 필드, enum 변형 필드, 리스트·옵션의
/// 안쪽까지 한 줄에 경로 하나 (`stats.max: f32`, `state.Attack.power: u32`). 필드 이름만 같고 안쪽 타입이 바뀐 것도 잡는다.
///
/// `resolve`는 중첩 타입 정보 함수를 부르는 방법이다 — 핫패치 뒤에는 점프 테이블의 새 버전을 부르도록 바꿔 끼운다.
#[must_use]
pub fn deep_signature(
    info: &TypeInfo,
    resolve: &dyn Fn(fn() -> TypeInfo) -> TypeInfo,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    signature_into(info, "", resolve, &mut stack, &mut out);
    out
}

/// 재귀 타입(`Option<Box<Self>>` 등)에서 끝나도록 지금 따라가는 타입 경로를 `stack`에 둔다.
fn signature_into(
    info: &TypeInfo,
    path: &str,
    resolve: &dyn Fn(fn() -> TypeInfo) -> TypeInfo,
    stack: &mut Vec<&'static str>,
    out: &mut Vec<String>,
) {
    const MAX_DEPTH: usize = 32;
    if stack.contains(&info.type_path) || stack.len() >= MAX_DEPTH {
        out.push(format!("{path}: {} (재귀)", info.type_path));
        return;
    }
    stack.push(info.type_path);
    let join = |name: &str| {
        if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}.{name}")
        }
    };
    let mut fields_into =
        |prefix: &str, fields: &'static [engine_reflect::FieldInfo], out: &mut Vec<String>| {
            for field in fields {
                let field_path = if prefix.is_empty() {
                    join(field.name)
                } else {
                    join(&format!("{prefix}.{}", field.name))
                };
                out.push(format!("{field_path}: {}", field.type_name));
                let nested = resolve(field.type_info);
                signature_into(&nested, &field_path, resolve, stack, out);
            }
        };
    match info.kind {
        TypeKind::Struct(fields) | TypeKind::TupleStruct(fields) => fields_into("", fields, out),
        TypeKind::Enum(variants) => {
            for variant in variants {
                match variant.kind {
                    VariantKind::Unit => out.push(format!("{}: 변형", join(variant.name))),
                    VariantKind::Tuple(fields) | VariantKind::Struct(fields) => {
                        out.push(format!("{}: 변형", join(variant.name)));
                        fields_into(variant.name, fields, out);
                    }
                }
            }
        }
        TypeKind::List(item) => {
            let nested = resolve(item);
            out.push(format!("{}: {}", join("[]"), nested.key()));
            signature_into(&nested, &join("[]"), resolve, stack, out);
        }
        TypeKind::Option(some) => {
            let nested = resolve(some);
            out.push(format!("{}: {}", join("?"), nested.key()));
            signature_into(&nested, &join("?"), resolve, stack, out);
        }
        TypeKind::Unit | TypeKind::Primitive => {}
    }
    stack.pop();
}

/// 레지스트리의 현재 모양.
#[must_use]
pub fn schema_fields(registry: &TypeRegistry) -> SchemaFields {
    registry
        .iter()
        .map(|r| (r.name().to_owned(), fields_of(r.info())))
        .collect()
}

/// 두 모양의 차이를 사람이 읽는 문장으로 ("Player: 필드 추가 shield (기본값)").
#[must_use]
pub fn schema_changes(before: &SchemaFields, after: &SchemaFields) -> Vec<String> {
    let mut changes = Vec::new();
    for (name, fields) in after {
        match before.get(name) {
            None => changes.push(format!("{name}: 새 컴포넌트")),
            Some(old) => {
                let added: Vec<&str> = fields
                    .iter()
                    .filter(|f| !old.contains(f))
                    .map(String::as_str)
                    .collect();
                let removed: Vec<&str> = old
                    .iter()
                    .filter(|f| !fields.contains(f))
                    .map(String::as_str)
                    .collect();
                if !added.is_empty() {
                    changes.push(format!("{name}: 필드 추가 {} (기본값)", added.join(", ")));
                }
                if !removed.is_empty() {
                    changes.push(format!(
                        "{name}: 필드 삭제 {} (값 버림)",
                        removed.join(", ")
                    ));
                }
            }
        }
    }
    for name in before.keys().filter(|n| !after.contains_key(*n)) {
        changes.push(format!("{name}: 컴포넌트 삭제 (값 버림)"));
    }
    changes
}

/// Luau `Script` 컴포넌트가 붙은 엔티티 수 (스크립트 기능이 없으면 0).
#[must_use]
pub fn scripted_entities(world: &World, registry: &TypeRegistry) -> usize {
    registry.get("Script").map_or(0, |script| {
        world
            .iter_entities()
            .filter(|&e| script.present(world, e))
            .count()
    })
}

/// 스크립트 엔티티가 재시작에서 잃는 것 (복원 경고·`live.doctor`).
fn script_state_warning(count: usize) -> String {
    format!(
        "스크립트가 붙은 엔티티 {count}개: 컴포넌트는 복원되지만 Luau 엔티티별 상태(self.x)·대기 중인 wait/task.spawn은 \
         저장되지 않아 on_start부터 다시 실행됩니다 (유지할 상태는 등록된 컴포넌트에 두세요)"
    )
}

fn meta_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".meta.json");
    PathBuf::from(name)
}

/// 스냅샷 결과.
#[derive(Debug, Clone)]
pub struct SnapshotSummary {
    /// 저장한 엔티티 수.
    pub entities: usize,
    /// 월드 전체 엔티티 수 (차이 = 등록된 컴포넌트가 없어 저장되지 않은 엔티티).
    pub total: usize,
    /// 프레임.
    pub frame: u64,
}

/// 월드를 스냅샷 파일로 쓴다 (씬 RON + 옆의 `.meta.json`: 프레임·일시정지·컴포넌트 모양).
///
/// # Errors
/// 레지스트리가 없거나 파일을 쓸 수 없으면.
pub fn write_snapshot(world: &World, path: &Path) -> Result<SnapshotSummary, String> {
    let registry = world
        .resource::<TypeRegistry>()
        .ok_or_else(|| "TypeRegistry가 없습니다".to_owned())?;
    let doc = snapshot(world, registry);
    let time = world.resource::<Time>();
    let summary = SnapshotSummary {
        entities: doc.entities.len(),
        total: world.entity_count(),
        frame: time.map_or(0, Time::frame),
    };
    let meta = json!({
        "format": 1,
        "frame": summary.frame,
        "paused": time.is_some_and(Time::is_paused),
        "pid": std::process::id(),
        "unix_ms": engine_platform::clock::unix_millis(),
        "schema": schema_fields(registry),
    });
    engine_platform::fs::write_output_file(path, doc.to_ron().as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta_text = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
    engine_platform::fs::write_output_file(&meta_path(path), &meta_text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    tracing::info!(target: "live", path = %path.display(), entities = summary.entities, frame = summary.frame, "라이브 스냅샷");
    Ok(summary)
}

/// 복원 결과 (`live.status`가 보여 준다).
#[derive(Debug, Clone, Default)]
pub struct RestoreReport {
    /// 스냅샷 경로.
    pub from: String,
    /// 되살린 엔티티 수.
    pub entities: usize,
    /// 복원 전에 지운 엔티티 수 (시작 시스템이 새로 만든 씬).
    pub cleared: usize,
    /// 스냅샷을 찍은 프레임.
    pub snapshot_frame: u64,
    /// 컴포넌트 모양 변화.
    pub changes: Vec<String>,
    /// 경고 (모르는 필드·컴포넌트를 버림 등).
    pub warnings: Vec<String>,
}

impl RestoreReport {
    /// JSON 모양.
    #[must_use]
    pub fn to_json(&self) -> Json {
        json!({
            "from": self.from,
            "entities": self.entities,
            "cleared": self.cleared,
            "snapshot_frame": self.snapshot_frame,
            "changes": self.changes,
            "warnings": self.warnings,
        })
    }
}

/// 스냅샷으로 월드를 되살린다: 씬 대상 엔티티를 지우고 스냅샷의 엔티티를 만든다 (필드 이름 매칭).
///
/// # Errors
/// 파일을 읽을 수 없거나 씬이 잘못됐으면.
pub fn restore_snapshot(world: &mut World, path: &Path) -> Result<RestoreReport, String> {
    let text =
        engine_platform::fs::read_text(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc = SceneDoc::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    // 프리팹 인스턴스는 지금의 프리팹 파일로 펼친다 (프리팹을 고치고 재시작하면 모든 인스턴스에 반영).
    let expanded = engine_scene::prefab::expand_in_world(world, &doc)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta: Json = engine_platform::fs::read_text(&meta_path(path))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Json::Null);
    let before: SchemaFields = serde_json::from_value(meta["schema"].clone()).unwrap_or_default();
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or_else(|| "TypeRegistry가 없습니다".to_owned())?;
    let after = schema_fields(&registry);
    let cleared = clear_scene_entities(world, &registry);
    let result = spawn_expanded(world, &registry, &expanded);
    let scripted = scripted_entities(world, &registry);
    world.insert_resource(registry);
    let mut loaded = result.map_err(|e| format!("{}: {e}", path.display()))?;
    if scripted > 0 {
        loaded.warnings.push(script_state_warning(scripted));
    }
    if let Some(time) = world.resource_mut::<Time>() {
        time.set_paused(meta["paused"].as_bool().unwrap_or(false));
    }
    let report = RestoreReport {
        from: path.display().to_string(),
        entities: loaded.entities.len(),
        cleared,
        snapshot_frame: meta["frame"].as_u64().unwrap_or(0),
        changes: if before.is_empty() {
            Vec::new()
        } else {
            schema_changes(&before, &after)
        },
        warnings: loaded.warnings,
    };
    tracing::info!(
        target: "live",
        from = report.from,
        entities = report.entities,
        changes = report.changes.len(),
        "라이브 재시작 복원: {}",
        if report.changes.is_empty() {
            "컴포넌트 모양 그대로".to_owned()
        } else {
            report.changes.join("; ")
        }
    );
    Ok(report)
}

/// 라이브 코딩 상태 리소스.
#[derive(Debug, Default)]
pub struct LiveState {
    /// 이번 실행이 스냅샷에서 복원됐으면 그 결과.
    pub restored: Option<RestoreReport>,
    /// 적용한 핫패치 수.
    pub patches: u32,
    /// 핫패치가 컴포넌트 모양을 바꿔 재시작이 필요하면 그 내용 (씬 저장도 막힘).
    pub dirty_schema: Option<Vec<String>>,
    /// dx 개발 서버에 연결됐는지.
    pub connected: bool,
}

/// 첫 프레임에 복원할 스냅샷 (경로, 복원 뒤 지울지).
struct PendingRestore(PathBuf, bool);

/// 라이브 코딩 기능: `live.*` 명령, `--restore` 복원, (hotpatch) dx 패치 수신.
#[derive(Debug, Clone, Copy, Default)]
pub struct LivePlugin;

impl Plugin for LivePlugin {
    fn build(&self, app: &mut App) {
        let args = app
            .world()
            .resource::<AppArgs>()
            .cloned()
            .unwrap_or_default();
        app.insert_resource(LiveState::default())
            .register_command::<LiveSnapshot>()
            .register_command::<LiveStatusCommand>()
            .register_command::<LiveDoctor>()
            .add_systems(Stage::Commands, restore_pending);
        if let Some(path) = args.restore {
            app.insert_resource(PendingRestore(path, false));
        }
        #[cfg(feature = "hotpatch")]
        hotpatch::install(app);
    }
}

/// 첫 프레임(시작 시스템이 씬을 만든 뒤)에 스냅샷으로 바꾼다.
fn restore_pending(world: &mut World) {
    let Some(PendingRestore(path, delete)) = world.remove_resource::<PendingRestore>() else {
        return;
    };
    match restore_snapshot(world, &path) {
        Ok(report) => {
            if delete {
                let _ = engine_platform::fs::remove_file(&path);
                let _ = engine_platform::fs::remove_file(&meta_path(&path));
            }
            if let Some(state) = world.resource_mut::<LiveState>() {
                state.restored = Some(report);
            }
        }
        Err(error) => {
            tracing::error!(target: "live", %error, "라이브 스냅샷 복원 실패 — 처음 상태로 시작합니다");
        }
    }
}

#[cfg(test)]
mod tests;
