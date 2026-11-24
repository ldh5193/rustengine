# 스파이크: Luau (mlua) — 네이티브 빌드·경계 비용, wasm 빌드

> 날짜: 2026-11-24 · 코드: `spikes/luau_probe/`
> 환경: Windows 11, Rust 1.100.0 (MSVC), mlua 0.12.3 (`luau`), luau0-src 0.24.1 (Luau 748)
> 목적: 설계 §4.9의 Luau가 우리 툴체인에서 빌드되는지, Rust ↔ Luau 경계 비용이 얼마인지, 웹(wasm)에서 쓸 수 있는지
> wasm 확인: 같은 날, 코드 `spikes/luau_wasm/` · WASI SDK 34 (clang 21) · wasm-bindgen 0.2.130 · Node 24.22 (V8 13.6)

## 결론

| 항목 | 결과 |
|---|---|
| Windows MSVC 네이티브 빌드 | ✅ 추가 설치 없이 빌드 (Luau C++ 소스를 `cc`로 컴파일, 첫 빌드 약 50초) |
| 샌드박스 (`Lua::sandbox(true)`) | ✅ `os`·`io` 없음, 전역 표 읽기 전용 |
| 바이트코드 컴파일 (`Compiler`) | ✅ 출시용 바이트코드 생성 가능 |
| **웹(wasm32-unknown-unknown) 빌드** | ✅ 엔진 웹 대상 그대로 빌드·실행. 조건 2개: **wasm 예외(exnref)** 와 **WASI 가져오기 8개**를 호스트가 제공 (아래) |
| wasm-bindgen 통과 | ✅ `--target web` 변환 후 실행까지 통과 (wasm 예외 명령이 든 모듈도 처리) |

## 경계 비용 (릴리스 빌드, 100만 회 평균)

| 호출 | 1회 |
|---|---|
| Luau → Rust 함수 (`add(s, 1)`) | **42.6ns** |
| Rust → Luau 함수 (`f.call(x)`) | **63.1ns** |
| Luau 내부 루프 한 번 (`s += i * 0.5`) | 10.5ns |

→ 설계 §4.9.1 "경계 비용"의 수치 기준: 엔티티 1000개에 스크립트 호출 1회 + 컴포넌트 접근 몇 번이면
프레임당 수백 µs. 엔티티 수천 개를 매 프레임 도는 로직은 Rust 시스템으로.

## wasm 결과 (`spikes/luau_wasm/`)

엔진과 같은 기능 조합(`luau`, `send`)으로 `wasm32-unknown-unknown`에 빌드하고, 브라우저와 같은 V8 엔진(Node 24)에서
① 생 wasm + Node WASI, ② **wasm-bindgen `--target web` 결과물** + WASI shim 두 경로로 실행했다. 두 경로 모두 9/9 통과.

| 확인 | 결과 |
|---|---|
| 실행 (`for` 루프 합) | ✅ |
| 문법 오류 → `Err(SyntaxError)` (Luau 컴파일러가 C++ 예외를 던짐) | ✅ |
| 실행 오류 → `Err`, `pcall`이 잡음, Rust 콜백 오류 전파 | ✅ |
| 샌드박스 (`io`·`os.execute` 없음) | ✅ |
| 인터럽트로 무한 루프 중단 (엔진처럼 `Err` 반환) | ✅ |
| 코루틴, 바이트코드 컴파일 | ✅ |

| 경계 비용 (100만 회 평균) | 네이티브 | wasm (V8) |
|---|---|---|
| Luau → Rust 함수 | 42.6ns | **45.1ns** |
| Rust → Luau 함수 | 63.1ns | **70.3ns** |
| Luau 내부 루프 한 번 | 10.5ns | **8.0ns** |

크기: Luau VM + 컴파일러 포함 wasm **1.6MB (gzip 505KB)**.

### 왜 처음 시도(zig)는 실패했나 — 핵심 제약

Luau는 오류 처리(`error()`, 문법 오류)를 **C++ 예외**로 한다. 보통의 wasm 빌드는 예외를 끄고(`-fno-exceptions`)
`__cxa_throw`가 없어 링크가 안 된다. 해결은 **wasm 예외 처리(exnref)**: C++을 `-fwasm-exceptions`로 컴파일하고
WASI SDK의 예외 지원 libc++abi·libunwind(`lib/wasm32-wasip1/eh`)를 링크한다. mlua 공식 방법(`tests/wasm/setup.sh`)과 같다.

### 웹 빌드에 필요한 것 (M3 웹 CI·웹 출시 때 적용)

1. 빌드 환경: WASI SDK (`CC/CXX/AR_wasm32_unknown_unknown`, `LUAU_CXXFLAGS`, 링크 플래그) — `spikes/luau_wasm/env.sh`
2. **Rust와 wasi-libc가 같은 할당자**를 써야 한다 (`posix_memalign`/`free`로 `#[global_allocator]`) — 웹 빌드의 `engine_platform`에 둔다
3. 브라우저가 **wasm exnref 예외**를 지원해야 한다 (V8 13.6에서 기본 켜짐 확인. 다른 브라우저는 출시 때 확인, 오래된 브라우저용으로는 `-wasm-use-legacy-eh=true` 빌드가 대안)
4. WASI 가져오기 8개(`environ_get`, `environ_sizes_get`, `clock_time_get`, `fd_close`, `fd_fdstat_get`, `fd_seek`, `fd_write`, `proc_exit`)를 JS로 제공 — 대부분 빈 구현, `fd_write`는 `console.log`로
5. **무한 루프 감시에 `VmState::Yield`를 쓰면 안 된다** (메인 스레드에서 멈춤) — 엔진은 이미 `Err`를 돌려준다

남은 확인: 실제 브라우저(Chrome·Firefox·Safari) 탭에서 wgpu와 함께 — 엔진 웹 빌드 작업 때.
