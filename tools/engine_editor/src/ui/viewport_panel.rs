//! 뷰포트 패널: 카메라 조작, 선택 표시, 붓, 기즈모, 클릭 선택, 에셋 놓기.

use engine_ecs::{Entity, World};
use engine_reflect::Reflect;
use engine_transform::{GlobalTransform, Transform};
use engine_ui::egui;
use glam::DVec3;

use super::{PanelCx, brushes, grid};
use crate::EditorState;
use crate::actions::Action;
use crate::assets_panel::AssetPayload;
use crate::doc::EditOp;
use crate::preview::Preview;
use crate::schema::EditorSchema;
use crate::viewport::{self, EditorCamera, GizmoDrag, GizmoMode, Handle, Projection, ViewMode};

/// 뷰포트 한 프레임의 입력 응답·화가·투영·마우스 위치.
pub(super) struct Frame<'a> {
    pub(super) response: &'a egui::Response,
    pub(super) painter: &'a egui::Painter,
    pub(super) proj: &'a Projection,
    pub(super) mouse: Option<egui::Pos2>,
}

/// 미리 보기 월드에서 찾은 선택 엔티티들.
struct Selection {
    primary: Option<Entity>,
    extra: Vec<(String, Entity)>,
}

/// 기즈모가 붙는 엔티티와 그 로컬·월드·부모 트랜스폼.
struct GizmoTarget {
    entity: Entity,
    local: Transform,
    global: GlobalTransform,
    parent: GlobalTransform,
}

/// 뷰포트 패널을 그리고 입력을 처리한다.
pub(super) fn show(ui: &mut egui::Ui, world: &mut World, cx: &mut PanelCx<'_>, proj: &Projection) {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let frame = Frame {
        response: &response,
        painter: &painter,
        proj,
        mouse: response.hover_pos(),
    };

    navigate(ui, &frame, cx.camera);

    if cx.state.snap.grid {
        grid::paint_grid(&painter, proj, cx.camera);
    }
    viewport::paint_markers(&painter, world, proj);
    let shapes = viewport::collect_helpers(world, cx.doc, cx.schema, &cx.state.helper_keys(cx.doc));
    viewport::paint_helpers(&painter, proj, &shapes);

    let selection = paint_selection(world, &frame, cx.state);
    let tile_mode =
        brushes::tile_brush(world, cx, &frame) || brushes::terrain_brush(world, cx.state, &frame);
    let target = gizmo_target(world, cx, selection.primary, tile_mode);
    let axes = target.as_ref().map_or([DVec3::X, DVec3::Y, DVec3::Z], |t| {
        viewport::gizmo_axes(cx.state.gizmo_space, cx.state.gizmo, t.global.rotation)
    });
    let hot = match (&target, frame.mouse) {
        (Some(t), Some(m)) => {
            viewport::hit_handle(proj, t.global.translation, &axes, cx.state.gizmo, m)
        }
        _ => None,
    };
    start_drag(
        world,
        cx,
        &frame,
        target.as_ref(),
        hot.map(|h| (h, axes)),
        &selection.extra,
    );
    update_drag(ui.ctx(), world, cx, &frame, target.as_ref());
    if let Some(t) = &target {
        let drag = cx.state.drag.as_ref();
        let showing = drag.map(|d| d.handle).or(hot);
        let shown_axes = drag.map_or(axes, |d| d.axes);
        viewport::paint_gizmo(
            &painter,
            proj,
            t.global.translation,
            &shown_axes,
            cx.state.gizmo,
            showing,
        );
    }

    if hot.is_none() && !tile_mode {
        click_select(ui, world, &frame, cx.actions);
    }
    rect_select(ui, cx, &frame, hot.is_none() && !tile_mode);
    brushes::terrain_options(ui, cx.state, rect);
    drop_asset(world, &frame, cx.camera.mode, cx.actions);
    preview_error(world, &painter, rect);
}

