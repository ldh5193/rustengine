//! A1-1주차: Rust 기초 문법 투어 (The Book 3장 범위)
//!
//! 사용법
//!   cargo run    → 아래 main()의 예제 실행
//!   cargo test   → 연습 문제 채점 (처음엔 실패하는 게 정상)
//!
//! 각 섹션의 "언리얼에서는?" 주석을 읽으며 이미 아는 C++/UE 지식과 연결해 보세요.

fn main() {
    section_1_mutability();
    section_2_shadowing();
    section_3_expressions();
    section_4_types();
}

// ─────────────────────────────────────────────────────────────
// 1. 불변이 기본값
// ─────────────────────────────────────────────────────────────
// 언리얼에서는? C++은 기본이 가변이고 `const`를 붙여야 불변.
//   Rust는 반대로 기본이 불변이고 `mut`를 붙여야 가변.
// 왜? "이 값이 바뀌는가?"를 코드만 보고 알 수 있게 하기 위해.
//   이 원칙이 4장의 빌림 규칙(가변 참조는 하나만)으로 이어진다.
fn section_1_mutability() {
    let health = 100;
    // health = 90; // ← 주석을 풀고 cargo build 해보세요. 에러 메시지를 꼭 읽어볼 것.

    let mut mana = 50;
    mana -= 10;

    println!("[1] health={health}, mana={mana}");
}

// ─────────────────────────────────────────────────────────────
// 2. 섀도잉 — 같은 이름으로 새 변수를 만든다
// ─────────────────────────────────────────────────────────────
// `mut`와 다르다: 섀도잉은 *새 변수*를 만들기 때문에 타입도 바꿀 수 있다.
// 흔한 용도: 입력을 단계별로 변환할 때 (문자열 → 숫자 → 검증된 숫자)
fn section_2_shadowing() {
    let level = "42"; //              &str
    let level: u32 = level.parse().expect("숫자가 아님"); // u32
    let level = level.min(99); //     최대 레벨 제한

    println!("[2] level={level}");
}

// ─────────────────────────────────────────────────────────────
// 3. 식(expression)과 문(statement)
// ─────────────────────────────────────────────────────────────
// Rust에서 블록 `{}`, `if`, `match`는 모두 *값을 만드는 식*이다.
// 마지막 줄에 세미콜론이 없으면 그 값이 블록의 결과가 된다.
// 언리얼에서는? C++의 삼항 연산자 `a ? b : c`가 Rust에서는 그냥 `if`.
fn section_3_expressions() {
    let is_crit = true;
    let damage = if is_crit { 200 } else { 100 }; // 삼항 연산자 대신

    let final_damage = {
        let armor = 30;
        damage - armor // ← 세미콜론 없음 = 이 블록의 값
    };

    println!("[3] final_damage={final_damage}, clamped={}", clamp_damage(-5));
}

// 함수도 마찬가지: 마지막 식이 반환값. `return`은 조기 반환할 때만 쓴다.
fn clamp_damage(d: i32) -> i32 {
    if d < 0 { 0 } else { d }
}

// ─────────────────────────────────────────────────────────────
// 4. 기본 타입 — 크기가 이름에 박혀 있다
// ─────────────────────────────────────────────────────────────
// 언리얼에서는? int32, uint8, float, double  ↔  Rust: i32, u8, f32, f64
//   UE가 int 대신 int32를 쓰는 이유(플랫폼마다 int 크기가 다름)를
//   Rust는 언어 차원에서 강제한다.
// 주의: Rust는 암시적 형변환이 *없다*. i32 + f32는 컴파일 에러.
fn section_4_types() {
    let hp: i32 = 75;
    let max_hp: i32 = 100;
    let ratio = hp as f32 / max_hp as f32; // 명시적 변환 필수

    let pos: (f32, f32, f32) = (1.0, 2.0, 3.0); // 튜플 ≈ 간이 FVector
    let (x, _, z) = pos; //                      구조 분해

    let inventory = [0u8; 4]; // 고정 크기 배열 ≈ TStaticArray / uint8[4]

    println!("[4] ratio={ratio:.2}, x={x}, z={z}, slots={}", inventory.len());
}

// ═════════════════════════════════════════════════════════════
// 연습 문제 — `todo!()`를 지우고 구현한 뒤 `cargo test`
// ═════════════════════════════════════════════════════════════

/// 연습 1: 경험치(xp)로 레벨 계산. 레벨 = xp / 100 + 1, 단 최대 10.
/// 힌트: 식으로 끝내기, `.min()`
#[allow(dead_code)]
fn level_from_xp(xp: u32) -> u32 {
    todo!()
}

/// 연습 2: 1부터 n까지 피보나치 수열의 n번째 값 (fib(1)=1, fib(2)=1, fib(3)=2 ...).
/// 반복문(`loop`, `while`, `for` 중 아무거나)으로 구현할 것.
/// 생각해볼 것: 이 함수 안에서 `mut`가 꼭 필요한 변수는 무엇인가?
#[allow(dead_code)]
fn fib(n: u32) -> u64 {
    todo!()
}

/// 연습 3: 섭씨 → 화씨. F = C × 9/5 + 32
/// 생각해볼 것: 인자가 i32로 들어온다면 어떤 변환이 필요한가?
#[allow(dead_code)]
fn celsius_to_fahrenheit(c: f32) -> f32 {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ex1_level() {
        assert_eq!(level_from_xp(0), 1);
        assert_eq!(level_from_xp(250), 3);
        assert_eq!(level_from_xp(99_999), 10);
    }

    #[test]
    fn ex2_fib() {
        assert_eq!(fib(1), 1);
        assert_eq!(fib(2), 1);
        assert_eq!(fib(10), 55);
        assert_eq!(fib(50), 12_586_269_025);
    }

    #[test]
    fn ex3_temperature() {
        assert_eq!(celsius_to_fahrenheit(0.0), 32.0);
        assert_eq!(celsius_to_fahrenheit(100.0), 212.0);
    }
}
