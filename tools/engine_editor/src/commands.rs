//! `editor.*` 명령: UI와 같은 [`Action`] 경로로 편집한다.

use engine_app::App;
use engine_command::{
    Access, Command, CommandAppExt, CommandContext, CommandError, Json, codes, json,
};
use engine_ecs::World;
use engine_reflect::{Reflect, ron};
use glam::DVec3;

use crate::actions::{Action, apply_now, display_name};
use crate::doc::{EditOp, EditorDoc, History};
use crate::play::PlaySession;
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, ViewMode};
use crate::{EditorState, assets_panel};

/// 명령들을 등록한다.
pub fn register(app: &mut App) {
    app.register_command::<EditorStateCommand>()
        .register_command::<EditorOpen>()
        .register_command::<EditorSelect>()
        .register_command::<EditorSet>()
        .register_command::<EditorCreate>()
        .register_command::<EditorDelete>()
        .register_command::<EditorDuplicate>()
        .register_command::<EditorReparent>()
        .register_command::<EditorPlace>()
        .register_command::<EditorPick>()
        .register_command::<EditorTerrain>()
        .register_command::<EditorUndo>()
        .register_command::<EditorRedo>()
        .register_command::<EditorSave>()
        .register_command::<EditorPlay>()
        .register_command::<EditorStop>()
        .register_command::<EditorView>()
        .register_command::<EditorPrefabCreate>()
        .register_command::<EditorPrefabUnpack>()
        .register_command::<EditorRevert>()
        .register_command::<EditorPrefabApply>()
        .register_command::<EditorLayout>()
        .register_command::<EditorTilePaint>()
        .register_command::<EditorTileFill>()
        .register_command::<EditorPreview>()
        .register_command::<EditorSheetClip>();
}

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

fn missing(what: &str) -> CommandError {
    CommandError::new(
        codes::UNSUPPORTED,
        format!("{what}가 없습니다 (EditorPlugin?)"),
    )
}

/// 에디터 상태 JSON.
fn state_json(world: &World) -> Json {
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
    json!({
        "path": doc.and_then(|d| d.path.as_ref()).map(|p| p.display().to_string()),
        "dirty": doc.is_some_and(EditorDoc::dirty),
        "selected": state.and_then(|s| s.selected.clone()),
        "selection": state.map(EditorState::selection),
        "layout": state.map(|s| json!({"left": s.layout.left, "right": s.layout.right, "bottom": s.layout.bottom})),
        "entities": entities,
        "undo": undo,
        "redo": redo,
        "schema": world.resource::<EditorSchema>().map(|s| s.source.clone()),
        "mode": world.resource::<EditorCamera>().map(|c| if c.mode == ViewMode::ThreeD { "3d" } else { "2d" }),
        "play": play.map(|p| format!("{:?}", p.state)),
        "prefab_error": doc.and_then(|d| d.view_error.clone()),
        "log": state.map(|s| s.log.iter().rev().take(10).rev().cloned().collect::<Vec<_>>()),
    })
}

/// 문서의 타일맵 칸을 칠한다 (Undo 한 칸). `tile`을 빼면 지운다.
#[derive(Reflect, Default)]
pub struct EditorTilePaint {
    /// 타일맵 엔티티 키
    key: String,
    /// 칸 목록 `[[x, y], ..]` (왼쪽 위부터)
    cells: Vec<Vec<u32>>,
    /// 범례 글자 하나
    tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    layer: Option<String>,
}

impl Command for EditorTilePaint {
    const NAME: &'static str = "editor.tile_paint";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let schema = ctx
            .world
            .resource::<EditorSchema>()
            .cloned()
            .unwrap_or_default();
        let doc = ctx
            .world
            .resource::<EditorDoc>()
            .ok_or_else(|| missing("EditorDoc"))?;
        let stored = doc.component(&self.key, "Tilemap").ok_or_else(|| {
            CommandError::new(
                codes::COMPONENT_MISSING,
                format!("`{}`에 Tilemap이 없습니다", self.key),
            )
        })?;
        let map = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored))
            .map_err(|e| CommandError::new(codes::INVALID_VALUE, e.to_string()))?;
        let layer = map
            .layer_index(self.layer.as_deref().unwrap_or_default())
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "층이 없습니다"))?;
        let symbol = self
            .tile
            .as_deref()
            .and_then(|t| t.chars().next())
            .unwrap_or('.');
        let cells = self
            .cells
            .iter()
            .filter_map(|c| Some((*c.first()? as usize, *c.get(1)? as usize)))
            .collect();
        run_action(
            ctx,
            Action::PaintTiles {
                key: self.key,
                layer,
                cells,
                symbol,
                gesture: None,
            },
        )
    }
}

