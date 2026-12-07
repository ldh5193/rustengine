# M46 3D 캐릭터·카메라·물리 보강 (2026-12-08)

3인칭 게임의 기본기: 지형 위를 걷는 캐릭터, 따라오는 카메라, 레벨 메시 충돌, 문·진자 같은 이어진 물체, 들어가면 알리는 구역.
언리얼의 CharacterMovement·Spring Arm·Complex Collision·Physics Constraint·Trigger Volume, 유니티의 CharacterController·Cinemachine·MeshCollider·Joint·isTrigger에 대응한다.

## 설계

- **메시 모양** `Shape3d::ConvexHull { points }`(동적 강체도), `Shape3d::TriMesh { vertices, indices }`(지형). `Shape3d`는 더는 `Copy`가 아니다.
- **`MeshCollider3d { convex, sensor }`**: `Mesh3d`가 있는 엔티티면 그 메시로, glTF 모델(`GltfScene`)이면 펼친 모든 프리미티브에 콜라이더를 만든다. 다시 펼치면 새 조각에도 붙는다.
- **자식 콜라이더**는 처음에 고정 몸이고, 부모가 옮겨지면 키네마틱으로 바뀐다. 레벨 지형은 고정이라 싸고, 아래 컨트롤러 문제도 피한다.
- **`CharacterController3d`** (캡슐과 함께, 부모 없는 엔티티, 강체 없음):
  - 게임은 `velocity.x/z`를 정한다. 점프는 `request_jump(speed)`(코요테·버퍼), 키를 떼면 `cut_jump(0.5)`, 바로 뛰려면 `jump(speed)`.
  - 엔진이 고정 틱마다 중력(`gravity_scale` × 설정 중력)을 더하고 rapier `KinematicCharacterController`로 캡슐을 쓸어 옮긴다. 벽을 따라 미끄러지고, `max_slope`, `snap`(바닥 붙기)이 적용된다.
  - 계단은 직접 오른다(`step_height`). rapier 자동 계단은 벽에 붙은 상태에서 위 검사가 여유 거리 안의 벽에 걸려 동작하지 않았다. 수평으로 막히면 들어 올리고 → 앞이 비었는지 → 아래에 걸을 수 있는 면이 있는지 본다.
  - 움직이는 발판: 밟은 키네마틱 몸의 속도만큼 함께 옮긴다.
  - rapier 컨트롤러는 키네마틱 몸을 바닥으로 밟으면, 바닥에서 떠오르게 하는 보정을 마찰 보정이 지워 제자리에 멈춘다(평평한 바닥 위 1초에 0.3~0.75 m에서 정지). 캐릭터 질의에서는 키네마틱 몸을 고정으로 보이게 한 몸 목록 복사본을 쓴다 (틱마다 한 번).
  - 상태 `state`: grounded·just_landed·on_wall·on_ceiling·sliding·ground(밟은 엔티티)·ground_normal·wall_normal.
- **`Joint3d { other, kind, anchor_a, anchor_b }`**: `Fixed`·`Hinge { axis, limits }`·`Ball`·`Rope { length }`. `other`가 비면 `anchor_b`는 월드 점이다. rapier impulse joint이고, 바뀌거나 몸이 다시 만들어지면 다시 넣는다.
- **`CameraFollow3d`** (카메라 엔티티):
  - `target`·`distance`·`height`·`yaw`·`pitch`(범위), 마우스(오른쪽 버튼 또는 `mouse_look`)·오른쪽 스틱, `smoothing`.
  - `collide`면 대상에서 카메라 쪽으로 광선을 쏴 벽 앞으로 당긴다 (대상·센서 제외, `PhysicsWorld3d::raycast_except`).
  - 게임 이동 기준 `move_basis()` = (앞, 오른쪽).
- **트리거**: 기존 `Collider3d.sensor` + `CollisionEvents3d.started`로 충분했다. 예제의 목표 구역이 이것을 쓴다.
- **명령**: `physics3d.character {"entity"}`, `physics3d.joints`(종류·간격), `camera3d.status`(각도·원하는 거리·실제 거리·막힘).
- **예제** `examples/third_person`: `assets/models/arena.gltf`(`make_arena.py`, 계단·경사로·가파른 경사·벽)에 `MeshCollider3d`를 붙였다. 그 위에 M45 hero(걷기·달리기 상태 머신), 움직이는 발판, 문 경첩, 밧줄 진자, 목표 구역, 볼록 껍질 상자를 두었다.

## 결과

| 항목 | 확인 |
|---|---|
| `engine_physics_3d` 테스트 (18개) | 상자·삼각형 메시·자식 메시 바닥에서 1초에 3 m, 계단 8칸(1.6 m)을 2초에 올라 위 발판, 2 m 벽은 못 넘음, 움직이는 발판과 함께 1초에 1 m + 그 위에서 걷기, 경첩 문은 자리를 지키며 돎 |
| `third_person` 시나리오 테스트 | W 4초 → 계단 위 1.6 m, 카메라 벽에 막혀 당겨짐, 경사로 → 2.0 m 위 목표 센서 1회 |
| `smoke-m46` (AI, MCP) | 카메라 5 → 2.95 m (막힘) → W 4초 계단 위 1.61 m → 경사로 위 2.01 m, 목표 1회 → 점프 +1.02 m → 발판 2초에 3.00 m 함께 → 볼록 껍질 상자 y 0.40 (바닥에 섬) → 관절 2개: 경첩 간격 0.0, 밧줄 2.5 |

고친 것: 장면의 문·발판 콜라이더가 `Transform.scale`에 한 번 더 곱해져 너무 컸다 (`Collider3d`는 엔티티 크기 배율을 따른다 — 단위 상자로 고침).

하지 않은 것:
- 캐릭터가 동적 강체를 미는 힘.
- 캐릭터끼리 밀기.
- 웅크리기(캡슐 높이 바꾸기).
- 1인칭 카메라 모드 (`CameraFollow3d { distance: 0.0 }`에 가깝지만 머리 위치·시야 회전을 따로 두지 않음).
- 관절 모터.
- 래그돌.
