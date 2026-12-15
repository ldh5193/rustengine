//! 기즈모: 손잡이 판정·그리기와 드래그를 트랜스폼으로 바꾸기.

use engine_ecs::{Entity, World};
use engine_transform::{GlobalTransform, Transform};
use engine_ui::egui;
use glam::{DQuat, DVec3};

use super::{GizmoMode, Projection, Snap, ViewMode};

/// 기즈모 손잡이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// 축 하나 (0 = X, 1 = Y, 2 = Z).
    Axis(usize),
    /// 가운데 (자유 이동 / 균일 크기 / 화면 축 회전).
    Center,
}

/// 진행 중인 기즈모 드래그.
#[derive(Debug, Clone)]
pub struct GizmoDrag {
    /// 대상 키.
    pub key: String,
    /// 잡은 손잡이.
    pub handle: Handle,
    /// 종류.
    pub mode: GizmoMode,
    /// 시작 마우스 위치.
    pub start_mouse: egui::Pos2,
    /// 시작 로컬 트랜스폼.
    pub start_local: Transform,
    /// 시작 월드 트랜스폼.
    pub start_global: GlobalTransform,
    /// 부모 월드 트랜스폼 (없으면 원점).
    pub parent: GlobalTransform,
    /// 함께 선택해 같이 움직이는 것: (키, 미리 보기 엔티티, 시작 로컬 트랜스폼).
    pub others: Vec<(String, engine_ecs::Entity, Transform)>,
}

/// 주 선택이 `from` → `to`로 바뀐 만큼 다른 선택도 바꾼다 (위치는 더하고, 회전은 곱하고, 크기는 비율로).
#[must_use]
pub fn follow(from: &Transform, to: &Transform, start: &Transform) -> Transform {
    let ratio = |a: f32, b: f32| if a.abs() > 1e-6 { b / a } else { 1.0 };
    let scale = glam::Vec3::new(
        ratio(from.scale.x, to.scale.x),
        ratio(from.scale.y, to.scale.y),
        ratio(from.scale.z, to.scale.z),
    );
    Transform {
        translation: start.translation + (to.translation - from.translation),
        rotation: (to.rotation * from.rotation.inverse() * start.rotation).normalize(),
        scale: start.scale * scale,
    }
}

/// 손잡이를 그릴 위치 (화면): (축 끝 3개, 가운데).
#[must_use]
pub fn handle_points(
    proj: &Projection,
    origin: DVec3,
) -> Option<([Option<egui::Pos2>; 3], egui::Pos2)> {
    let center = proj.to_screen(origin)?;
    let length = 70.0 * proj.units_per_point(origin);
    let axes = [DVec3::X, DVec3::Y, DVec3::Z];
    let mut ends = [None; 3];
    for (i, axis) in axes.iter().enumerate() {
        if proj.mode == ViewMode::TwoD && i == 2 {
            continue;
        }
        ends[i] = proj.to_screen(origin + *axis * length);
    }
    Some((ends, center))
}

/// 축 색 (X 빨강, Y 초록, Z 파랑).
#[must_use]
pub fn axis_color(i: usize, hot: bool) -> egui::Color32 {
    let base = match i {
        0 => egui::Color32::from_rgb(230, 70, 70),
        1 => egui::Color32::from_rgb(90, 210, 90),
        _ => egui::Color32::from_rgb(80, 140, 255),
    };
    if hot {
        egui::Color32::from_rgb(255, 230, 90)
    } else {
        base
    }
}

fn distance_to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// 회전 고리 (월드 축 둘레 원) 화면 점들.
#[must_use]
pub fn ring(proj: &Projection, origin: DVec3, axis: usize) -> Vec<egui::Pos2> {
    let radius = 60.0 * proj.units_per_point(origin);
    let (u, v) = match axis {
        0 => (DVec3::Y, DVec3::Z),
        1 => (DVec3::Z, DVec3::X),
        _ => (DVec3::X, DVec3::Y),
    };
    (0..=48)
        .filter_map(|i| {
            let a = f64::from(i) / 48.0 * std::f64::consts::TAU;
            proj.to_screen(origin + (u * a.cos() + v * a.sin()) * radius)
        })
        .collect()
}