/// 휠로 확대·축소하고 오른쪽·가운데 끌기로 카메라를 움직인다.
fn navigate(ui: &egui::Ui, frame: &Frame<'_>, camera: &mut EditorCamera) {
    let (response, proj, mouse) = (frame.response, frame.proj, frame.mouse);
    let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
    if response.hovered() && scroll.abs() > 0.0 {
        let factor = (scroll * 0.002).exp();
        match camera.mode {
            ViewMode::TwoD => {
                if let Some(m) = mouse {
                    let before = proj.to_world_2d(m);
                    camera.zoom = (camera.zoom * factor).clamp(0.02, 64.0);
                    let after = Projection::new(camera, proj.screen).to_world_2d(m);
                    camera.center += before - after;
                }
            }
            ViewMode::ThreeD => camera.distance = (camera.distance / factor).clamp(0.2, 2000.0),
        }
    }
    let delta = response.drag_delta();
    let secondary = response.dragged_by(egui::PointerButton::Secondary);
    let middle = response.dragged_by(egui::PointerButton::Middle);
    match camera.mode {
        ViewMode::TwoD if secondary || middle => {
            camera.center -=
                glam::DVec2::new(f64::from(delta.x), f64::from(-delta.y)) / proj.points_per_unit();
        }
        ViewMode::ThreeD if secondary => {
            camera.yaw -= delta.x * 0.008;
            camera.pitch = (camera.pitch - delta.y * 0.008).clamp(-1.55, 1.55);
            fly(ui, proj, camera);
        }
        ViewMode::ThreeD if middle => {
            let (right, up) = proj.camera_axes();
            let k = proj.units_per_point(camera.target);
            camera.target += (-right * f64::from(delta.x) + up * f64::from(delta.y)) * k;
        }
        _ => {}
    }
}

/// 오른쪽 버튼을 누른 채 WASD·QE로 3D 카메라를 날린다 (Shift = 빠르게).
fn fly(ui: &egui::Ui, proj: &Projection, camera: &mut EditorCamera) {
    let (right, up) = proj.camera_axes();
    let forward = (camera.target - camera.eye()).normalize_or_zero();
    let (step, dt, fast) = ui.ctx().input(|i| {
        let axis = |plus: egui::Key, minus: egui::Key| {
            f64::from(u8::from(i.key_down(plus))) - f64::from(u8::from(i.key_down(minus)))
        };
        (
            forward * axis(egui::Key::W, egui::Key::S)
                + right * axis(egui::Key::D, egui::Key::A)
                + up * axis(egui::Key::E, egui::Key::Q),
            f64::from(i.stable_dt.min(0.1)),
            i.modifiers.shift,
        )
    });
    if step != DVec3::ZERO {
        let speed = f64::from(camera.distance).max(2.0) * if fast { 3.0 } else { 1.0 };
        camera.target += step.normalize_or_zero() * speed * dt;
        ui.ctx().request_repaint();
    }
}

/// 빈 곳에서 끌면 사각형을 그리고, 놓으면 그 안의 엔티티를 고른다 (Shift = 더하기).
fn rect_select(ui: &egui::Ui, cx: &mut PanelCx<'_>, frame: &Frame<'_>, allowed: bool) {
    let response = frame.response;
    if allowed
        && cx.state.drag.is_none()
        && response.drag_started_by(egui::PointerButton::Primary)
        && let Some(start) = response.interact_pointer_pos()
    {
        cx.state.rect_select = Some((start.x, start.y));
    }
    let Some((x, y)) = cx.state.rect_select else {
        return;
    };
    let Some(now) = response.interact_pointer_pos().or(frame.mouse) else {
        cx.state.rect_select = None;
        return;
    };
    let area = egui::Rect::from_two_pos(egui::pos2(x, y), now);
    frame.painter.rect(
        area,
        0.0,
        egui::Color32::from_rgba_unmultiplied(110, 170, 255, 30),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(110, 170, 255)),
        egui::StrokeKind::Inside,
    );
    if response.drag_stopped() || !response.dragged_by(egui::PointerButton::Primary) {
        cx.state.rect_select = None;
        if area.width() > 3.0 || area.height() > 3.0 {
            cx.actions.push(Action::SelectRect {
                rect: [area.min.x, area.min.y, area.max.x, area.max.y],
                add: ui.ctx().input(|i| i.modifiers.shift),
            });
        }
    }
}

