# rustengine 코딩 표준 v1.0

> 상태: **확정 (2026-11-23)**
> 원칙: **규칙은 문서가 아니라 도구가 강제한다.** 사람이든 AI 에이전트든 `cargo xtask check`를 통과하지 못하면 커밋·병합할 수 없다.
> UE 코딩 표준(명명, `check`/`ensure`, UHT 검증)과 같은 엄격함을 목표로 하되, Rust 도구(rustfmt, clippy, cargo-deny)로 기계적으로 강제한다.

적용 범위: `crates/`, `tools/`, `xtask/`. `learning/`은 학습용이라 제외.

---

## 1. 강제 장치

| 장치 | 강제하는 것 | 실행 시점 |
|---|---|---|
| `rustfmt.toml` | 코드 모양 (들여쓰기, import 정렬) | 저장 시, pre-commit, CI |
| `[workspace.lints]` + clippy | 금지 패턴 (§3) | `cargo xtask check`, CI (`-D warnings`) |
| `cargo-deny` | 의존성 라이선스·보안 권고·중복 버전 | CI |
| `xtask` 정책 검사 | `unsafe` 허용 크레이트 목록, 플랫폼 코드 위치, `// SAFETY:` 주석 | `cargo xtask check` |
| CI | 위 전부 + 테스트 + 헤드리스 시나리오, 플랫폼 빌드 매트릭스 | 모든 push / PR |

```
cargo xtask check   # fmt --check → clippy -D warnings → test → deny → 정책 검사 → 헤드리스 스모크
```
한 명령으로 사람·AI·CI가 같은 검사를 한다 (P7과 같은 정신).

## 2. 명명 규칙

Rust 표준 명명(`snake_case` 함수·변수·모듈, `UpperCamelCase` 타입, `SCREAMING_SNAKE_CASE` 상수)을 따른다.
UE의 `F`/`U`/`A`/`b` 접두사는 쓰지 않는다 — Rust는 타입 시스템과 모듈 경로가 그 역할을 한다.

| 대상 | 규칙 | 예 |
|---|---|---|
| 크레이트 | `engine_` + 영역 | `engine_ecs`, `engine_net` |
| 컴포넌트·리소스 | 명사 | `Health`, `Velocity`, `Time` |
| 시스템 | 동사구 | `move_bullets`, `propagate_transforms` |
| 이벤트 | 과거형 | `Damaged`, `EntitySpawned` |
| 명령 | `영역.동사` | `entity.set_parent`, `time.step` |
| 플러그인 | `XxxPlugin` | `Render2dPlugin` |
| bool | `is_` / `has_` / `can_` | `is_paused`, `has_authority` |
| 단위가 모호한 값 | 단위 접미사 | `timeout_secs`, `size_px`, `distance_m` |
| 약어 | 한 단어로 취급 | `HttpServer`(O), `HTTPServer`(X) |

## 3. Lint 정책

`Cargo.toml` (워크스페이스 루트):

```toml
[workspace.lints.rust]
unsafe_code = "deny"              # 허용 목록 크레이트만 crate 루트에서 #![allow(unsafe_code)]
unsafe_op_in_unsafe_fn = "deny"
missing_docs = "deny"             # 모든 공개 항목에 문서 주석
unused_must_use = "deny"
rust_2024_compatibility = "deny"

[workspace.lints.clippy]
pedantic = { level = "deny", priority = -1 }
needless_pass_by_value = "allow"  # 유일한 pedantic 예외: ECS 시스템은 Res<T>·Query<..>를 값으로 받는 것이 설계
unwrap_used = "deny"              # 엔진 코드에서 unwrap 금지
expect_used = "deny"
panic = "deny"
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"
print_stdout = "deny"             # 출력은 tracing으로만
print_stderr = "deny"
undocumented_unsafe_blocks = "deny"
float_cmp = "deny"                # 부동소수점 == 비교 금지
cast_possible_truncation = "deny" # 암묵적 손실 변환 금지 (f64 → f32는 명시적 함수로)
large_enum_variant = "deny"
mem_forget = "deny"
```

`clippy.toml`: `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true` (테스트에서는 허용).