/// 타일맵을 사각형(`mode: "rect"`, `w`×`h`) 또는 이어진 같은 글자 칸(`mode: "fill"`)으로 칠한다 (Undo 한 칸). `tile`을 빼면 지운다.
#[derive(Reflect, Default)]
pub struct EditorTileFill {
    /// 타일맵 엔티티 키
    key: String,
    /// 시작 칸 x
    x: u32,
    /// 시작 칸 y
    y: u32,
    /// `rect`(기본) 또는 `fill`
    mode: Option<String>,
    /// 사각형 너비 (칸)
    w: Option<u32>,
    /// 사각형 높이 (칸)
    h: Option<u32>,
    /// 범례 글자 하나
    tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    layer: Option<String>,
}

impl Command for EditorTileFill {
    const NAME: &'static str = "editor.tile_fill";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let schema = ctx
            .world
            .resource::<EditorSchema>()
            .cloned()
            .unwrap_or_default();
        let doc = ctx
            .world
            .resource::<EditorDoc>()
            .ok_or_else(|| missing("EditorDoc"))?;
        let stored = doc.component(&self.key, "Tilemap").ok_or_else(|| {
            CommandError::new(
                codes::COMPONENT_MISSING,
                format!("`{}`에 Tilemap이 없습니다", self.key),
            )
        })?;
        let map = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored))
            .map_err(|e| CommandError::new(codes::INVALID_VALUE, e.to_string()))?;
        let layer = map
            .layer_index(self.layer.as_deref().unwrap_or_default())
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "층이 없습니다"))?;
        let (x, y) = (self.x as usize, self.y as usize);
        let cells = match self.mode.as_deref().unwrap_or("rect") {
            "fill" => map.flood_cells(layer, x, y),
            "rect" => {
                let (w, h) = (
                    self.w.unwrap_or(1).max(1) as usize,
                    self.h.unwrap_or(1).max(1) as usize,
                );
                crate::ui::rect_cells((x, y), (x + w - 1, y + h - 1))
            }
            other => {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("mode `{other}` (rect·fill)"),
                ));
            }
        };
        let symbol = self
            .tile
            .as_deref()
            .and_then(|t| t.chars().next())
            .unwrap_or('.');
        let count = cells.len();
        let mut out = run_action(
            ctx,
            Action::PaintTiles {
                key: self.key,
                layer,
                cells,
                symbol,
                gesture: None,
            },
        )?;
        out["cells"] = json!(count);
        Ok(out)
    }
}

/// 에셋을 뷰포트 가운데에 미리 본다 (파티클 효과 재생, 시트 클립 재생, 이미지). `path`가 비면 끈다. 문서는 바뀌지 않는다.
#[derive(Reflect, Default)]
pub struct EditorPreview {
    /// 에셋 경로 (`*.particle.ron`, `*.sheet.ron`, 이미지)
    path: String,
    /// 시트 클립 이름 (기본 첫 클립)
    clip: Option<String>,
}

impl Command for EditorPreview {
    const NAME: &'static str = "editor.preview";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        crate::preview::preview_asset(ctx.world, &self.path, self.clip.as_deref());
        let entity = ctx
            .world
            .resource::<crate::preview::AssetPreview>()
            .and_then(|p| p.entity);
        Ok(json!({ "path": self.path, "entity": entity.map(|e| e.to_string()) }))
    }
}

/// 시트 파일의 클립을 만들거나 바꾸거나(`remove`면 지운다) 저장한다. 실행 중 게임·에디터는 파일 감시로 다시 읽는다.
#[derive(Reflect, Default)]
pub struct EditorSheetClip {
    /// 시트 경로 (에셋 폴더 기준, `*.sheet.ron`)
    path: String,
    /// 클립 이름
    name: String,
    /// 시트 프레임 번호들
    frames: Option<Vec<u32>>,
    /// 초당 프레임
    fps: Option<f32>,
    /// `Loop`·`Once`·`PingPong`
    mode: Option<String>,
    /// 클립을 지운다
    remove: Option<bool>,
}

