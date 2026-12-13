# rustengine 코딩 표준

규칙은 문서가 아니라 도구가 강제한다: `cargo xtask check` (fmt → clippy `-D warnings` → test → cargo-deny → 정책 검사 → 헤드리스 스모크)를 통과해야 커밋할 수 있다.
적용 범위는 `crates/`, `tools/`, `xtask/`, `examples/` (`learning/` 제외). 작업 규칙 요약은 `AGENTS.md`.

## 1. 명명

Rust 표준 명명을 따른다 (`snake_case` 함수·변수·모듈, `UpperCamelCase` 타입, `SCREAMING_SNAKE_CASE` 상수). 접두사(`F`·`U`·`b`)는 쓰지 않는다.

| 대상 | 규칙 | 예 |
|---|---|---|
| 크레이트 | `engine_` + 영역 | `engine_ecs` |
| 컴포넌트·리소스 | 명사 | `Health`, `Time` |
| 시스템 | 동사구 | `move_bullets` |
| 이벤트 | 과거형 | `Damaged` |
| 명령 | `영역.동사` | `time.step` |
| 플러그인 | `XxxPlugin` | `RenderPlugin` |
| bool | `is_`·`has_`·`can_` (씬에 저장되는 컴포넌트 필드는 짧은 형용사도 허용: `playing`, `looping`) | `is_paused` |
| 단위가 모호한 값 | 단위 접미사 | `timeout_secs`, `distance_m` |
| 약어 | 한 단어로 | `HttpServer` |

## 2. Lint

- 설정의 원본은 루트 `Cargo.toml`의 `[workspace.lints]`: clippy `pedantic` 전체 + `unwrap_used`·`expect_used`·`panic`·`todo`·`dbg_macro`·`print_stdout`·`print_stderr`·`float_cmp`·`cast_possible_truncation`·`missing_docs`·`unsafe_code` 금지. 테스트에서는 `unwrap`·`expect` 허용 (`clippy.toml`).
- 예외는 `#[expect(clippy::xxx, reason = "...")]`로만. `#[allow]` 금지. `reason`에는 **왜 안전한지**를 쓴다 ("화면 크기"가 아니라 "화면 픽셀 수는 f32로 정확히 표현된다").
- lint를 피하려고 매개변수를 튜플로 묶지 않는다 — 인자가 많으면 구조체로 묶는다. 함수가 100줄을 넘으면 나눈다. `too_many_lines`·`too_many_arguments` 예외는 새로 늘리지 않는다 (패널·단계마다 함수로, 함께 다니는 인자는 문맥 구조체로).
- 숫자 상수에는 이름을 붙인다 (버퍼 크기·문턱값·픽셀 좌표).

## 3. 에러 처리

| 상황 | 쓰는 것 |
|---|---|
| 실패할 수 있는 작업 | `Result<T, E>` |
| 라이브러리 크레이트의 에러 타입 | 크레이트별 에러 enum (`thiserror`, 예: `AssetError`·`FlowError`). `Result<_, String>`은 메시지를 게임·스크립트가 직접 쓰는 콜백(스크립트 확장 함수, 프리팹 로더, 저장 마이그레이션)에만 |
| 도구·바이너리 (`tools/`, `xtask`) | `anyhow` |
| 깨지면 안 되는 불변식 | `engine_check!(cond, "msg")` — 릴리스에서도 검사, 크래시 리포트 후 종료 (UE `check`) |
| 이상하지만 계속 진행 가능 | `engine_ensure!(cond, "msg")` — 처음 한 번 에러 로그 (UE `ensure`) |
| 결과 무시 | `let _ = ...;` 위에 무시하는 이유 주석 필수 |

`unsafe`는 `xtask/unsafe_allowlist.txt`의 크레이트에서만, 모든 블록 위에 `// SAFETY:` 주석.

## 4. 주석·문서

- **최소로.** 타입·모듈의 목적과 공개 인터페이스를 한 문장으로. 코드를 다시 말하는 주석, 단계·알고리즘 설명, 배경·이력, 마일스톤 번호, 설계 절 참조, UE/Unity 비교는 코드에 쓰지 않고 `docs/`에 쓴다.
- 구현 안 `//`는 코드만 보면 버그처럼 보이는 곳에 한 줄로만.
- 모든 공개 항목에 `///` 한 문장 (lint 강제), 크레이트 루트 `//!`에 역할 한 줄. 리플렉트된 필드·명령의 문서 주석은 인스펙터 툴팁·MCP 설명으로 그대로 쓰인다.
- 주석·문서·로그·오류 `hint`는 한국어 평서문 현재형, 식별자·커밋 메시지·명령 이름은 영어. 외부 표준 용어(ECS, PBR)는 번역하지 않는다.

