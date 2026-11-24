//! 게임 시간과 고정 틱.
//!
//! UE 대응: `UWorld::GetDeltaSeconds()` / `GetTimeSeconds()` + 물리 서브스테핑.
//! 정밀도 규칙(설계 §4.13): 경과 시간은 f64, 프레임 delta는 f32, 고정 틱 누적기는 정수 나노초.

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
    /// 기본 고정 틱 간격: 60Hz.
    pub const DEFAULT_FIXED_STEP_NANOS: u64 = 1_000_000_000 / 60;

    /// 기본 고정 틱 간격을 `Duration`으로.
    pub const DEFAULT_FIXED_STEP: Duration = Duration::from_nanos(Self::DEFAULT_FIXED_STEP_NANOS);

    /// 프레임을 하나 진행한다. 게임 루프만 호출한다.
    ///
    /// `real_delta`가 `max_delta`(기본 250ms)보다 크면 잘라낸다. 디버거에 멈춰 있다가 돌아왔을 때
    /// 고정 틱이 수백 번 몰아서 실행되는 것("죽음의 나선")을 막기 위해서다.
    ///
    /// | 상태 | 이번 프레임의 게임 시간 |
    /// |---|---|
    /// | 진행 중 | `real_delta` × 배속 (최대 `max_delta`) |
    /// | 일시정지 + 단계 진행 대기 | 고정 틱 1개 (`step`마다 정확히 `FixedUpdate` 1회) |
    /// | 일시정지 | 0 |
    pub fn advance(&mut self, real_delta: Duration) {
        self.begin_frame();
        self.apply_delta(real_delta);
    }

    /// 프레임 번호만 올린다. 게임 루프는 이것 → 명령 처리 → [`Time::apply_delta`] 순으로 부른다
    /// (명령이 이번 프레임의 시간 진행 방식을 정할 수 있도록).
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// 이번 프레임의 경과 시간을 적용한다 ([`Time::advance`] 표 참고).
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
    /// 게임 루프는 이 함수가 `false`를 줄 때까지 `FixedUpdate`를 반복한다.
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

    /// 고정 틱 간격(초, f64). 물리처럼 f64로 적분하는 곳에서 쓴다 (정수 나노초에서 바로 계산 = 결정적).
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "틱 간격 나노초는 2^53보다 훨씬 작다"
    )]
    pub fn fixed_delta_secs_f64(&self) -> f64 {
        self.fixed_step_nanos as f64 / 1e9
    }

    /// 지금까지 실행된 고정 틱 수. 네트워크·리플레이의 시간 기준이 된다.
    #[must_use]
    pub fn fixed_tick(&self) -> u64 {
        self.fixed_tick
    }

    /// 일시정지 여부.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// 일시정지를 켜거나 끈다. 일시정지 중에도 프레임 번호는 증가한다 (렌더·도구는 계속 동작).
    /// 일시정지를 풀면 남은 단계 진행 요청은 버린다.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused {
            self.pending_steps = 0;
        }
    }

    /// 일시정지 상태에서 다음 `frames`개 프레임을 고정 틱 하나씩 진행하도록 예약한다.
    /// 일시정지 중이 아니면 먼저 일시정지한다. UE 대응: 에디터의 "Advance Single Frame".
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

    /// 배속을 바꾼다 (0~100). UE 대응: `slomo`.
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
        // 250ms까지만 인정 → 15틱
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
