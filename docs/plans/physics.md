# 물리 마일스톤 계획

> 날짜: 2026-11-24 · 상태: **물리 A(M7) 완료 2026-11-24** — 결과는 §6. 물리 B는 M11
> 근거: `docs/DESIGN.md` §6 ("물리: 2D 직접 간단히 → `rapier`"), §4.13 ("물리 정밀도는 물리 마일스톤에서 결정"), `docs/notes/M6-gaps.md` #1·#2·#4·#10

## 1. 범위를 둘로 나눈다

| 묶음 | 내용 | 시점 | 이유 |
|---|---|---|---|
| **물리 A: 2D 물리 (직접 구현)** | 콜라이더·겹침 이벤트·질의 → 강체·접촉 해결 → 결정성·되감기 | **멀티플레이 전 (권장)** | swarm 2인 플레이가 충돌을 쓰고, 네트워크 예측(되감기 재시뮬레이션)이 물리 상태 설계에 기댄다 |
| 물리 B: 3D 물리 (`rapier3d`) | 같은 컴포넌트 모양으로 3D 백엔드 | 3D 렌더러 뒤 | 화면에 그릴 수 없으면 확인할 수 없다. 3D 솔버를 직접 만드는 것은 학습 대비 비용이 너무 큼 |

UE 비교: A는 Chaos의 "Collision 채널 + Overlap/Hit 이벤트 + LineTrace + Simulate Physics" 부분, B는 Chaos 3D 강체 전체.

## 2. 물리 A 단계

### A0. 선행 작업 (부족한 점 #1)
- **쿼리 충돌 검사가 `With`/`Without`를 본다**: `Query<&Transform, With<Player>>` + `Query<&mut Transform, Without<Player>>`처럼 필터가 서로 배타적이면 허용 (`With<Player>` + `With<Enemy>`는 둘 다 가진 엔티티가 있을 수 있어 여전히 거부).
  - 물리 동기화 시스템이 바로 이 모양을 쓴다 (강체 `Transform` 쓰기 + 정적 물체 `Transform` 읽기).
  - 완료: swarm `chaser_brain`을 일반 시스템으로 되돌려도 `add_systems`가 통과하고, port_difftest 오차 0 유지.

### A1. 콜라이더와 겹침 (부족한 점 #2·#10)
| 항목 | 내용 | UE 대응 |
|---|---|---|
| `Collider` | `Circle { radius }`, `Box { half }`(회전 포함 OBB), 이후 `Capsule` | Sphere/Box Collision 컴포넌트 |
| `CollisionLayers` | `member`·`mask` 비트 + 이름 붙은 레이어 (`assets/physics.ron`) | Collision 채널·프리셋 |
| `Sensor` | 밀어내지 않고 겹침만 알림 | Generate Overlap Events, 충돌 응답 Overlap |
| 넓은 단계 | 균일 격자 (2D는 이것으로 충분, 측정 후 SAP 검토) | Chaos broadphase |
| 좁은 단계 | 원-원, 원-상자, 상자-상자(SAT) → 접촉점·법선·깊이 | |
| 이벤트 | `CollisionStarted`/`CollisionEnded` (Rust `Events<T>` 리소스) | OnComponentBeginOverlap/EndOverlap |
| 질의 | `physics.raycast`, `overlap_shape`, `point` (레이어 필터) | LineTraceByChannel, OverlapMulti |
| Luau | `on_collision_start(self, other)`/`on_collision_end`, `physics.raycast(...)` | 블루프린트 OnBeginOverlap 이벤트 노드 |
| 명령·MCP | `physics.raycast`, `physics.overlap`, `physics.contacts {entity}` | — |
| 디버그 | `debug.colliders` (F3 공용), 접촉점·법선 표시 | `show collision`, `p.Chaos.DebugDraw` |

- 완료: swarm의 총알×적·적×플레이어 이중 루프를 겹침 이벤트로 교체. `chaser`가 Luau `on_collision_start`로 피격 반응. AI가 MCP로 `physics_contacts`를 읽어 "왜 안 맞았나"를 설명.
- 일부러 남긴 이중 처치 버그는 이벤트 방식에서도 재현되게 유지 (같은 프레임 두 총알 → 이벤트 두 개).

