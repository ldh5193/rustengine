# M21 파티클 (2D)

| UE / Unity | rustengine |
|---|---|
| Niagara System 에셋 / Particle System 설정 | `*.particle.ron` (`ParticleEffect`, UID `ptc_`) |
| Niagara Component / Particle System 컴포넌트 | `ParticleEmitter` (`engine_particles`, 기능 `particles`) |
| Spawn System at Location (한 번 쓰고 사라짐) | `ParticleEmitter::once(..)`, `particle.spawn`, Luau `particles.spawn` |

## 1. 형식

```ron
(
    image: (path: "images/spark.png"),   // 없으면 단색 사각형, rect로 아틀라스 일부
    rate: 0.0, burst: 24, duration: 0.0, // 초당·시작할 때 한 번에·뿜는 시간(0 = 멈출 때까지)
    lifetime: (x: 0.35, y: 0.7), speed: (x: 40.0, y: 120.0),
    angle: 90.0, spread: 360.0, radius: 0.0,
    gravity: (x: 0.0, y: 0.0), drag: 3.0,
    size: (x: 7.0, y: 2.0), start_color: (..), end_color: (..),
    max: 1000, local: false,             // local = 입자가 이미터를 따라 움직임
)
```

빠진 필드는 기본값 (`#[reflect(default)]`). 읽을 때 검사: 수명 범위, 속력 범위, 음수, 뿜는 것이 없음, `max` 0.

## 2. 실행

- CPU 시뮬레이션, `PostUpdate`, 게임 시간(`Time::delta_secs`) — 일시정지·배속·헤드리스 고정 틱을 따른다.
- 이미터 난수 = 엔진 `Rng`(`--seed`) 상태를 **읽기만** 해서 만든 값 ⊕ 엔티티 번호 → 결정적이면서 게임 난수 순서를 바꾸지 않는다 (처음에 `Rng`를 소비했더니 swarm 웨이브가 바뀌어 M6 버그 재현 스모크가 깨졌다 — 시각 효과가 게임플레이를 바꾸면 안 된다).
- 입자는 배열 묶음(SoA)으로 저장, 죽은 입자는 맨 뒤와 바꿔 지운다 (할당 없음).
- 그리기: 이미터 하나 = M20 스프라이트 묶음 하나. 렌더러는 GPU 버퍼가 충분하면 다시 만들지 않고 덮어쓴다 (이번에 추가, 타일 청크도 이득).
- `local: false`(기본)는 뿜은 자리에 남고, 묶음 원점은 처음 위치라 f32 정밀도가 원점 근처처럼 유지된다.
- 효과 파일을 저장하면 다시 읽고, 살아 있는 입자는 그대로 두고 새 설정으로 이어진다.

## 3. 명령·도구

- `particle.spawn {"effect", "x", "y", "z"?}` → 한 번 뿜고 지워지는 엔티티.
- `particle.stats` → 이미터별 효과·살아 있는 수·시간, 전체 입자 수, 시뮬레이션 µs.
- Luau `particles.spawn(effect, x, y) -> Entity`.
- 에디터: 에셋 `[파티클]`, 뷰포트로 끌어 놓으면 `ParticleEmitter`, 미리 보기에서 재생. `rengine asset check`가 `*.particle.ron` 검사.

## 4. 결과 (2026-12-02)

- swarm: 적을 처치하면 노란 불꽃 24개 (`effects/kill.particle.ron`, 부드러운 점 `images/spark.png` 선형 필터).
- 테스트: `engine_particles` 4개 (같은 시드 = 같은 위치·다른 시드 = 다름, burst가 max를 넘지 않고 수명 뒤 끝남, 초당 수·크기 보간, 잘못된 효과 보고), swarm 시나리오 2개 (처치 → 입자 24개 → 1초 뒤 이미터 지워짐, 파티클이 있어도 120프레임 뒤 게임 `Rng` 상태가 같음).
- `smoke-m21` 통과 (4.6초): `particle_spawn` → 3틱 뒤 입자 24개·화면의 노란 픽셀 0 → 243 → 1초 뒤 이미터 지워짐 → 효과 파일 `burst` 24 → 40, 1.1초 뒤 반영.
- 비용 (릴리스): 입자 9,624개·이미터 401개 프레임당 0.31 ms (32 ns/개).
- 함께 고친 것: M19에서 `ship.png`를 4프레임 띠로 바꾼 뒤 swarm 우주선이 네 대로 보이던 것 (`rect` 지정).

하지 않은 것: 크기·색 곡선(지금은 시작 → 끝 직선), 회전, 충돌하는 입자, 하위 이미터, GPU 시뮬레이션, 병렬 진행(1만 개 0.31 ms라 아직 불필요), 3D 빌보드(M36).
