//! 파티클 효과 에셋 `*.particle.ron`.

use engine_asset::AssetRef;
use engine_graphics::{Color, ImageRect};
use engine_reflect::{Reflect, ron};
use glam::Vec2;

/// 파티클 효과: 뿜는 방식과 입자 하나의 일생.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct ParticleEffect {
    /// 입자 그림 (없으면 단색 사각형)
    pub image: Option<AssetRef>,
    /// 그림 안 영역 (크기 0 = 전체)
    pub rect: ImageRect,
    /// 초당 뿜는 수
    pub rate: f32,
    /// 시작할 때 한 번에 뿜는 수
    pub burst: u32,
    /// 뿜는 시간 (초, 0 = 멈출 때까지)
    pub duration: f32,
    /// 수명 범위 (초)
    pub lifetime: Vec2,
    /// 처음 속력 범위 (월드 단위/초)
    pub speed: Vec2,
    /// 방향 (도, 0 = 오른쪽, 90 = 위)
    pub angle: f32,
    /// 퍼짐 (도, 방향 ± 절반)
    pub spread: f32,
    /// 처음 위치를 퍼뜨리는 반지름
    pub radius: f32,
    /// 중력 가속도
    pub gravity: Vec2,
    /// 감속 (초당 비율)
    pub drag: f32,
    /// 크기 (시작, 끝)
    pub size: Vec2,
    /// 시작 색
    pub start_color: Color,
    /// 끝 색
    pub end_color: Color,
    /// 동시에 살아 있는 최대 수
    pub max: u32,
    /// 입자가 이미터를 따라 움직인다 (끄면 뿜은 자리에 남는다)
    pub local: bool,
}

impl Default for ParticleEffect {
    fn default() -> Self {
        Self {
            image: None,
            rect: ImageRect::default(),
            rate: 20.0,
            burst: 0,
            duration: 0.0,
            lifetime: Vec2::new(1.0, 1.0),
            speed: Vec2::new(20.0, 40.0),
            angle: 90.0,
            spread: 30.0,
            radius: 0.0,
            gravity: Vec2::ZERO,
            drag: 0.0,
            size: Vec2::new(4.0, 4.0),
            start_color: Color::WHITE,
            end_color: Color::WHITE.with_alpha(0.0),
            max: 1000,
            local: false,
        }
    }
}

impl ParticleEffect {
    /// 텍스트를 읽고 검사한다. 빠진 필드는 기본값.
    ///
    /// # Errors
    /// 문법·타입 오류, 또는 [`ParticleEffect::check`]의 문제.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value = ron::from_str(text).map_err(|e| e.to_string())?;
        let effect = Self::from_value(&value).map_err(|e| e.to_string())?;
        let problems = effect.check();
        if problems.is_empty() {
            Ok(effect)
        } else {
            Err(problems.join("; "))
        }
    }

    /// 문제 목록 (비었으면 정상).
    #[must_use]
    pub fn check(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.lifetime.x <= 0.0 || self.lifetime.y < self.lifetime.x {
            problems.push("lifetime은 0보다 크고 (최소, 최대) 순이어야 합니다".to_owned());
        }
        if self.speed.y < self.speed.x {
            problems.push("speed는 (최소, 최대) 순이어야 합니다".to_owned());
        }
        if self.rate < 0.0 || self.duration < 0.0 || self.drag < 0.0 {
            problems.push("rate·duration·drag는 0 이상이어야 합니다".to_owned());
        }
        if self.rate == 0.0 && self.burst == 0 {
            problems.push("rate와 burst가 모두 0이면 아무것도 뿜지 않습니다".to_owned());
        }
        if self.max == 0 {
            problems.push("max가 0입니다".to_owned());
        }
        problems
    }
}
