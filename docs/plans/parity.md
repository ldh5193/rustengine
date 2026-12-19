# M53 최종 점검: Unity·UE 기능 대조표 (2026-12-08)

M0~M53을 마친 뒤 "Unity 수준의 2D·3D 데모 게임을 만들 수 있는가"를 기능별로 따진다.
- 근거: 검증 게임 둘 — 2D `examples/lantern`(M44), 3D `examples/shrine`(M52). 두 게임 모두 AI 봇이 패키지·타이틀부터 끝까지 플레이한다.
- 표기: ✅ 있음(스모크·테스트로 확인), 🟡 부분(쓸 만하지만 Unity·UE보다 좁음), ❌ 없음.
- 규모: 크레이트 56개, Rust 약 10만 줄, AI 스모크 52개 (`cargo xtask check`).

## 1. 요약

- **2D**: Unity 2D(URP 2D 렌더러·Tilemap·Sprite·Physics2D·Animator·UI Toolkit) 기준으로 데모 게임에 필요한 것이 모두 있다. M57에서 2D 뼈 애니메이션·경사 타일 그림자를 더했다. 2D 그림자·노멀맵·블룸·자동 타일·캐릭터 컨트롤러 조작감까지 들어 있다.
- **3D**: Unity URP 기본 기능 대부분이 있다 — PBR·그림자 캐스케이드·스켈레탈 애니메이션·캐릭터 컨트롤러·지형·내비메시·후처리·FXAA·인스턴싱·LOD.
  - 없는 것: SSAO, 실시간 GI·반사 프로브, IK·블렌드 트리, 랙돌·천, 타임라인.
  - 이것들이 빠져도 "작은 3D 액션 데모"는 만들 수 있다 (shrine).
  - UE5급(Nanite·Lumen·MetaHuman) 기능은 목표가 아니다.
- **UE·Unity보다 나은 점 (AI 에이전트 친화)**:
  - 모든 편집·조사를 엔진 명령 = MCP 도구로 한다 (에디터 포함 360개 이상).
  - 같은 시드·입력이면 비트 단위로 같은 결과 (헤드리스 고정 틱, 물리 되감기, 명령 저널 재생).
  - 씬·프리팹·그래프가 의미 단위 diff가 되는 텍스트다.
  - 기능마다 AI 스모크가 숫자로 확인한다.

## 2. 대조표

