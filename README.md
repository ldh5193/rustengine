# rustengine

## 프로젝트 목표

**Rust로 게임 엔진을 직접 설계하고 구현한다.**

좋은 엔진을 만들기 위해 구현에 앞서 다음 세 축의 이해를 선행한다.

1. **엔진 아키텍처** — 엔진이 어떤 계층과 서브시스템으로 이루어지고, 왜 그렇게 나뉘는가
2. **그래픽스** — 수학 기초부터 GPU 파이프라인, 셰이더 함수 하나가 하드웨어에서 일으키는 동작까지
3. **Rust** — 언어 철학(소유권, 안전성, 제로 코스트 추상화)과 그것이 엔진 설계에 주는 제약과 기회

## 출발점

- 언리얼 엔진 컨텐츠 프로그래머 (주니어)
- 강점: 게임플레이 코드, UE의 Actor/Component, 게임 루프에 대한 실무 감각
- 보완할 점: 그래픽스 기초, 엔진 내부 아키텍처, Rust

## 문서

- [학습 커리큘럼](docs/CURRICULUM.md)
- [아키텍처 설계](docs/DESIGN.md)
- [코딩 표준](docs/CODING_STANDARD.md)
- [작업 안내 (사람·AI 공용)](AGENTS.md)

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

## 라이선스

MIT 또는 Apache-2.0 중 선택 (`LICENSE-MIT`, `LICENSE-APACHE`).
