# 스파이크: Luau (mlua) — 네이티브 빌드·경계 비용, wasm 빌드

> 날짜: 2026-11-24 · 코드: `spikes/luau_probe/`
> 환경: Windows 11, Rust 1.100.0 (MSVC), mlua 0.12.3 (`luau`), luau0-src 0.24.1 (Luau 748)
> 목적: 설계 §4.9의 Luau가 우리 툴체인에서 빌드되는지, Rust ↔ Luau 경계 비용이 얼마인지, 웹(wasm)에서 쓸 수 있는지

## 결론

| 항목 | 결과 |
|---|---|
| Windows MSVC 네이티브 빌드 | ✅ 추가 설치 없이 빌드 (Luau C++ 소스를 `cc`로 컴파일, 첫 빌드 약 50초) |
| 샌드박스 (`Lua::sandbox(true)`) | ✅ `os`·`io` 없음, 전역 표 읽기 전용 |
| 바이트코드 컴파일 (`Compiler`) | ✅ 출시용 바이트코드 생성 가능 |
| **웹(wasm32) 빌드** | ⏸ **미검증** — wasm 대상 C++ 컴파일러(clang/zig/emscripten)와 `wasm32` Rust 대상이 이 PC에 없음. 설치 승인 후 확인 |

## 경계 비용 (릴리스 빌드, 100만 회 평균)

| 호출 | 1회 |
|---|---|
| Luau → Rust 함수 (`add(s, 1)`) | **42.6ns** |
| Rust → Luau 함수 (`f.call(x)`) | **63.1ns** |
| Luau 내부 루프 한 번 (`s += i * 0.5`) | 10.5ns |

→ 설계 §4.9.1 "경계 비용"의 수치 기준: 엔티티 1000개에 스크립트 호출 1회 + 컴포넌트 접근 몇 번이면
프레임당 수백 µs. 엔티티 수천 개를 매 프레임 도는 로직은 Rust 시스템으로.

## wasm 확인 계획 (승인 후)

1. `rustup target add wasm32-unknown-unknown wasm32-wasip1`
2. wasm 대상 C++ 컴파일러 하나: `zig`(pip `ziglang`, 설치 없이 폴더 하나) 또는 LLVM clang
3. `luau_probe`를 `wasm32-wasip1`로 빌드 → Node의 WASI로 실행 (Luau가 C++ 표준 라이브러리를 쓰므로 wasi-libc++가 있는 대상부터)
4. 그다음 엔진 웹 빌드 대상인 `wasm32-unknown-unknown` — C++ 런타임이 없는 대상이라 가장 큰 위험

실패 시 대안: 웹 빌드만 Luau 대신 다른 실행기(설계 재검토), 또는 emscripten 대상.
