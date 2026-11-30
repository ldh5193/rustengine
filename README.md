# rustengine

**Rust로 만든, AI 에이전트 친화적인 2D/3D 게임 엔진.**

사람이 에디터와 개발 도구로 하는 일을 AI 에이전트도 똑같이 할 수 있게 만든다.
에이전트는 실행 중인 게임을 MCP로 멈추고, 엔티티를 찾아 값을 바꾸고, 한 프레임씩 진행하고, 스크린숏·소리·물리·프로파일을 숫자로 확인한다.

## AI 에이전트 친화적이라는 것

| 무엇 | 어떻게 |
|---|---|
| **모든 조작 = 명령** | 엔진 기능은 명령 레지스트리(`time.step`, `entity.get`, `physics.raycast`, `editor.set` …)로 노출된다. 사람의 UI와 AI가 같은 경로를 쓴다 |
| **MCP 내장** | `tools/engine_mcp`가 원격 제어(TCP JSON-RPC)를 MCP 도구로 1:1 연결한다. `.mcp.json`이 있어 Claude Code 같은 에이전트가 바로 붙는다 |
| **결정성·재현** | 헤드리스는 고정 1/60초, 시드 고정, 병렬 = 순차 비트 동일. 명령 저널로 버그를 그대로 재생한다. 물리 스냅샷·복원으로 되감는다 |
| **관찰 가능성** | 구조화 로그(JSONL, 프레임 번호), 크래시 리포트, 오프스크린 스크린숏(UI 포함), 오디오 캡처(RMS·곡선), 렌더 그래프, 시스템별 통계·병렬 배치, Chrome Trace 캡처 |
| **텍스트 에셋** | 씬·비헤이비어 트리는 RON 텍스트(기본값 생략, 의미 단위 diff). 엔진 없이 `rengine asset check/diff`, `rengine graph check`로 검사한다 |
| **스키마** | 리플렉션에서 컴포넌트 스키마·Luau 타입 정의(`.d.luau`)·그래프 카탈로그를 내보낸다 |
| **저장소 안내** | [`AGENTS.md`](AGENTS.md)에 명령·결과 읽는 법·규칙을 모았다. `cargo xtask check`가 코딩 표준을 도구로 강제한다 |

## 기능

- **코어**: 아키타입 ECS(unsafe 없음), `derive(Component, Reflect)`, 시스템 매개변수, 잡 시스템(배치 병렬·`par_for_each_mut`), 파이프라인 렌더 스레드
- **렌더**: wgpu, 2D 스프라이트, 3D 포워드 PBR·HDR·ACES·그림자, glTF 2.0, 렌더 그래프
- **게임플레이**: 2D 물리(자체, 결정적), 3D 물리(rapier3d), 오디오(kira, 공간 음향), 액션 입력, 비헤이비어 트리, 멀티플레이(서버 권한·예측·보간)
- **반복 속도**: Luau 스크립팅(핫 리로드), 라이브 코딩(스냅샷 재시작 + subsecond 핫패치), 에셋 UID·`.meta`·핫 리로드
- **도구**: egui 개발 도구(인스펙터·콘솔·통계·그래프 뷰), 독립 에디터 `rengine-editor`(기즈모·Undo·에셋 브라우저·Play/Stop), CLI `rengine`

## 배경

언리얼 엔진 컨텐츠 프로그래머가 엔진 아키텍처·그래픽스·Rust를 배우며 직접 설계하고 구현하는 엔진이다. 설계 문서와 코드 곳곳에 UE 대응 개념을 적어 두었다 ([설계 §3 언리얼 ↔ rustengine 대응표](docs/DESIGN.md)).

## 문서

- [학습 커리큘럼](docs/CURRICULUM.md)
- [아키텍처 설계](docs/DESIGN.md)
- [코딩 표준](docs/CODING_STANDARD.md)
- [작업 안내 (사람·AI 공용)](AGENTS.md)
- [조사 보고서](docs/research/)

## 빠른 시작

```
cargo run -p hello                                  # 창 모드 예제
cargo run -p hello -- --headless --frames 120       # 창 없이 120프레임
cargo run -p dodge                                  # M3 데모 게임 (WASD, F1 개발 도구, F2 통계)
cargo run -p swarm                                  # M6 첫 게임 (WASD 이동, 방향키 사격, R 재시작)
cargo run -p guard                                  # M10 비헤이비어 트리 경비병 (WASD, F4 그래프 뷰)
cargo run -p sandbox3d                              # M11 3D 물리 + 소리 (Space 공 던지기, F3 콜라이더, R 처음부터)
cargo run -p crowd --release                        # M12 잡 시스템: 2만 에이전트 (T = 1 스레드 ↔ 코어 수), M13: -- --render-thread
cargo run -p engine_editor -- --game dodge --scene scenes/dodge.scene.ron   # M14 에디터 (viewer3d도 같은 방식)
cargo run -p scene_demo -- --headless --remote 0    # 원격 제어로 띄우기 → Claude Code가 MCP로 조작
cargo xtask check                                   # 전체 검사 (커밋 전 필수)
```

## 진행 상황

| 마일스톤 | 상태 |
|---|---|
| M0 기반 + 관찰성 | 완료 (2026-11-24) |
| M1 ECS + 리플렉션 + RON 씬 | 완료 (2026-11-24) |
| M2 명령 + 원격 제어 + MCP | 완료 (2026-11-24) |
| M3 2D 렌더 + 사람용 도구 | 완료 (2026-11-24) |
| M4 에셋 시스템 | 완료 (2026-11-24) |
| M5 라이브 코딩 + Luau 스크립팅 | 완료 (2026-11-24, 웹 wasm 스파이크 통과) |
| M6 첫 2D 게임 + 스크립트 승격 | 완료 (2026-11-24, 부족한 점: `docs/notes/M6-gaps.md`) |
| M7 2D 물리 | 완료 (2026-11-24, 결과: `docs/plans/physics.md` §6) |
| M8 멀티플레이 | 완료 (2026-11-26, 결과: `docs/plans/multiplayer.md` §6) |
| M9 3D 렌더러 | 완료 (2026-11-26, 결과: `docs/plans/renderer3d.md` §6) |
| M10 도메인 그래프 | 완료 (2026-11-27, 결과: `docs/plans/graphs.md` §6) |
| M11 3D 물리 + 오디오 | 완료 (2026-11-27, 결과: `docs/plans/physics3d-audio.md` §6) |
| M12 잡 시스템 | 완료 (2026-11-27, 결과: `docs/plans/jobs.md` §6) |
| M13 파이프라인 렌더 스레드 | 완료 (2026-11-27, 결과: `docs/plans/render-thread.md` §6) |
| M14 독립 에디터 | 완료 (2026-11-28, 결과: `docs/plans/editor.md` §6) |
| M15 프리팹 | 완료 (2026-11-30, 결과: `docs/plans/prefabs.md` §6) |

## 라이선스

MIT 또는 Apache-2.0 중 선택 (`LICENSE-MIT`, `LICENSE-APACHE`).
