//! 3D 카메라.

use engine_ecs::Component;
use engine_reflect::Reflect;

/// 3D 카메라 (원근 투영). 여럿이면 `order`가 큰 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera3d {
    /// 세로 시야각 (도)
    pub fov_degrees: f32,
    /// 가까운 평면 (m)
    pub near: f32,
    /// 노출 EV100. 클수록 어둡게 찍힌다
    pub exposure_ev100: f32,
    /// 우선순위
    pub order: i32,
    /// 가장자리 계단 줄이기 (톤매핑 안 FXAA)
    pub antialias: bool,
    /// 멀티샘플 안티에일리어싱 표본 수 (1 = 끔, 2 이상 = 4×)
    pub msaa: u32,
    /// 시간 안티에일리어싱 (켜면 FXAA 대신, 깊이 프리패스 사용)
    pub taa: bool,
    /// 가림 컬링: 불투명 물체 뒤에 완전히 숨은 물체를 그리지 않는다 (몇 프레임 전 깊이 기준)
    pub occlusion_culling: bool,
    /// 3D 장면을 그리는 크기의 화면 대비 비율 (0.25..1, 1 = 화면 크기). 작으면 화면 크기로 키워 보여 준다
    pub render_scale: f32,
    /// 키울 때 가장자리를 또렷하게 하는 세기 (0..1, `render_scale`이 1보다 작을 때만)
    pub sharpen: f32,
}

impl Default for Camera3d {
    fn default() -> Self {
        Self {
            fov_degrees: 60.0,
            near: 0.05,
            exposure_ev100: 9.7,
            order: 0,
            antialias: true,
            msaa: 1,
            taa: false,
            occlusion_culling: false,
            render_scale: 1.0,
            sharpen: 0.5,
        }
    }
}

impl Camera3d {
    /// 노출 EV100 → 곱할 배율 (물리 기반: 1 / (1.2 · 2^EV100)).
    #[must_use]
    pub fn exposure(&self) -> f32 {
        1.0 / (1.2 * self.exposure_ev100.exp2())
    }
}
