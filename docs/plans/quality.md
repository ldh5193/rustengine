# M54~M63: 품질 보강 로드맵 (2026-12-08)

M53 대조표(`docs/plans/parity.md` §4)의 다음 후보를 주제별 마일스톤으로 나눈다. 각 마일스톤은 엔진 명령·AI 스모크와 함께 끝낸다.

| 마일스톤 | 주제 | 핵심 | 확인 (스모크) |
|---|---|---|---|
| M54 ✅ | 3D 화질 | SSAO(깊이 프리패스 + 반구 표본 + 깊이 인식 흐림, `PostProcess3d.ambient_occlusion`), MSAA 4×(`Camera3d.msaa`) | 모서리 아래 어두워짐 비율, MSAA 가장자리 계단 감소 |
| M55 ✅ | 3D 애니메이션 | 1D 블렌드 트리(상태 `blend: [(clip, at)]` + 매개변수), 두 뼈 IK(`FootIk3d`·`TwoBoneIk3d`) | 걷기·달리기 섞인 가중치, 계단 위 발 높이 오차 |
| M56 ✅ | 효과 | 메시 파티클(`ParticleEmitter3d.mesh`), 데칼(`Decal3d`: 상자 투영, 깊이 프리패스 재사용) | 데칼 픽셀 색, 메시 파편이 땅에 멈춤 |
| M57 ✅ | 2D 보강 | 2D 뼈 애니메이션(`Skeleton2d`, 뼈 계층 + 키 클립), 경사 타일 그림자(다각형 가림막) | 뼈 끝 위치, 경사 뒤 그림자 픽셀 |
| M58 ✅ | 야외 3D | 지형 초목(`TerrainFoliage`: 레이어 가중치로 흩뿌린 인스턴스, 거리 컬링), 지형 LOD(청크 거리별 간격) | 초목 인스턴스 수·결정성, LOD 삼각형 감소 |

웹(wasm) 빌드는 툴체인(`wasm32-unknown-unknown` 타깃) 설치가 필요해 사용자 승인 뒤로 미룬다.

## M54 결과: SSAO·MSAA (2026-12-08)

- 패스: `shadow → depth3d(불투명 깊이 프리패스, reverse-Z) → ssao3d(차폐 + 흐림) → opaque3d(MSAA면 해상) → bloom3d → tonemap`.
- SSAO (`PostProcess3d.ambient_occlusion` 세기, `ao_radius` m, `ao_direct` 직접광 비율 기본 0.25 — URP SSAO의 Direct Lighting Strength와 같은 뜻, 볼륨으로 섞임).
  - 프리패스 깊이에서 카메라 기준 위치를 되살리고, 법선은 이웃 중 깊이 차가 작은 쪽으로 만든다 (가장자리 번짐 방지).
  - 반구 표본 16개(황금각 나선 + 픽셀별 회전 노이즈), 범위 검사로 먼 배경은 차폐로 세지 않음.
  - 5×5 깊이 인식 흐림 → R8 텍스처 → PBR이 환경광·하늘빛 차폐에 곱하고 직접광에는 `ao_direct`만큼.
  - 꺼져 있으면 프리패스·차폐 패스 모두 없음 (1×1 흰 텍스처를 묶음).
  - 한계: 프리패스는 한쪽면 불투명 묶음만 그린다 (양면·알파 잘라내기 물체는 차폐를 만들지 않음).
- MSAA (`Camera3d.msaa`: 1 = 끔, 2 이상 = 4×). HDR·깊이를 표본 4개로 그리고 불투명 패스 끝에서 해상. 파이프라인은 값이 바뀔 때만 다시 만든다. MSAA일 때 3D 디버그 선은 프리패스 깊이로 가린다.
- 기본값은 둘 다 꺼짐 (FXAA는 켜짐). shrine은 둘 다 켰다.
- 확인 (`smoke-m54`, viewer3d 960×540): SSAO 켬 → 물체 무리 주변 2530픽셀이 8 넘게 어두워지고 빈 바닥은 0픽셀. MSAA 4×(FXAA 끔) → 밝기 차 60 넘는 가장자리 픽셀 4326 → 3176 (27% 감소; 그림자·텍스처 경계도 세므로 도형 가장자리만의 감소는 더 크다).
- 조사: `render_graph`의 패스 `depth3d`·`ssao3d`, 자원 `hdr`(MSAA 표본 수)·`ao`.

