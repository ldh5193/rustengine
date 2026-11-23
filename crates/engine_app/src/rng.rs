//! 결정적 난수 (`SplitMix64`).
//!
//! 게임플레이 시뮬레이션은 이 리소스로만 난수를 얻는다 (설계 §4.12 규칙 3).
//! 같은 `--seed`면 같은 순서의 값이 나오므로 버그 재현·리플레이·네트워크 예측이 가능하다.
//! UE 대응: `FRandomStream` (시드 고정 난수열).

/// 시드 고정 난수 생성기. `DefaultPlugins`가 `--seed` 값으로 리소스를 넣는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// 시드로 만든다.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// 64비트 난수.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `[0, 1)` 범위 실수. 24비트 정밀도.
    #[expect(
        clippy::cast_precision_loss,
        reason = "24비트 정수는 f32로 정확히 표현된다"
    )]
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1_u32 << 24) as f32
    }

    /// `[min, max)` 범위 실수.
    pub fn range_f32(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }

    /// `[min, max)` 범위 정수. `min >= max`면 `min`. (나머지 연산의 편향은 2^-32 수준으로 무시)
    pub fn range_u32(&mut self, min: u32, max: u32) -> u32 {
        if min >= max {
            return min;
        }
        let span = u64::from(max - min);
        min + u32::try_from(self.next_u64() % span).unwrap_or(0)
    }

    /// 확률 `p`로 `true`.
    pub fn chance(&mut self, p: f32) -> bool {
        self.next_f32() < p
    }
}

#[cfg(test)]
mod tests {
    use super::Rng;

    #[test]
    fn same_seed_same_sequence() {
        let a: Vec<u64> = std::iter::repeat_with({
            let mut r = Rng::new(42);
            move || r.next_u64()
        })
        .take(5)
        .collect();
        let b: Vec<u64> = std::iter::repeat_with({
            let mut r = Rng::new(42);
            move || r.next_u64()
        })
        .take(5)
        .collect();
        assert_eq!(a, b);
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }

    #[test]
    fn ranges_stay_in_bounds() {
        let mut rng = Rng::new(7);
        for _ in 0..10_000 {
            let f = rng.range_f32(-2.0, 3.0);
            assert!((-2.0..3.0).contains(&f));
            let u = rng.range_u32(10, 13);
            assert!((10..13).contains(&u));
        }
        assert_eq!(rng.range_u32(5, 5), 5);
    }
}
