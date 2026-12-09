//! 뷰포트 표시: 선택 외곽과 그림 없는 엔티티의 위치 표시.

use engine_ecs::{Entity, World};
use engine_graphics::Sprite;
use engine_scene::SceneKey;
use engine_transform::GlobalTransform;
use engine_ui::egui;
use glam::{DMat3, DVec2, DVec3};

use super::pick::sprite_size;
use super::{Projection, ViewMode};

/// 선택 표시 (2D 스프라이트 외곽 / 위치 십자).
pub fn paint_selection(
    painter: &egui::Painter,
    world: &mut World,
    proj: &Projection,
    entity: Entity,
) {
    let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 200, 60));
    let Some(global) = world.get::<GlobalTransform>(entity).copied() else {
        return;
    };
    if proj.mode == ViewMode::TwoD
        && let Some(sprite) = world.get::<Sprite>(entity).cloned()
    {
        let size = sprite_size(world, &sprite).as_dvec2();
        let anchor = sprite.anchor.as_dvec2();
        let min = -anchor * size;
        let max = (DVec2::ONE - anchor) * size;
        let rot = DMat3::from_quat(global.rotation.as_dquat());
        let scale = global.scale.as_dvec3();
        let corners: Vec<egui::Pos2> = [
            DVec2::new(min.x, min.y),
            DVec2::new(max.x, min.y),
            DVec2::new(max.x, max.y),
            DVec2::new(min.x, max.y),
            DVec2::new(min.x, min.y),
        ]
        .iter()
        .filter_map(|c| {
            proj.to_screen(global.translation + rot * (DVec3::new(c.x, c.y, 0.0) * scale))
        })
        .collect();
        painter.add(egui::Shape::line(corners, stroke));
        return;
    }
    if let Some(p) = proj.to_screen(global.translation) {
        painter.circle_stroke(p, 8.0, stroke);
    }
}

/// 그림 없는 엔티티(그룹·광원·씬 카메라) 위치 표시.
pub fn paint_markers(painter: &egui::Painter, world: &mut World, proj: &Projection) {
    let markers: Vec<GlobalTransform> = world
        .query_filtered::<&GlobalTransform, (engine_ecs::With<SceneKey>, engine_ecs::Without<Sprite>)>()
        .copied()
        .collect();
    for global in markers {
        if let Some(p) = proj.to_screen(global.translation) {
            painter.circle_stroke(
                p,
                4.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(170)),
            );
        }
    }
}
