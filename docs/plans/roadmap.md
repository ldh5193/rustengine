# 로드맵: 게임 제작에 빠진 것 (M19~M39)

2026-12-02 점검 결과, 2D는 작은 게임이 가능하고 3D는 데모 수준이다. 아래는 빠진 기능을 순서대로 채우는 계획이다.
2026-12-03 M24 뒤 다시 점검: UE·Unity 2D와 비교해 액션 게임의 기본기(게임패드·카메라·캐릭터 물리·트윈·조명·상태 머신·자동 타일·UI 내비게이션)가 빠져 M25~M32로 넣고, 검증 게임과 3D를 M33~M39로 미뤘다.
앞 단계의 결과를 뒤 단계가 쓰도록 순서를 정했고, 2D를 먼저 끝내 검증 게임으로 확인한 뒤 3D로 간다.

모든 마일스톤의 공통 완료 조건 (AGENTS.md):
- 사람이 에디터로 하는 일은 같은 일을 하는 엔진 명령(`분류.동사`)과 MCP 도구로도 된다.
- `cargo xtask smoke`에 AI 시나리오(`smoke-mNN`)를 넣고, 결과는 숫자(픽셀·값·시간)로 확인한다.
- 마일스톤마다 `docs/plans/<주제>.md`에 계획을 먼저 쓰고, 끝나면 같은 문서에 결과 절을 붙인다.

## 순서 한눈에

| 단계 | 내용 | UE 대응 | 선행 |
|---|---|---|---|
| **2D** | | | |
| M19 ✅ | 스프라이트 애니메이션 + 아틀라스 (`sprite-animation.md`) | Paper2D Flipbook, Sprite Sheet | — |
| M20 ✅ | 타일맵 + 타일 충돌 (`tilemap.md`) | Paper2D Tile Map | M19 (타일셋 = 아틀라스) |
| M21 ✅ | 파티클 (2D) (`particles.md`) | Niagara (스프라이트 렌더러) | M19 (애니메이션 입자) |
| M22 ✅ | 씬 전환 + 게임 흐름 (`game-flow.md`) | OpenLevel, GameMode, GameInstance | — |
| M23 ✅ | 길찾기 (2D 격자) (`navigation.md`) | NavMesh + AI MoveTo | M20 (타일에서 격자) |
| M24 ✅ | 패키징·배포 + 시작하기 문서 (`packaging.md`) | Package Project | M22 (시작 씬) |
| M25 ✅ | 게임패드 + 아날로그 액션 (`gamepad.md`) | Enhanced Input (게임패드·축) | — |
| M26 ✅ | 2D 카메라: 따라가기·경계·흔들림·픽셀 스냅 (`camera2d.md`) | Spring Arm·Camera Shake / Cinemachine | — |
| M27 ✅ | 2D 캐릭터 물리: 캡슐·한쪽 발판·캐릭터 컨트롤러 (`character2d.md`) | CharacterMovement / CharacterController2D·PlatformEffector2D | M20 |
| M28 ✅ | 트윈·연출 (`tween.md`) | Timeline·Curve / DOTween | — |
| M29 ✅ | 스프라이트 그리기 확장: 9-슬라이스·2D 조명 (`sprite-render.md`) | Paper2D 머티리얼 / URP 2D Light·9-slice | — |
| M30 ✅ | 스프라이트 애니메이션 상태 머신 (`anim-state.md`) | Anim Blueprint 상태 머신 / Animator | M19 |
| M31 ✅ | 타일맵 확장: 자동 타일·애니메이션 타일 (`tilemap.md` 확장 절) | Rule Tile·Animated Tile | M20 |
| M32 ✅ | 게임 UI 확장: 포커스 내비게이션·글자 입력·스크롤 (`game-ui.md` 확장 절) | UMG 내비게이션·EditableText·ScrollBox | M25 |
| M33 | 2D 검증 게임 | — | M19~M32 |
| **3D** | | | |
| M34 | 스켈레탈 애니메이션 | Skeletal Mesh, Anim Sequence, Anim Blueprint 상태 머신 | — |
| M35 | 캐릭터 컨트롤러 + 메시 콜라이더 | CharacterMovementComponent, Complex Collision | — |
| M36 | 3D 렌더 확장 | Sky Atmosphere·IBL, 머티리얼 텍스처, Post Process Volume | M21 (파티클 공유) |
| M37 | 3D 에디터 다듬기 | 뷰포트 피킹, 기즈모 | — |
| M38 | 3D 내비메시 | Recast NavMesh | M35 |
| M39 | 3D 검증 게임 | — | M34~M38 |