## M55 결과: 1D 블렌드 트리·두 뼈 IK·발 IK (2026-12-08)

- 1D 블렌드 (UE Blend Space 1D, Unity 1D Blend Tree): 상태에 `blend: [(clip: "Idle", at: 0.0), (clip: "Walk", at: 3.0), (clip: "Run", at: 6.5)], blend_param: "speed"`.
  - 3D: 이웃 두 클립을 가중 평균 (위치·크기는 가중 합, 회전은 같은 반구로 맞춘 뒤 정규화).
  - 시간은 0..1 위상으로 진행하고, 한 바퀴 길이 = 클립 길이의 가중 평균 → 걷기·달리기 발걸음이 맞는다 (UE sync group과 같은 효과).
  - 재생 이름은 `@상태` (`anim3d_status`의 `clip`), 가중치는 `blend: [{clip, weight}]`.
  - 크로스페이드는 블렌드 상태끼리도 그대로 (나가는 쪽도 매 프레임 가중치를 다시 구함).
  - 2D 스프라이트 상태 머신은 가장 많이 섞인 클립 하나를 고른다 (스프라이트는 섞을 수 없음).
- 두 뼈 IK `TwoBoneIk3d` (UE Two Bone IK, Unity Two Bone IK Constraint): `chain: (upper, lower, end: 아래 뼈 로컬 끝점)`, `target`(엔티티 이름) 또는 `point`(월드), `pole`(모델 로컬, 다리가 거의 곧을 때 가운데 관절 방향), `weight`.
  - 해석적 풀이 (코사인 법칙 두 각 + 끝점을 목표로 돌리는 회전). 닿지 않으면 쭉 뻗는다.
- 발 IK `FootIk3d` (엔진 기능 `physics3d`): `hips`, `legs: [IkChain]`, `max_drop`, `probe`, `smoothing`.
  - 발마다 정적 콜라이더 광선 → 애니메이션 발 높이를 땅 높이에 더한 목표 → 가장 낮은 쪽만큼 골반을 내림(부드럽게) → 다리마다 두 뼈 IK.
  - 클립이 키를 갖지 않은 뼈도 쌓이지 않게, IK가 바꾼 로컬 값을 리소스(`IkMemory`)에 기억했다가 다음 프레임 애니메이션이 덮어쓰지 않았으면 되돌린 뒤 다시 푼다 (컴포넌트를 리플렉션으로 바꿔도 기록은 남음).
- 조사: `anim3d_ik {"entity"}` → `two_bone`(목표·오차)·`foot`(drop·ground·error), `x`·`y`·`z`를 주면 두 뼈 IK 목표 설정.
- 적용: shrine 주인공 `move` 블렌드 상태 + 발 IK, third_person 주인공 발 IK.
- 확인 (`smoke-m55`): shrine 멈춤 Idle 1.0 → W 걷기 Walk 1.00 → Shift 달리기 Run 1.00(위상 0..1) → third_person 계단 가장자리(옆으로 서서 두 발이 0.6·0.4 m 칸): 땅 0.60/0.40 m, 골반 -0.207 m, 발 끝 오차 최대 0.9 mm, IK를 끄면 골반 +0.207 m 복귀. 단위 테스트: 가중치 나누기, 위상 동기 블렌드(0.75초 → 위상 0.5, 회전 반씩), IK가 닿는 목표에 1 mm 안·뼈 길이 유지·닿지 않으면 쭉 뻗음.
- 한계: 루트 모션·리타기팅·2D 블렌드 스페이스는 없음. 손 IK는 `TwoBoneIk3d`로 가능하지만 예제 모델 팔은 뼈 하나라 쓰지 않았다.

## M56 결과: 메시 파티클·데칼 (2026-12-08)

- 메시 파티클 (Unity Particle System Mesh 렌더 모드, UE Niagara Mesh Renderer): `ParticleEmitter3d`에 `mesh: Some(Cube(size: 1.0))`, `material`, `spin`(도/초, 입자마다 무작위 축), `floor`(이미터 기준 높이, 닿으면 튐), `bounce`.
  - 같은 `*.particle.ron` 효과를 쓰고, 입자는 조명·그림자를 받는 물체로 그린다 (같은 메시·텍스처는 인스턴싱 한 번).
  - 크기 = 효과 크기 × `scale`, 기본색 × 입자 색(시작→끝).
  - 회전 난수는 회전이 켜진 이미터에서만 뽑아, 빌보드 효과의 결정적 결과는 그대로.
