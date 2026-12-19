# 로드맵: 게임 제작에 빠진 것 (M19~M78)

2026-12-02 점검 결과, 2D는 작은 게임이 가능하고 3D는 데모 수준이다. 아래는 빠진 기능을 순서대로 채우는 계획이다.
2026-12-03 M24 뒤 다시 점검: UE·Unity 2D와 비교해 액션 게임의 기본기(게임패드·카메라·캐릭터 물리·트윈·조명·상태 머신·자동 타일·UI 내비게이션)가 빠져 M25~M32로 넣고, 검증 게임과 3D를 M33~M39로 미뤘다.
2026-12-04 M32 뒤 다시 점검: 2D 게임을 끝까지 만들기에 빠진 것(그리기 순서·보간, UI 위젯, 오디오 버스, 머티리얼, 조작감, 전환·로딩, 다국어, 그림자·블룸, 물리 보강, 2D 제작 도구, 출시 구성)을 주제별로 M33~M43에 넣고, 검증 게임을 M44, 3D를 M45~M50으로 미뤘다.
2026-12-07 M40 뒤 다시 점검: 목표를 "Unity 수준의 2D·3D 데모 게임을 만들 수 있는 엔진"으로 두고 3D를 Unity 기준으로 다시 나눴다 — 카메라·트리거·관절(M46), 스폿 라이트·점광원 그림자·안개(M47), 컬링·인스턴싱·LOD·3D 블룸(M48), 지형(M49)을 넣어 M45~M53으로 늘렸다.
2026-12-08 M53 뒤: 대조표(`parity.md` §4)의 다음 후보를 품질 보강 M54~M58로 나눴다 (`docs/plans/quality.md`).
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
| M33 ✅ | 그리기 순서·렌더 보간·픽셀 퍼펙트 (`render-order.md`) | Translucency Sort Priority·물리 보간 / Sorting Layer·Pixel Perfect Camera | — |
| M34 ✅ | 게임 UI 완성: UI 입력 차단·줄바꿈·슬라이더·체크박스·드롭다운·UI 9-슬라이스·스크롤 막대 (`game-ui.md` M34 절) | UMG 위젯·Handled 입력 | M32 |
| M35 ✅ | 오디오 믹서: 버스·버스 볼륨·페이드·덕킹 (`audio-mixer.md`) | Sound Class·Submix | — |
| M36 ✅ | 스프라이트 머티리얼: 내장 효과·사용자 셰이더·발광·마스크 (`sprite-material.md`) | 머티리얼 에디터 / Shader Graph 2D | M29 |
| M37 ✅ | 캐릭터 조작감: 계단·발판 내려가기·경사 속도·코요테 타임·점프 버퍼 (`character2d.md` M37 절) | CharacterMovement 세부 | M27 |
| M38 ✅ | 씬 전환 연출·비동기 로딩·저장 버전 (`game-flow.md` M38 절) | 로딩 스크린·레벨 스트리밍 | M22 |
| M39 ✅ | 다국어·글꼴 에셋 (`localization.md`) | String Table·Localization | M34 |
| M40 ✅ | 2D 그림자·노멀맵·블룸 (`sprite-render.md` M40 절) | 2D 조명 그림자·Post Process | M29 |
| M41 ✅ | 2D 물리 보강: 다각형·관절·연속 충돌 (`physics.md` M41 절) | Physics Constraint·CCD | M27 |
| M42 ✅ | 2D 제작 도구: 시트·애니메이션 편집기, Aseprite, 타일 붓·타일 충돌 모양, 파티클 미리 보기 (`editor2d.md`) | Flipbook·Tile Set·Niagara 에디터 | M30·M31 |
| M43 ✅ | 출시 구성: ship 빌드·에셋 묶음·아이콘·터치 입력 (`packaging.md` M43 절) | Shipping 구성·.pak | M24 |
| M44 ✅ | 2D 검증 게임 (`examples/lantern`, `docs/notes/M44-gaps.md`) | — | M19~M43 |
| **3D** | | | |
| M45 ✅ | 스켈레탈 애니메이션 + 3D 애니메이션 상태 머신 (`anim3d.md`) | Skeletal Mesh·Anim Sequence·Anim Blueprint / Animator | M30 |
| M46 ✅ | 3D 캐릭터·카메라·물리 보강: 캐릭터 컨트롤러, 메시·볼록 콜라이더, 트리거, 관절, 따라가기·궤도 카메라 (`character3d.md`) | CharacterMovement·Spring Arm·Complex Collision / CharacterController·Cinemachine | M11 |
| M47 ✅ | 3D 재질·조명: glTF 텍스처 전부(노멀·차폐·발광), 알파 블렌드·컷아웃, 스폿 라이트, 점·스폿 그림자, 하늘·환경광(IBL), 안개 (`render3d-lighting.md`) | 머티리얼·Sky Light·Exponential Height Fog / URP Lit | M9 |
| M48 ✅ | 3D 성능·후처리: 절두체 컬링, 인스턴싱, LOD, 3D 블룸·노출·색 보정, 3D 파티클 (`render3d-post.md`) | Post Process Volume·HLOD·Niagara | M47·M21 |
| M49 ✅ | 지형: 높이 맵·텍스처 섞기·높이장 콜라이더·편집 명령 (`terrain.md`) | Landscape / Terrain | M46·M47 |
| M50 ✅ | 3D 에디터: GPU 피킹, 표면 스냅, 모델 끌어 놓기, 3D 기즈모 다듬기 (`editor3d.md`) | 레벨 에디터 뷰포트 | M45~M49 |
| M51 ✅ | 3D 내비메시: 굽기·길찾기·에이전트 (`navmesh.md`) | Recast NavMesh / NavMesh | M46·M49 |
| M52 ✅ | 3D 검증 게임 (`docs/notes/M52-gaps.md`) | — | M45~M51 |
| M53 ✅ | 최종 점검: 2D·3D 검증 게임에서 나온 부족한 점 처리, Unity·UE 기능 대조표 (`docs/plans/parity.md`) | — | M44·M52 |
| M54 ✅ | 3D 화질: SSAO·MSAA (`quality.md`) | URP SSAO·MSAA / UE SSAO | M48 |
| M55 ✅ | 3D 애니메이션: 1D 블렌드 트리·두 뼈 IK (`quality.md`) | Blend Tree·IK / Blend Space·Control Rig | M45 |
| M56 ✅ | 효과: 메시 파티클·데칼 (`quality.md`) | Particle System Mesh·Decal Projector / Niagara·Decal | M48·M54 |
| M57 ✅ | 2D 보강: 2D 뼈 애니메이션·경사 타일 그림자 (`quality.md`) | 2D Animation·Shadow Caster 2D | M40·M42 |
| M59 ✅ | TAA (`quality.md`) | TAA | M54 |
| M60 ✅ | 반사 프로브 (`quality.md`) | Reflection Probe / Reflection Capture | M47 |
| M61 ✅ | GPU 파티클·리본 (`quality.md`) | VFX Graph·Trail / Niagara GPU·Ribbon | M48·M56 |
| M62 ✅ | 2D 블렌드·루트 모션 (`quality.md`) | 2D Blend Tree·Root Motion / Blend Space·Root Motion | M55 |
| M63 ✅ | 웹 빌드 (`quality.md`) | WebGL·WebGPU 빌드 / HTML5(옛) | M43 |
| M64 ✅ | 패스별 GPU 시간·성능 측정 (`rendering2.md`) | Frame Debugger·Profiler / GPU Visualizer | M54 |
| M65 ✅ | 가림 컬링 (`rendering2.md`) | Occlusion Culling / HZB Occlusion | M54 |
| M66 ✅ | 라이트 프로브 (`rendering2.md`) | Light Probe / Volumetric Lightmap | M60 |
| M67 ✅ | 물·체적 안개 (`rendering2.md`) | Water·Volumetric Fog | M47·M60 |
| M68 ✅ | 저장소 밖 프로젝트 (`workflow.md`) | Unity Hub 새 프로젝트 / UE 프로젝트 브라우저 | M43 |
| M69 ✅ | 에디터 사람용 기능 (`workflow.md`) | 에디터 기본 조작 | M14·M50 |
| M70 ✅ | 코드 편집기·코드 반영 (`workflow.md`) | 스크립트 → IDE / Live Coding | M13·M69 |
| M71 ✅ | 실행 환경 호환성 (`compat.md`) | `-force-d3d11` / `-dx12`, persistentDataPath, 크래시 리포터 | M43 |
| M72 ✅ | 에디터 보강 (`editor-tools.md`) | 콜라이더·라이트 기즈모, Local/Global, 자동 저장, 플레이 모드 인스펙터, Message Log | M69·M70 |
| M73 ✅ | 화면 공간 반사·물 굴절 (`rendering3.md`) | SSR, Opaque Texture·Scene Color 굴절 | M54·M67 |
| M74 ✅ | 라이트 프로브 격자 — 구운 간접광 (`rendering3.md`) | Light Probe Group·Adaptive Probe Volumes, Volumetric Lightmap | M60·M66 |
| M75 ✅ | 3D 사용자 표면 셰이더 (`rendering3.md`) | Surface Shader·Custom Function, Material Custom 노드 | M36·M46 |
| M76 ✅ | 렌더 배율·업스케일 (`rendering3.md`) | URP Render Scale, r.ScreenPercentage (공간 업스케일) | M59 |
| M77 ✅ | 정반사 안정화 (`rendering4.md`) | Geometric Specular AA, 블룸 반딧불 억제 | M48·M76 |
| M78 ✅ | 시간 업스케일 (`rendering4.md`) | TAAU, TSR·FSR2 (움직임 벡터 없이 카메라 재투영만) | M59·M76 |
| M58 ✅ | 야외 3D: 지형 초목·LOD (`quality.md`) | Terrain Details·LOD / Foliage·Landscape LOD | M48·M49 |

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