규칙 예외는 `#[expect(clippy::xxx, reason = "...")]`로만 — 이유 없는 `#[allow]` 금지. `expect`는 더 이상 필요 없어지면 경고가 나서 예외가 방치되지 않는다.

## 4. 에러 처리와 단언 — UE의 `check` / `ensure` 대응

| 상황 | 쓰는 것 | UE 대응 |
|---|---|---|
| 실패할 수 있는 작업 (파일, 파싱, 네트워크) | `Result<T, E>` 반환 | — |
| 라이브러리 크레이트의 에러 타입 | 크레이트별 `enum Error` + `thiserror` | — |
| 도구·바이너리 (`tools/`, `xtask`) | `anyhow` | — |
| 절대 깨지면 안 되는 불변식 | `engine_check!(cond, "msg")` — 릴리스에서도 검사, 실패 시 크래시 리포트 후 종료 | `check()` |
| 이상하지만 계속 진행 가능 | `engine_ensure!(cond, "msg")` — 처음 한 번 에러 로그 + 스택, 이후 계속 | `ensure()` |
| 개발 빌드에서만 확인 | `engine_debug_check!` | `checkSlow()` |
| 결과 무시 | `let _ = ...;` 뒤에 무시하는 이유 주석 필수 | — |

- 게임 루프 안의 `panic!`·`unwrap` 금지 (lint로 강제). 패닉은 `engine_check!` 한 곳에서만 발생하고, 반드시 크래시 리포트를 남긴다.

## 5. `unsafe` 정책

- 기본 금지. 허용 크레이트 목록은 `xtask/unsafe_allowlist.txt`에서 관리 (초기: `engine_ecs`, `engine_platform`).
- 모든 `unsafe` 블록 바로 위에 `// SAFETY:` 주석으로 왜 안전한지 서술 (lint 강제).
- `unsafe`를 포함한 모듈은 `miri` 테스트 대상 (CI 별도 잡).
- 목록에 크레이트를 추가하려면 설계 문서에 이유를 기록.

## 6. 문서화

- **주석은 최소로.** 남기는 것은 타입·모듈의 목적과 공개 인터페이스 설명뿐, 한 문장으로 짧게. 코드를 다시 말하는 주석, 단계 설명, 배경·역사·UE 비교, 설계 절 참조는 쓰지 않는다. 구현 안 `//`는 코드만 보면 버그처럼 보이는 곳에 한 줄로만 (`// SAFETY:`, `let _` 이유는 예외로 필수).
- 모든 공개 항목에 `///` 문서 주석 (lint 강제). 한 문장 요약.
- 크레이트 루트 `//!`에 역할 한 줄.
- 예제가 있는 문서 주석은 `cargo test`가 실행하는 doctest로.
- 리플렉트된 필드의 문서 주석은 인스펙터 툴팁, `.d.luau`, MCP 설명으로 그대로 쓰인다 (UE의 `meta=(ToolTip)`와 같은 역할).
- **언어**: 주석·문서·로그 메시지·명령 오류의 `hint`는 한국어, 식별자·커밋 메시지·명령 이름은 영어. 외부 표준 용어(ECS, PBR, ack 등)는 번역하지 않는다.
- 설계 배경·흐름 그림·측정 수치는 코드가 아니라 `docs/`에 쓴다. 바꾼 이력·작성자 같은 메타 주석은 쓰지 않는다 (git이 기록한다).
- 주석의 문체는 평서문 현재형 ("~한다"). 할 일은 `// TODO(이유):`로, 이유 없는 TODO는 남기지 않는다.

## 7. 테스트

| 규칙 | 내용 |
|---|---|
| 새 기능 | 단위 테스트 필수 |
| 시스템 | `TestApp`으로 헤드리스 테스트 (N프레임 실행 후 상태 확인) |
| 버그 수정 | 재현 회귀 테스트를 먼저 추가 |
| 직렬화 | RON 왕복 테스트 (저장 → 로드 → 동일) |
| 네트워크 | 서버 + 클라이언트 헤드리스 다중 인스턴스 테스트 (M8~) |
| 무작위 | 시드 고정, 테스트끼리 상태 공유 금지 |
| 편집증 테스트 금지 | 요구 사항·실제 버그가 아니라 불안 때문에 쓰는 테스트를 만들지 않는다: 언어·외부 라이브러리 동작 확인, 생성자·getter·`Default`·상수 재확인, 다른 테스트와 중복, 타입이 이미 막는 상황, 목적과 무관한 부수 값 단언 |