- 데칼 (Unity URP Decal Projector, UE Deferred Decal): `"Decal3d": (image: Some((path: "images/scorch.png")), color: .., size: (x: 2.6, y: 2.6, z: 2.5), roughness: 0.8, brightness: 0.0, order: 0)` — 엔티티 -Z 쪽 상자 안 표면에 투영.
  - 깊이 프리패스(M54)에서 위치·법선을 되살리고, 상자 밖·투영 방향을 보지 않는 면(옆면)·상자 앞뒤 끝은 사라지게.
  - 색은 PBR과 같은 조명 함수(`surface_light`, 그림자·SSAO·안개 포함)로 칠한다 → 그림자 안 데칼은 어둡다. `brightness`는 발광.
  - 패스: 데칼이 있으면 `opaque3d`(불투명·하늘) → `decal3d` → `transparent3d`(반투명, MSAA 해상)로 나눠 반투명 물체 위에는 찍히지 않는다. 데칼이 없으면 예전처럼 한 패스.
  - 한계: 프리패스에 들어가는 한쪽면 불투명 물체에만 찍힌다. 노멀 맵 데칼·데칼 아틀라스는 없음.
- PBR 셰이더의 조명 계산을 `PBR_LIGHT`의 `surface_light`로 떼어 PBR·데칼이 함께 쓴다.
- 조사: `particle_stats`의 `emitters3d`(alive·mesh·가장 낮은 입자 높이), `render_graph`의 `decal3d`·`transparent3d`.
- 적용 (shrine): 칼에 맞을 때마다 돌 파편 14개(`effects/debris.particle.ron`), 쓰러진 골렘 자리에 그을린 데칼, 불씨 아래·출발점에 빛나는 룬 데칼 (`assets/images/make_decals.py`).
- 확인 (`smoke-m56`, shrine 960×540, MSAA 4×): 시작 룬 데칼 켬·끔 → 1485픽셀 바뀜 → 칼에 맞은 골렘에서 메시 파편 14개, 12프레임 뒤 가장 낮은 것 3.66 m → 92프레임 뒤 2.463 m (골렘 발 높이 2.463 m와 같음).

## M57 결과: 2D 뼈 애니메이션·경사 타일 그림자 (2026-12-08)

- 2D 뼈 애니메이션 (Unity 2D Animation의 뼈, Spine 컷아웃 방식): 파일 `*.skel2d.ron` (UID `skl_`) = `bones`(이름·부모·위치·각도·크기) + `parts`(뼈에 붙는 스프라이트 조각: 이미지 또는 단색, 크기·위치·각도·순서) + `clips`(뼈별 각도·위치·크기 키).
  - 엔티티에 `"Skeleton2d": (skeleton: (path: "anims/keeper.skel2d.ron"), layer, order)` → 뼈 엔티티(이름 = 뼈 이름)와 조각 스프라이트를 `Transient` 자식으로 펼친다. 파일을 고치면 다시 읽고 다시 펼친다.
  - 파일을 3D 애니메이터와 같은 모델(노드 = 뼈, 애니메이션 = 클립, 회전 = z축)로 바꾸므로 같은 엔티티의 `Animator3d`가 그대로 움직인다 → 상태 머신·트리거·1D 블렌드·크로스페이드·`TwoBoneIk3d`를 2D 뼈대에도 쓴다. 조사도 `anim3d_status {"entity", "bone"}`.
  - 한계: 메시 변형(스킨 가중치로 휘는 조각)은 없다 — 조각은 뼈에 단단히 붙는다.