### A2. 강체
| 항목 | 내용 | UE 대응 |
|---|---|---|
| `RigidBody` | `Dynamic` / `Kinematic` / `Static` | Simulate Physics / Kinematic / Static 이동성 |
| `Velocity`, `Mass`, `Gravity`, `Damping` | 질량·관성은 콜라이더에서 자동 계산 (덮어쓰기 가능) | Mass Override |
| 적분 | `FixedUpdate`에서 반암시적 오일러 | Chaos 고정 서브스텝 |
| 접촉 해결 | 순차 충격량(Sequential Impulse) + 웜 스타트 + 마찰·반발 | Physical Material (Friction, Restitution) |
| 잠자기 | 일정 시간 느리면 계산 제외 | Sleep |
| 보간 | 렌더용 `Transform`을 고정 틱 사이에서 보간 (선택) | 물리 서브스텝 보간 |
| 관절 | 거리 관절 1개만 (나머지는 rapier 교체 때) | Physics Constraint |

- 완료: `examples/physics_sandbox` — 상자 10개 쌓기가 10초 동안 무너지지 않고 잠듦, 공 튕기기 높이가 반발 계수대로, 1,000개 몸체 프레임 비용 측정(`cargo xtask budget`에 추가).

### A3. 결정성과 되감기 (멀티플레이 준비)
- 물리 상태는 **전부 컴포넌트**로 둔다 (`Velocity`, 접촉 캐시는 `PhysicsState` 리소스 + Reflect). → 기존 월드 스냅샷·저널이 그대로 물리를 포함.
- 반복 순서 고정 (해시맵 순회 금지, 엔티티 ID 순 정렬), 솔버는 사칙연산·`sqrt`만 사용 (`sin`/`cos`은 플랫폼 libm마다 다를 수 있어 회전은 저장된 cos/sin 쌍 갱신).
- `physics.snapshot` / `physics.restore` 명령 (`live.snapshot` 재사용 검토).
- 완료 테스트:
  1. 프레임 N에서 저장 → M프레임 진행 → 복원 → 다시 M프레임 → **비트 단위 동일** (= M7 클라이언트 예측의 되감기 재시뮬레이션).
  2. 창 모드 녹화 저널을 재생하면 물리 결과가 비트 단위 동일 (M6 저널 v2 재사용).
  3. Windows·Linux CI에서 같은 시나리오의 최종 위치 해시가 같음.

### A4. 백엔드 교체 지점 (조사 결과에 따라 선택)
- 게임이 쓰는 것(컴포넌트·이벤트·질의·명령·Luau API)을 **플러그인 경계**로 고정하고, 계산은 `engine_physics_2d`(직접) 안에 둔다.
- 스파이크: 같은 컴포넌트로 `rapier2d-f64` 백엔드 플러그인을 만들어 A1–A3 시나리오 테스트를 그대로 돌려 본다 (결과가 비트 단위로 같을 수는 없으므로 행동 기준 비교).
  - 확인할 것: rapier는 `enhanced-determinism`(SIMD와 함께 못 씀)과 상태 스냅샷·복원을 지원한다고 문서에 적혀 있으나, 0.35 베타에서 SIMD 일괄 처리가 항상 켜진다는 변경이 있어 결정성 조건 재확인 필요.

## 3. 결정할 것 (A 시작 전 조사로 확정)

