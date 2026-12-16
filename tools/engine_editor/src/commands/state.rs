//! 상태 명령: 에디터 상태 보기, 선택, 패널 크기, 카메라.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::World;
use engine_reflect::{Reflect, ron};

use super::{missing, run_action};
use crate::EditorState;
use crate::actions::{Action, apply_now, display_name};
use crate::doc::{EditorDoc, History};
use crate::play::PlaySession;
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, ViewMode};

/// 엔티티의 프리팹 정보 (프리팹에서 오지 않았으면 `null`).
fn prefab_json(doc: &EditorDoc, key: &str) -> Json {
    let Some(link) = doc.link(key) else {
        return Json::Null;
    };
    let source = doc
        .raw_entity(&link.instance)
        .and_then(|e| e.prefab.as_ref())
        .map(|p| p.source.path.clone());
    json!({
        "instance": link.instance,
        "local": link.local,
        "source": source,
    })
}

/// 에디터 상태 JSON.
pub(super) fn state_json(world: &World) -> Json {
    let doc = world.resource::<EditorDoc>();
    let state = world.resource::<EditorState>();
    let (undo, redo) = world.resource::<History>().map_or_default(|h| {
        let (u, r) = h.labels();
        (
            u.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            r.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        )
    });
    let entities: Vec<Json> = doc.map_or_default(|d| {
        d.shown()
            .entities
            .iter()
            .map(|e| {
                let mut row = json!({
                    "key": e.key,
                    "name": display_name(e),
                    "parent": e.parent,
                    "components": e.components.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
                });
                let prefab = prefab_json(d, &e.key);
                if !prefab.is_null() {
                    row["prefab"] = prefab;
                }
                row
            })
            .collect()
    });
    let play = world.resource::<PlaySession>();
    let packaging = world.resource::<crate::packaging::Packaging>();
    json!({
        "path": doc.and_then(|d| d.path.as_ref()).map(|p| p.display().to_string()),
        "game": world.resource::<crate::Project>().and_then(|p| p.game.clone()),
        "dirty": doc.is_some_and(EditorDoc::dirty),
        "selected": state.and_then(|s| s.selected.clone()),
        "selection": state.map(EditorState::selection),
        "layout": state.map(|s| json!({"left": s.layout.left, "right": s.layout.right, "bottom": s.layout.bottom})),
        "snap": state.map(|s| json!({
            "always": s.snap.always, "grid": s.snap.grid, "move_2d": s.snap.move_2d,
            "move_3d": s.snap.move_3d, "angle": s.snap.angle, "scale": s.snap.scale,
        })),
        "settings": state.map(|s| json!({
            "external_editor": s.settings.external_editor, "ui_scale": s.settings.ui_scale,
            "autosave_secs": s.settings.autosave_secs,
        })),
        "clipboard": state.map(|s| s.clipboard.iter().map(|e| e.key.clone()).collect::<Vec<_>>()),
        "dialog": state.and_then(|s| s.dialog.as_ref()).map(|d| format!("{d:?}")),
        "code": super::tools::code_json(world),
        "entities": entities,
        "undo": undo,
        "redo": redo,
        "schema": world.resource::<EditorSchema>().map(|s| s.source.clone()),
        "mode": world.resource::<EditorCamera>().map(|c| if c.mode == ViewMode::ThreeD { "3d" } else { "2d" }),
        "play": play.map(|p| format!("{:?}", p.state)),
        "reloading": play.is_some_and(|p| p.reloading),
        "gizmo": state.map(|s| json!({
            "mode": format!("{:?}", s.gizmo).to_lowercase(), "space": s.gizmo_space.name(),
        })),
        "helpers": state.map(|s| s.helpers.name()),
        "problems": world.resource::<crate::problems::Problems>().map(|p| p.list.len()),
        "packaging": packaging.is_some_and(|p| p.running),
        "package_ok": packaging.and_then(|p| p.last_ok),
        "prefab_error": doc.and_then(|d| d.view_error.clone()),
        "log": state.map(|s| s.log.iter().rev().take(10).rev().cloned().collect::<Vec<_>>()),
    })
}

/// 에디터 상태: 게임 패키지, 연 파일, 바뀜 여부, 선택, 엔티티 목록(프리팹은 펼친 모양), Undo/Redo 목록, Play 상태, 최근 로그.
#[derive(Reflect, Default)]
pub struct EditorStateCommand {
    /// 이 엔티티의 컴포넌트 값(채운 값, RON)도 돌려준다
    entity: Option<String>,
}

impl Command for EditorStateCommand {
    const NAME: &'static str = "editor.state";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut out = state_json(ctx.world);
        if let Some(key) = self.entity {
            let doc = ctx
                .world
                .resource::<EditorDoc>()
                .ok_or_else(|| missing("EditorDoc"))?;
            let schema = EditorSchema::of(ctx.world);
            let entity = doc.entity(&key).ok_or_else(|| {
                CommandError::new(
                    codes::ENTITY_NOT_FOUND,
                    format!("엔티티 `{key}`가 문서에 없습니다"),
                )
            })?;
            let components: serde_json::Map<String, Json> = entity
                .components
                .iter()
                .map(|(n, v)| (n.clone(), json!(ron::to_string(&schema.filled(n, v)))))
                .collect();
            out["components"] = Json::Object(components);
            let mut prefab = prefab_json(doc, &key);
            if !prefab.is_null() {
                let overridden: Vec<&str> = entity
                    .components
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .filter(|n| doc.is_overridden(&key, n))
                    .collect();
                prefab["overridden"] = json!(overridden);
                prefab["removed"] = json!(doc.removed_components(&key));
                out["prefab"] = prefab;
            }
        }
        Ok(out)
    }
}

