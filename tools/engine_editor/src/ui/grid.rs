//! 뷰포트 바닥 격자.

use engine_ui::egui;
use glam::DVec3;

use crate::viewport::{EditorCamera, Projection, ViewMode};

/// 보기 방식에 맞는 격자와 축 선을 그린다.
pub(super) fn paint_grid(painter: &egui::Painter, proj: &Projection, camera: &EditorCamera) {
    let color = egui::Color32::from_white_alpha(18);
    let axis = egui::Color32::from_white_alpha(45);
    match camera.mode {
        ViewMode::TwoD => {
            let rect = painter.clip_rect();
            let mut step = 32.0;
            while step * proj.points_per_unit() < 16.0 {
                step *= 4.0;
            }
            let min = proj.to_world_2d(rect.left_bottom());
            let max = proj.to_world_2d(rect.right_top());
            let mut x = (min.x / step).floor() * step;
            while x <= max.x {
                if let (Some(a), Some(b)) = (
                    proj.to_screen(DVec3::new(x, min.y, 0.0)),
                    proj.to_screen(DVec3::new(x, max.y, 0.0)),
                ) {
                    painter.line_segment(
                        [a, b],
                        egui::Stroke::new(1.0, if x == 0.0 { axis } else { color }),
                    );
                }
                x += step;
            }
            let mut y = (min.y / step).floor() * step;
            while y <= max.y {
                if let (Some(a), Some(b)) = (
                    proj.to_screen(DVec3::new(min.x, y, 0.0)),
                    proj.to_screen(DVec3::new(max.x, y, 0.0)),
                ) {
                    painter.line_segment(
                        [a, b],
                        egui::Stroke::new(1.0, if y == 0.0 { axis } else { color }),
                    );
                }
                y += step;
            }
        }
        ViewMode::ThreeD => {
            let center = (camera.target / 1.0).round();
            let half = 20;
            for i in -half..=half {
                let f = f64::from(i);
                let c = if i == 0 { axis } else { color };
                let a = proj.to_screen(DVec3::new(center.x + f, 0.0, center.z - f64::from(half)));
                let b = proj.to_screen(DVec3::new(center.x + f, 0.0, center.z + f64::from(half)));
                if let (Some(a), Some(b)) = (a, b) {
                    painter.line_segment([a, b], egui::Stroke::new(1.0, c));
                }
                let a = proj.to_screen(DVec3::new(center.x - f64::from(half), 0.0, center.z + f));
                let b = proj.to_screen(DVec3::new(center.x + f64::from(half), 0.0, center.z + f));
                if let (Some(a), Some(b)) = (a, b) {
                    painter.line_segment([a, b], egui::Stroke::new(1.0, c));
                }
            }
        }
    }
}