/// 마우스 아래 손잡이.
#[must_use]
pub fn hit_handle(
    proj: &Projection,
    origin: DVec3,
    mode: GizmoMode,
    mouse: egui::Pos2,
) -> Option<Handle> {
    let (ends, center) = handle_points(proj, origin)?;
    if mouse.distance(center) < 9.0 {
        return Some(Handle::Center);
    }
    if mode == GizmoMode::Rotate {
        let axes: &[usize] = if proj.mode == ViewMode::TwoD {
            &[2]
        } else {
            &[0, 1, 2]
        };
        for &axis in axes {
            let points = ring(proj, origin, axis);
            if points
                .windows(2)
                .any(|w| distance_to_segment(mouse, w[0], w[1]) < 6.0)
            {
                return Some(Handle::Axis(axis));
            }
        }
        return None;
    }
    for (i, end) in ends.iter().enumerate() {
        if let Some(end) = end
            && distance_to_segment(mouse, center, *end) < 7.0
        {
            return Some(Handle::Axis(i));
        }
    }
    None
}

/// 기즈모를 그린다.
pub fn paint_gizmo(
    painter: &egui::Painter,
    proj: &Projection,
    origin: DVec3,
    mode: GizmoMode,
    hot: Option<Handle>,
) {
    let Some((ends, center)) = handle_points(proj, origin) else {
        return;
    };
    match mode {
        GizmoMode::Rotate => {
            let axes: &[usize] = if proj.mode == ViewMode::TwoD {
                &[2]
            } else {
                &[0, 1, 2]
            };
            for &axis in axes {
                let points = ring(proj, origin, axis);
                let color = axis_color(axis, hot == Some(Handle::Axis(axis)));
                painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, color)));
            }
        }
        GizmoMode::Move | GizmoMode::Scale => {
            for (i, end) in ends.iter().enumerate() {
                let Some(end) = end else {
                    continue;
                };
                let color = axis_color(i, hot == Some(Handle::Axis(i)));
                painter.line_segment([center, *end], egui::Stroke::new(3.0, color));
                if mode == GizmoMode::Move {
                    painter.circle_filled(*end, 5.0, color);
                } else {
                    painter.rect_filled(
                        egui::Rect::from_center_size(*end, egui::vec2(9.0, 9.0)),
                        0.0,
                        color,
                    );
                }
            }
        }
    }
    let center_color = if hot == Some(Handle::Center) {
        egui::Color32::from_rgb(255, 230, 90)
    } else {
        egui::Color32::from_gray(230)
    };
    painter.rect_stroke(
        egui::Rect::from_center_size(center, egui::vec2(12.0, 12.0)),
        0.0,
        egui::Stroke::new(2.0, center_color),
        egui::StrokeKind::Middle,
    );
}

/// 드래그 중 마우스 위치 → 새 로컬 트랜스폼.
#[must_use]
pub fn drag_transform(
    drag: &GizmoDrag,
    proj: &Projection,
    mouse: egui::Pos2,
    snap: Option<&Snap>,
) -> Transform {
    match drag.mode {
        GizmoMode::Move => drag_move(drag, proj, mouse, snap),
        GizmoMode::Rotate => drag_rotate(drag, proj, mouse, snap),
        GizmoMode::Scale => drag_scale(drag, proj, mouse, snap),
    }
}

/// 이동 드래그: 화면 이동량을 월드 이동으로 바꿔 부모 공간 위치에 더한다.
fn drag_move(
    drag: &GizmoDrag,
    proj: &Projection,
    mouse: egui::Pos2,
    snap: Option<&Snap>,
) -> Transform {
    let origin = drag.start_global.translation;
    let delta = mouse - drag.start_mouse;
    let mut local = drag.start_local;
    let parent_rot = drag.parent.rotation.as_dquat();
    let parent_scale = drag.parent.scale.as_dvec3().max(DVec3::splat(1e-9));
    let world_delta = match drag.handle {
        Handle::Center => match proj.mode {
            ViewMode::TwoD => {
                DVec3::new(f64::from(delta.x), f64::from(-delta.y), 0.0) / proj.points_per_unit()
            }
            ViewMode::ThreeD => {
                let (right, up) = proj.camera_axes();
                let k = proj.units_per_point(origin);
                (right * f64::from(delta.x) - up * f64::from(delta.y)) * k
            }
        },
        Handle::Axis(i) => {
            let axis = [DVec3::X, DVec3::Y, DVec3::Z][i];
            let (Some(a), Some(b)) = (proj.to_screen(origin), proj.to_screen(origin + axis)) else {
                return local;
            };
            let screen_axis = b - a;
            let per_unit = screen_axis.length();
            if per_unit < 1e-4 {
                return local;
            }
            let along = delta.dot(screen_axis / per_unit) / per_unit;
            axis * f64::from(along)
        }
    };
    let mut target = origin + world_delta;
    if let Some(snap) = snap {
        let step = if proj.mode == ViewMode::TwoD {
            snap.move_2d
        } else {
            snap.move_3d
        }
        .max(1e-6);
        target = (target / step).round() * step;
    }
    let world_move = target - origin;
    local.translation =
        drag.start_local.translation + (parent_rot.inverse() * world_move) / parent_scale;
    local
}

