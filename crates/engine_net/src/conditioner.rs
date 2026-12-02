//! 링크 조건기: 지연·지터·손실(길버트–엘리엇 버스트)·중복을 시드 고정 난수로 흉내 낸다.

use std::time::Duration;

use engine_app::Rng;

/// 조건 설정. 기본값은 "완벽한 링크" (지연·손실 없음).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkConditioner {
    /// 한 방향 지연 (왕복이면 두 배)
    pub latency: Duration,
    /// 지연에 더하는 `[0, jitter)` 무작위 지연
    pub jitter: Duration,
    /// 평균 손실률 `0.0..1.0`
    pub loss: f64,
    /// 평균 연속 손실 길이 (패킷 수, 1 이상)
    pub burst: f64,
    /// 중복 전달 확률
    pub duplicate: f64,
}

impl Default for LinkConditioner {
    fn default() -> Self {
        Self {
            latency: Duration::ZERO,
            jitter: Duration::ZERO,
            loss: 0.0,
            burst: 1.0,
            duplicate: 0.0,
        }
    }
}

impl LinkConditioner {
    /// 지연(ms)과 손실률로.
    #[must_use]
    pub fn new(latency_ms: u64, loss: f64) -> Self {
        Self {
            latency: Duration::from_millis(latency_ms),
            loss,
            ..Self::default()
        }
    }

    /// 지터(ms).
    #[must_use]
    pub fn with_jitter(mut self, jitter_ms: u64) -> Self {
        self.jitter = Duration::from_millis(jitter_ms);
        self
    }

    /// 평균 연속 손실 길이.
    #[must_use]
    pub fn with_burst(mut self, burst: f64) -> Self {
        self.burst = burst;
        self
    }

    /// 중복 확률.
    #[must_use]
    pub fn with_duplicate(mut self, duplicate: f64) -> Self {
        self.duplicate = duplicate;
        self
    }

    /// 아무것도 하지 않는 링크인지.
    #[must_use]
    pub fn is_perfect(&self) -> bool {
        *self == Self::default()
    }
}

/// 길버트–엘리엇 전이 확률 (좋음 → 나쁨 `p`, 나쁨 → 좋음 `r`). 정상 상태 손실률 = `loss`.
fn transitions(loss: f64, burst: f64) -> (f64, f64) {
    let loss = loss.clamp(0.0, 1.0);
    if loss >= 1.0 {
        return (1.0, 0.0);
    }
    let r = 1.0 / burst.max(1.0);
    let p = loss * r / (1.0 - loss);
    if p <= 1.0 {
        (p, r)
    } else {
        (1.0, (1.0 - loss) / loss)
    }
}

/// 한 방향 링크의 상태 (조건 + 난수 + 길버트–엘리엇 상태).
#[derive(Debug, Clone)]
pub struct Link {
    /// 조건
    pub conditioner: LinkConditioner,
    rng: Rng,
    bad: bool,
    /// 지금까지 보낸 패킷 수
    pub sent: u64,
    /// 지금까지 버린 패킷 수
    pub dropped: u64,
}

impl Link {
    /// 시드로 만든다.
    #[must_use]
    pub fn new(conditioner: LinkConditioner, seed: u64) -> Self {
        Self {
            conditioner,
            rng: Rng::new(seed),
            bad: false,
            sent: 0,
            dropped: 0,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "53비트 정수는 f64로 정확히 표현된다"
    )]
    fn unit(&mut self) -> f64 {
        (self.rng.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// 패킷 하나를 보낼 때: 도착까지 걸릴 지연 목록 (비었으면 잃음, 둘이면 중복).
    pub fn schedule(&mut self) -> Vec<Duration> {
        self.sent += 1;
        let c = self.conditioner;
        if c.is_perfect() {
            return vec![Duration::ZERO];
        }
        let (p, r) = transitions(c.loss, c.burst);
        let flip = self.unit();
        self.bad = if self.bad { flip >= r } else { flip < p };
        if self.bad {
            self.dropped += 1;
            return Vec::new();
        }
        let copies = if self.unit() < c.duplicate { 2 } else { 1 };
        (0..copies)
            .map(|_| c.latency + c.jitter.mul_f64(self.unit()))
            .collect()
    }
}
