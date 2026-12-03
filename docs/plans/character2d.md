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