### 렌더링

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 스프라이트·일괄 그리기·아틀라스 | SpriteRenderer | Paper2D | ✅ M4·M19 | |
| 정렬 레이어·y 정렬·픽셀 퍼펙트 | Sorting Layer, Pixel Perfect Camera | — | ✅ M33 | |
| 9-슬라이스 | Sprite Editor | Paper2D 9-slice | ✅ M29 | |
| 2D 조명·그림자·노멀맵 | URP 2D Lights, Shadow Caster 2D | — | ✅ M29·M40·M44·M57 | 다각형 가림막, 경사 타일도 그림자 |
| 2D 사용자 셰이더 | Shader Graph (2D) | Material Editor | ✅ M36 | WGSL `material()` 함수 하나, 핫 리로드 |
| PBR (금속·거칠기·노멀·차폐·발광·알파) | URP Lit | Default Lit | ✅ M9·M47·M77 | 법선이 픽셀 안에서 도는 만큼 거칠기를 올려 정반사 번쩍임을 줄임 (M77) |
| 해 그림자 캐스케이드·스폿·점 그림자 | URP Shadows | CSM, Virtual Shadow Maps | ✅ M47 | 1024² × 12층 고정 예산 |
| 하늘·IBL·안개·반사 프로브 | Skybox, Reflection Probe, Fog | Sky Atmosphere, Reflection Capture, Lumen | 🟡 M47·M60 | 반사 프로브(상자 투영)·프로브 확산 간접광(M66)·라이트 프로브 격자(M74, 구운 간접광) 있음, 실시간 GI·라이트맵 굽기 없음 |
| HDR·톤매핑·블룸·자동 노출·색 보정·비네트 | URP Volume | Post Process Volume | ✅ M9·M48 | 볼륨(상자·섞기·우선순위) 포함 |
| 안티에일리어싱 | MSAA·FXAA·TAA | TAA·TSR | ✅ M53·M54·M59 | FXAA(기본 켬)·MSAA 4×·TAA(`Camera3d.taa`, 카메라 재투영). 렌더 배율 + 공간 업스케일(`Camera3d.render_scale`, M76), TAA와 함께 켜면 시간 업스케일(M78, 카메라 재투영만 — 물체별 움직임 벡터 없음) |
| SSAO | URP SSAO | SSAO | ✅ M54 | 깊이 프리패스 + 반구 16표본, 볼륨으로 섞임, 직접광 비율 |
| SSR | HDRP SSR | SSR | ✅ M73 | 포워드 셰이더 안에서 깊이 프리패스를 걷고 지난 프레임 색을 읽음. 물에도 비침. 거친 반사 흐림 없음 |
| 인스턴싱·절두체 컬링·LOD·가림 컬링 | GPU Instancing, LOD Group, Occlusion Culling | ISM, HLOD, HZB Occlusion | ✅ M48·M65 | 가림 컬링은 실행 중 깊이 타일 (굽기 없음, 2~3프레임 늦음) |
| 파티클 (2D·3D) | Particle System, VFX Graph, Trail | Niagara (CPU·GPU·Ribbon) | ✅ M21·M48·M56·M61 | CPU 빌보드·메시 입자, GPU 입자(컴퓨트, 수만 개), 궤적 리본. 입자 충돌·노드 그래프 편집 없음 |
| 렌더 그래프·렌더 스레드 | SRP | RDG, Render Thread | ✅ M9·M13 | `render.graph`로 패스·자원 조사 |
| 데칼 | Decal Projector | Deferred Decal | ✅ M56 | 깊이 프리패스 투영 + PBR 조명, 반투명 앞 |
| 라이트맵 굽기 | Progressive Lightmapper | Lightmass | ❌ | 표면별 라이트맵은 없음. 위치별 간접광은 라이트 프로브 격자(M74)로 굽는다 |

### 애니메이션

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 스프라이트 플립북·이벤트 | Animation Clip | Flipbook | ✅ M19·M42 | Aseprite 가져오기 |
| 상태 머신 (매개변수·트리거·끝나면 전이·상태 배율) | Animator Controller | Anim Blueprint State Machine | ✅ M30·M45·M53 | 2D·3D 같은 형식 |
| 스켈레탈 (glTF 스킨·크로스페이드·뼈 붙이기) | Humanoid/Generic Rig | Skeletal Mesh | ✅ M45 | CPU 스키닝 |
| 2D 뼈 애니메이션 | 2D Animation (Bones) | Paper2D(없음) | 🟡 M57 | 컷아웃 조각 (메시 변형 없음), 3D 애니메이터 공용 |
| 1D 블렌드 트리·두 뼈 IK·발 IK | 1D Blend Tree, Two Bone IK | Blend Space 1D, Two Bone IK, Foot IK | ✅ M55 | 위상 동기, 발 IK는 정적 콜라이더 광선 |
| 2D 블렌드 스페이스·루트 모션 | 2D Blend Tree, Root Motion | Blend Space, Root Motion | ✅ M62 | gradient band, 루트 모션은 수평만 |
| 리타기팅 | Humanoid Retarget | IK Retargeter | ❌ | |
| 트윈 | DOTween(외부) | Timeline·Curves | ✅ M28 | |
| 타임라인·시퀀서 | Timeline | Sequencer | ❌ | |