impl Command for EditorSheetClip {
    const NAME: &'static str = "editor.sheet_clip";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        use engine::anim::{PlayMode, SheetClip, SpriteSheet};
        use engine_reflect::Reflect as _;
        let file = ctx
            .world
            .resource::<engine_asset::AssetServer>()
            .map(|s| s.path(&self.path))
            .ok_or_else(|| missing("AssetServer"))?;
        let text = engine_platform::fs::read_text(&file)
            .map_err(|e| CommandError::new(codes::IO, format!("{}: {e}", file.display())))?;
        let mut sheet =
            SpriteSheet::parse(&text).map_err(|e| CommandError::new(codes::INVALID_VALUE, e))?;
        let index = sheet.clips.iter().position(|c| c.name == self.name);
        if self.remove == Some(true) {
            if let Some(i) = index {
                sheet.clips.remove(i);
            }
        } else {
            let mut clip = index.map_or_else(
                || SheetClip {
                    name: self.name.clone(),
                    ..SheetClip::default()
                },
                |i| sheet.clips[i].clone(),
            );
            if let Some(frames) = self.frames {
                clip.frames = frames;
                clip.durations.clear();
            }
            if let Some(fps) = self.fps {
                clip.fps = fps;
            }
            if let Some(mode) = &self.mode {
                clip.mode = match mode.as_str() {
                    "Once" => PlayMode::Once,
                    "PingPong" => PlayMode::PingPong,
                    _ => PlayMode::Loop,
                };
            }
            match index {
                Some(i) => sheet.clips[i] = clip,
                None => sheet.clips.push(clip),
            }
        }
        let body = engine_reflect::ron::to_string(&sheet.to_value());
        SpriteSheet::parse(&body).map_err(|e| CommandError::new(codes::INVALID_VALUE, e))?;
        engine_platform::fs::write_output_file(&file, format!("{body}\n").as_bytes())
            .map_err(|e| CommandError::new(codes::IO, e.to_string()))?;
        let clips: Vec<Json> = sheet
            .clips
            .iter()
            .map(|c| json!({ "name": c.name, "frames": c.frames, "fps": c.fps, "mode": format!("{:?}", c.mode) }))
            .collect();
        Ok(json!({ "path": self.path, "clips": clips }))
    }
}

fn run_action(ctx: &mut CommandContext<'_>, action: Action) -> Result<Json, CommandError> {
    if ctx.world.resource::<EditorDoc>().is_none() {
        return Err(missing("EditorDoc"));
    }
    let before = ctx
        .world
        .resource::<EditorState>()
        .map_or(0, |s| s.log.len());
    apply_now(ctx.world, action);
    let mut out = state_json(ctx.world);
    let new_log: Vec<String> = ctx
        .world
        .resource::<EditorState>()
        .map_or_default(|s| s.log.iter().skip(before).cloned().collect());
    out["messages"] = json!(new_log);
    Ok(out)
}

/// 에디터 상태: 연 파일, 바뀜 여부, 선택, 엔티티 목록(프리팹은 펼친 모양), Undo/Redo 목록, Play 상태, 최근 로그.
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
            let schema = ctx
                .world
                .resource::<EditorSchema>()
                .cloned()
                .unwrap_or_default();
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

/// 씬 파일을 연다 (에셋 폴더 기준 경로 또는 실제 경로).
#[derive(Reflect, Default)]
pub struct EditorOpen {
    /// 예: scenes/dodge.scene.ron
    path: String,
}

