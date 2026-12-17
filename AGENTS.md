# AGENTS.md — rustengine 작업 규칙 (사람·AI 에이전트 공용)

Rust로 만드는 AI 에이전트 친화적 2D/3D 게임 엔진. 사람이 UI로 하는 일을 에이전트도 명령·MCP로 똑같이 한다.
이 파일이 규칙의 유일한 원본이다 (`CLAUDE.md`·`GEMINI.md`·`.github/copilot-instructions.md`는 여기를 가리키기만 한다).

| 찾는 것 | 문서 |
|---|---|
| 기능별 사용법 (씬 형식·API·조사 명령), 결과 파일 형식, 크레이트 구조 | `docs/REFERENCE.md` — 필요한 줄만 grep |
| 코딩 규칙 상세 | `docs/CODING_STANDARD.md` |
| 설계·마일스톤 | `docs/DESIGN.md` (§8), `docs/plans/roadmap.md`, `docs/plans/parity.md` (Unity·UE 대조, 남은 것) |
| 사람용 시작 안내 | `docs/guide/README.md` |

## 규칙

규칙은 검사로 지킨다: `cargo xtask check` (fmt → clippy → test → 정책 → 스모크, pre-commit 훅·CI와 같음).

1. **`cargo xtask check`를 통과한 코드만 커밋한다.** 훅을 건너뛰지 않는다 (`--no-verify` 금지). 클론 후 `git config core.hooksPath .githooks`.
2. 커밋 메시지는 Conventional Commits (`feat(ecs): ...`), 브랜치는 `main` 기준 `feat/…`·`fix/…`·`docs/…`.
3. lint 예외는 `#[expect(lint, reason = "왜 안전한지")]`로만. `#[allow]` 금지.
4. 엔진 코드에서 `unwrap`·`expect`·`panic!`·`println!` 금지. 로그는 `tracing`, 불변식은 `engine_check!`, 이상 상황은 `engine_ensure!`.
5. `std::fs`·스레드 생성·플랫폼 `cfg`·시계(`Instant`)는 `engine_platform`에서만, `wgpu`는 `engine_render`에서만.
6. 매 프레임 경로에서 힙 할당·INFO 이상 로그 금지. 계측은 `profile_scope!`만.
7. **주석·문서는 한국어, 식별자·커밋 메시지는 영어.** 주석은 타입·모듈의 목적과 공개 인터페이스를 한 문장으로만. 구현 설명·배경·마일스톤 번호·UE/Unity 비교는 코드에 쓰지 않고 `docs/`에.
8. 공개 항목에는 문서 주석. 새 기능에는 동작 계약을 확인하는 테스트 — 불안해서 쓰는 테스트(라이브러리 동작·뻔한 값·중복·일어날 수 없는 상황)는 쓰지 않는다.
9. **이미 있는 헬퍼를 먼저 찾아 쓴다.** 같은 코드를 두 번째로 쓰게 되면 공용으로 올린다 (스모크는 `xtask/src/smoke_util.rs`, 렌더러는 `engine_render/src/gpu.rs`).
10. 모든 텍스트 파일은 BOM 없는 UTF-8, 줄 끝 LF. PowerShell 5.1의 `-Encoding utf8`은 BOM을 붙이므로 쓰지 않는다.
11. 씬에 에셋 참조를 적을 때는 `(uid: "...", path: "...")` — UID는 소스 옆 `.meta`에 있다 (없으면 씬 검사가 실패).
12. lint 예외·의존성 추가·예산 초과는 이유를 남긴다 (`reason`, 커밋 메시지).

## AI 에이전트가 엔진을 다루는 법

1. **명령으로 조작하고 명령으로 확인한다.** 로그 출력을 넣으려고 코드를 고치기 전에 `world_query`·`entity_get`·`render_screenshot`·`stats_*`로 관찰한다. 사용자의 실제 마우스·키보드는 쓰지 않는다 (입력은 `input_key` 등 합성 입력).
2. **값을 바꾸기 전에 `time_pause`**, 진행은 `time_step {"frames": N}` (정확히 고정 틱 N회). 결과의 `frame`으로 언제 일어난 일인지 적는다.
3. **새 기능은 명령과 함께.** UI로만 되는 기능을 만들지 않는다 — 같은 일을 하는 엔진 명령(`분류.동사`, 문서 주석 = MCP 설명)을 등록하고 `cargo xtask smoke`에 AI 시나리오를 넣는다.
4. **확인은 숫자로.** 테스트·스모크·스크린숏 픽셀·`audio_capture`·통계 값으로 확인하고, 확인하지 못한 것은 확인하지 못했다고 보고한다. 검사 실패를 숨기거나 테스트를 지워서 통과시키지 않는다.
5. **씬·그래프는 텍스트로 고친 뒤 검사한다**: `rengine asset check`·`graph check`, 바뀐 내용은 `asset diff`·`graph diff`. 에셋을 옮길 때는 `rengine asset mv`.