/// 선택한 엔티티들의 표시를 그리고 미리 보기 엔티티를 돌려준다.
fn paint_selection(world: &mut World, frame: &Frame<'_>, state: &EditorState) -> Selection {
    let (painter, proj) = (frame.painter, frame.proj);
    let preview_entity = state
        .selected
        .as_ref()
        .and_then(|k| world.resource::<Preview>().and_then(|p| p.entity(k)));
    if let Some(entity) = preview_entity {
        viewport::paint_selection(painter, world, proj, entity);
    }
    let extra_entities: Vec<(String, engine_ecs::Entity)> = state
        .extra
        .iter()
        .filter_map(|k| {
            world
                .resource::<Preview>()
                .and_then(|p| p.entity(k))
                .map(|e| (k.clone(), e))
        })
        .collect();
    for (_, entity) in &extra_entities {
        viewport::paint_selection(painter, world, proj, *entity);
    }
    Selection {
        primary: preview_entity,
        extra: extra_entities,
    }
}

/// 주 선택이 `Transform`을 갖고 붓이 꺼져 있으면 기즈모 대상.
fn gizmo_target(
    world: &World,
    cx: &PanelCx<'_>,
    preview_entity: Option<Entity>,
    tile_mode: bool,
) -> Option<GizmoTarget> {
    let (doc, state) = (cx.doc, &*cx.state);
    preview_entity
        .filter(|_| !tile_mode)
        .filter(|_| {
            state
                .selected
                .as_ref()
                .is_some_and(|k| doc.component(k, "Transform").is_some())
        })
        .and_then(|e| {
            viewport::transforms_of(world, e).map(|(local, global, parent)| GizmoTarget {
                entity: e,
                local,
                global,
                parent,
            })
        })
}

/// 손잡이를 잡고 끌기 시작하면 드래그 상태를 만든다.
fn start_drag(
    world: &World,
    cx: &mut PanelCx<'_>,
    frame: &Frame<'_>,
    target: Option<&GizmoTarget>,
    hot: Option<(Handle, [DVec3; 3])>,
    extra_entities: &[(String, Entity)],
) {
    let (doc, state, response) = (cx.doc, &mut *cx.state, frame.response);
    let primary_started = response.drag_started_by(egui::PointerButton::Primary);
    if primary_started
        && let (Some(target), Some((handle, axes)), Some(key)) =
            (target, hot, state.selected.clone())
    {
        let others = extra_entities
            .iter()
            .filter(|(k, _)| doc.component(k, "Transform").is_some())
            .filter_map(|(k, e)| {
                viewport::transforms_of(world, *e).map(|(l, _, _)| (k.clone(), *e, l))
            })
            .collect();
        state.drag = Some(GizmoDrag {
            key,
            handle,
            mode: state.gizmo,
            start_mouse: response.interact_pointer_pos().unwrap_or_default(),
            start_local: target.local,
            start_global: target.global,
            parent: target.parent,
            axes,
            others,
        });
    }
}

/// 진행 중인 드래그를 미리 보기에 반영하고, 놓으면 편집 동작을 쌓는다.
fn update_drag(
    ctx: &egui::Context,
    world: &mut World,
    cx: &mut PanelCx<'_>,
    frame: &Frame<'_>,
    target: Option<&GizmoTarget>,
) {
    let Some(drag) = cx.state.drag.clone() else {
        return;
    };
    let snap = cx.state.snap;
    let snap = (snap.always || ctx.input(|i| i.modifiers.ctrl)).then_some(&snap);
    let (Some(m), Some(target)) = (
        frame.response.interact_pointer_pos().or(frame.mouse),
        target,
    ) else {
        cx.state.drag = None;
        return;
    };
    let local = viewport::drag_transform(&drag, frame.proj, m, snap);
    let moved = preview_drag(world, &drag, target.entity, local);
    if frame.response.drag_stopped() {
        cx.actions.push(drag_edit(cx.schema, &drag, local, moved));
        cx.state.drag = None;
    }
}