### M33 그리기 순서·렌더 보간·픽셀 퍼펙트
- 정렬 레이어(`SortingLayers`, 레이어별 y 정렬)·`Sprite.layer`/`order`, 타일 층·파티클도. 렌더 보간 `Interpolate`(고정 틱 두 상태 사이). `Camera2d.resolution` 정수 배율.
- 완료: 겹친 스프라이트 앞뒤를 스크린숏 픽셀로, 보간 계수·그린 위치를 명령으로 확인.

### M34 게임 UI 완성
- 게임 UI 위 클릭·휠을 게임 입력에서 빼기, `UiText` 줄바꿈, `UiSlider`·`UiToggle`·`UiDropdown`, `UiImage.slice`, 스크롤 막대·끌기·패드 스크롤.
- 완료: 설정 메뉴(볼륨 슬라이더·전체 화면 체크·언어 드롭다운)를 AI가 패드·마우스로 조작.

### M35 오디오 믹서
- 버스(Master·Music·Sfx·Ui·사용자), 소리마다 버스, 버스 볼륨·음소거·페이드, 덕킹(효과음 때 음악 줄이기).
- 완료: `audio_capture` RMS로 버스 볼륨·덕킹 확인.

### M36 스프라이트 머티리얼
- 내장 효과(번쩍임·외곽선·디졸브·색 바꾸기), 사용자 WGSL 셰이더 에셋(핫 리로드), 발광 스프라이트(조명 제외), 스프라이트 마스크.
- 완료: 효과별 스크린숏 픽셀, 셰이더 오류는 명령으로 보고.

