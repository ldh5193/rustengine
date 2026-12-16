//! 보조 동작: 모양 표시·기즈모 설정, 기즈모 축으로 움직이기, 자동 저장, 실행 중 보기, 배포 묶음, 에셋 보여 주기.

use engine_ecs::World;
use engine_reflect::Reflect;

use super::Action;
use super::common::{edit, log};
use crate::doc::{EditOp, EditorDoc};
use crate::preview::Preview;
use crate::schema::EditorSchema;
use crate::viewport::{self, GizmoMode};
use crate::{BottomTab, EditorState, autosave, live, packaging, project};

/// 보조 동작을 처리 함수로 넘긴다.
pub(super) fn apply(world: &mut World, action: Action) {
    match action {
        Action::SetHelpers(mode) => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.helpers = mode;
            }
            project::write_settings(world);
        }
        Action::SetGizmo { mode, space } => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.gizmo = mode.unwrap_or(s.gizmo);
                s.gizmo_space = space.unwrap_or(s.gizmo_space);
            }
        }
        Action::Nudge { axis, amount } => nudge(world, axis, amount),
        Action::AutosaveNow => match autosave::write_now(world) {
            Some(file) => log(world, format!("자동 저장: {}", file.display())),
            None => log(world, "자동 저장: 저장하지 않은 변경이 없습니다"),
        },
        Action::Recover(accept) => autosave::resolve(world, accept),
        Action::LiveSelect(entity) => live::select(world, entity),
        Action::LiveSet {
            entity,
            component,
            path,
            value,
        } => live::set(world, &entity, &component, &path, &value),
        Action::Package { ship, debug } => packaging::start(world, ship, debug),
        Action::ShowAsset(path) => show_asset(world, &path),
        _ => {}
    }
}

/// 주 선택을 기즈모 축으로 움직이고 `Transform` 편집으로 남긴다.
fn nudge(world: &mut World, index: usize, amount: f64) {
    let Some((key, mode, space)) = world
        .resource::<EditorState>()
        .and_then(|s| Some((s.selected.clone()?, s.gizmo, s.gizmo_space)))
    else {
        return;
    };
    let transforms = world
        .resource::<Preview>()
        .and_then(|p| p.entity(&key))
        .and_then(|e| viewport::transforms_of(world, e))
        .filter(|_| {
            world
                .resource::<EditorDoc>()
                .is_some_and(|d| d.component(&key, "Transform").is_some())
        });
    let Some((local, global, parent)) = transforms else {
        log(
            world,
            format!("`{key}`에 Transform이 없어 움직일 수 없습니다"),
        );
        return;
    };
    let axes = viewport::gizmo_axes(space, mode, global.rotation);
    let moved = viewport::nudge(mode, &axes, index, amount, (&local, &global, &parent));
    let verb = match mode {
        GizmoMode::Move => "이동",
        GizmoMode::Rotate => "회전",
        GizmoMode::Scale => "크기",
    };
    let value = EditorSchema::of(world).stored("Transform", &moved.to_value());
    edit(
        world,
        &format!("{key} {verb}"),
        EditOp::SetComponent {
            key,
            name: "Transform".to_owned(),
            value: Some(value),
        },
    );
}

/// 에셋 탭을 열고 그 에셋이 있는 폴더로 간다.
fn show_asset(world: &mut World, path: &str) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.bottom_tab = BottomTab::Assets;
        s.folder = path
            .rsplit_once('/')
            .map_or_default(|(dir, _)| dir.to_owned());
        s.asset_filter.clear();
        s.log(format!("에셋: {path}"));
    }
}