## 5. 재사용

- 새 헬퍼를 쓰기 전에 이미 있는지 찾는다 (`World::parent`, `GlobalTransform::mul_transform`, `engine_app::Rng`, `engine_asset::decode_png`, `engine_command`의 엔티티·오류 헬퍼, `engine_render/src/gpu.rs`, `xtask/src/smoke_util.rs`).
- 같은 코드가 두 곳에 생기면 공용 위치로 올린다. 한 크레이트 안에서만 쓰면 그 크레이트의 `pub(crate)`, 여러 크레이트면 가장 아래 크레이트의 `pub`.
- 쓰이지 않는 `pub` 항목은 지운다. 기능이 꺼졌을 때만 쓰는 빈 스텁 대신 호출부에 `cfg`를 단다.

## 6. 테스트

- 새 기능에는 동작 계약을 확인하는 테스트, 버그 수정에는 재현 테스트. 시스템은 `TestApp`으로 헤드리스 테스트, 직렬화는 RON 왕복, 무작위는 시드 고정.
- **편집증 테스트 금지**: 언어·외부 라이브러리 동작 확인, 생성자·getter·`Default`·상수 재확인, 다른 테스트와 중복, 타입이 이미 막는 상황, 목적과 무관한 값 단언.
- 스모크(`xtask/src/mNN_smoke.rs`)는 결과를 숫자로 확인하고, 띄우기·스크린숏·픽셀 비교는 `smoke_util`의 것을 쓴다.

## 7. 성능 (매 프레임 실행되는 경로)

- 힙 할당·큰 `clone()` 금지 (재사용 버퍼). INFO 이상 로그 금지.
- 계측은 `profile_scope!`만. `#[inline]`은 측정 근거가 있을 때만.
- 성능 변경은 전·후 수치를 커밋 메시지에. `cargo xtask budget` 예산을 넘기면 이유를 적는다.

## 8. 결정성

- 시뮬레이션에서 `HashMap` 순회 순서에 의존하지 않는다 (`BTreeMap` 또는 정렬).
- 시간은 `Time` 리소스, 난수는 `Rng` 리소스로만. 게임플레이 시뮬레이션은 고정 틱.
- `Entity`를 저장·네트워크 데이터에 직접 쓰지 않는다.

## 9. 모듈 경계 (`cargo xtask policy` 검사)

- 플랫폼 분기(`cfg(target_os)` 등), `std::fs`, 스레드 생성, 시계(`Instant`·`SystemTime`)는 `engine_platform`에서만. 예외: `engine_window`의 winit 웹 확장 호출.
- `wgpu` 타입은 `engine_render` 밖으로 내보내지 않는다.
- **크레이트는 더 낮은 계층에만 의존한다** (같은 계층끼리도 금지). 계층표는 `xtask/src/layers.rs` — 새 크레이트는 여기에 넣어야 검사를 통과한다. 두 기능을 잇는 코드는 둘보다 높은 계층의 크레이트에 둔다 (예: 입력 + 3D 물리 = `engine_camera`).
- `engine_render` 안: `two/`(2D)와 `three/`(3D)는 서로를 쓰지 않고, 공용 모듈(`gpu`·`graph`·`output`·`textures`·`timer`·`ui`·`bloom`·`shaders`)은 둘 다 쓰지 않는다. 둘을 묶는 곳은 `renderer.rs`·`extract.rs`·`pipeline.rs`·`lib.rs`뿐.
- 한 타입은 한 가지 일만 맡는다: 필드가 스무 개를 넘거나 서로 다른 자원 묶음을 함께 들면 구성요소로 나눈다. 새 렌더 패스는 패스 표(`three/passes.rs`, `two/mod.rs`의 `passes`)에 선언과 그리는 함수를 한 항목으로 넣는다 — 이름 문자열로 분기하지 않는다.

## 10. 의존성·git

- 버전은 루트 `[workspace.dependencies]`에서만, `default-features = false`로 시작. 허용 라이선스는 cargo-deny 설정 (GPL 계열 금지). 새 크레이트는 커밋 메시지에 이유.
- 기준 브랜치 `main`, Conventional Commits, 모든 커밋은 `cargo xtask check` 통과 상태. 비밀 정보 커밋 금지.