### M37 캐릭터 조작감
- 계단 오르기(step offset), 아래+점프로 한쪽 발판 내려가기, 경사 속도 보정, 코요테 타임·점프 버퍼.
- 완료: 합성 입력으로 계단·발판 내려가기·끝에서 늦은 점프를 숫자로.

### M38 씬 전환 연출·비동기 로딩·저장 버전
- 페이드 전환, 백그라운드 씬 로딩 + 로딩 화면(진행률), 저장 파일 버전과 마이그레이션.
- 완료: 전환 중 프레임이 멈추지 않음(프레임 시간), 옛 버전 저장 읽기.

### M39 다국어·글꼴
- 문자열 표(`*.strings.ron`), 바인딩 `{t:키}`, 로캘 바꾸기, 글꼴 에셋(`UiText.font`).
- 완료: 로캘을 바꾸면 UI 글자가 바뀜, 빠진 키 보고.

### M40 2D 그림자·노멀맵·블룸
- 빛 가림(가림막 → 그림자), 노멀맵 스프라이트, 블룸 후처리.
- 완료: 스크린숏 픽셀로 그림자·블룸 확인, 비용 측정.

### M41 2D 물리 보강
- 볼록 다각형 콜라이더, 관절(거리·회전·용수철), 빠른 물체 연속 충돌(CCD).
- 완료: 총알이 얇은 벽을 뚫지 않음, 사슬 다리가 버팀.

### M42 2D 제작 도구
- 에디터 시트 편집기(격자·클립·미리 재생)·상태 머신 보기, Aseprite JSON 가져오기, 타일 붓(자동 타일·채우기·사각형), 타일별 충돌 모양, 파티클 미리 보기.
- 완료: AI가 에디터 명령으로 시트 클립을 만들고 타일을 채움.

### M43 출시 구성
- 게임별 `ship` 빌드(원격 제어·개발 도구 빼기), 에셋 묶음 파일, 실행 파일 아이콘·버전, 터치 입력.
- 완료: ship 묶음에 원격 포트가 열리지 않음, 묶음 파일로 실행.

### M44 2D 검증 게임
- 새 게임(플랫포머 또는 탑다운 액션)을 M19~M43만으로 처음부터 만든다. 엔진 코드를 고치지 않고 만드는 것이 목표.
- 엔진 수정이 필요했던 곳 = 부족한 점 → `docs/notes/M44-gaps.md` (M6 방식).
- 완료: 패키지로 실행되는 한 판짜리 게임, AI 플레이 스모크, 부족한 점 목록.