impl Command for EditorOpen {
    const NAME: &'static str = "editor.open";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Open(self.path.into()))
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

/// 컴포넌트를 붙이거나 바꾼다(`value` = RON, 빠진 필드는 지금 값 → 기본값). `remove: true`면 뺀다. Undo 한 칸.
#[derive(Reflect, Default)]
pub struct EditorSet {
    /// 엔티티 키
    key: String,
    /// 컴포넌트 이름 (예: Transform)
    component: String,
    /// RON 값 (예: "(translation: (x: 10.0, y: 0.0, z: 0.0))")
    value: Option<String>,
    /// 컴포넌트를 뺀다
    remove: Option<bool>,
    /// `true`면 선택 모두에 (바꾼 필드만, 그 컴포넌트가 있는 것만). `key`가 값의 기준이다
    selection: Option<bool>,
}

/// 주어진 필드만 지금 값 위에 덮는다 (구조체 재귀).
fn overlay(base: engine_reflect::Value, given: engine_reflect::Value) -> engine_reflect::Value {
    use engine_reflect::Value;
    match (base, given) {
        (Value::Struct(mut fields), Value::Struct(given)) => {
            for (name, v) in given {
                match fields.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => {
                        let old = std::mem::replace(&mut slot.1, Value::Unit);
                        slot.1 = overlay(old, v);
                    }
                    None => fields.push((name, v)),
                }
            }
            Value::Struct(fields)
        }
        (_, given) => given,
    }
}

impl Command for EditorSet {
    const NAME: &'static str = "editor.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let schema = ctx
            .world
            .resource::<EditorSchema>()
            .cloned()
            .unwrap_or_default();
        let doc = ctx
            .world
            .resource::<EditorDoc>()
            .ok_or_else(|| missing("EditorDoc"))?;
        if doc.entity(&self.key).is_none() {
            return Err(CommandError::new(
                codes::ENTITY_NOT_FOUND,
                format!("엔티티 `{}`가 없습니다", self.key),
            ));
        }
        let value = if self.remove.unwrap_or(false) {
            None
        } else {
            if !schema.knows(&self.component) {
                return Err(CommandError::new(
                    codes::UNKNOWN_COMPONENT,
                    format!("스키마에 `{}`가 없습니다", self.component),
                )
                .hint("editor.state의 schema 확인, 게임 스키마 갱신"));
            }
            let given = match &self.value {
                Some(text) => ron::from_str(text)
                    .map_err(|e| CommandError::new(codes::INVALID_VALUE, format!("RON: {e}")))?,
                None => engine_reflect::Value::Struct(Vec::new()),
            };
            let current = doc
                .component(&self.key, &self.component)
                .map(|v| schema.filled(&self.component, v))
                .or_else(|| schema.default_of(&self.component).cloned())
                .unwrap_or(engine_reflect::Value::Unit);
            let full = schema.filled(&self.component, &overlay(current, given));
            Some(schema.stored(&self.component, &full))
        };
        let label = format!(
            "{}.{} {}",
            self.key,
            self.component,
            if value.is_some() { "설정" } else { "빼기" }
        );
        if let (Some(value), true) = (&value, self.selection.unwrap_or(false)) {
            return run_action(
                ctx,
                Action::EditAll {
                    label,
                    key: self.key,
                    name: self.component,
                    value: value.clone(),
                    gesture: None,
                },
            );
        }
        run_action(
            ctx,
            Action::Edit {
                label,
                op: EditOp::SetComponent {
                    key: self.key,
                    name: self.component,
                    value,
                },
                gesture: None,
            },
        )
    }
}

/// 새 엔티티 (Name + Transform). 결과의 `selected`가 새 키.
#[derive(Reflect, Default)]
pub struct EditorCreate {
    /// 부모 키
    parent: Option<String>,
    /// 위치 x
    x: Option<f64>,
    /// 위치 y
    y: Option<f64>,
    /// 위치 z
    z: Option<f64>,
}

impl Command for EditorCreate {
    const NAME: &'static str = "editor.create";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let at = DVec3::new(
            self.x.unwrap_or(0.0),
            self.y.unwrap_or(0.0),
            self.z.unwrap_or(0.0),
        );
        run_action(
            ctx,
            Action::CreateEntity {
                parent: self.parent,
                at,
            },
        )
    }
}

fn select_then(
    ctx: &mut CommandContext<'_>,
    key: String,
    action: Action,
) -> Result<Json, CommandError> {
    if ctx
        .world
        .resource::<EditorDoc>()
        .is_some_and(|d| d.entity(&key).is_none())
    {
        return Err(CommandError::new(
            codes::ENTITY_NOT_FOUND,
            format!("엔티티 `{key}`가 없습니다"),
        ));
    }
    apply_now(ctx.world, Action::Select(Some(key)));
    run_action(ctx, action)
}