### 물리

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 2D 강체·충돌·관절·총알·다각형 | Physics2D (Box2D) | — | ✅ M7·M41 | 자체 구현, f64, 결정적 |
| 2D 캐릭터 (경사·계단·한쪽 발판·코요테) | (직접 작성) | — | ✅ M27·M37 | Unity보다 많음 |
| 3D 강체·관절·메시·높이장 콜라이더 | PhysX | Chaos | ✅ M11·M46·M49 | rapier3d |
| 3D 캐릭터 컨트롤러·발판 | CharacterController | CharacterMovement | ✅ M46 | |
| 되감기·결정성 | — | — | ✅ M7·M11 | `physics*_snapshot/restore` |
| 랙돌·천·차량 | Ragdoll Wizard, Cloth, WheelCollider | Physics Asset, Chaos Cloth/Vehicle | ❌ | 관절은 있음 (랙돌은 손으로 조립 가능) |

### AI·길찾기

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 2D 격자 길찾기 | (외부) | — | ✅ M23 | |
| 3D 내비메시·에이전트 | NavMesh Surface/Agent | Recast, AIController | 🟡 M51·M52 | 다층 높이 격자 + A* (폴리곤 아님), 고정 콜라이더가 바뀌면 다시 굽기, 오프 메시 링크·RVO 없음 |
| 비헤이비어 트리 (그래프 편집·실행 강조) | (외부) | Behavior Tree | ✅ M10 | |

### 오디오·입력·UI

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 2D·3D 소리, 버스·페이드·덕킹 | AudioSource, Mixer | Sound Cue, Submix | ✅ M11·M35 | 리버브 등 효과 없음 |
| 키보드·마우스·패드·터치, 액션 매핑 | Input System | Enhanced Input | ✅ M25·M43 | 실제 패드·터치는 사람 확인 못 함 |
| 게임 UI (배치·바인딩·포커스·위젯·스크롤) | UI Toolkit/uGUI | UMG | ✅ M16·M32·M34 | |
| 다국어·글꼴 | Localization | String Tables | ✅ M39 | |

### 콘텐츠·도구

| 기능 | Unity | UE | rustengine | 비고 |
|---|---|---|---|---|
| 텍스트 씬·프리팹(덮어쓰기·적용·핫 리로드) | Scene/Prefab (YAML) | Level/Blueprint Class | ✅ M2·M15·M17 | 의미 단위 diff (`asset diff`) |
| 에디터 (계층·인스펙터·기즈모·Undo·다중 선택·Play) | Editor | Editor | ✅ M14·M18 | |
| 2D 제작 (타일 붓·채우기·시트 클립·미리 보기) | Tile Palette | — | ✅ M20·M42 | |
| 3D 제작 (정밀 피킹·표면 스냅·지형 붓) | Scene View, Terrain Tools | Landscape Mode | 🟡 M50·M58 | 초목은 규칙으로 흩뿌림 (손 붓 심기·기즈모 가림 없음) |
| 지형 | Terrain | Landscape | ✅ M49·M58 | 높이 맵·레이어 넷·붓·초목·청크 LOD (구멍·지오모핑 없음) |
| 스크립팅 | C# | C++·Blueprint | ✅ Rust + Luau | Luau → Rust 승격 (`port_skeleton`·동등성 테스트) |
| 라이브 코딩 | Domain Reload | Live Coding | ✅ M5 | 월드 유지 재시작 + 함수 본문 핫패치 |
| 프로파일러 | Profiler | Unreal Insights | ✅ M1·M12 | Tracy, Perfetto 캡처, 시스템·배치별 통계 |
| 멀티플레이 (복제·예측·보간·망 조건) | Netcode for GameObjects | Replication | ✅ M8 | |
| 잡 시스템 | Jobs/Burst | Task Graph | ✅ M12 | 비트 단위로 같은 결과 |
| 게임 흐름·씬 전환·저장·버전 | SceneManager, (직접) | GameMode, SaveGame | ✅ M22·M38 | 씬을 다시 읽어도 `Persistent`는 하나 (M53) |
| 출시 묶음 (ship 빌드·pak·아이콘·웹) | Build Settings, WebGL | Packaging | 🟡 M24·M43·M63 | Windows(+ macOS 빌드), 웹(wasm32 + WebGPU, 브라우저 실행 미확인). 모바일·콘솔 없음 |
| 비주얼 스크립팅·셰이더 그래프 | Visual Scripting, Shader Graph | Blueprint, Material Editor | ❌ | 그래프 인프라(M10)는 있음 |
| 에셋 스토어·생태계 | Asset Store | Marketplace/Fab | ❌ | |

