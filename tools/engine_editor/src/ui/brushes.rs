//! 타일 붓과 지형 붓: 인스펙터의 붓 설정, 뷰포트에서 칠하기.

use engine::tilemap::Tilemap;
use engine_ecs::World;
use engine_reflect::Reflect;
use engine_transform::GlobalTransform;
use engine_ui::egui;
use glam::DVec2;

use super::PanelCx;
use super::viewport_panel::Frame;
use crate::EditorState;
use crate::actions::Action;
use crate::preview::Preview;
use crate::schema::EditorSchema;
use crate::viewport::{self, ViewMode};

/// 인스펙터의 타일 붓: 켜기·층·범례 글자·지우개 (T = 켜고 끄기).
pub(super) fn tile_palette(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    stored: &engine_reflect::Value,
    state: &mut EditorState,
) {
    let Ok(map) = Tilemap::from_value(&schema.filled("Tilemap", stored)) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        let mut on = state.tile_brush.is_some();
        if ui.toggle_value(&mut on, "타일 붓 (T)").changed() {
            state.tile_brush = on.then_some(crate::TileBrush {
                layer: 0,
                symbol: map
                    .legend
                    .first()
                    .and_then(|l| l.symbol.chars().next())
                    .unwrap_or('.'),
                mode: crate::BrushMode::Point,
                anchor: None,
            });
        }
        let Some(brush) = &mut state.tile_brush else {
            return;
        };
        for (i, layer) in map.layers.iter().enumerate() {
            ui.selectable_value(&mut brush.layer, i, format!("층 {}", layer.name));
        }
        ui.end_row();
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Point, "점");
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Rect, "사각형");
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Fill, "채우기");
        ui.end_row();
        for entry in &map.legend {
            if let Some(c) = entry.symbol.chars().next() {
                ui.selectable_value(&mut brush.symbol, c, format!("{c} ({})", entry.frame));
            }
        }
        ui.selectable_value(&mut brush.symbol, '.', "지우개");
    });
    ui.separator();
}

/// 지형 붓: 선택한 지형 위를 끌면 고친다 (Shift 낮추기, Ctrl 평평하게, Alt 칠하기). 붓이 켜져 있으면 `true`.
pub(super) fn terrain_brush(world: &mut World, state: &mut EditorState, frame: &Frame<'_>) -> bool {
    use crate::terrain_tool::{TerrainMode, apply};
    let (proj, response, painter) = (frame.proj, frame.response, frame.painter);
    let Some(mut brush) = state.terrain_brush else {
        return false;
    };
    let Some(entity) = state
        .selected
        .as_ref()
        .and_then(|k| world.resource::<Preview>().and_then(|p| p.entity(k)))
        .filter(|e| world.get::<engine_terrain::Terrain>(*e).is_some())
    else {
        return false;
    };
    let Some(pos) = response.hover_pos() else {
        return true;
    };
    let Some((point, _)) = viewport::surface(world, proj, pos) else {
        return true;
    };
    painter.circle_stroke(
        pos,
        6.0,
        egui::Stroke::new(2.0, egui::Color32::from_rgb(120, 220, 120)),
    );
    if response.dragged_by(egui::PointerButton::Primary) || response.clicked() {
        let m = response.ctx.input(|i| i.modifiers);
        let mode = if m.alt {
            TerrainMode::Paint
        } else if m.command {
            TerrainMode::Flatten
        } else if m.shift {
            TerrainMode::Lower
        } else {
            TerrainMode::Raise
        };
        if apply(world, entity, mode, point, &mut brush) > 0
            && let Some(key) = state.selected.clone()
            && !state.terrain_edited.contains(&key)
        {
            state.terrain_edited.push(key);
        }
    } else {
        brush.flatten_to = None;
    }
    state.terrain_brush = Some(brush);
    true
}