/// 드래그 결과를 미리 보기 엔티티에만 넣고 함께 움직인 것들의 새 트랜스폼을 돌려준다.
fn preview_drag(
    world: &mut World,
    drag: &GizmoDrag,
    entity: Entity,
    local: Transform,
) -> Vec<(String, Transform)> {
    if let Some(t) = world.get_mut::<Transform>(entity) {
        *t = local; // 미리 보기만 (문서는 놓을 때)
    }
    drag.others
        .iter()
        .map(|(k, e, start)| {
            let t = viewport::follow(&drag.start_local, &local, start);
            if let Some(slot) = world.get_mut::<Transform>(*e) {
                *slot = t;
            }
            (k.clone(), t)
        })
        .collect()
}

/// 끝난 드래그를 `Transform` 편집 묶음으로 만든다.
fn drag_edit(
    schema: &EditorSchema,
    drag: &GizmoDrag,
    local: Transform,
    moved: Vec<(String, Transform)>,
) -> Action {
    let verb = match drag.mode {
        GizmoMode::Move => "이동",
        GizmoMode::Rotate => "회전",
        GizmoMode::Scale => "크기",
    };
    let label = if moved.is_empty() {
        format!("{} {verb}", drag.key)
    } else {
        format!("{} 외 {}개 {verb}", drag.key, moved.len())
    };
    let ops = std::iter::once((drag.key.clone(), local))
        .chain(moved)
        .map(|(key, t)| EditOp::SetComponent {
            key,
            name: "Transform".to_owned(),
            value: Some(schema.stored("Transform", &t.to_value())),
        })
        .collect();
    Action::Edit {
        label,
        op: EditOp::Batch(ops),
        gesture: None,
    }
}

/// 빈 곳·엔티티 클릭으로 선택한다 (Ctrl = 넣고 빼기).
fn click_select(ui: &egui::Ui, world: &mut World, frame: &Frame<'_>, actions: &mut Vec<Action>) {
    let (response, proj) = (frame.response, frame.proj);
    if response.clicked_by(egui::PointerButton::Primary)
        && let Some(m) = response.interact_pointer_pos()
    {
        let picked = viewport::pick(world, proj, m);
        let toggle = ui.ctx().input(|i| i.modifiers.command);
        actions.push(match picked {
            Some(key) if toggle => Action::ToggleSelect(key),
            picked => Action::Select(picked),
        });
    }
}

/// 끌어 온 에셋을 놓은 자리에 배치한다 (씬은 연다).
fn drop_asset(world: &mut World, frame: &Frame<'_>, mode: ViewMode, actions: &mut Vec<Action>) {
    let (response, proj, mouse) = (frame.response, frame.proj, frame.mouse);
    if let Some(payload) = response.dnd_release_payload::<AssetPayload>() {
        let at = response
            .interact_pointer_pos()
            .or(mouse)
            .map_or(DVec3::ZERO, |m| match mode {
                ViewMode::TwoD => {
                    let p = proj.to_world_2d(m);
                    DVec3::new(p.x, p.y, 0.0)
                }
                ViewMode::ThreeD => {
                    viewport::surface(world, proj, m).map_or_else(|| proj.ground(m), |(p, _)| p)
                }
            });
        if payload.importer == "scene" {
            actions.push(Action::Open(payload.path.clone().into()));
        } else {
            actions.push(Action::PlaceAsset {
                path: payload.path.clone(),
                uid: payload.uid.clone(),
                importer: payload.importer.clone(),
                at,
            });
        }
    }
}

/// 미리 보기 실패 이유를 뷰포트 왼쪽 위에 적는다.
fn preview_error(world: &World, painter: &egui::Painter, rect: egui::Rect) {
    if let Some(error) = world.resource::<Preview>().and_then(|p| p.error.clone()) {
        painter.text(
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            format!("미리 보기 실패: {error}"),
            egui::FontId::proportional(13.0),
            egui::Color32::from_rgb(255, 120, 90),
        );
    }
}