## 2D

### M19 스프라이트 애니메이션 + 아틀라스
- `Sprite`에 그릴 영역(`rect`, 텍스처 안 UV) 추가 → 한 텍스처에서 여러 그림.
- 아틀라스 에셋: 이미지 `.meta`에 격자 자르기(`cell: (w, h)`) 또는 `*.atlas.ron`(이름 → 영역). 하위 에셋 `img_…#walk_0`.
- `SpriteAnimation` 컴포넌트: 클립(프레임 목록·초당 프레임·반복/한 번/핑퐁), 재생·멈춤·속도, 끝·프레임 이벤트(Luau `on_animation_event`).
- 에디터: 아틀라스 미리 보기, 인스펙터에서 클립 재생.
- 명령: `anim.play {"entity", "clip"}`, `anim.status`(현재 클립·프레임).
- 완료: dodge 플레이어가 걷기·대기 애니메이션, AI가 `time_step` 후 스크린숏 픽셀로 프레임이 바뀐 것을 확인.

### M20 타일맵 + 타일 충돌
- 타일셋 = M19 아틀라스 + 타일별 속성(충돌 모양, 사용자 태그).
- `Tilemap` 컴포넌트: 여러 층, 청크(예: 32×32) 단위 저장·그리기 일괄 처리, 씬 RON에 줄 단위 텍스트(diff가 읽히게).
- 충돌: 붙은 타일을 사각형으로 합쳐 `engine_physics_2d` 정적 콜라이더 생성, 타일을 바꾸면 그 청크만 다시.
- 에디터: 타일 붓·지우개·채우기·사각형, 층 선택, Undo.
- 명령: `tilemap.set {"entity", "x", "y", "tile"}`, `tilemap.get`, `tilemap.fill`.
- 완료: 1000×1000 타일 맵 프레임 비용 예산 안, AI가 명령으로 벽을 그리고 플레이어가 막히는 것을 위치 값으로 확인.

### M21 파티클 (2D)
- `ParticleEmitter` 컴포넌트: 연속·한 번에 뿜기, 수명, 속도·각도 범위, 중력, 크기·색 곡선, 애니메이션 입자(M19).
- CPU 시뮬레이션 + 스프라이트 일괄 그리기, 엔진 시드로 결정적, 잡 시스템 병렬(`par_for_each_mut`).
- 에셋 `*.particle.ron` + 핫 리로드, 에디터 미리 보기.
- 명령: `particle.spawn {"effect", "x", "y"}`, `particle.stats`(입자 수·비용).
- 완료: swarm 처치 이펙트, 입자 1만 개 예산 안, 같은 시드 = 같은 스크린숏.

### M22 씬 전환 + 게임 흐름
- 씬 불러오기·바꾸기: `SceneManager`(현재 씬 내리고 새 씬 펼치기, 추가 씬 겹치기), 유지 엔티티(`Persistent`), 로딩 중 화면(백그라운드 에셋 로딩 사용).
- 게임 흐름 상태: `GameState` 리소스(예: Title → Play → Result)와 상태별 시스템 실행 조건(`run_if_state`), 상태 진입·나감 이벤트.
- 저장 데이터: 슬롯별 저장·불러오기(`SaveGame` 컴포넌트만 직렬화).
- 명령: `scene.load {"path"}`, `state.set`, `state.get`, `save.write`/`save.read`.
- 완료: dodge에 타이틀 → 게임 → 결과 → 다시, AI가 UI 버튼으로 흐름을 끝까지 돌고 저장 슬롯 왕복 확인.