## 8. 성능 규칙 (핫 패스 = 매 프레임 실행 시스템)

- 매 프레임 힙 할당 금지 — 재사용 버퍼 사용. Tracy 할당 추적으로 확인.
- 큰 데이터 `clone()` 금지.
- 핫 패스 해시맵은 `ahash`/`FxHash` (기본 SipHash는 느림).
- `#[inline]`은 측정 근거가 있을 때만.
- 성능 관련 변경은 전/후 측정 수치를 PR에 기록.
- 계측은 `profile_scope!`만 사용 (기본 빌드에서 비용 0). 로그용 `trace_span!`을 계측에 쓰지 않는다.
- 시스템은 엔진이 자동 계측한다. 시스템 안의 비싼 구간만 직접 감싼다.
- 매 프레임 실행되는 경로에서 INFO 이상 로그 금지 (로그 한 줄 ≈ 8µs, M0 측정).
- 새 기능은 Cargo feature 뒤에 둘 수 있게 설계한다. `cargo xtask budget` 예산을 넘기면 커밋 메시지에 이유를 적는다.

## 9. 결정성·네트워크 규칙 (설계 §4.12)

- 시뮬레이션 코드에서 `HashMap` 순회 순서에 의존 금지 → `IndexMap` / `BTreeMap` 또는 정렬 후 순회.
- 시뮬레이션 코드에서 `std::time` 직접 사용 금지 → `Time` 리소스.
- 난수는 `Rng` 리소스로만.
- `Entity`를 저장·네트워크 데이터에 직접 쓰지 않음.
- 게임플레이 시뮬레이션은 `FixedUpdate`.

## 10. 플랫폼 규칙 (설계 §4.11)

- `#[cfg(target_os = ...)]` 등 플랫폼 분기는 `engine_platform` 안에서만 (xtask 검사).
- 엔진 크레이트에서 `std::fs` 직접 사용 금지 → `AssetReader`.
- `std::thread::spawn`·`thread::Builder` 직접 사용 금지 → `engine_platform::thread::spawn_named`(이름 붙은 스레드) 또는 M12 잡 시스템 경유.
- wgpu 타입은 `engine_render` 공개 API에 노출 금지.

## 11. 의존성

- 버전은 워크스페이스 루트 `[workspace.dependencies]`에서만 지정.
- `default-features = false`로 시작해 필요한 기능만 켬.
- 허용 라이선스 (cargo-deny): MIT, Apache-2.0, BSD-2/3, Zlib, ISC, Unicode-3.0, MPL-2.0(파일 단위). GPL·AGPL 계열 금지 (우리 MIT/Apache 이중 라이선스와 충돌).
- 새 크레이트 추가 시 커밋 메시지에 이유 기록.

## 12. git

- 기준 브랜치 `main`. 작업은 `feat/…`, `fix/…`, `docs/…` 브랜치.
- 커밋 메시지: Conventional Commits (`feat(ecs): add archetype storage`).
- 모든 커밋은 `cargo xtask check` 통과 상태.
- 비밀 정보(.env, 토큰) 커밋 금지.

## 13. AI 에이전트

- 규칙의 원본은 `AGENTS.md` 하나다. `CLAUDE.md`·`GEMINI.md`·`.github/copilot-instructions.md`는 그것을 가리키기만 하고, MCP 설정(`.mcp.json`·`.cursor/mcp.json`·`.vscode/mcp.json`·`.gemini/settings.json`)은 모두 같은 `engine_mcp`를 띄운다 (`cargo xtask policy` 검사). 특정 모델·도구 전용 규칙을 만들지 않는다.
- AI 에이전트도 같은 규칙·같은 검사. 작업 완료 전 `cargo xtask check` 통과가 필수, 훅 우회 금지.
- lint 예외(`#[expect]`)를 AI가 추가할 때는 `reason`에 근거를 쓴다.
- 엔진 조작·확인 규칙(명령으로 관찰, `time_pause`, 새 기능 = 명령 함께, 숫자로 확인)은 `AGENTS.md` "AI 에이전트 공통 규칙".