- 경사 타일 그림자: `LightOccluder2d`가 볼록 다각형(`points`)도 받는다. 타일 충돌 층 `occluders: true`면 경사 칸(`SlopeUp`·`SlopeDown`·`HalfBottom`)도 그 모양의 가림막이 된다. 그림자 볼륨은 꼭짓점 수와 상관없이 빛을 등진 변마다 만든다.
- 적용 (lantern): 출발점 등불지기 `Keeper`(뼈 9개, 조각 9개, Idle·Wave 클립, 주인공이 40 안이면 손을 흔듦), 경사 칸 그림자 (M44 #5 처리).
- 확인 (`smoke-m57`): 가까이 wave — 손 끝 y 51.6 > 어깨 49.0 → 멀리 idle — 손 42.5, 경사 칸 삼각형 가림막 2개, 등불 옆에 삼각형 가림막을 두면 12698픽셀 어두워짐. 단위 테스트: 뼈대 파일 → 노드 트리·z 회전 클립·모르는 부모 거부, 삼각형 가림막 그림자는 빛 반대쪽으로 늘어남.

## M58 결과: 지형 초목·지형 LOD (2026-12-08)

- 지형 초목 (Unity Terrain Details·Trees, UE Foliage): 지형 엔티티에 `"TerrainFoliage": (seed: 11, layers: [(mesh: Gltf(asset: (..), mesh: 0, primitive: 0), material: (..), density: 0.006, splat_layer: 0, min_weight: 0.6, max_slope: 25.0, scale: (x: 0.8, y: 1.4), cull: 110.0, sink: 0.1)])`.
  - 밀도로 정한 격자 칸마다 한 번 흔들어 자리를 잡고, 그 자리의 스플랫 레이어 비율(비율만큼 남김)·경사로 거른다. 크기·회전은 무작위, 같은 시드면 같은 자리 (splitmix64).
  - 인스턴스는 지형의 `Transient` 자식 엔티티(`Mesh3d`·`Material3d`·`Lod3d.cull`) → M48 인스턴싱·절두체 컬링·거리 컬링·그림자를 그대로 쓴다.
  - 지형을 고치면(붓) 다시 흩뿌린다. 조사 `terrain_foliage {"entity", "rebuild"}` → 종류별 개수.
  - 초목 모델 `assets/models/foliage.gltf` (소나무·풀 묶음·바위, `make_foliage.py`).
- `Mesh3d`가 glTF 메시를 직접 가리키면(`GltfScene` 없이) 그 모델도 읽는다 (예전에는 `GltfScene`이 먼저 읽어야 보였다).
- 지형 LOD (UE Landscape LOD, Unity Terrain Pixel Error): `Terrain.lod_distance`(기본 48 m, 0 = 끔)부터 청크를 정점 2칸 간격, 두 배 거리부터 4칸 간격 메시로.
  - 청크 엔티티 위치 = 청크 가운데 (LOD 거리 기준), 메시는 그 기준 좌표.
  - 청크 가장자리마다 아래로 내린 치마(skirt)를 붙여 간격이 다른 이웃 청크 사이 틈을 가린다.
  - 한계: 지형 구멍, 거리에 따라 부드럽게 바뀌는 지오모핑은 없다.
- 적용 (shrine): 골짜기에 소나무 64·풀 3590·바위 7 (풀은 35 m, 소나무 110 m까지만 그림).
- 확인 (`smoke-m58`): 개수 [64, 3590, 7], 다시 흩뿌려도 같음, 먼 초목 2783개 컬링 → 지형 청크 12개가 성긴 메시: 삼각형 37280 → 21920 (42% 감소). 단위 테스트: 흩뿌리기 밀도(20 m × 20 m × 1/m² ≈ 400)·같은 시드 = 같은 자리·다른 레이어 위에는 없음·땅 높이, 성긴 청크도 윗면은 높이 맵 그대로·치마는 아래로.

## M59~M63: 남은 후보 (2026-12-08, M58 뒤)

| 마일스톤 | 주제 | 핵심 | 확인 (스모크) |
|---|---|---|---|
| M59 ✅ | TAA | 투영 흔들기(Halton 8) + 깊이 재투영 + 이웃 색 범위 자르기 (`Camera3d.taa`) | 가장자리 감소, 카메라가 돌 때 잔상 |
| M60 ✅ | 반사 프로브 | 프로브 위치 큐브맵 굽기(`ReflectionProbe3d`, 최대 4), 상자 안 정반사 | 금속 구 반사 색 |
| M61 ✅ | GPU 파티클·리본 | 컴퓨트 셰이더 입자(`GpuParticles3d`), 궤적 리본(`Trail3d`) | 입자 수·그리기, 리본 길이 |
| M62 ✅ | 2D 블렌드·루트 모션 | 매개변수 둘 블렌드(`blend2d`), 루트 모션(`Animator3d.root_motion`) | 가중치, 이동 거리 |
| M63 ✅ | 웹 빌드 | wasm32 + WebGPU, 에셋 묶음 내려받기 | 브라우저 없이 빌드·묶음 검사 |

## M59 결과: TAA (2026-12-08)

- `"Camera3d": (taa: true)` (UE TAA, Unity URP TAA). 켜면 FXAA는 쓰지 않고 깊이 프리패스를 켠다.
- 프레임마다 투영을 Halton(2,3) 8프레임 주기로 픽셀 안에서 흔든다 (그림자 층은 흔들지 않음).
- `taa3d` 패스 (반투명 뒤, 블룸 앞): 깊이 프리패스로 위치를 되살려 지난 프레임의 흔들지 않은 투영(카메라 이동 포함)으로 이전 위치를 찾고, 이력 텍스처를 쌍선형으로 읽어 지금 픽셀 3×3 이웃의 색 범위로 자른 뒤 10%씩 섞는다 (밝기 가중으로 반짝임 억제). 결과를 이력에 쓰고 HDR로 복사, 이력 둘을 번갈아 쓴다.
- 한계: 물체별 속도 벡터가 없어 움직이는 물체는 색 범위 자르기로만 잔상을 막는다. 크기가 바뀌거나 처음 켜면 한 프레임은 섞지 않는다.
- 확인 (`smoke-m59`, viewer3d): 거친 가장자리 4329 → 736 (83% 감소), 카메라를 10프레임 돌린 뒤 같은 자세의 AA 없는 화면과 평균 밝기 차 1.01 (멈췄을 때 0.82 — 재투영이 맞아 번지지 않음). 단위 테스트: 흔들기는 픽셀 안·양쪽·8프레임 주기.

## M60 결과: 반사 프로브 (2026-12-08)

- `"ReflectionProbe3d": (extent: (x: 6.0, y: 4.0, z: 6.0), intensity: 1.0, revision: 0)` (Unity Reflection Probe, UE Box Reflection Capture). 카메라에 가까운 4개까지.
- 굽기 (`probe3d` 패스, 그림자 뒤): 프로브 위치에서 큐브 6면에 불투명 물체·하늘을 노출 1로 그린다 (128², 양면, 컬링 없음, 프로브는 끔). 위 밉을 쌍선형으로 줄여 밉 8단계. 한 프레임에 프로브 하나씩, 위치·`revision`이 바뀌면 다시 굽는다. 큐브 면 행렬은 WebGPU 큐브맵 표본 규칙(왼손)에 맞춰 x를 뒤집는다.
- 쓰기 (PBR `surface_light`): 표면이 상자 안이면 반사 방향을 상자 벽까지 늘려(상자 투영 = 시차 보정) 거칠기 × 7 밉을 읽어 정반사로 쓴다. 상자 가장자리 1 m에서 하늘 반사와 섞인다. 확산은 Unity처럼 하늘빛 그대로 (프로브로 바꾸면 하늘빛 배율이 빠져 과하게 밝았다).
- 명령: `render_probe_bake {"entity"?}` (다시 굽기), 조사 `render_graph`의 자원 `probes`(구운 수·채운 칸)·패스 `probe3d`.
- 한계: 굽는 동안 그림자 캐스케이드는 카메라 기준이라 카메라에서 먼 프로브는 그림자가 덜 맞는다. 실시간 갱신·라이트맵(간접 확산광)은 없다.
- 확인 (`smoke-m60`, viewer3d): 거울 구 앞에 발광 빨간 상자 — 거울 자리 빨간 픽셀 하늘 반사만 1311 → 프로브 1625 → `render_probe_bake` 뒤 구운 수 1 → 2. 단위 테스트: 굽는 면 행렬이 큐브맵 표본 규칙(면 선택·uv)과 1e-4 안에서 같다.

## M61 결과: GPU 파티클·궤적 리본 (2026-12-08)

- GPU 파티클 (Unity VFX Graph, UE Niagara GPU): `"GpuParticles3d": (capacity: 30000, rate: 6000.0, lifetime: (x: 2.0, y: 4.0), speed: (..), spread: 60.0, radius: 0.4, gravity: (x: 0.0, y: 0.5, z: 0.0), drag: 0.3, size: (x: 0.11, y: 0.02), start_color, end_color, brightness: 5000.0, playing, seed)`.
  - 입자 상태(위치·나이·속도·수명 32바이트)는 GPU 저장 버퍼에만 있다. 이미터마다 고리 버퍼: 이번 프레임에 뿜을 칸 [시작, 시작 + 수)는 해시 난수로 새로 만들고, 나머지 산 입자는 중력·끌림으로 움직인다 (`particles3d` 컴퓨트 패스, 64개씩).
  - 그리기: 반투명 패스 끝에서 인스턴스 = 입자인 카메라를 보는 사각형 (죽은 입자는 화면 밖), 둥근 가장자리, 더하기 섞기, 깊이는 읽기만 (MSAA 표본 수 맞춤).
  - 기준점(처음 위치) 기준 f32 좌표라 이미터가 멀리 움직여도 정밀도가 유지된다.
  - CPU는 입자를 읽지 않는다: `render_graph` 자원 `gpu_particles`(이미터·용량·뿜은 수)로 본다. WebGL2는 컴퓨트가 없어 WebGPU에서만.
- 궤적 리본 (Unity Trail Renderer, UE Niagara Ribbon): `"Trail3d": (duration: 0.25, width: 0.04, color, brightness, emitting)` — 엔티티 위치(뿌리)와 로컬 +Y × `width` 끝점을 매 프레임 기록해 `duration`초 동안 띠로 그린다. 띠는 코드로 만든 메시(조명 없음, 양면, 반투명) + 뒤로 갈수록 옅어지는 1×64 텍스처. 점이 둘보다 적으면 띠 엔티티를 지운다.
- 적용 (shrine): 사당 돌 위 푸른 불꽃 3만 개, 칼 궤적 (공격 상태일 때만 `emitting`).
- 확인 (`smoke-m61`): 1.5초에 뿜은 수 20599 (용량 30000), 끄고 5초 뒤 사당 위 5599픽셀이 어두워짐(입자가 사라짐), 칼 궤적 엔티티 칼질 전 0 → 칼질 중 1 → 끝난 뒤 0. 단위 테스트: 리본은 점마다 정점 둘, 오래된 점일수록 옅음.

## M62 결과: 2D 블렌드 스페이스·루트 모션 (2026-12-08)

- 2D 블렌드 스페이스 (UE Blend Space, Unity 2D Freeform Cartesian): 상태에 `blend2d: [(clip: "Walk", at: (x: 0.0, y: 1.0)), ..], blend_param: "move_x", blend_param_y: "move_y"`.
  - 가중치 = gradient band 보간: 점마다 다른 점 쪽으로의 투영 비율로 1에서 줄여 가장 작은 값, 합으로 나눈다 → 샘플 점 위에서는 그 클립만 1, 사이에서는 이웃끼리, 반대쪽 점은 섞이지 않는다.
  - 1D 블렌드와 같은 길(재생 이름 `@상태`, 위상 동기, 크로스페이드). 2D 스프라이트는 가장 많이 섞인 클립.
- 루트 모션 (UE Root Motion, Unity Apply Root Motion): `Animator3d.root_motion: true, root_bone: "Hips"`.
  - 클립(블렌드면 섞은 자세)의 뿌리 뼈 위치를 프레임마다 비교해 수평 이동을 구한다. 한 바퀴 넘어가면 (끝 − 지난) + (지금 − 처음). 클립이 바뀌면 기준을 다시 잡는다.
  - 뼈는 수평 제자리(쉬는 x·z, 높이 흔들림은 유지)로 돌리고, 이동은 모델 회전·크기로 월드에 옮겨 맨 위 부모를 움직인다. 그 부모가 `CharacterController3d`면 속도로 (벽·경사 처리), 아니면 위치에 더한다.
  - 조사: `anim3d_status`의 `root_delta`(이번 프레임 월드 이동).
- 주인공 모델에 클립 셋 추가 (`make_hero.py`): StrafeL·StrafeR(옆걸음), Forward(골반이 1초에 앞으로 1 m). viewer3d Hero 상태 머신에 `strafe`(2D 블렌드)·`forward`(루트 모션 시험) 트리거.
- 확인 (`smoke-m62`, viewer3d Hero): (1, 0) → StrafeR 1.0, (0.5, 0.5) → Idle·Walk·StrafeR 0.33씩 (StrafeL 없음) → 루트 모션 Forward 1.5초: 엔티티 2.10 m 이동 (1 m/s × 크기 1.4), 골반은 엔티티 바로 위 (수평 0 m). 단위 테스트: 점 위 정확·사이 섞임·반대쪽 없음, 루트 모션이 한 바퀴를 넘어도 클립 이동만큼.

## M63 결과: 웹 빌드 (2026-12-08)

자세한 내용은 `docs/plans/packaging.md` M63 절. `rengine package lantern --web` → `target/dist/lantern-web/` (wasm 14.8 MB, 에셋 묶음 726 KB). 브라우저 실행은 사람이 확인해야 한다 (헤드리스 Chrome 실행이 이 환경에서 막힘).