### M23 길찾기 (2D 격자)
- 격자 내비게이션: 타일맵·콜라이더에서 막힌 칸 굽기, A*(대각선·코너 자르기 금지), 결과 경로 매끄럽게.
- 많은 수는 흐름장(crowd 예제의 것을 엔진으로 올림).
- 비헤이비어 트리 태스크 `MoveToPath`, Luau `nav.path(from, to)`.
- 명령: `nav.path`, `nav.debug`(막힌 칸·경로 그리기 → 스크린숏).
- 완료: guard가 미로를 돌아 추격, AI가 경로 길이·도착 프레임 확인.

### M24 패키징·배포 + 시작하기 문서
- `rengine package <게임> --target windows`: 릴리스 빌드, 에셋 복사(`.meta` 포함, 임포트 캐시 미리 굽기), 개발 도구·원격 제어 끈 빌드 옵션, 폴더 + zip.
- 패키지 검사: 패키지를 헤드리스로 N프레임 돌려 시작 씬·에셋 누락 확인.
- GitHub Releases 올리기는 `cargo xtask dist`로 준비만 하고, 실제 공개는 사용자 승인 후.
- 문서 `docs/guide/`: 설치 → 새 게임 만들기 → 에디터 → 스크립트 → 패키징 (사람용 튜토리얼).
- 완료: 깨끗한 폴더에서 zip만 풀어 dodge 실행, 패키지 검사 통과.

### M25 게임패드 + 아날로그 액션
- `gilrs`로 게임패드 연결·버튼·축 (창 모드에서 입력 스레드, 헤드리스는 끔). 실제·합성 입력이 같은 큐, 저널 녹화·재생.
- `ActionMap`에 패드 버튼·축 방향 묶기, 액션 세기 `Actions::value` (축은 데드존 뒤 0~1), `axis(neg, pos)`가 스틱이면 아날로그.
- 명령: `input.gamepad {"button"|"axis", "value", "mode"}`, `input.state`에 패드 상태.
- 완료: 키보드 게임이 코드 수정 없이 패드로 움직임, AI가 합성 스틱 입력으로 위치 확인.

### M26 2D 카메라
- `CameraFollow { target, offset, deadzone, smoothing, bounds }`, `CameraShake`(트라우마 방식, 엔진 시드로 결정적), `Camera2d.pixel_snap`.
- 명령: `camera.status`, `camera.shake`.
- 완료: 카메라가 대상을 따라가며 맵 밖을 보이지 않음 (스크린숏·카메라 위치 숫자).

### M27 2D 캐릭터 물리
- 캡슐 콜라이더, 한쪽 방향 발판, `CharacterController2d`(키네마틱 미끄러지기 이동, 바닥·벽·천장 판정, 경사 한계, 바닥 붙기, 움직이는 발판 따라가기).
- 명령: `physics.character {"entity"}`.
- 완료: 경사·발판이 있는 맵을 AI가 합성 입력으로 이동, 바닥 판정을 숫자로 확인.

### M28 트윈·연출
- `Tween` 컴포넌트: 리플렉션 필드 경로(`Transform.translation.x`, `Sprite.color`)를 이징 곡선으로, 반복·핑퐁·지연·순서 묶음, 끝 이벤트. Rust·Luau·명령으로 시작.
- 완료: AI가 프레임별 값으로 곡선 확인.

### M29 스프라이트 그리기 확장
- 9-슬라이스(`Sprite.slice`), 2D 조명(`Light2d` 점광원 + 환경광, 조명 텍스처를 곱하는 패스).
- 완료: 스크린숏 픽셀로 늘린 테두리 두께 유지·조명 밝기 확인, 비용 예산 안.

### M30 스프라이트 애니메이션 상태 머신
- 시트 파일의 `machine`: 상태(클립)·전이(조건 = 매개변수 비교·클립 끝)·매개변수. `SpriteAnimator`가 상태 머신을 따름.
- 명령: `anim.set {"entity", "param", "value"}`, `anim.status`에 상태·전이.
- 완료: 매개변수만 바꿔 대기 → 달리기 → 점프 전이를 AI가 확인.

### M31 타일맵 확장
- 자동 타일(이웃 규칙 → 프레임), 애니메이션 타일(범례 프레임 목록·fps).
- 완료: 글자 하나로 칠한 지형이 테두리·모서리 프레임으로 그려짐 (스크린숏).

