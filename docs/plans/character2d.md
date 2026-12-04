# M27 2D 캐릭터 물리

| UE / Unity | rustengine (`engine_physics_2d`) |
|---|---|
| Capsule Component / CapsuleCollider2D | `Collider::capsule(너비, 높이)` (`Shape::Capsule { half_height, radius }`) |
| One-way 플랫폼 / PlatformEffector2D | `Collider::rect(..).one_way()`, 타일맵 층 `one_way: true` |
| CharacterMovementComponent (Walking·Falling, Walkable Floor Angle, Perch, Based Movement) / CharacterController2D·`Move` | `CharacterController2d { velocity, gravity, max_slope, snap }` + `state`(grounded·just_landed·on_wall·on_ceiling·ground·법선) |

## 1. 동작

- 캡슐: 선분 + 반지름. 캡슐-원은 선분 위 가장 가까운 점, 캡슐-상자·캡슐-캡슐은 볼록 거리 함수를 황금 분할로 최소화 (결정적). 누운 캡슐이 면에 닿으면 접촉점 둘. 광선은 두 끝 원 + 몸통 상자.
- 한쪽 발판: 법선(발판 → 상대)이 발판 로컬 위쪽과 0.7보다 가까울 때만 막는다. 아래·옆에서 들어온 쌍은 떨어질 때까지 계속 지나간다 (쌍 목록, 되감기 상태에 포함). 타일맵 한쪽 층은 줄마다 따로 콜라이더.
- 캐릭터 컨트롤러 (고정 틱, 물리 틱 뒤): `velocity += gravity·dt`, 움직일 거리를 콜라이더 반 크기 단위로 나눠(최대 16) 옮기며 겹침을 깊은 것부터 푼다.
  - 법선 y ≥ cos(max_slope) = 바닥: 세로로만 밀어 올림 (경사에 서 있어도 미끄러지지 않음), 아래 속도 0.
  - 법선 y ≤ -0.7 = 천장: 위 속도 0.
  - 나머지 = 벽·가파른 경사: 옆으로만 밀어냄 (가파른 경사를 타고 오르지 않음), 벽 쪽 가로 속도 0.
  - 바닥에 있던 캐릭터가 떨어질 때 아래로 `snap`만큼 살펴 바닥이면 붙임 (내리막에서 뜨지 않음). 점프(`jump`)한 틱은 붙이지 않는다.
  - 밟은 물체가 키네마틱이면 그 속도만큼 함께 옮김 (움직이는 발판).
  - 한쪽 발판은 이번 하위 단계 전에 이미 겹쳐 있었으면 지나감.
  - 움직이는 강체는 지금 `Transform`으로 모양을 다시 계산 (물리 틱 뒤의 위치).
- 게임은 `velocity`를 정하고(`Update`면 다음 고정 틱에 반영) `grounded()`·`jump(speed)`를 쓴다. 캐릭터 자신은 강체 없는 콜라이더라 상자·공은 정적 물체처럼 부딪힌다.

## 2. 명령

- `physics.character {"entity"}` → 위치·속도·grounded·just_landed·on_wall·on_ceiling·밟은 엔티티 이름·바닥 법선·경사 각도·벽 법선.
- `physics.contacts`의 `body.shape`에 `capsule {a, b, radius}`.

## 3. 결과 (2026-12-03)

- physics_sandbox에 Hero(캡슐 10×24, A/D·←/→·왼쪽 스틱 걷기, W·↑·패드 South 점프)와 한쪽 발판 Ledge.
- 테스트: 착지 높이(반 높이 12, 오차 0.05), 30° 경사를 150틱 오르는 동안 공중 ≤ 2틱, 70° 경사는 못 오르고 벽 판정, 한쪽 발판을 아래에서 뚫고 올라가 그 위에 섬(높이 오차 0.05), 키네마틱 발판(30/초)이 1초에 30만큼 태워 감, 캡슐-원·상자(선 것·누운 것 두 점)·캡슐·광선.
- `smoke-m27` 통과: 바닥 y -288 → 패드 South 점프(최고 -193.5) → Ledge 위 y -204 → D 90틱 → Ramp 위 y -169.4, 경사 20.1° (실제 0.35 rad = 20.05°).

하지 않은 것: 계단 오르기(step offset — 지금은 snap으로 내려가기만), 캐릭터끼리 밀기·강체 밀기 힘, 발판에서 내려가기(아래 + 점프로 한쪽 발판 통과), 경사 위 속도 보정(오르막에서 느려지지 않게 경사 방향으로 투영), 다각형 콜라이더·관절, 회전한 캐릭터(중력 방향 바꾸기), Luau `character.*`.