실행 중인 게임 붙기:
- 게임을 `--remote 0`으로 띄운다 (주소 `.engine/remote.json`, 헤드리스 화면은 `--offscreen`). MCP 도구는 엔진 명령과 1:1 (`time.step` → `time_step`), 목록 `cmd_list`, 인자 `cmd_describe {"name": ..}`.
- 엔티티는 이름(`Slime`), 씬 키(`hero/pet`), ID(`3v0`)로 가리킨다. 실패하면 `code`와 `hint`를 읽는다.
- 화면 `render_screenshot` → PNG, 소리 `audio_capture` → RMS·크기 곡선, 입력 `input_key {"key": "Space"}` (`"mode": "Press"`/`"Release"`로 유지).
- 직접 붙을 때: TCP `127.0.0.1:<port>`에 한 줄에 JSON-RPC 2.0 메시지 하나.

## 자주 쓰는 명령

| 하는 일 | 명령 |
|---|---|
| 전체 검사 / 정책만 / 스모크 하나 | `cargo xtask check` / `cargo xtask policy` / `cargo xtask smoke-m54` |
| 게임 실행 (창) | `cargo run -p dodge` (`lantern`·`shrine`·`tiles`·`viewer3d`·`third_person` …, `-- --title`) |
| 헤드리스 + 원격 제어 + GPU | `cargo run -p shrine -- --headless --offscreen --remote 0` |
| 에디터 | `cargo run -p engine_editor -- --game dodge --scene scenes/dodge.scene.ron` |
| 씬 검사·보기·비교 | `cargo run -q -p engine_cli -- asset check assets` / `asset show <파일>` / `asset diff a b` |
| 게임 시나리오 테스트 | `cargo test -p dodge` (`engine_test::TestApp`) |
| 배포 묶음 | `cargo run -q -p engine_cli -- package dodge` (`--ship --pak`, `--web`) |
| 라이브 코딩 | `cargo run -q -p engine_cli -- live dodge -- --headless` |
| 도구 설치 / 저장소 밖 새 프로젝트 | `cargo xtask install` / `rengine new mygame` (`--3d`, `--engine-path <엔진 저장소>`) |

엔진 공통 인자: `--headless`, `--frames N`, `--seed N`, `--paused`, `--log FILTER`, `--remote PORT`(0 = 자동), `--offscreen`, `--size WxH`, `--assets DIR`, `--replay PATH`, `--gpu <dx12|vulkan|software|이름>`, `--fullscreen`, `--data-dir DIR`, `--diagnose`, `--threads N`, `--render-thread` (전체는 `docs/REFERENCE.md`).
종료 코드: 0 정상, 1 창·이벤트 루프 오류, 2 GPU 초기화 실패, 101 패닉 (크래시 리포트 `saved/crashes/`, 로그 `saved/logs/*.jsonl`).

## 구조 (요약)

```
crates/engine        파사드 + DefaultPlugins + prelude (게임은 이것만 의존)
crates/engine_*      기능별 크레이트 — 목록과 역할은 docs/REFERENCE.md "구조"
tools/engine_cli     rengine (씬·그래프 검사, new, package, live)
tools/engine_mcp     MCP 서버 ↔ 원격 제어 브리지
tools/engine_editor  독립 에디터 rengine-editor
examples/            예제·검증 게임 (2D lantern, 3D shrine)
xtask/               검사 도구 (check·policy·smoke·budget·dist)
assets/              텍스트 에셋 (씬·프리팹·효과·모델 생성 스크립트)
docs/                설계·규칙·참고서·계획(plans)·조사(research)
```

새 컴포넌트는 `#[derive(Component, Reflect, Default)]` + `app.register_component::<T>()`, 새 명령은 `impl Command` + `app.register_command::<T>()` (예시는 `docs/REFERENCE.md` 끝).

## 현재 단계

M0~M74 완료 (2D·3D 데모 게임 제작 가능, 검증 게임 `lantern`·`shrine`). 마일스톤별 결과는 `docs/plans/`, 남은 것은 `docs/plans/parity.md` §4.