### M32 게임 UI 확장
- 키보드·게임패드 포커스 이동(방향·Tab), 포커스 표시, `UiTextInput`, `UiScroll`.
- 명령: `ui.focus`, `ui.type`.
- 완료: 메뉴를 패드만으로 조작, 이름 입력을 AI가 합성 입력으로.

### M33 2D 검증 게임
- 새 게임(플랫포머 또는 탑다운 액션)을 M19~M32만으로 처음부터 만든다. 엔진 코드를 고치지 않고 만드는 것이 목표.
- 엔진 수정이 필요했던 곳 = 부족한 점 → `docs/notes/M33-gaps.md` (M6 방식).
- 완료: 패키지로 실행되는 한 판짜리 게임, AI 플레이 스모크, 부족한 점 목록.

## 3D

### M34 스켈레탈 애니메이션
- glTF 스킨·뼈·애니메이션 읽기, GPU 스키닝(정점 셰이더), 그림자 패스 포함.
- `Animator` 컴포넌트: 클립 재생·블렌드(가중치), 루트 모션 선택.
- 애니메이션 상태 머신: `engine_graph`의 새 도메인(상태·전이·조건 = 블랙보드 값), 그래프 뷰에서 편집·실행 중 강조 (M10 남은 것 "상태 머신 도메인"을 여기서).
- 명령: `anim3d.status`(상태·클립·시간·가중치), `anim3d.set {"entity", "param", "value"}`.
- 완료: 걷기·뛰기·대기 캐릭터, AI가 매개변수를 바꿔 상태 전이와 뼈 위치를 숫자로 확인.

### M35 캐릭터 컨트롤러 + 메시 콜라이더
- `CharacterController3d`: 캡슐, 키네마틱 이동, 경사 한계, 계단 오르기, 바닥 붙기, 점프·중력, 움직이는 발판 따라가기.
- 메시 콜라이더: glTF에서 삼각형 메시(정적)·볼록 껍질(동적), 자식 콜라이더 묶음(복합 모양).
- 명령: `physics3d.character {"entity"}`(바닥·경사·속도).
- 완료: 경사·계단·발판이 있는 테스트 맵을 AI가 합성 입력으로 끝까지 이동.

### M36 3D 렌더 확장
- 하늘: 스카이박스·HDR 환경 맵, IBL(확산·반사).
- 재질: glTF 텍스처 전부(베이스·노멀·금속/거칠기·발광·차폐), 알파 블렌드·컷아웃.
- 포스트 프로세스: 블룸, 자동 노출, 색 보정 — 볼륨 컴포넌트로 영역별.
- 3D 파티클: M21 시뮬레이션 공유 + 빌보드 렌더러.
- 완료: 스크린숏 비교로 각 기능 켜고 끔 차이 확인, 프레임 비용 예산 안.

### M37 3D 에디터 다듬기
- 정밀 피킹: GPU ID 버퍼(엔티티 번호를 그린 텍스처) — glTF 실제 모양으로 선택.
- 회전 기즈모 고리 가림 처리, 표면 스냅(놓을 때 바닥에 붙이기).
- 에디터 안 PIE(같은 뷰포트에서 실행).
- 완료: AI가 화면 좌표로 glTF 모델을 정확히 선택, PIE 시작·정지 후 문서 그대로.

### M38 3D 내비메시
- 정적 지오메트리(M35 메시 콜라이더)에서 내비메시 굽기(복셀화 → 영역 → 폴리곤), 경로 찾기·경로 따라가기, 장애물 회피.
- 구현은 직접 또는 크레이트(Recast 포팅 등) 조사 후 결정 — 의존성 추가 시 이유 기록.
- 명령: `nav3d.bake`, `nav3d.path`, `nav3d.debug`.
- 완료: 계단·경사가 있는 맵에서 AI 캐릭터가 목표까지, 굽기 결과 결정적.

### M39 3D 검증 게임
- 작은 3인칭 액션 게임을 M34~M38만으로. 부족한 점 → `docs/notes/M39-gaps.md`.
- 완료: 패키지로 실행, AI 플레이 스모크.