## M37 조작감: 계단·발판 내려가기·경사 따라가기·코요테 타임·점프 버퍼·가변 점프 (2026-12-04)

플랫포머다운 손맛에 필요한 세부를 컨트롤러에 넣는다. 언리얼 CharacterMovement의 MaxStepHeight·"walkable floor" 이동, 유니티 CharacterController.stepOffset·PlatformEffector2D(아래로 내려가기)에 대응한다. 코요테 타임·점프 버퍼는 두 엔진 모두 게임 코드에서 만들던 것이다.

### 설계
- `step_height`(0 = 끔): 바닥에 서서 가로로 가다 벽에 막히면 세 단계로 다시 해 본다.
  1. 그 높이만큼 올라간다.
  2. 앞으로 간다. 둥근 캡슐 바닥이 턱 모서리에서 미끄러지지 않도록 적어도 반지름만큼 간다.
  3. (`step_height` + `snap`)만큼 내려앉는다.

  내려앉은 곳이 바닥이고 원래보다 더 갔으면 그 결과를 쓴다. 천장에 막히면 오르지 않는다.
- `drop_through(초)`: 그동안 한쪽 발판(콜라이더·타일 층)과 바닥 붙기를 무시한다.
- `follow_slopes`: 바닥에 서 있으면 가로 속도를 바닥 접선 방향으로 옮긴다. 그래서 오르막과 내리막에서 바닥 위 속도가 같고, 내리막에서 통통 튀지 않는다.
- `request_jump(속도)`:
  - 바닥에 있거나 바닥을 떠난 지 `coyote_time`(기본 0.1초) 안이면 다음 틱에 뛴다.
  - 그렇지 않으면 `jump_buffer`(기본 0.1초) 동안 기다렸다가 착지하면 뛴다.
  - 예전 `jump(속도)`(바로 뛰기)는 그대로 있다.
- `cut_jump(배율)`: 올라가는 중이면 세로 속도를 줄인다. 점프 키를 일찍 떼면 낮게 뛴다.
- 타이머(`CharacterTimers`: 바닥을 떠난 시간·기다리는 점프·발판 무시 시간)는 저장하지 않는다. `physics.character`에 `since_ground`·`jump_pending`·`dropping`·`step_height`가 나온다.
- 기본값은 예전 동작 그대로다(`step_height` 0, `follow_slopes` 꺼짐). physics_sandbox Hero는 다음처럼 쓴다.
  - `step_height` 8, `follow_slopes` 켬
  - W = `request_jump`, W를 떼면 `cut_jump(0.5)`
  - S+W = `drop_through(0.25)`
  - 왼쪽에 높이 6·12·18 계단을 두었다.

### 결과
| 항목 | 확인 |
|---|---|
| 테스트 | 높이 6 턱: `step_height` 0이면 막히고(x 45), 8이면 올라서(y 18) 높이 20 턱에서 멈춘다. `drop_through(0.25)`: 한쪽 발판 위에서 아래 바닥으로(y -88). 코요테: 끝에서 떨어진 지 3틱에 `request_jump`하면 0.1초 설정에서는 뛰고 0초면 못 뛴다. 버퍼: 착지 직전에 누른 점프가 착지하면 나간다. 30° 경사: `follow_slopes`면 1초에 바닥 위로 100, 끄면 더 간다 |
| physics_sandbox | Hero에 `step_height` 8·`follow_slopes`를 켰다. W = 점프 요청이고 떼면 낮게, S+W = 발판 내려가기. 왼쪽 벽에 6·12·18 계단 |
| `smoke-m37` (AI, MCP) | W 2틱 → 높이 32.7, 30틱 → 92.0(일찍 떼면 낮게). Ledge 위 → S+W → Floor y -288. A로 계단을 올라 Step2 위 y -270. M27 스모크는 패드 South를 15틱 눌러 같은 발판에 오르도록 바꿨다(짧게 누르면 낮은 점프) |

하지 않은 것:
- 벽 점프·벽 미끄러지기·대시·사다리 상태.
- 공중 가속과 마찰 곡선. 지금은 게임이 `velocity.x`를 직접 정한다.
- 경사에서 미끄러져 내려가기(가파른 경사 자동 미끄럼).
- 계단 내려가기를 `snap`보다 높이 하기.