/// 엔티티를 고른다 (인스펙터·기즈모 대상). 키를 비우면 해제.
#[derive(Reflect, Default)]
pub struct EditorSelect {
    /// 엔티티 키 (없고 `keys`도 없으면 선택 해제)
    key: Option<String>,
    /// 여럿 선택 (첫 키가 주 선택 — 인스펙터·기즈모 기준)
    keys: Option<Vec<String>>,
    /// `true`면 지금 선택에 `key`를 넣거나 뺀다 (Ctrl+클릭)
    toggle: Option<bool>,
}

impl Command for EditorSelect {
    const NAME: &'static str = "editor.select";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let all: Vec<&String> = self.key.iter().chain(self.keys.iter().flatten()).collect();
        if let Some(key) = all.iter().find(|k| {
            ctx.world
                .resource::<EditorDoc>()
                .is_some_and(|d| d.entity(k).is_none())
        }) {
            return Err(CommandError::new(
                codes::ENTITY_NOT_FOUND,
                format!("엔티티 `{key}`가 없습니다"),
            ));
        }
        let action = match (self.keys, self.key, self.toggle.unwrap_or(false)) {
            (Some(keys), _, _) => Action::SelectMany(keys),
            (None, Some(key), true) => Action::ToggleSelect(key),
            (None, key, _) => Action::Select(key),
        };
        run_action(ctx, action)
    }
}

/// 에디터 패널 크기를 바꾸고 저장한다 (준 것만). 지금 크기는 `editor_state`의 `layout`.
#[derive(Reflect, Default)]
pub struct EditorLayout {
    /// 왼쪽 계층 패널 너비 (포인트)
    left: Option<f32>,
    /// 오른쪽 인스펙터 너비
    right: Option<f32>,
    /// 아래 에셋·로그 패널 높이
    bottom: Option<f32>,
}

impl Command for EditorLayout {
    const NAME: &'static str = "editor.layout";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut layout = ctx
            .world
            .resource::<EditorState>()
            .map_or_default(|s| s.layout);
        let clamp = |v: f32| v.clamp(80.0, 2000.0);
        if let Some(v) = self.left {
            layout.left = clamp(v);
        }
        if let Some(v) = self.right {
            layout.right = clamp(v);
        }
        if let Some(v) = self.bottom {
            layout.bottom = clamp(v);
        }
        run_action(ctx, Action::SetLayout(layout))
    }
}

/// 에디터 카메라: 보기 방식(2d/3d), 2D 가운데·배율, 3D 중심·거리·각, 또는 선택한 엔티티로 맞추기.
#[derive(Reflect, Default)]
pub struct EditorView {
    /// "2d" 또는 "3d"
    mode: Option<String>,
    /// 선택한 엔티티로 맞춘다
    frame: Option<bool>,
    /// 2D 가운데 x / 3D 중심 x
    x: Option<f64>,
    /// 2D 가운데 y / 3D 중심 y
    y: Option<f64>,
    /// 3D 중심 z
    z: Option<f64>,
    /// 2D 확대 배율
    zoom: Option<f32>,
    /// 3D 거리 (m)
    distance: Option<f32>,
    /// 3D 수평 각 (도)
    yaw: Option<f32>,
    /// 3D 위아래 각 (도)
    pitch: Option<f32>,
}

impl Command for EditorView {
    const NAME: &'static str = "editor.view";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if let Some(mode) = &self.mode {
            let mode = match mode.as_str() {
                "2d" => ViewMode::TwoD,
                "3d" => ViewMode::ThreeD,
                other => {
                    return Err(CommandError::new(
                        codes::INVALID_ARGS,
                        format!("mode는 2d/3d: {other}"),
                    ));
                }
            };
            apply_now(ctx.world, Action::SetMode(mode));
        }
        if self.frame.unwrap_or(false) {
            apply_now(ctx.world, Action::FrameSelected);
        }
        let camera = ctx
            .world
            .resource_mut::<EditorCamera>()
            .ok_or_else(|| missing("EditorCamera"))?;
        match camera.mode {
            ViewMode::TwoD => {
                camera.center.x = self.x.unwrap_or(camera.center.x);
                camera.center.y = self.y.unwrap_or(camera.center.y);
                camera.zoom = self.zoom.unwrap_or(camera.zoom);
            }
            ViewMode::ThreeD => {
                camera.target.x = self.x.unwrap_or(camera.target.x);
                camera.target.y = self.y.unwrap_or(camera.target.y);
                camera.target.z = self.z.unwrap_or(camera.target.z);
                camera.distance = self.distance.unwrap_or(camera.distance);
                camera.yaw = self.yaw.map_or(camera.yaw, f32::to_radians);
                camera.pitch = self.pitch.map_or(camera.pitch, f32::to_radians);
            }
        }
        Ok(json!({
            "mode": if camera.mode == ViewMode::ThreeD { "3d" } else { "2d" },
            "center": [camera.center.x, camera.center.y],
            "zoom": camera.zoom,
            "target": [camera.target.x, camera.target.y, camera.target.z],
            "distance": camera.distance,
            "yaw": camera.yaw.to_degrees(),
            "pitch": camera.pitch.to_degrees(),
        }))
    }
}