/// 엔티티와 자손을 지운다 (Undo 한 칸).
#[derive(Reflect, Default)]
pub struct EditorDelete {
    /// 엔티티 키 (없으면 지금 선택 전부)
    key: Option<String>,
}

impl Command for EditorDelete {
    const NAME: &'static str = "editor.delete";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        match self.key {
            Some(key) => select_then(ctx, key, Action::DeleteSelected),
            None => run_action(ctx, Action::DeleteSelected),
        }
    }
}

/// 엔티티와 자손을 복제한다. 결과의 `selected`가 복제본 키.
#[derive(Reflect, Default)]
pub struct EditorDuplicate {
    /// 엔티티 키 (없으면 지금 선택 전부 — 결과의 `selection`이 복제본들)
    key: Option<String>,
}

impl Command for EditorDuplicate {
    const NAME: &'static str = "editor.duplicate";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        match self.key {
            Some(key) => select_then(ctx, key, Action::DuplicateSelected),
            None => run_action(ctx, Action::DuplicateSelected),
        }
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

/// 부모를 바꾼다 (계층 패널 끌어 놓기와 같음). `parent`를 비우면 최상위.
#[derive(Reflect, Default)]
pub struct EditorReparent {
    /// 엔티티 키
    key: String,
    /// 새 부모 키
    parent: Option<String>,
}

impl Command for EditorReparent {
    const NAME: &'static str = "editor.reparent";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let label = format!("`{}` 부모 변경", self.key);
        run_action(
            ctx,
            Action::Edit {
                label,
                op: EditOp::SetParent {
                    key: self.key,
                    parent: self.parent,
                },
                gesture: None,
            },
        )
    }
}

/// 에셋을 장면에 놓는다: 이미지 → Sprite, glTF → `GltfScene`, `.prefab.ron` → 프리팹 인스턴스(위치만 덮어씀).
/// 3D 뷰에서 `screen_x`·`screen_y`(화면 포인트)를 주면 그 아래 표면(메시·지형) 위에 놓는다.
#[derive(Reflect, Default)]
pub struct EditorPlace {
    /// 에셋 폴더 기준 경로 (예: images/ship.png)
    asset: String,
    /// 화면 x (포인트, 3D 표면 스냅)
    screen_x: Option<f32>,
    /// 화면 y
    screen_y: Option<f32>,
    /// 위치 x
    x: Option<f64>,
    /// 위치 y
    y: Option<f64>,
    /// 위치 z
    z: Option<f64>,
}

impl Command for EditorPlace {
    const NAME: &'static str = "editor.place";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (uid, importer) = assets_panel::lookup(ctx.world, &self.asset).ok_or_else(|| {
            CommandError::new(
                codes::INVALID_ARGS,
                format!("에셋 `{}`가 색인에 없습니다", self.asset),
            )
            .hint("asset.list로 경로 확인")
        })?;
        let mut at = DVec3::new(
            self.x.unwrap_or(0.0),
            self.y.unwrap_or(0.0),
            self.z.unwrap_or(0.0),
        );
        if let (Some(sx), Some(sy)) = (self.screen_x, self.screen_y)
            && let Some(proj) = screen_projection(ctx.world)
        {
            let pos = engine_ui::egui::pos2(sx, sy);
            at = crate::viewport::surface(ctx.world, &proj, pos)
                .map_or_else(|| proj.ground(pos), |(p, _)| p);
        }
        run_action(
            ctx,
            Action::PlaceAsset {
                path: self.asset,
                uid,
                importer,
                at,
            },
        )
    }
}

/// 에디터 카메라·마지막 화면 크기의 투영.
fn screen_projection(world: &World) -> Option<crate::viewport::Projection> {
    let camera = world.resource::<EditorCamera>()?;
    let (w, h) = world.resource::<EditorState>()?.screen;
    Some(crate::viewport::Projection::new(
        camera,
        engine_ui::egui::vec2(w, h),
    ))
}