/// 회전 드래그: 기즈모 중심 둘레로 마우스가 돈 각만큼 축 둘레로 돌린다.
fn drag_rotate(
    drag: &GizmoDrag,
    proj: &Projection,
    mouse: egui::Pos2,
    snap: Option<&Snap>,
) -> Transform {
    let origin = drag.start_global.translation;
    let mut local = drag.start_local;
    let parent_rot = drag.parent.rotation.as_dquat();
    let Some(center) = proj.to_screen(origin) else {
        return local;
    };
    let a0 = (drag.start_mouse - center).angle();
    let a1 = (mouse - center).angle();
    let mut angle = f64::from(a1 - a0);
    let axis = match drag.handle {
        Handle::Axis(i) => [DVec3::X, DVec3::Y, DVec3::Z][i],
        Handle::Center => match proj.mode {
            ViewMode::TwoD => DVec3::Z,
            ViewMode::ThreeD => -(proj.camera_axes().0.cross(proj.camera_axes().1)),
        },
    };
    // 화면 y가 아래로 커지므로 축이 카메라를 향하면 반대로.
    let toward_camera = match proj.mode {
        ViewMode::TwoD => true,
        ViewMode::ThreeD => {
            let (right, up) = proj.camera_axes();
            axis.dot(right.cross(up)) > 0.0
        }
    };
    if toward_camera {
        angle = -angle;
    }
    if let Some(snap) = snap {
        let step = snap.angle.max(0.01).to_radians();
        angle = (angle / step).round() * step;
    }
    let spin = DQuat::from_axis_angle(axis.normalize_or(DVec3::Z), angle);
    let world_rot = spin * drag.start_global.rotation.as_dquat();
    local.rotation = (parent_rot.inverse() * world_rot).normalize().as_quat();
    local
}

/// 크기 드래그: 끈 거리에 비례해 전체 또는 한 축의 크기를 바꾼다.
#[expect(clippy::cast_possible_truncation, reason = "크기는 f32")]
#[expect(clippy::many_single_char_names, reason = "화면 축 끝점 a, b와 배율 f")]
fn drag_scale(
    drag: &GizmoDrag,
    proj: &Projection,
    mouse: egui::Pos2,
    snap: Option<&Snap>,
) -> Transform {
    let origin = drag.start_global.translation;
    let delta = mouse - drag.start_mouse;
    let mut local = drag.start_local;
    let factor = |d: f32| (1.0 + f64::from(d) / 80.0).max(0.01);
    match drag.handle {
        Handle::Center => {
            let f = factor(delta.x - delta.y);
            local.scale = (drag.start_local.scale.as_dvec3() * f).as_vec3();
        }
        Handle::Axis(i) => {
            let axis = [DVec3::X, DVec3::Y, DVec3::Z][i];
            let (Some(a), Some(b)) = (proj.to_screen(origin), proj.to_screen(origin + axis)) else {
                return local;
            };
            let dir = (b - a).normalized();
            let f = factor(delta.dot(dir));
            let mut s = drag.start_local.scale;
            s[i] = (f64::from(s[i]) * f) as f32;
            local.scale = s;
        }
    }
    if let Some(snap) = snap {
        let step = snap.scale.max(0.001);
        local.scale = (local.scale / step).round() * step;
    }
    local
}

/// 엔티티 키의 (로컬, 월드, 부모 월드) 트랜스폼.
#[must_use]
pub fn transforms_of(
    world: &World,
    entity: Entity,
) -> Option<(Transform, GlobalTransform, GlobalTransform)> {
    let local = *world.get::<Transform>(entity)?;
    let global = world
        .get::<GlobalTransform>(entity)
        .copied()
        .unwrap_or_default();
    let parent = world
        .parent(entity)
        .and_then(|p| world.get::<GlobalTransform>(p).copied())
        .unwrap_or_default();
    Some((local, global, parent))
}
