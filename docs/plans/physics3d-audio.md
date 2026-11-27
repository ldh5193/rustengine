# 3D 물리 + 오디오 마일스톤 계획 (M11)

> 날짜: 2026-11-27 · 상태: **M11 완료 (2026-11-27)** — 결과는 §6
> 근거: `docs/DESIGN.md` §6 ("물리: 2D 직접 → `rapier`", "오디오: `kira`"), §8 M11 ("3D 물리(`rapier3d`, M7과 같은 컴포넌트), 오디오"), `docs/plans/physics.md` (물리 B), `docs/notes/M6-gaps.md` #11 (오디오 없음)

## 1. 목표와 완료 기준

- **3D 물리:** `rapier3d`를 M7 2D 물리와 같은 모양의 컴포넌트(`Collider3d`, `RigidBody3d`, `Velocity3d`, `PhysicsMaterial3d`)로 감싼다. 이벤트·질의·명령·되감기도 2D와 같은 이름 규칙(`physics3d.*`).
- **오디오:** `kira`로 효과음·반복음·3D 공간 음향. 창이 없거나 오디오 장치가 없어도 같은 믹서가 게임 시간에 맞춰 돈다 → AI가 **소리를 파일로 받아 숫자로 확인**한다 (화면의 `render.screenshot`과 같은 역할).
- `examples/sandbox3d`: 상자 탑과 경사면, Space로 공을 던지면 무너지고 부딪히는 소리가 그 자리에서 난다 (UE Physics Content Example의 축소판).
- `examples/swarm`: 사격·처치음 (M6 부족한 점 #11 해결).

**완료 기준:**
1. 상자 10단 탑이 3초 동안 서 있고(떨림 없음), 공을 맞히면 무너진다 (테스트).
2. 저장 → 2초 진행 → 복원 → 2초 진행이 비트 단위로 같다 (3D 되감기).
3. AI가 MCP로 3D 물체에 속도를 주고(`component_set`), `physics3d_contacts`·`physics3d_raycast`로 확인하고, 콜라이더 디버그 선을 켠 스크린숏을 본다.
4. AI가 `audio_capture`로 받은 소리에서 왼쪽에 놓인 소리는 왼쪽 채널이 크고, 멀리 둔 소리는 작다는 것을 숫자로 확인한다.

**UE와 비교:**

| 이번 마일스톤 | UE |
|---|---|
| `Collider3d` (`Ball`·`Cuboid`·`Capsule`·`Cylinder`) | Sphere/Box/Capsule Collision 컴포넌트 |
| `RigidBody3d` (`Dynamic`·`Kinematic`·`Static`) | Simulate Physics / Movable·Static |
| `layers`·`mask` | Collision 채널·프리셋 |
| `CollisionEvents3d` | `OnComponentHit` / `OnBeginOverlap` |
| `PhysicsWorld3d::raycast` | `LineTraceByChannel` |
| `physics3d.debug` | `show collision` |
| `AudioSource` (+ `spatial`) | Audio 컴포넌트 (+ Attenuation 설정) |
| `AudioListener` | 플레이어 컨트롤러의 오디오 리스너 |
| `Audio::play_at` | `PlaySoundAtLocation` |
| `audio.status` / `audio.capture` | `au.Debug.Sounds` / Audio Insights |

## 2. 결정

| 항목 | 결정 | 이유 |
|---|---|---|
| 3D 백엔드 | `rapier3d` 0.36, f32, `enhanced-determinism` | 설계 §6. 직접 만들기는 학습 대비 비용이 큼. 결정성 기능을 켜서 OS가 달라도 같은 결과 |
| 컴포넌트 이름 | 2D와 같은 모양 + `3d` 접미사 (`Collider3d` ..) | `Camera2d`/`Camera3d`와 같은 규칙. 한 게임에 둘 다 있어도 겹치지 않는다 |
| 단위 | m, kg, 초. 중력 -9.81 (Y 위) | 3D 렌더러(M9)와 같다 |
| 정밀도 | rapier는 f32, `Transform`은 f64. 경계에서 변환 | 원점에서 수 km 안은 충분. 큰 월드의 물리 원점 이동은 남은 일 |
| 동기화 | 고정 틱마다: 새·바뀐 컴포넌트 → rapier, 한 틱, 동적 강체 → `Transform`·`Velocity3d`. 게임·AI가 `Transform`·`Velocity3d`를 직접 바꾸면 그 값으로 옮긴다(텔레포트) | 사람·AI가 쓰는 값은 컴포넌트뿐. rapier 핸들은 밖에 보이지 않는다 |
| 되감기 | rapier 상태 구조체 복제(물체·콜라이더·섬·넓은/좁은 단계) + 등록된 컴포넌트 | M7 `physics.snapshot`과 같은 사용법 |
| 오디오 라이브러리 | `kira` 0.12. 디코더는 WAV·Ogg Vorbis만 | 설계 §6. 믹서·트윈·공간 트랙이 있다 |
| 오디오 출력 | 창 모드: 장치(cpal). 헤드리스·장치 없음: **게임 시간 구동** — 프레임마다 `dt × 48000` 샘플을 직접 뽑는다 | 헤드리스에서도 같은 믹서가 돌아 결정적이고, 멈추면 소리도 멈춘다 |
| 소리 확인 | 메인 트랙 끝에 탭 효과를 달아 최근 10초를 링 버퍼에. `audio.capture {seconds, path}` → WAV + 채널별 RMS·최대값 | 사람은 듣고, AI는 숫자와 파일로 본다 |
| 에셋 | `.wav`·`.ogg` → 임포터 `audio`, UID `snd_`, 핫 리로드 | 다른 에셋과 같은 규칙 |
| 기능 | 엔진 기능 `audio`(기본 켬, 서버 제외), `physics3d`(선택) | 3D 물리는 3D 게임만 필요. 서버 빌드 크기 예산 보호 |

## 3. 단계

### P0. 3D 물리 (`engine_physics_3d`)
- 컴포넌트·동기화·이벤트(`started`/`ended`, 부딪힌 속도)·질의(`raycast`, `overlap_sphere`, `touching`).
- 명령: `physics3d.contacts`, `physics3d.raycast`, `physics3d.overlap`, `physics3d.debug`, `physics3d.snapshot`/`restore`.
- 테스트: 떨어져서 바닥에 멈춤, 10단 탑 안정, 센서 이벤트, 레이어, 레이캐스트, 키네마틱, 텔레포트, 되감기 비트 동일.

### P1. 3D 디버그 선 + `examples/sandbox3d`
- `DebugDraw`에 3D 선·상자·구. 렌더러: 톤매핑 뒤 메인 텍스처에 깊이 테스트하며 그린다 (패스 `debug3d`).
- 예제: 바닥, 상자 탑, 경사면, 궤도 카메라, Space = 공 던지기, F3 = 콜라이더.

### A0. 오디오 (`engine_audio`)
- `AudioClip` 에셋, `AudioSource {clip, volume, looping, spatial, ..}`, `AudioListener`, 한 번 재생 `Audio` 리소스.
- 출력 둘(장치 / 게임 시간), 탭 링 버퍼, 명령 `audio.status`, `audio.play`, `audio.capture`, `audio.volume`.
- Luau `audio.play("audio/shot.wav")`.
- 테스트: 사인파 클립 재생 → 캡처 RMS, 왼쪽 소스 → 왼쪽 채널이 큼, 먼 소스 → 작음, 멈추면 무음.

### A1. 게임에 소리 + AI 스모크
- sandbox3d 충돌음(부딪힌 속도 → 볼륨), swarm 사격·처치음.
- `cargo xtask smoke-m11`: ① 3D 탑 서 있음 ② 공 던지기 → 접촉·무너짐 ③ 레이캐스트 ④ 디버그 스크린숏 ⑤ 되감기 동일 ⑥ 소리 캡처: 충돌음 있음, 좌우·거리.

## 4. 범위 밖 (다음으로)
관절(rapier에 있음, 컴포넌트 미노출), 캐릭터 컨트롤러, 메시 콜라이더(glTF), 자식 엔티티 콜라이더(복합 모양), 물리 원점 이동, 스트리밍 음악, 오디오 효과(리버브·필터) 노출, 3D 물리 멀티플레이 예측.

## 5. 위험
| 위험 | 대응 |
|---|---|
| rapier 상태 복제 후 재진행이 다를 수 있음 (작업 공간 캐시) | 테스트로 확인. 다르면 serde 스냅샷으로 |
| 오디오 장치가 없는 PC·CI | 장치를 못 열면 게임 시간 구동으로 내려가고 경고 한 줄 |
| kira 오디오 스레드와 링 버퍼 잠금 | 탭은 `try_lock`, 못 잡으면 그 블록은 버린다 (소리는 끊기지 않음) |

## 6. 결과 (2026-11-27)

| 단계 | 확인 |
|---|---|
| P0 `engine_physics_3d` | 테스트 11개: 떨어져 바닥에서 잠듦, 부딪힌 속도(1.25 m 낙하 ≈ 4.95 m/s), 10단 탑 3초 이동 < 0.02 m, 공이 탑을 무너뜨림, 센서(밀지 않음), 레이어 통과, 레이캐스트·겹침·명령, 키네마틱이 밀어냄, 밖에서 바꾼 `Transform`·`Velocity3d` 반영, 모양 변경·지우기, **되감기 2초 비트 동일** |
| P1 3D 디버그 선 + `sandbox3d` | `DebugDraw::line3`·`box3`·`sphere3`, 렌더 그래프에 `debug3d` 패스(톤매핑 뒤, 불투명 패스 깊이로 가림). 시나리오 4개: 탑 3초, 던지면 무너지고 충돌음, 경사면 공, 발전기 소리가 왼쪽·멀면 작음 |
| A0 `engine_audio` | 테스트 6개: 헤드리스 1초 = 48000프레임, 한 번 재생이 가운데에서 들리고 끝나면 조용, 왼쪽 소스는 왼쪽 귀가 큼·멀면 작음·지우면 멈춤, 멈추면 소리도 멈춤, **같은 입력이면 같은 샘플**, 명령(status·capture WAV·mute·play) |
| A1 소리 + AI 스모크 | swarm 사격·처치음 (테스트 1개). `smoke-m11`: 탑 2초 이동 0.0000 m → 광선이 Box9 → 발전기 RMS 왼쪽 0.024 / 오른쪽 0.017 → 던지기: 맨 위 y 9.48 → 0.93, 충돌음 큰 구간 10개 → 콜라이더 선 픽셀 4507개 → 되감기 후 같은 입력 비트 동일 |

예산: 서버·hello 빌드는 그대로 (오디오·3D 물리는 기능으로만 들어감: 서버 3.9/4.0MB, 의존성 서버 66, hello 135). `sandbox3d`는 의존성 226개 (rapier3d·kira·cpal·symphonia).

계획과 다른 점:
- **거리 감쇠를 직접 한다.** kira 기본은 dB가 거리에 비례해(-60 → 0 dB) 절반 거리에서 -30 dB라 거의 안 들렸다. UE 기본(Linear)처럼 진폭이 직선으로 줄게 바꿨다 — 절반 거리 = 절반 크기.
- **마스터 볼륨을 녹음 탭 안에서 곱한다.** kira 메인 트랙은 효과를 볼륨보다 먼저 돌려, 탭이 음소거 전 소리를 들었다 (테스트가 잡음).
- **WAV는 `pcm` 디코더 기능이 따로 필요했다** (`wav`는 컨테이너만). 처음에는 모든 소리가 조용히 실패해 무음이었다.
- 효과음은 녹음 대신 `cargo xtask gen-sounds`가 수식으로 합성한다 (다시 만들면 바이트 단위로 같다).

남은 것: 관절·캐릭터 컨트롤러·메시 콜라이더(glTF)·자식 콜라이더 묶음(복합 모양) 컴포넌트, 물리 원점 이동, Luau 3D 물리 함수, 스트리밍 음악·오디오 효과(리버브·필터)·버스(Sound Class) 노출, 3D 물리 네트워크 예측.