/// 화면 점(포인트) 아래 엔티티와 3D 표면 위치 (뷰포트 클릭과 같은 판정). `at`(월드 점)을 주면 그 점이 보이는 화면 자리로.
#[derive(Reflect, Default)]
pub struct EditorPick {
    /// 화면 x (포인트)
    x: Option<f32>,
    /// 화면 y (포인트)
    y: Option<f32>,
    /// 월드 점 [x, y, z]
    at: Option<Vec<f64>>,
}

impl Command for EditorPick {
    const NAME: &'static str = "editor.pick";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let proj = screen_projection(ctx.world).ok_or_else(|| missing("EditorCamera"))?;
        let pos = match &self.at {
            Some(p) if p.len() == 3 => {
                proj.to_screen(DVec3::new(p[0], p[1], p[2]))
                    .ok_or_else(|| {
                        CommandError::new(codes::INVALID_VALUE, "점이 카메라 뒤에 있습니다")
                    })?
            }
            _ => engine_ui::egui::pos2(self.x.unwrap_or(0.0), self.y.unwrap_or(0.0)),
        };
        let key = crate::viewport::pick(ctx.world, &proj, pos);
        let hit = (proj.mode == crate::ViewMode::ThreeD)
            .then(|| crate::viewport::surface(ctx.world, &proj, pos))
            .flatten();
        Ok(json!({
            "key": key,
            "screen": [pos.x, pos.y],
            "point": hit.map(|(p, _)| [p.x, p.y, p.z]),
            "entity": hit.map(|(_, e)| e.to_string()),
        }))
    }
}

/// 선택한(또는 `key`) 지형에 붓을 한 번 쓴다: `mode` raise·lower·flatten·paint, 월드 `x`·`z`. 저장(`editor.save`)하면 PNG도 쓴다.
#[derive(Reflect, Default)]
pub struct EditorTerrain {
    /// 지형 엔티티 키 (빼면 선택)
    key: Option<String>,
    /// raise·lower·flatten·paint
    mode: String,
    /// 월드 x
    x: f64,
    /// 월드 z
    z: f64,
    /// 반지름 (m, 기본 5)
    radius: Option<f32>,
    /// 높이(m)·칠하기 세기 (기본 0.2)
    amount: Option<f32>,
    /// 칠할 레이어
    layer: Option<u32>,
}

impl Command for EditorTerrain {
    const NAME: &'static str = "editor.terrain";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mode = crate::terrain_tool::TerrainMode::parse(&self.mode).ok_or_else(|| {
            CommandError::new(
                codes::INVALID_ARGS,
                format!("mode는 raise·lower·flatten·paint: {}", self.mode),
            )
        })?;
        let key = self
            .key
            .or_else(|| {
                ctx.world
                    .resource::<EditorState>()
                    .and_then(|s| s.selected.clone())
            })
            .ok_or_else(|| CommandError::new(codes::INVALID_ARGS, "지형 키나 선택이 필요합니다"))?;
        let entity = ctx
            .world
            .resource::<crate::preview::Preview>()
            .and_then(|p| p.entities.get(&key).copied())
            .ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_ARGS,
                    format!("`{key}` 엔티티가 미리 보기에 없습니다"),
                )
            })?;
        let mut brush = crate::terrain_tool::TerrainBrush {
            radius: self.radius.unwrap_or(5.0),
            amount: self.amount.unwrap_or(0.2),
            layer: self.layer.unwrap_or(0) as usize,
            flatten_to: None,
        };
        let point = DVec3::new(self.x, 0.0, self.z);
        let touched = crate::terrain_tool::apply(ctx.world, entity, mode, point, &mut brush);
        if touched == 0 {
            return Err(CommandError::new(
                codes::INVALID_VALUE,
                format!("`{key}`는 읽힌 지형이 아니거나 붓이 지형 밖입니다"),
            ));
        }
        if let Some(s) = ctx.world.resource_mut::<EditorState>()
            && !s.terrain_edited.contains(&key)
        {
            s.terrain_edited.push(key.clone());
        }
        #[expect(clippy::cast_possible_truncation, reason = "지형 로컬 좌표")]
        let height = ctx
            .world
            .get::<engine_terrain::Terrain>(entity)
            .and_then(|t| {
                let origin = ctx
                    .world
                    .get::<engine_transform::GlobalTransform>(entity)
                    .map_or(DVec3::ZERO, |g| g.translation);
                t.height_at((self.x - origin.x) as f32, (self.z - origin.z) as f32)
            });
        Ok(json!({ "key": key, "vertices": touched, "height": height }))
    }
}