## 3D

### M45 스켈레탈 애니메이션 + 3D 상태 머신
- glTF 스킨·관절·애니메이션 채널(이동·회전·크기) 읽기, 하위 에셋 `mdl_…#anim0`.
- GPU 스키닝(정점 셰이더, 관절 행렬 저장 버퍼), 그림자 패스 포함.
- `Animator3d`: 클립 재생·속도·반복, 두 클립 블렌드(크로스페이드), 상태 머신은 M30 시트 `machine` 형식을 그대로(`*.anim3d.ron`), 이벤트.
- 뼈에 붙이기 `BoneAttachment { bone }`.
- 명령: `anim3d.status`(상태·클립·시간·가중치·뼈 위치), `anim3d.set {"entity", "param", "value"}`.
- 완료: 걷기·대기 캐릭터 glTF(생성 도구로 만든 것), AI가 매개변수를 바꿔 상태 전이와 뼈 위치·스크린숏 차이를 숫자로 확인.

### M46 3D 캐릭터·카메라·물리 보강
- `CharacterController3d`: 캡슐, 키네마틱 이동(rapier KinematicCharacterController), 경사 한계, 계단, 바닥 붙기, 점프·중력·코요테, 움직이는 발판.
- 메시 콜라이더: glTF 삼각형 메시(정적)·볼록 껍질(동적), 트리거(센서) 이벤트, 관절(고정·회전·구·거리).
- 카메라: `CameraFollow3d`(3인칭 궤도·거리·충돌로 당기기·부드러움), 1인칭 마우스 보기.
- 명령: `physics3d.character`, `camera3d.status`.
- 완료: 경사·계단·발판 맵을 AI가 합성 입력으로 끝까지 이동, 카메라가 벽에 막히면 당겨짐.

### M47 3D 재질·조명
- glTF 재질 전부: 노멀 맵(접선), 차폐, 발광 텍스처, 알파 블렌드(뒤에서 앞으로 정렬)·컷아웃, 양면.
- `SpotLight`, 점·스폿 그림자(큐브·투영 그림자 맵, 그림자 켠 빛 수 제한), 해 그림자 단계(캐스케이드).
- 하늘: 단색·그라데이션·HDR 이미지, 환경광(IBL 확산·반사 미리 계산), 거리 안개.
- 완료: 스크린숏으로 각 기능 켜고 끔 차이, viewer3d 갱신.

### M48 3D 성능·후처리
- 절두체 컬링(경계 구), 같은 메시·재질 인스턴싱, LOD(거리별 메시), 그리기 통계 `render.stats3d`.
- `PostProcess3d` 볼륨(전역·상자 영역): 블룸, 자동 노출, 색 보정(대비·채도·색온도), 비네트.
- 3D 파티클: M21 시뮬레이션을 3D 위치로 + 카메라를 보는 빌보드.
- 완료: 메시 1만 개 장면에서 그리기 호출·프레임 비용 예산, 컬링 끈 것과 같은 그림.

### M49 지형
- `Terrain`: 높이 맵 이미지(또는 RON 격자) → 청크 메시, 텍스처 4장 섞기(스플랫 맵), 높이장 콜라이더.
- 편집 명령: `terrain.raise`·`terrain.flatten`·`terrain.paint {"x","z","radius","amount"}`, 에디터 붓.
- 완료: 지형 위를 캐릭터가 걷고, 붓으로 높인 곳 높이를 레이캐스트로 확인.

### M50 3D 에디터
- GPU 피킹(엔티티 번호 텍스처) — glTF 실제 모양으로 선택, 표면 스냅(놓을 때 아래 표면에), 모델·프리팹 끌어 놓기, 기즈모 가림.
- 완료: AI가 화면 좌표로 모델을 정확히 선택, 끌어 놓은 모델이 지형 위에.

### M51 3D 내비메시
- 정적 메시·지형에서 내비메시 굽기(복셀화 → 걸을 수 있는 칸 → 영역 → 폴리곤), A* + 깔때기, `NavAgent3d`, 간단 회피.
- 명령: `nav3d.bake`, `nav3d.path`, `nav3d.debug`.
- 완료: 계단·경사 맵에서 AI 캐릭터가 목표까지, 굽기 결과 결정적.

### M52 3D 검증 게임
- 작은 3인칭 액션 게임을 M45~M51만으로. 부족한 점 → `docs/notes/M52-gaps.md`.
- 완료: 패키지로 실행, AI 플레이 스모크.

### M53 최종 점검
- 두 검증 게임에서 나온 부족한 점 처리, `docs/plans/parity.md`에 Unity·UE 기능 대조표(있음·부분·없음과 이유).