/// 타일 붓이 켜져 있고 선택이 타일맵이면 왼쪽 끌기로 칠한다. 칠하는 중이면 `true` (기즈모·클릭 선택 끔).
pub(super) fn tile_brush(world: &mut World, cx: &mut PanelCx<'_>, frame: &Frame<'_>) -> bool {
    let (state, mode, actions) = (&mut *cx.state, cx.camera.mode, &mut *cx.actions);
    let (proj, response) = (frame.proj, frame.response);
    let Some(brush) = state.tile_brush else {
        return false;
    };
    let Some(key) = state.selected.clone() else {
        return false;
    };
    let entity = world.resource::<Preview>().and_then(|p| p.entity(&key));
    let found =
        entity.and_then(|e| Some((world.get::<Tilemap>(e)?, *world.get::<GlobalTransform>(e)?)));
    let (Some((map, global)), ViewMode::TwoD) = (found, mode) else {
        return false;
    };
    let scale = glam::DVec2::new(f64::from(global.scale.x), f64::from(global.scale.y));
    let cell = response
        .hover_pos()
        .or(response.interact_pointer_pos())
        .and_then(|m| map.cell_at((proj.to_world_2d(m) - global.translation.truncate()) / scale));
    if let Some(cell) = cell {
        outline_cell(frame, map, &global, scale, cell);
    }
    let primary = response.dragged_by(egui::PointerButton::Primary)
        || response.clicked_by(egui::PointerButton::Primary);
    if response.drag_started_by(egui::PointerButton::Primary)
        || response.clicked_by(egui::PointerButton::Primary)
    {
        state.tile_stroke += 1;
    }
    let gesture = Some(format!("tile-{}", state.tile_stroke));
    let paint = |cells: Vec<(usize, usize)>| Action::PaintTiles {
        key: key.clone(),
        layer: brush.layer,
        cells,
        symbol: brush.symbol,
        gesture: gesture.clone(),
    };
    match brush.mode {
        crate::BrushMode::Point => {}
        crate::BrushMode::Fill => {
            if response.clicked_by(egui::PointerButton::Primary)
                && let Some((x, y)) = cell
            {
                actions.push(paint(map.flood_cells(brush.layer, x, y)));
                actions.push(Action::EndGesture);
            }
            return true;
        }
        crate::BrushMode::Rect => {
            if response.drag_started_by(egui::PointerButton::Primary)
                && let Some(b) = &mut state.tile_brush
            {
                b.anchor = cell;
            }
            if let (Some(start), Some(end)) = (brush.anchor, cell)
                && response.drag_stopped()
            {
                actions.push(paint(rect_cells(start, end)));
                actions.push(Action::EndGesture);
                if let Some(b) = &mut state.tile_brush {
                    b.anchor = None;
                }
            }
            return true;
        }
    }
    if primary
        && let Some((x, y)) = cell
        && map.tile(brush.layer, x, y) != brush.symbol
    {
        actions.push(Action::PaintTiles {
            key,
            layer: brush.layer,
            cells: vec![(x, y)],
            symbol: brush.symbol,
            gesture: Some(format!("tile-{}", state.tile_stroke)),
        });
    }
    if response.drag_stopped() || response.clicked_by(egui::PointerButton::Primary) {
        actions.push(Action::EndGesture);
    }
    true
}

/// 마우스 아래 칸의 테두리를 그린다.
fn outline_cell(
    frame: &Frame<'_>,
    map: &Tilemap,
    global: &GlobalTransform,
    scale: DVec2,
    (x, y): (usize, usize),
) {
    let (proj, painter) = (frame.proj, frame.painter);
    let center = map.cell_center(x, y) * scale + global.translation.truncate();
    let half =
        glam::DVec2::new(f64::from(map.tile_size.x), f64::from(map.tile_size.y)) * scale / 2.0;
    let corners = [center - half, center + half].map(|p| proj.to_screen(p.extend(0.0)));
    if let [Some(a), Some(b)] = corners {
        painter.rect_stroke(
            egui::Rect::from_two_pos(a, b),
            0.0,
            egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 220, 90)),
            egui::StrokeKind::Middle,
        );
    }
}

/// 두 칸을 모서리로 하는 사각형 안 칸들.
pub(crate) fn rect_cells(a: (usize, usize), b: (usize, usize)) -> Vec<(usize, usize)> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .collect()
}

/// 지형 붓이 켜져 있으면 뷰포트 왼쪽 위에 반지름·세기·레이어 칸을 그린다.
pub(super) fn terrain_options(ui: &egui::Ui, state: &mut EditorState, viewport: egui::Rect) {
    let Some(brush) = &mut state.terrain_brush else {
        return;
    };
    egui::Area::new(egui::Id::unique("editor_terrain_brush"))
        .fixed_pos(viewport.left_top() + egui::vec2(8.0, 30.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("지형 붓 (B)");
                    ui.label("반지름");
                    ui.add(
                        egui::DragValue::new(&mut brush.radius)
                            .speed(0.1)
                            .range(0.5..=200.0),
                    );
                    ui.label("세기");
                    ui.add(
                        egui::DragValue::new(&mut brush.amount)
                            .speed(0.01)
                            .range(0.01..=10.0),
                    );
                    ui.label("레이어");
                    ui.add(egui::DragValue::new(&mut brush.layer).range(0..=3));
                });
                ui.weak("끌기 = 올리기 · Shift = 내리기 · Ctrl = 평평하게 · Alt = 레이어 칠하기");
            });
        });
}
