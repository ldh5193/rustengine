# M30 스프라이트 애니메이션 상태 머신

| UE / Unity | rustengine (`engine_anim`) |
|---|---|
| Anim Blueprint 상태 머신 / Animator Controller | 시트 파일(`*.sheet.ron`)의 `machine: (params, triggers, states, start, transitions)` |
| 상태 = 애니메이션 시퀀스 / State = Motion | `(name: "run", clip: "run", speed_param: "speed")` |
| Transition Rule / Conditions, Has Exit Time | `(from: "idle", to: "run", when: [(param: "speed", op: Greater, value: 0.1)])`, `on_end: true` |
| Any State / Trigger 매개변수 | `from: "*"`, `trigger: "hit"` (전이하면 꺼짐) |
| `SetFloat`·`SetTrigger` | `animator.set("speed", v)`·`animator.trigger("hit")`, Luau `anim.set`·`anim.trigger`, 명령 `anim.set` |

## 1. 동작

- 시트에 `machine.states`가 있으면 켜진다. 매 프레임 재생 전에 한 번 판정: 지금 상태에서 나가는 전이(그리고 `*` 전이) 중 위에서부터 처음 맞는 것 하나.
- 조건: `when`(모두 참) + `trigger`(켜져 있어야) + `on_end`(지금 클립이 한 번 끝났거나 한 바퀴 돌았어야). 전이하면 새 상태의 클립을 처음부터, 이벤트 `enter:<상태>`(`AnimationEvents`·Luau `on_animation_event`).
- 매개변수는 수 하나 (참·거짓은 1·0). 값은 `SpriteAnimator.params`(씬에 저장 가능), 없으면 시트 기본값. 트리거는 실행 중에만.
- `speed_param`: 그 매개변수를 재생 속도에 곱한다 (걷기 속도에 맞춘 발걸음).
- 검사: 없는 클립·상태·매개변수·트리거는 시트를 읽을 때 오류 (`rengine asset check`, `anim.status`의 `error`).

## 2. 결과 (2026-12-03)

- dodge 우주선: `idle`·`thrust`(속도 매개변수 = 이동 세기)·`hit`(한 번 재생, 트리거) — 게임 코드는 `animator.set("speed", dir.length())`와 피격 때 `animator.trigger("hit")`만.
- 테스트: 시트 검사가 빠진 클립·상태·매개변수·트리거를 모두 알림, dodge 시나리오 — W로 thrust, 트리거로 hit(마지막 전이 thrust → hit, 트리거 꺼짐), 0.25초 동안 hit 유지 후 idle.
- `smoke-m30` 통과: idle → W thrust → 뗌 idle → Luau `anim.trigger` hit → 20틱 뒤 idle → 패드 스틱 0.5 → speed 0.375 thrust.
- 게임 코드가 매 프레임 매개변수를 정하면 `anim.set`보다 게임이 이긴다 (M19 `anim.play`와 같음) — 입력으로 바꾼다.

하지 않은 것: 블렌드(스프라이트라 불필요), 전이 시간·교차 페이드, 하위 상태 머신·레이어, 그래프 뷰 편집(M10 `engine_graph` 도메인으로 — 3D 상태 머신 M34에서 함께), 에디터의 상태 머신 미리 보기.
