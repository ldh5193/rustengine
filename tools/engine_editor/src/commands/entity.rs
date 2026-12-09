//! 엔티티 명령: 컴포넌트 설정, 만들기, 지우기, 복제, 부모 바꾸기, 에셋 놓기, 화면 점 판정.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::World;
use engine_reflect::{Reflect, ron};
use glam::DVec3;

use super::{missing, run_action, select_then};
use crate::actions::Action;
use crate::doc::{EditOp, EditorDoc};
use crate::schema::EditorSchema;
use crate::viewport::EditorCamera;
use crate::{EditorState, assets_panel};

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
        let schema = EditorSchema::of(ctx.world);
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

/// 부모를 바꾼다 (계층 패널 끌어 놓기와 같음). `parent`를 비우면 최상위.
#[derive(Reflect, Default)]
pub struct EditorReparent {
    /// 엔티티 키
    key: String,
    /// 새 부모 키
    parent: Option<String>,
}

action_command!(EditorReparent, "editor.reparent", |this| Action::Edit {
    label: format!("`{}` 부모 변경", this.key),
    op: EditOp::SetParent {
        key: this.key,
        parent: this.parent,
    },
    gesture: None,
});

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
