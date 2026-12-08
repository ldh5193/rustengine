//! 게임 시간(일시정지·배속·단계 진행)과 고정 틱.

use std::time::Duration;

/// 시간 리소스. 게임 루프가 매 프레임 갱신한다.
#[derive(Debug, Clone)]
pub struct Time {
    frame: u64,
    delta: Duration,
    elapsed_secs: f64,
    fixed_step_nanos: u64,
    fixed_accum_nanos: u64,
    fixed_tick: u64,
    max_delta: Duration,
    paused: bool,
    scale: f64,
    pending_steps: u32,
}

impl Default for Time {
    fn default() -> Self {
        Self {
            frame: 0,
            delta: Duration::ZERO,
            elapsed_secs: 0.0,
            fixed_step_nanos: Self::DEFAULT_FIXED_STEP_NANOS,
            fixed_accum_nanos: 0,
            fixed_tick: 0,
            max_delta: Duration::from_millis(250),
            paused: false,
            scale: 1.0,
            pending_steps: 0,
        }
    }
}

impl Time {
    /// 기본 고정 틱 수 (초당).
    pub const DEFAULT_FIXED_HZ: u64 = 60;

    /// 기본 고정 틱 간격 (ns).
    pub const DEFAULT_FIXED_STEP_NANOS: u64 = 1_000_000_000 / Self::DEFAULT_FIXED_HZ;

    /// 기본 고정 틱 간격을 `Duration`으로.
    pub const DEFAULT_FIXED_STEP: Duration = Duration::from_nanos(Self::DEFAULT_FIXED_STEP_NANOS);

    /// 프레임을 하나 진행한다 (`real_delta`는 `max_delta`로 자른다).
    pub fn advance(&mut self, real_delta: Duration) {
        self.begin_frame();
        self.apply_delta(real_delta);
    }

    /// 프레임 번호만 올린다. 이어서 [`Time::apply_delta`]를 부른다.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// 이번 프레임의 경과 시간을 적용한다.
    pub fn apply_delta(&mut self, real_delta: Duration) {
        let delta = if !self.paused {
            real_delta.min(self.max_delta).mul_f64(self.scale)
        } else if self.pending_steps > 0 {
            self.pending_steps -= 1;
            Duration::from_nanos(self.fixed_step_nanos)
        } else {
            Duration::ZERO
        };
        self.delta = delta;
        self.elapsed_secs += delta.as_secs_f64();
        let nanos = u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX);
        self.fixed_accum_nanos = self.fixed_accum_nanos.saturating_add(nanos);
    }

    /// 누적된 시간에서 고정 틱 하나를 꺼낸다. 꺼냈으면 `true`.
    pub fn expend_fixed_step(&mut self) -> bool {
        if self.fixed_accum_nanos >= self.fixed_step_nanos {
            self.fixed_accum_nanos -= self.fixed_step_nanos;
            self.fixed_tick += 1;
            true
        } else {
            false
        }
    }

    /// 현재 프레임 번호. 첫 프레임이 1이다 (0은 루프 시작 전).
    #[must_use]
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// 이번 프레임의 경과 시간(초).
    #[must_use]
    pub fn delta_secs(&self) -> f32 {
        self.delta.as_secs_f32()
    }

    /// 시작 후 누적 경과 시간(초). 일시정지 중에는 늘지 않는다.
    #[must_use]
    pub fn elapsed_secs(&self) -> f64 {
        self.elapsed_secs
    }

    /// 고정 틱 간격(초).
    #[must_use]
    pub fn fixed_delta_secs(&self) -> f32 {
        Duration::from_nanos(self.fixed_step_nanos).as_secs_f32()
    }

    /// 고정 틱 간격(초, f64).
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "틱 간격 나노초는 2^53보다 훨씬 작다"
    )]
    pub fn fixed_delta_secs_f64(&self) -> f64 {
        self.fixed_step_nanos as f64 / 1e9
    }

    /// 마지막 고정 틱 뒤 남은 시간의 틱 비율 (0~1, 렌더 보간 계수).
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "틱 간격 안의 나노초 비율 (0~1)"
    )]
    pub fn fixed_overstep(&self) -> f32 {
        (self.fixed_accum_nanos as f64 / self.fixed_step_nanos.max(1) as f64).clamp(0.0, 1.0) as f32
    }

    /// 지금까지 실행된 고정 틱 수.
    #[must_use]
    pub fn fixed_tick(&self) -> u64 {
        self.fixed_tick
    }

    /// 일시정지 여부.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// 일시정지를 켜거나 끈다. 풀면 남은 단계 진행 요청은 버린다.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused {
            self.pending_steps = 0;
        }
    }

    /// 다음 `frames`개 프레임을 고정 틱 하나씩 진행하도록 예약한다 (일시정지도 켠다).
    pub fn request_steps(&mut self, frames: u32) {
        self.paused = true;
        self.pending_steps = self.pending_steps.saturating_add(frames);
    }

    /// 아직 진행하지 않은 단계 수.
    #[must_use]
    pub fn pending_steps(&self) -> u32 {
        self.pending_steps
    }

    /// 배속. 1.0이 실제 속도.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// 배속을 바꾼다 (0~100).
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = if scale.is_finite() {
            scale.clamp(0.0, 100.0)
        } else {
            1.0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::Time;
    use std::time::Duration;

    fn drain(time: &mut Time) -> u32 {
        let mut n = 0;
        while time.expend_fixed_step() {
            n += 1;
        }
        n
    }

    #[test]
    fn one_second_gives_sixty_fixed_ticks() {
        let mut time = Time::default();
        for _ in 0..4 {
            time.advance(Duration::from_millis(250));
        }
        assert_eq!(drain(&mut time), 60);
        assert_eq!(time.frame(), 4);
        assert!((time.elapsed_secs() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn huge_delta_is_clamped() {
        let mut time = Time::default();
        time.advance(Duration::from_secs(10));
        assert_eq!(drain(&mut time), 15);
    }

    #[test]
    fn steps_advance_one_fixed_tick_each_while_paused() {
        let mut time = Time::default();
        time.request_steps(2);
        assert!(time.is_paused());
        for expected in [1, 1, 0] {
            time.advance(Duration::from_millis(100));
            assert_eq!(drain(&mut time), expected);
        }
        assert_eq!(time.fixed_tick(), 2);
    }

    #[test]
    fn scale_multiplies_delta() {
        let mut time = Time::default();
        time.set_scale(0.5);
        time.advance(Duration::from_millis(200));
        assert!((time.elapsed_secs() - 0.1).abs() < 1e-9);
    }

    #[test]
    fn paused_time_does_not_advance() {
        let mut time = Time::default();
        time.set_paused(true);
        time.advance(Duration::from_millis(100));
        assert_eq!(time.frame(), 1);
        assert_eq!(time.delta_secs().to_bits(), 0.0_f32.to_bits());
        assert_eq!(drain(&mut time), 0);
    }
}