| 질문 | 권장안 | 이유 |
|---|---|---|
| 2D 물리 정밀도 | **f64** | `Transform` 위치가 f64라 변환이 없고, 2D에서는 성능 차이가 작음. 교체 백엔드는 `rapier2d-f64` |
| 물리 단계 | `FixedUpdate` 고정 | 결정성·네트워크 틱과 일치 |
| Rust ↔ Luau 이벤트 (부족한 점 #4) | 이번에는 **충돌 콜백만**, 일반 이벤트(`on_event`)는 멀티플레이의 `net_event`와 함께 | 범위 제한 |
| 3D 백엔드 | `rapier3d` (직접 구현 안 함) | 학습 효과 대비 비용 |
| `avian` | 쓰지 않음 | Bevy ECS에 묶여 있어 우리 ECS에서 쓸 수 없음 |

## 4. 학습 자료 (커리큘럼에 추가)

- Erin Catto, GDC 물리 발표들 (Sequential Impulse, 웜 스타트) + Box2D Lite 소스 — A2의 기준 구현
- Christer Ericson, *Real-Time Collision Detection* 4·5장 (경계 볼륨, SAT) — A1
- Glenn Fiedler, "Fix Your Timestep!" / "Deterministic Lockstep" — A2 보간, A3
- Box2D v3 문서의 결정성 절 — A3

## 5. 위험

| 위험 | 대응 |
|---|---|
| 직접 만든 솔버가 쌓기에서 떨림 | Box2D Lite 구조를 그대로 따르고, 쌓기 테스트를 완료 기준에 넣음. 안 되면 A4 rapier로 교체 |
| 범위가 커짐 (관절·CCD·캐릭터 이동기) | A에는 넣지 않음. CCD는 빠른 총알만 레이캐스트로 대신 |
| 매 프레임 비용 증가 | `profile_scope!` + `FrameStats`에 물리 시간·접촉 수, 예산 측정 |

## 6. 결과 (M7, 2026-11-24)

| 단계 | 커밋 | 완료 기준 | 결과 |
|---|---|---|---|
| A0 | `baa2396` | `chaser_brain` 일반 시스템 + 동등성 오차 0 | 통과. `Access`가 쿼리별 조건(반드시 있음/없음)을 기록 |
| A1 | `f3d224e` | swarm 이중 루프 → 이벤트, Luau 콜백, AI 조사 | 통과. `hits`는 `CollisionEvents`, 피격은 `PhysicsWorld::touching`, 공전자 `on_collision_start`. 일부러 남긴 이중 처치 버그는 이벤트 방식에서도 재현 (테스트로 즉시 재현 가능) |
| A2 | `64670d9` | 10단 쌓기 10초, 반발 높이, 1000개 측정 | 통과. 쌓기·피라미드가 서고 100프레임 안에 잠듦, 반발 e²h ±12%, 마찰 거리 v²/2μg ±10%. 1000개: 1.1ms/프레임(쏟아져 쌓이는 동안) |
| A3 | (이 커밋) | 되감기 비트 동일, 저널 재생 비트 동일, CI 해시 | 앞 둘 통과. 해시는 Windows 디버그·릴리스 동일, **Linux·macOS는 원격 CI가 아직 없어 미확인** |
| A4 | — | rapier 백엔드 실험 | 하지 않음 (직접 구현이 기준을 통과했고, M8 되감기가 내부 상태 접근을 필요로 함) |

### 계획과 달라진 점
- **2점 블록 해법 추가**: 계획(Box2D Lite 구조)대로 점을 하나씩 풀면 10단 쌓기가 비대칭으로 흔들리다 무너졌다 (측정: 8반복에서 150프레임 뒤 붕괴). Box2D v2의 블록 해법(두 접촉점의 법선 충격량을 2×2로 동시에)으로 해결.
- **기본값을 측정으로 정함**: 바움가르테 0.2는 10단 쌓기가 수백 프레임 동안 천천히 출렁이며 잠들지 못함 → 0.1. 반복 10, 여유 0.2.
- **Luau 확장 경로가 생김**: `engine_script`가 물리를 모르게 `add_script_function`·`add_script_callback`·`ScriptCallbacks`를 만들었다. 부족한 점 #4(일반 이벤트)의 기반이기도 하다.
- **되감기는 범용**: `engine_scene::capture_state`/`restore_state`(같은 엔티티 ID에 값 복원) + `PhysicsWorld::save_state`. 명령은 `physics.snapshot`/`physics.restore`.

### 남은 것 (M8 이후)
- 컨티뉴어스 충돌(CCD) 없음: 아주 빠른 물체는 얇은 벽을 통과할 수 있다 (총알은 센서 + 짧은 이동이라 swarm은 문제없음).
- 관절 없음 (계획의 거리 관절 1개도 뺌 — 필요한 게임이 아직 없음). 캡슐·다각형 없음.
- 강체는 엔티티 원점이 질량 중심 (오프셋 콜라이더는 관성에만 반영), 루트 엔티티만.
- 렌더 보간 없음: 고정 틱(60Hz)과 화면 주사율이 다르면 미세하게 끊겨 보일 수 있다.
- 되감기는 저장 뒤 **지워진** 엔티티를 되살리지 못한다 (`lost`). 리플렉션 기반이라 느리다 → M8에서 예측 대상 엔티티만 빠르게 저장하는 경로 필요.


## M41 2D 물리 보강: 볼록 다각형·관절·빠른 물체 (2026-12-04)

M7의 남은 것 중 게임에 바로 필요한 세 가지를 채운다.
- 상자·원·캡슐이 아닌 모양
- 이어진 물체(다리·밧줄·진자·용수철)
- 총알처럼 빠른 물체가 얇은 벽을 뚫는 문제

언리얼의 Physics Constraint·CCD, 유니티의 PolygonCollider2D·Joint2D(Distance·Hinge·Spring)·Continuous 충돌 감지에 대응한다.

### 설계
- **`Shape::Polygon { points }`**(엔티티 기준, 8개까지, 오목하면 볼록 껍질): `Collider::polygon(&[..])`.
  - 충돌: 분리축으로 가장 얕은 면을 찾고 맞은편 면을 잘라 접촉점 1~2개를 만든다. 상자-상자를 일반화한 것이고, 상자는 다각형으로 본다.
  - 원은 가장 가까운 변(안이면 가장 얕은 면), 캡슐은 다각형까지의 부호 거리로 선분 위 가장 가까운 점을 찾는다.
  - 광선은 볼록 다각형 반평면 자르기다.
  - 질량·관성은 다각형 넓이 공식으로 낸다. 디버그 선·`physics.contacts` 모양에도 들어간다.
- **`Joint2d { other, kind, anchor_a, anchor_b }`**(이 엔티티 = A, `other` 이름·씬 키, 비면 월드 점):
  - `Distance`(막대): 길이 0이면 처음 거리.
  - `Rope`: 최대 거리, 당길 때만.
  - `Revolute`: 핀·경첩. 두 점을 2×2 블록으로 묶는다.
  - `Spring { length, frequency, damping }`: 부드러운 구속(진동수·감쇠비).
  - 접촉과 같은 순차 충격량 반복 안에서 풀고, 위치를 적분한 뒤 남은 오차는 위치를 직접 옮겨 3번 줄인다 (막대·밧줄·핀, Box2D NGS 방식). Baumgarte만 쓰면 60 길이 막대에서 오차가 2를 넘었다.
  - 관절로 이은 강체는 같은 섬이라 함께 깨고 잔다.
  - 오차는 `Joint2d.cache.error`와 `physics.joints`에 나온다.
- **빠른 물체 `RigidBody.bullet`**:
  - 속도를 푼 뒤, 이번 틱 이동을 몸 두께 절반씩 나눠 다른 콜라이더와 겹치는지 본다.
  - 처음 겹친 자리(살짝 파고든 곳)에 둔다. 다음 틱 접촉이 튕겨 낸다.
  - 저렴한 보수적 전진 방식이라 상대 물체는 틱 시작 위치로 본다.
- `Collider`·`Shape`는 다각형 꼭짓점 목록 때문에 더는 `Copy`가 아니다(`Clone`).
- `physics_sandbox`: 왼쪽 위에 흔들다리(널빤지 6장, 양쪽 기둥 핀)와 진자를 두었다.

### 결과
| 항목 | 확인 |
|---|---|
| 단위 테스트 (`engine_physics_2d` 41개) | 다각형-다각형·원·캡슐 접촉, 쐐기 위에 멈춤, 광선. 관절: 막대 길이 60 최대 오차 1.2 안, 밧줄은 늘어나지 않고 짧아질 수 있음, 핀 이음매 2 안, 용수철은 쉬는 길이 근처에 멈춤. 총알(초속 6000, 반지름 2)은 두께 2 벽 앞에서 멈추고 보통 강체는 지나침 |
| `smoke-m41` (AI, MCP, physics_sandbox) | 삼각형 쐐기 위 공 y -290.2, 총알 x 556.7(벽 앞) vs 보통 강체 x 21360(뚫음), `physics_joints` 관절 8개 최대 오차 0.08 (위치 투영 전 1.72) |
| 기존 | 결정성(스냅샷 되감기 비트 동일)·M7·M27·M37 스모크 그대로 통과 |

하지 않은 것:
- 오목 다각형 분해. 지금은 볼록 껍질로 바꾼다.
- 관절 각도 제한·모터·끊어지는 힘.
- 관절 충격량 웜 스타트(틱 사이 유지). 긴 사슬은 반복 횟수(`velocity_iterations`)를 늘린다.
- 빠른 물체끼리의 정확한 TOI.
- 회전으로 생기는 터널링(가늘고 긴 막대가 빠르게 도는 경우).
