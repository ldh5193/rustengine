//! 광원: 해·점·스폿·환경광.

use engine_ecs::Component;
use engine_reflect::Reflect;

use crate::Color;

/// 해 (평행광). 방향 = `Transform`의 -Z, 세기는 lux.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 조도 (lux)
    pub illuminance: f32,
    /// 그림자를 드리운다 (해 하나만)
    pub shadows: bool,
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            illuminance: 10_000.0,
            shadows: true,
        }
    }
}

/// 점광원. 세기는 lumen, `range` 밖은 0.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(default)]
pub struct PointLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 광속 (lumen)
    pub intensity: f32,
    /// 영향 반경 (m)
    pub range: f32,
    /// 그림자 (큐브 6면, 그림자 켠 빛 수에 한도)
    pub shadows: bool,
}

impl Default for PointLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 100_000.0,
            range: 20.0,
            shadows: false,
        }
    }
}

/// 스폿 라이트: `Transform`의 -Z 방향 원뿔. 세기는 lumen (같은 광속의 점광원과 원뿔 안 밝기가 같다).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(default)]
pub struct SpotLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 광속 (lumen)
    pub intensity: f32,
    /// 영향 반경 (m)
    pub range: f32,
    /// 안쪽 원뿔 반각 (도, 이 안은 최대 밝기)
    pub inner_angle: f32,
    /// 바깥 원뿔 반각 (도, 밖은 0)
    pub outer_angle: f32,
    /// 그림자
    pub shadows: bool,
}

impl Default for SpotLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 100_000.0,
            range: 20.0,
            inner_angle: 20.0,
            outer_angle: 30.0,
            shadows: true,
        }
    }
}

/// 사방에서 오는 고른 빛. 여럿이면 처음 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AmbientLight {
    /// 색 (선형)
    pub color: Color,
    /// 밝기 (cd/m²)
    pub brightness: f32,
}

impl Default for AmbientLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            brightness: 300.0,
        }
    }
}
