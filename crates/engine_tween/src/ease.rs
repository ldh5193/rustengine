//! 이징 곡선.

use engine_reflect::Reflect;

/// 0~1 진행을 0~1(넘칠 수 있음) 값으로 바꾸는 곡선 (DOTween·UE Ease 이름).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ease {
    /// 일정한 속도
    Linear,
    /// 천천히 시작
    InQuad,
    /// 천천히 끝 (기본)
    #[default]
    OutQuad,
    /// 천천히 시작·끝
    InOutQuad,
    /// 더 천천히 시작
    InCubic,
    /// 더 천천히 끝
    OutCubic,
    /// 더 천천히 시작·끝
    InOutCubic,
    /// 사인 곡선으로 시작·끝
    InOutSine,
    /// 끝을 살짝 넘었다 돌아옴
    OutBack,
    /// 끝에서 출렁임
    OutElastic,
    /// 끝에서 튕김
    OutBounce,
}

impl Ease {
    /// 곡선 값.
    #[must_use]
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::InQuad => t * t,
            Self::OutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Self::InOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
                }
            }
            Self::InCubic => t * t * t,
            Self::OutCubic => 1.0 - (1.0 - t).powi(3),
            Self::InOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Self::InOutSine => -((std::f32::consts::PI * t).cos() - 1.0) / 2.0,
            Self::OutBack => {
                let c1 = 1.701_58;
                let c3 = c1 + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
            }
            Self::OutElastic => {
                if t <= 0.0 || t >= 1.0 {
                    t
                } else {
                    let c4 = std::f32::consts::TAU / 3.0;
                    2f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
                }
            }
            Self::OutBounce => bounce(t),
        }
    }
}

fn bounce(t: f32) -> f32 {
    let (n1, d1) = (7.5625, 2.75);
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984_375
    }
}
