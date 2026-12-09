//! 화면 투영: 월드 ↔ 화면 변환과 광선.

use engine_ui::egui;
use glam::{DVec2, DVec3, Mat4, Quat, Vec3, Vec4};

use super::{EditorCamera, ViewMode};

/// 이번 프레임의 화면 투영 (egui 포인트 기준).
#[derive(Debug, Clone, Copy)]
pub struct Projection {
    /// 화면 크기 (포인트).
    pub screen: egui::Vec2,
    /// 보기 방식 (2D 또는 3D).
    pub mode: ViewMode,
    /// 2D 화면 가운데 월드 좌표.
    center: DVec2,
    /// 월드 1단위당 포인트.
    points_per_unit: f64,
    eye: DVec3,
    rotation: Quat,
    view_proj: Mat4,
    fov: f32,
}

impl Projection {
    /// 카메라와 화면 크기(포인트)에서 만든다. 2D `zoom`은 게임 `Camera2d.zoom`처럼 포인트 기준이다.
    #[must_use]
    pub fn new(camera: &EditorCamera, screen: egui::Vec2) -> Self {
        let aspect = (screen.x / screen.y.max(1.0)).max(1e-4);
        let fov = camera.fov_degrees.to_radians().max(0.01);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, aspect, 0.05);
        let rotation = camera.rotation();
        Self {
            screen,
            mode: camera.mode,
            center: camera.center,
            points_per_unit: f64::from(camera.zoom.max(1e-4)),
            eye: camera.eye(),
            rotation,
            view_proj: proj * Mat4::from_quat(rotation.inverse()),
            fov,
        }
    }

    /// 월드 1단위가 몇 포인트인지 (2D).
    #[must_use]
    pub fn points_per_unit(&self) -> f64 {
        self.points_per_unit
    }

    /// 월드 → 화면. 카메라 뒤면 `None`.
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "화면 좌표는 f32")]
    pub fn to_screen(&self, p: DVec3) -> Option<egui::Pos2> {
        match self.mode {
            ViewMode::TwoD => {
                let d = (DVec2::new(p.x, p.y) - self.center) * self.points_per_unit;
                Some(egui::pos2(
                    self.screen.x * 0.5 + d.x as f32,
                    self.screen.y * 0.5 - d.y as f32,
                ))
            }
            ViewMode::ThreeD => {
                let rel = (p - self.eye).as_vec3();
                let clip = self.view_proj * Vec4::new(rel.x, rel.y, rel.z, 1.0);
                if clip.w <= 1e-5 {
                    return None;
                }
                let ndc = clip / clip.w;
                Some(egui::pos2(
                    f32::midpoint(ndc.x, 1.0) * self.screen.x,
                    (1.0 - ndc.y) * 0.5 * self.screen.y,
                ))
            }
        }
    }

    /// 2D: 화면 → 월드 (z = 0).
    #[must_use]
    pub fn to_world_2d(&self, pos: egui::Pos2) -> DVec2 {
        let dx = f64::from(pos.x - self.screen.x * 0.5);
        let dy = f64::from(self.screen.y * 0.5 - pos.y);
        self.center + DVec2::new(dx, dy) / self.points_per_unit
    }

    /// 3D: 화면 점을 지나는 광선 (시작점 = 카메라, 방향 정규화).
    #[must_use]
    pub fn ray(&self, pos: egui::Pos2) -> (DVec3, DVec3) {
        let ndc_x = pos.x / self.screen.x.max(1.0) * 2.0 - 1.0;
        let ndc_y = 1.0 - pos.y / self.screen.y.max(1.0) * 2.0;
        let half_h = (self.fov * 0.5).tan();
        let aspect = self.screen.x / self.screen.y.max(1.0);
        let dir = self.rotation * Vec3::new(ndc_x * half_h * aspect, ndc_y * half_h, -1.0);
        (self.eye, dir.normalize().as_dvec3())
    }

    /// 3D: 화면 점이 가리키는 바닥(y = 0) 위치. 바닥과 평행하면 카메라 앞 10 m.
    #[must_use]
    pub fn ground(&self, pos: egui::Pos2) -> DVec3 {
        let (origin, dir) = self.ray(pos);
        if dir.y.abs() > 1e-6 {
            let t = -origin.y / dir.y;
            if t > 0.0 {
                return origin + dir * t;
            }
        }
        origin + dir * 10.0
    }

    /// 3D: 카메라 오른쪽·위 (월드).
    #[must_use]
    pub fn camera_axes(&self) -> (DVec3, DVec3) {
        (
            (self.rotation * Vec3::X).as_dvec3(),
            (self.rotation * Vec3::Y).as_dvec3(),
        )
    }

    /// 3D: 점 `p` 근처에서 화면 1포인트가 월드 몇 m인지.
    #[must_use]
    pub fn units_per_point(&self, p: DVec3) -> f64 {
        match self.mode {
            ViewMode::TwoD => 1.0 / self.points_per_unit,
            ViewMode::ThreeD => {
                let depth = (p - self.eye).length().max(0.01);
                depth * f64::from((self.fov * 0.5).tan()) * 2.0 / f64::from(self.screen.y.max(1.0))
            }
        }
    }
}