/// 마지막 편집을 되돌린다.
#[derive(Reflect, Default)]
pub struct EditorUndo {}

impl Command for EditorUndo {
    const NAME: &'static str = "editor.undo";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Undo)
    }
}

/// 되돌린 편집을 다시 한다.
#[derive(Reflect, Default)]
pub struct EditorRedo {}

impl Command for EditorRedo {
    const NAME: &'static str = "editor.redo";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Redo)
    }
}

/// 문서를 저장한다 (경로를 주면 다른 이름으로).
#[derive(Reflect, Default)]
pub struct EditorSave {
    /// 저장 경로 (에셋 폴더 기준 또는 실제 경로)
    path: Option<String>,
}

impl Command for EditorSave {
    const NAME: &'static str = "editor.save";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Save(self.path.map(Into::into)))
    }
}

/// 편집 중인 문서로 게임을 실행한다 (빌드 포함, 백그라운드). `editor.state`의 `play`가 Running이 되면 실행 중.
#[derive(Reflect, Default)]
pub struct EditorPlay {}

impl Command for EditorPlay {
    const NAME: &'static str = "editor.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Play)
    }
}

/// 실행 중인 게임을 끝낸다 (문서는 Play 전 그대로).
#[derive(Reflect, Default)]
pub struct EditorStop {}

impl Command for EditorStop {
    const NAME: &'static str = "editor.stop";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Stop)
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
    const ACCESS: Access = Access::Read;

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

/// 엔티티(자손 포함)를 프리팹 파일로 만들고 그 자리를 인스턴스로 바꾼다. 결과 `messages`에 만든 경로.
#[derive(Reflect, Default)]
pub struct EditorPrefabCreate {
    /// 엔티티 키
    key: String,
    /// 저장 경로 (에셋 폴더 기준, 예: prefabs/enemy.prefab.ron). 없으면 prefabs/<이름>.prefab.ron
    path: Option<String>,
}

impl Command for EditorPrefabCreate {
    const NAME: &'static str = "editor.prefab_create";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(
            ctx,
            Action::MakePrefab {
                key: self.key,
                path: self.path,
            },
        )
    }
}

/// 프리팹 인스턴스를 보통 엔티티로 푼다 (덮어쓴 값 반영, 안쪽 프리팹까지). Undo 한 칸.
#[derive(Reflect, Default)]
pub struct EditorPrefabUnpack {
    /// 인스턴스 키
    key: String,
}

impl Command for EditorPrefabUnpack {
    const NAME: &'static str = "editor.prefab_unpack";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::UnpackPrefab { key: self.key })
    }
}

/// 프리팹에서 온 엔티티의 덮어쓰기를 지워 프리팹 값으로 되돌린다.
#[derive(Reflect, Default)]
pub struct EditorRevert {
    /// 엔티티 키 (펼친 키, 예: `slime_a` 또는 `slime_a/eye`)
    key: String,
    /// 컴포넌트 (없으면 이 엔티티의 덮어쓰기 전부)
    component: Option<String>,
}

/// 프리팹 안 엔티티의 덮어쓰기를 프리팹 파일에 써 넣는다. 다른 인스턴스·실행 중 게임도 따라온다.
/// Undo는 이 문서의 덮어쓰기만 되살린다.
#[derive(Reflect, Default)]
pub struct EditorPrefabApply {
    /// 엔티티 키 (펼친 키, 예: `slime_b` 또는 `slime_b/eye`)
    key: String,
    /// 컴포넌트 (없으면 이 엔티티의 덮어쓰기 전부)
    component: Option<String>,
}

impl Command for EditorPrefabApply {
    const NAME: &'static str = "editor.prefab_apply";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(
            ctx,
            Action::ApplyOverride {
                key: self.key,
                component: self.component,
            },
        )
    }
}

impl Command for EditorRevert {
    const NAME: &'static str = "editor.revert";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(
            ctx,
            Action::RevertOverride {
                key: self.key,
                component: self.component,
            },
        )
    }
}