### AI 에이전트 친화 (UE·Unity에 없는 것)

| 기능 | rustengine |
|---|---|
| 모든 기능 = 엔진 명령 = MCP 도구 | 게임 실행 중·에디터 모두. 문서 주석이 도구 설명 |
| 헤드리스 GPU 스크린숏·오디오 캡처 | `render.screenshot`(`--offscreen`), `audio.capture`(RMS·크기 곡선) |
| 결정적 재현 | 고정 틱 헤드리스, 시드, 명령 저널 재생, 물리 되감기 |
| 기능별 AI 스모크 | `cargo xtask check` 안에서 52개가 숫자로 확인 |
| 코드 규칙을 검사로 강제 | 정책 검사(파일·스레드·wgpu 위치, BOM, 도구별 안내 파일), lint 예외에 이유 |

## 3. 두 검증 게임의 부족한 점 처리

| 출처 | 항목 | 처리 |
|---|---|---|
| M44 #3 | 모르는 씬 필드를 조용히 버림 | 로드할 때 경고 (`entities.<키>.components.<타입>.<필드>: 알 수 없는 필드 (무시)`) — shrine을 만들 때 실제로 잡힘 |
| M44 #4 | 게임 일시정지 개념 | 배속 0 = 게임 일시정지, `time.pause` = 디버그 정지로 문서화 (lantern·shrine 같은 방식) |
| M44 #5 | 경사 타일 그림자 | 남김 (다각형 가림막 필요) |
| M44 #6 | 반복 트윈을 씬에 둘 수 없음 | `Tween`은 등록된 컴포넌트라 씬에 쓸 수 있음 (경로·이징·반복이 모두 리플렉션 필드) |
| M52 #2 | 상태별 재생 속도 | `AnimState.speed` (2D·3D 상태 머신 공통). shrine 공격 2배속 — `smoke-m53` 16프레임에 0.533초 |
| M52 #3 | 내비 에이전트가 넉백을 덮어씀 | `NavAgent3d::stun(초)` — shrine 칼질 넉백 (테스트 `a_sword_hit_knocks_the_golem_back`) |
| M52 #4 | `Persistent` 중복 | 씬을 다시 읽을 때 같은 이름의 `Persistent`가 남아 있으면 새로 읽은 것을 버림 (테스트 `reloading_a_scene_keeps_one_persistent_entity_per_name`) |
| M52 #5·#6 | 근접 판정·지형 위 배치 | `physics3d.overlap`·`Terrain::height_at`·에디터 표면 스냅으로 충분 — 문서화 |
| 점검 | 3D 안티에일리어싱 없음 | 톤매핑 안 FXAA, `Camera3d.antialias` (기본 켬) |

## 4. 다음 후보

M64~M67 (`rendering2.md`)에서 패스별 GPU 시간, 가림 컬링, 프로브 확산 간접광, 물·체적 안개를 넣었다. 남은 것 (우선순위):

1. 제작 도구: 3D 에디터 초목·프리팹 붓, 애니메이션 상태 머신 그래프 편집기. (스냅, 코드 편집 패널, 사람용 편집 기능은 M68~M70 `workflow.md`, 모양 표시·로컬 기즈모·자동 저장·문제 목록·실행 중 보기·빠른 열기는 M72 `editor-tools.md`에서 넣었다.)
2. 렌더링: 라이트맵 굽기·실시간 GI, 움직임 벡터, 셰이더 그래프 (SSR·물 굴절은 M73, 구운 간접광 격자는 M74, 3D 사용자 표면 셰이더는 M75, 렌더 배율·공간 업스케일은 M76에서 넣었다. 다음 계획은 `rendering4.md`).
3. 애니메이션·물리: 리타기팅, 2D 뼈 메시 변형, 타임라인, 랙돌·천·차량, 입자 충돌.
4. 플랫폼: 웹 실행 확인·wasm 크기, 모바일·콘솔.
