# AGENTS.md — rustengine 작업 안내 (사람·AI 에이전트 공용)

Rust로 만드는 AI 에이전트 친화적 2D/3D 게임 엔진 — 사람이 UI로 하는 일을 에이전트도 명령·MCP로 똑같이 한다. 설계는 `docs/DESIGN.md`, 규칙은 `docs/CODING_STANDARD.md`.

## 반드시 지킬 것

1. 작업을 끝내기 전에 **`cargo xtask check`를 통과**시킨다. 통과하지 못한 코드는 커밋하지 않는다. 클론 후 `git config core.hooksPath .githooks`로 pre-commit 훅을 켠다 (검사 실패 시 커밋 거부).
2. lint 예외는 `#[expect(lint, reason = "...")]`로만, 이유를 적는다. `#[allow]` 금지.
3. 매 프레임 경로에서 INFO 이상 로그 금지, 계측은 `profile_scope!`만.
4. 엔진 코드에서 `unwrap`/`expect`/`panic!`/`println!` 금지 (lint가 막음). 로그는 `tracing`, 불변식은 `engine_check!`, 이상 상황은 `engine_ensure!`.
5. `std::fs`, `std::thread::spawn`, 플랫폼 `cfg`는 `engine_platform`에서만. `wgpu`는 `engine_render`에서만 (`cargo xtask policy`가 검사).
6. 공개 항목에는 문서 주석. 새 기능에는 동작 계약을 확인하는 테스트 — 불안해서 쓰는 테스트(라이브러리 동작·뻔한 값·중복·일어날 수 없는 상황 확인)는 쓰지 않는다 (`docs/CODING_STANDARD.md` §7).
7. 브랜치는 `main` 기준 `feat/…`·`fix/…`·`docs/…`, 커밋 메시지는 Conventional Commits.
8. 모든 텍스트 파일(코드·문서·씬·설정)은 **BOM 없는 UTF-8**, 줄 끝 LF (`.editorconfig`, `cargo xtask policy`가 검사). PowerShell 5.1의 `-Encoding utf8`은 BOM을 붙이므로 쓰지 않는다.
9. **주석·문서는 한국어, 식별자·커밋 메시지는 영어.** 주석은 최소로: 타입·모듈의 목적과 공개 인터페이스 설명만 한 문장으로. 구현 설명·배경·UE 비교는 코드에 쓰지 않고 `docs/`에. 자세한 것은 `docs/CODING_STANDARD.md` §6.
10. 커밋 메시지 첫 줄은 Conventional Commits (`feat(ecs): ...`, `fix: ...`) — `.githooks/commit-msg`가 거부한다. 훅을 건너뛰지 않는다 (`--no-verify` 금지).

## AI 에이전트 공통 규칙 (모델·도구 무관)

이 파일이 **규칙의 유일한 원본**이다. 도구별 파일은 여기를 가리키기만 한다 — 규칙을 바꿀 때는 이 파일만 고친다 (`cargo xtask policy`가 도구별 파일이 이 파일을 가리키는지, MCP 설정이 모두 `engine_mcp`를 띄우는지 검사).

| 도구 | 읽는 안내 파일 | MCP 설정 |
|---|---|---|
| Codex, Cursor, Copilot 코딩 에이전트 등 `AGENTS.md` 지원 도구 | `AGENTS.md` | Cursor `.cursor/mcp.json` |
| Claude Code | `CLAUDE.md` → `@AGENTS.md` | `.mcp.json` |
| Gemini CLI | `GEMINI.md` → `@AGENTS.md` (`.gemini/settings.json`이 `AGENTS.md`도 읽게 함) | `.gemini/settings.json` |
| GitHub Copilot (VS Code) | `.github/copilot-instructions.md` → `AGENTS.md` | `.vscode/mcp.json` |

규칙은 말이 아니라 검사로 지킨다: `cargo xtask check`(pre-commit 훅·CI), `.githooks/commit-msg`. 어떤 모델이든 같은 검사를 통과해야 한다.

1. **엔진은 명령으로 조작하고 명령으로 확인한다.** 실행 중인 게임은 MCP(또는 원격 제어 TCP)의 엔진 명령으로 보고 바꾼다 — 로그 출력을 넣으려고 코드를 고치기 전에 `world_query`·`entity_get`·`render_screenshot`·`stats_*`로 먼저 관찰한다. 사용자의 실제 마우스·키보드는 쓰지 않는다 (입력은 `input_key` 등 합성 입력).
2. **값을 바꾸기 전에 `time_pause`**, 진행은 `time_step`. 결과의 `frame`으로 언제 일어난 일인지 적는다 (재현 가능하게).
3. **새 기능은 명령과 함께.** 사람이 UI(개발 도구·에디터)로만 할 수 있는 기능을 만들지 않는다 — 같은 일을 하는 엔진 명령(`분류.동사`, 문서 주석 = MCP 설명)을 같이 등록하고, 가능하면 `cargo xtask smoke`에 AI 시나리오를 넣는다.
4. **확인은 숫자로.** "될 것 같다" 대신 테스트·스모크·스크린숏 픽셀·`audio_capture`·통계 값으로 확인하고, 확인하지 못한 것은 확인하지 못했다고 보고한다. 검사 실패를 숨기거나 테스트를 지워서 통과시키지 않는다.
5. **씬·그래프는 텍스트로 고친 뒤 검사한다.** `rengine asset check`·`graph check`로 확인, 바뀐 내용은 `asset diff`·`graph diff`(의미 단위)로 보고한다. 에셋을 옮길 때는 `rengine asset mv` (`.meta`·참조 함께).
6. lint 예외·의존성 추가·예산 초과는 이유를 남긴다 (`reason = ".."`, 커밋 메시지).

## 명령

| 하는 일 | 명령 |
|---|---|
| 전체 검사 (CI와 동일) | `cargo xtask check` |
| 정책 검사만 / 스모크만 | `cargo xtask policy` / `cargo xtask smoke` |
| 경량성 예산 (릴리스 크기·의존성·프레임 비용) | `cargo xtask budget` |
| 창·GPU 없는 빌드 예제 | `cargo run -p server -- --frames 300` |
| 씬 예제 (로드 → 시뮬레이션 → 저장) | `cargo run -p scene_demo -- --headless --frames 120 --export-schema .engine/schema.json` |
| 씬 검사 (엔진 없이) | `cargo run -q -p engine_cli -- asset check assets` (스키마·에셋 참조, `--fix`로 낡은 경로·빠진 UID 수정) |
| 에셋 이름 바꾸기 | `cargo run -q -p engine_cli -- asset mv images/a.png images/b.png` (`.meta` 함께, 모든 씬 경로 갱신, `--dry-run`) |
| 라이브 코딩 2단 (저장 → 빌드 → 월드 유지한 채 재시작) | `cargo run -q -p engine_cli -- live dodge -- --headless` (게임 인자는 `--` 뒤). 등록된 컴포넌트만 유지 — Luau 엔티티별 상태(`self.x`)·대기 중인 `wait`는 사라지고 `on_start`가 다시 돈다 (`live.doctor`·`live.status` 경고) |
| 라이브 코딩 1단 (함수 본문 핫패치, 실행 파일 크레이트만) | `dx serve --hot-patch --interactive=false --platform windows -p dodge --features hotpatch` |
| Luau 스크립트 실행·조회 | `script_eval {"code": "return world.find('Player').Player.coins"}`, `script_list`, `script_check`, `script_types` |
| 게임 시나리오 테스트 | `cargo test -p dodge` (`engine_test::TestApp`: `step`, `hold(KeyCode::W)`, `get::<Player>("Player")`) |
| 씬 내용 (기본값 채움) / 의미 단위 비교 | `... -- asset show <파일>` / `... -- asset diff <a> <b>` (`--json` 지원) |
| 컴포넌트 스키마 | `... -- schema [타입]` (`.engine/schema.json` 필요) |
| ECS 성능 측정 | `cargo run --release -p ecs_bench` |
| 프로파일링 계측 켜기 | `--features profiling` (기본 빌드에서는 계측 코드 없음, 할당 집계 포함) |
| Tracy 실시간 타임라인 | `cargo run -p hello --features tracy` (Tracy 뷰어를 먼저 띄움) |
| 원격 제어로 실행 | `cargo run -p scene_demo -- --headless --remote 0` (주소는 `.engine/remote.json`) |
| MCP 브리지 (AI 에이전트용) | `.mcp.json`에 등록됨 → Claude Code가 `cargo run -q -p engine_mcp`로 띄운다 |
| 명령 저널 재생 | `cargo run -p scene_demo -- --headless --replay saved/journal/<파일>.jsonl` (창 모드 판은 실제 입력·프레임 시간까지 재생. `--remote 0`을 붙이면 끝에서 멈춰 조사) |
| M6 게임 | `cargo run -p swarm` (WASD 이동, 방향키 사격, R 재시작). 일부러 남긴 버그: 같은 프레임 두 발 → 이중 처치. 입력은 플레이어의 `SwarmInput` 컴포넌트로 (혼자 = 키보드, 서버 = 클라이언트 입력) |
| 2D 물리 샌드박스 | `cargo run -p physics_sandbox` (Space 상자, B 공, F3 콜라이더, R 처음부터). 강체: `(Collider::rect(20.0, 20.0), RigidBody::dynamic())`, 키네마틱은 `Velocity`로 움직임 |
| 2D 물리 조사 (MCP) | `physics_contacts {"entity": "Player"}`(닿은 쌍·콜라이더·레이어), `physics_raycast {"x":0,"y":0,"dx":1,"dy":0}`, `physics_overlap {"x":0,"y":0,"r":30}`, `physics_debug {"colliders": true}` → `render_screenshot`, 되감기 `physics_snapshot {"name": "a"}` / `physics_restore {"name": "a"}` (같은 입력이면 비트 단위로 같은 결과) |
| 멀티플레이 (M8) | 실제 2인: `cargo run -p swarm -- --headless --serve 5000` + `cargo run -p swarm -- --connect 127.0.0.1:5000` (창 둘). 한 프로세스 서버+클라이언트 2: `cargo test -p swarm --test net`. 서버 `insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))` + `app.replicate::<Enemy>()`, 클라이언트 `NetClient::new(ClientEndpoint::connect_memory(net.socket(1), 0))`. 조사: `net_stats`(RTT·손실·대역폭), `net_entities`, `net_conditioner {"latency_ms":100,"loss":0.05}` |
| 스크립트 → Rust 승격 | `port_skeleton {"script": "scripts/chaser.luau"}` → 이식 → `app.port_script::<C>(경로)` → `engine_test::port_difftest`로 동등성 확인 (`cargo test -p swarm chaser_port`) |
| 3D 뷰어 (M9) | `cargo run -p viewer3d` (왼쪽 끌기 회전, 휠 거리, R 처음). 장면 `assets/scenes/viewer3d.scene.ron` (`Mesh3d: (source: Sphere(radius: 0.45, segments: 32))`, `Material3d`, `DirectionalLight`(lux), `PointLight`(lumen), `AmbientLight`, `Camera3d.exposure_ev100`, glTF는 `"GltfScene": (asset: (path: "models/lantern.gltf"))` — 노드가 `Transient` 자식으로 펼쳐짐, 이미지는 하위 에셋 `mdl_…#image0`). 조사: `render_graph`(패스 순서·읽기·쓰기·그리기 수·빠진 패스), `render_screenshot` |
| 비헤이비어 트리 (M10) | `cargo run -p guard` (WASD, R). 트리 `assets/ai/guard.bt.ron`: `nodes`는 ID → `(kind: "MoveTo", params: (target: "patrol_point", speed: 70.0))`, `edges`는 `(from: "main.0", to: "chase.in")` — 복합 노드 자식 순서 = 출력 핀 번호, `variables` = 블랙보드 키(`Bool`·`Int`·`Float`·`Vec2`·`Entity`). 노드: `Root`, `Selector`, `Sequence`, 데코레이터 `IfSet`·`IfCompare`·`IfBool`(`abort: Never/Itself/LowerPriority/Both`)·`Cooldown`, 태스크 `Wait`·`MoveTo`·`Follow`·`ClearKey`·`SetBool` + 게임 `register_bt_action::<T>()`. 저장하면 다시 컴파일(블랙보드 유지). 엔티티: `BehaviorTree::new("ai/guard.bt.ron")`, 블랙보드는 `Blackboard` 컴포넌트 |
| 그래프 조사 (MCP) | 그래프 뷰 열기 `devtools_graph {"path": "ai/guard.bt.ron", "entity": "Guard"}` → `render_screenshot {"ui": true}` (헤드리스 `--offscreen`), `bt_status {"entity": "Guard"}`(실행 경로·노드별 결과·블랙보드·최근 전이·컴파일 오류), `graph_check {"path": "ai/guard.bt.ron"}`, `graph_diff {"a": .., "b": ..}`, `graph_catalog {"domain": "behavior_tree"}` |
| 그래프 검사·비교 (엔진 없이) | `cargo run -q -p engine_cli -- graph check assets` / `graph diff a.bt.ron b.bt.ron` / `graph show f` (`--json`). 카탈로그 `.engine/graphs.json`은 게임을 `--export-schema .engine/schema.json`으로 한 번 실행하면 생김 |
| 스켈레탈 애니메이션 (M45) | `GltfScene`과 같은 엔티티에 `"Animator3d": (clip: "Idle", fade: 0.25, machine: (params: [(name: "speed")], triggers: ["wave"], states: [(name: "idle", clip: "Idle"), ..], transitions: [..]))` — 머신 형식은 M30과 같고 `clip` = glTF 애니메이션 이름, 상태 `speed: 2.0` = 재생 배율(2D·3D 공통). Rust `animator.set("speed", v)`·`trigger("wave")`·`play("Run")`. 1D 블렌드 상태 `(name: "move", blend: [(clip: "Idle", at: 0.0), (clip: "Walk", at: 3.0), (clip: "Run", at: 6.5)], blend_param: "speed")`(M55, 위상 동기, 재생 이름 `@move`), 2D 블렌드 `(name: "strafe", blend2d: [(clip: "Walk", at: (x: 0.0, y: 1.0)), ..], blend_param: "move_x", blend_param_y: "move_y")`(M62), 루트 모션 `"Animator3d": (.., root_motion: true, root_bone: "Hips")`(M62, 맨 위 부모를 움직임, 캐릭터 컨트롤러면 속도). IK `"TwoBoneIk3d": (chain: (upper: "ThighL", lower: "ShinL", end: (x: 0.0, y: -0.45, z: 0.0)), target: "Ball")`, 발 IK `"FootIk3d": (hips: "Hips", legs: [..])`(기능 `physics3d`). 뼈에 붙이기 `"BoneAttachment": (model: "Hero", bone: "ArmR")`. 노드 엔티티 `GltfNodes.find(world, "ArmR")`. 조사: `anim3d_status {"entity": "Hero", "bone": "ShinL"}`(상태·클립·시간·가중치·`blend`·뼈 위치), `anim3d_ik {"entity"}`(발 IK drop·ground·error), `anim3d_set {"entity", "param", "value"?}`(빼면 트리거), `anim3d_play`. 예: viewer3d Hero (`assets/models/make_hero.py`) |
| 3D 캐릭터·카메라 (M46) | `cargo run -p third_person` (WASD·스틱, Space 점프, Shift 달리기, 오른쪽 끌기 카메라). 캐릭터: 루트에 `"CharacterController3d": ()` + `"Collider3d": (shape: Capsule(half_height: 0.55, radius: 0.3), offset: (y: 0.86))` → 게임은 `c.velocity.x/z`, `c.request_jump(6.5)`, `c.cut_jump(0.5)` (`step_height` 0.35, `max_slope` 45°, 밟은 키네마틱 발판 따라감). 레벨 메시: glTF 엔티티에 `"MeshCollider3d": ()`(`convex: true` = 동적용). 관절 `"Joint3d": (other: "", kind: Hinge(axis: (x: 0.0, y: 1.0, z: 0.0), limits: (-90.0, 90.0)), anchor_a: (..), anchor_b: (..))` (`Fixed`·`Ball`·`Rope(length)`, Vec3는 x·y·z 모두 적기). 카메라 `"CameraFollow3d": (target: "Player", distance: 5.0, height: 1.4)` → 게임 이동 기준 `camera.move_basis()`. `Collider3d`는 `Transform.scale`에 곱해진다. 조사: `physics3d_character {"entity"}`(grounded·on_wall·ground_name·slope·jump_pending), `physics3d_joints`(간격), `camera3d_status`(actual_distance·blocked) |
| 3D 재질·조명 (M47) | 머티리얼: `"Material3d": (.., normal_texture: Some((path: ..)), normal_scale: 1.0, occlusion_texture: .., emissive_texture: .., alpha_mode: Mask, alpha_cutoff: 0.5, double_sided: true)` (`Opaque`·`Mask`·`Blend`, glTF 값 자동). 빛: `"SpotLight": (intensity: 2000000.0, range: 12.0, inner_angle: 15.0, outer_angle: 25.0, shadows: true)`(-Z 방향), `PointLight.shadows`. 그림자 1024² × 12층 = 해 캐스케이드 3(0~8·8~25·25~70 m) + 스폿 1층·점광원 6층, 모자라면 그 빛은 그림자 없음. 하늘 `"Sky3d": (image: Some((path: "images/sky.png")), brightness: 1500.0, lighting: 0.6)`(이미지 없으면 `top`·`horizon`·`bottom` 그라데이션), 안개 `"Fog3d": (density: 0.012, start: 6.0, height_falloff: 0.2)`. 조사: `render_graph`의 shadow 그리기 수·자원 설명(그림자 층·머티리얼·하늘) |
| 3D 성능·후처리 (M48) | 인스턴싱·절두체 컬링은 자동 (같은 메시·머티리얼 = 그리기 한 번). LOD `"Lod3d": (levels: [(distance: 20.0, source: Sphere(radius: 0.6, segments: 8))], cull: 80.0)`. 후처리 `"PostProcess3d": (bloom_intensity: 0.35, bloom_threshold: 1.0, exposure_compensation: 0.0, auto_exposure: true, contrast: 1.0, saturation: 1.0, temperature: 0.0, vignette: 0.25)` (`extent`가 0이면 전역, 아니면 상자 볼륨 + `blend_distance`, `priority`). 3D 파티클 `"ParticleEmitter3d": (effect: (path: "effects/fire.particle.ron"), scale: 0.02, brightness: 3000.0)`(로컬 +Y 원뿔), 메시 입자 `mesh: Some(Cube(size: 1.0)), material: (..), spin: 540.0, floor: Some(-1.0)`(M56). 데칼 `"Decal3d": (image: Some((path: "images/scorch.png")), size: (x: 2.0, y: 2.0, z: 2.0), brightness: 0.0)`(엔티티 -Z로 투영, M56). GPU 파티클 `"GpuParticles3d": (capacity: 30000, rate: 6000.0, ..)`(M61, 컴퓨트 패스 `particles3d`, 조사 `render_graph` 자원 `gpu_particles`), 궤적 `"Trail3d": (duration: 0.25, width: 0.04, emitting: true)`(M61, 로컬 +Y 끝까지의 띠). 측정 `cargo run -p viewer3d -- --forest 10000`. 안티에일리어싱 FXAA `Camera3d.antialias`(기본 켬, M53), MSAA `"Camera3d": (msaa: 4)`(M54), TAA `"Camera3d": (taa: true)`(M59, 패스 `taa3d`). 반사 프로브 `"ReflectionProbe3d": (extent: (x: 6.0, y: 4.0, z: 6.0))`(M60, 4개까지, 다시 굽기 `render_probe_bake`). SSAO `"PostProcess3d": (ambient_occlusion: 1.0, ao_radius: 0.6, ao_direct: 0.25)`(M54, 깊이 프리패스 `depth3d` → `ssao3d`). 조사: `render_graph`의 자원 `stats3d`(물체·컬링·LOD·그리기 호출·삼각형)·패스 `bloom3d`·`exposure3d`·`decal3d`·`transparent3d`, `particle_stats`(`emitters3d`: mesh·lowest) |
| 지형 (M49) | `cargo run -p third_person -- --scene scenes/terrain.scene.ron`. `"Terrain": (size: (x: 128.0, y: 128.0), height: 20.0, heightmap: Some((path: "terrain/valley_height.png")), splatmap: Some((path: "terrain/valley_splat.png")), layers: [(texture: Some((path: "terrain/grass.png")), tiling: 4.0), ..])` (엔티티 위치 = 최소 x·z 모서리, 높이 맵 16비트 회색 PNG 권장, 스플랫 RGBA = 레이어 넷). 엔진 기능 `terrain`(+`physics3d` = 높이장 콜라이더). Rust `terrain.height_at(x, z)`·`brush`·`paint`. 코드로 만든 메시 `MeshSource::Generated { key }` + `ResMut<GeneratedMeshes>.set(key, mesh, albedo)`. 붓·조사: `terrain_raise {"entity", "x", "z", "radius", "amount"}`·`terrain_flatten`·`terrain_paint {.., "layer"}`·`terrain_height`·`terrain_save`(PNG로) |
| 지형 초목·LOD (M58) | 지형 엔티티에 `"TerrainFoliage": (seed: 11, layers: [(mesh: Gltf(asset: (path: "models/foliage.gltf"), mesh: 0, primitive: 0), material: (base_color: (r: .., g: .., b: .., a: 1.0)), density: 0.006, splat_layer: 0, min_weight: 0.6, max_slope: 25.0, scale: (x: 0.8, y: 1.4), cull: 110.0)])` (목록 안 `Color`는 a까지 적기). 지형 LOD `Terrain.lod_distance`(기본 48, 0 = 끔). `Mesh3d`의 `Gltf` 소스는 `GltfScene` 없이도 읽힌다. 조사 `terrain_foliage {"entity": "Valley", "rebuild": true}`(종류별 개수), `render_graph`의 `stats3d`(LOD 바꿈·거리로 뺌·삼각형). 예: shrine 골짜기 |
| 3D 에디터 (M50) | `cargo run -p engine_editor -- --game third_person --scene scenes/terrain.scene.ron`. 3D 뷰 클릭 = glTF·지형 실제 삼각형으로 선택, 에셋 끌어 놓기 = 아래 표면 위에. 지형 붓: 지형 선택 → **B**, 왼쪽 끌기 높이기(Shift 낮추기, Ctrl 평평하게, Alt 칠하기), Ctrl+S에 높이·스플랫 PNG도 저장. 명령 `editor_pick {"x", "y"}` 또는 `{"at": [x, y, z]}` → `key`·`point`·`screen`, `editor_place {.., "screen_x", "screen_y"}`(표면 스냅), `editor_terrain {"mode": "raise", "x", "z", "radius", "amount", "layer"}` |
| 3D 내비메시 (M51) | 엔진 기능 `nav3d`. 영역 `"NavMesh3d": (size: (x: 40.0, y: 8.0, z: 40.0), cell: 0.25, agent_radius: 0.35, agent_height: 1.8, max_climb: 0.35, max_slope: 45.0)` (엔티티 위치 = 최소 모서리, 정적 콜라이더만, 시작 때 자동 굽기). 에이전트 `"NavAgent3d": (speed: 3.5)` + `CharacterController3d`(있으면 수평 속도를 정함), Rust `agent.go(Vec3)`, 넉백 동안 멈춤 `agent.stun(0.35)`, `engine::nav3d::find_path(world, a, b)`. 예: third_person Guide. 조사: `nav3d_bake`(칸·ms), `nav3d_path {"from": [x,y,z], "to": [..]}`, `nav3d_move {"entity", "to"}`, `nav3d_status`(idle·moving·arrived·blocked·남은 점), `nav3d_debug {"on": true}` → `render_screenshot` |
| 3D 검증 게임 (M52) | `cargo run -p shrine -- --title` (WASD·스틱, Shift 달리기, Space 점프, J·Enter·West 칼, Esc 일시정지). 불씨 셋(`Ember`)을 모아 사당(`Shrine`)으로, 골렘(`Golem` + `NavAgent3d`)은 12 m 안이면 쫓아옴. 상태 `Player:Hero.hp`·`embers`, 게임 일시정지 `shrine.pause`. 부족한 점 `docs/notes/M52-gaps.md` |
| 3D 물리 + 소리 (M11) | `cargo run -p sandbox3d` (Space 공 던지기, F3 콜라이더, R, 끌기·휠 카메라). 엔진 기능 `physics3d`·`audio`. 강체: `(Collider3d::cuboid(1.0, 1.0, 1.0), RigidBody3d::dynamic())` (단위 m, 중력 -Y, 강체 없는 콜라이더 = 정적), 이벤트 `CollisionEvents3d.started`(`impact_speed` m/s). 소리: `AudioSource::looping("audio/hum.wav")` + 카메라에 `AudioListener`, 한 번 재생 `ResMut<Audio>` → `play("audio/shot.wav")`·`play_at(clip, pos, db)`, Luau `audio.play(clip)`. `.wav`·`.ogg` → UID `snd_`. 효과음은 `cargo xtask gen-sounds`로 합성 |
| 3D 물리·소리 조사 (MCP) | `physics3d_contacts {"entity": "Box9"}`(종류·질량·잠듦·접촉), `physics3d_raycast {"x":0,"y":30,"z":0,"dx":0,"dy":-1,"dz":0}`, `physics3d_overlap`, `physics3d_debug {"colliders": true}` → `render_screenshot`, `physics3d_snapshot`/`physics3d_restore`. 소리는 듣는 대신 `audio_capture {"seconds": 1, "path": "x.wav"}` → 채널별 `rms`·`peak`, 0.1초 `envelope`, `silent` (헤드리스는 게임 시간 구동이라 결정적), `audio_status`(재생 중 소리·위치·거리), `audio_play {"clip": .., "x":..}`, `audio_volume {"muted": true}` |
| 잡 시스템 (M12) | `cargo run -p crowd --release` (T = 1 스레드 ↔ 코어 수). 같은 스테이지의 이웃 시스템 중 접근(컴포넌트·리소스 읽기/쓰기)이 겹치지 않는 것끼리 워커에서 동시에 돈다 — 매개변수 시스템만, 독점 `fn(&mut World)`은 혼자, `Commands`를 쓰면 배치가 거기서 끝남. 결과는 `--threads 1`과 비트 단위로 같다. 한 시스템 안 병렬: `q.par_for_each_mut(\|(pos, vel)\| ..)` / `par_for_each` (그 엔티티 값만 바꿀 것). `--threads N`(0 = 코어 수, 1 = 순차), 실행 중 `JobSettings` 리소스 |
| 병렬 실행 조사 (MCP) | `stats_schedule {"stage": "Update"}` → 배치별 시스템·스레드·`split_reason`(예: "`Transform` (이쪽이 쓰고 저쪽이 읽음) — `steer`와 겹침"), `jobs_threads {"threads": 1}`(다음 프레임부터, 병렬 버그 의심 시), `profile_capture` 트레이스의 `tid` = 워커 트랙, `stats_systems`의 `thread`·`batch` |
| 렌더 스레드 (M13) | `--render-thread` 또는 실행 중 `render_pipeline {"enabled": true}` (기본 끔). 켜면 게임이 N+1 프레임을 계산하는 동안 렌더 스레드가 N을 그린다 → 화면·스크린숏은 한 프레임 늦고, `stats_frame`의 `rendered_frame`(= 게임 프레임 - 1)·`render_thread_ms`, `render_graph`의 `rendered_frame`으로 어느 프레임인지 본다. `vsync_wait_ms`는 메인이 렌더 스레드를 기다린 시간. 캡처에는 `render` 트랙. 렌더 버그를 의심하면 먼저 끄고 재현 |
| 에디터 (M14) | `cargo run -p engine_editor -- --game dodge --scene scenes/dodge.scene.ron` (바이너리 `rengine-editor`). 게임 코드를 링크하지 않는다: 게임을 `--export-schema`로 한 번 돌려 받은 `.engine/editor/<게임>.schema.json`으로 인스펙터를 그리고, 미리 보기는 엔진 컴포넌트만 만든다. 왼쪽 계층(끌어 놓아 부모 변경, 오른쪽 클릭 메뉴), 오른쪽 인스펙터(`+ 컴포넌트`), 아래 에셋(뷰포트로 끌어 놓기, 씬 더블클릭 = 열기)·로그. 뷰포트: 클릭 선택, W/E/R 이동·회전·크기 기즈모(Ctrl = 스냅), 2D 오른쪽/가운데 끌기·휠, 3D 오른쪽 끌기 회전·가운데 끌기 이동·휠, F = 선택으로. Ctrl+Z/Y/S/D, Delete. 다중 선택(M18): 계층 Ctrl+클릭 넣고 빼기·Shift+클릭 범위, 뷰포트 Ctrl+클릭 — 기즈모는 함께 움직이고, 인스펙터에서 바꾼 필드만 선택 모두에, Delete·Ctrl+D는 한 번에(Undo 한 칸). 패널 크기는 `.engine/editor/settings.json`에 저장. Play = 문서를 `.engine/editor/play.scene.ron`에 쓰고 게임을 `--restore`로 새 창 실행, Stop = 종료(문서 그대로). 저장은 바꾼 엔티티 블록만 다시 쓴다(주석·손으로 맞춘 줄 유지). 프리팹 인스턴스는 계층에서 파란 이름 + `[프리팹 ..]`, 안쪽 엔티티는 흐리게(옮기기·지우기 불가), 인스펙터의 노란 `*` = 덮어쓴 컴포넌트(오른쪽 클릭 → 프리팹 값으로), 계층 오른쪽 클릭 → 프리팹으로 만들기·풀기·열기. 스키마는 게임·엔진 소스가 바뀌었을 때만 다시 받는다(`--schema-refresh` 강제), `--scene`이 없으면 마지막 파일을 연다 |
| 프리팹 (M15) | 파일 `assets/prefabs/*.prefab.ron` (씬과 같은 형식, 부모 없는 루트 하나, UID `pfb_`). 씬 안 인스턴스: `"slime_a": (prefab: (source: (uid: .., path: "prefabs/slime.prefab.ron"), removed: ["Collider"], overrides: {"eye": (components: {"Sprite": (..)})}), components: {"Transform": (translation: (x: 40.0))})` — `components`는 루트에 덮어쓸 **바꾼 필드만**, 자식은 `overrides`(로컬 키 = 프리팹 키에서 루트 접두사를 뗀 것). 월드 키는 `slime_a/eye`. 로드 때 펼치고(`PrefabLoader`), 저장·`live.snapshot`은 바뀐 필드만 다시 덮어쓰기로. 프리팹을 고치면 덮어쓰지 않은 값만 모든 인스턴스에 반영. 검사·보기 `rengine asset check`(펼쳐서 스키마)·`asset show`(펼친 모양)·`asset diff`(`prefab.overrides.eye.Sprite.size.x`). **실행 중 핫 리로드(M17)**: `.prefab.ron`을 저장하면 실행 중 게임(창 모드·`--remote`)의 모든 인스턴스가 새 프리팹을 따른다 — 엔티티를 다시 만들지 않고, 덮어쓴 값·실행 중에 바꾼 값은 유지. 감시가 꺼진 헤드리스는 `prefab_reload`(결과: `changed`·`spawned`·`despawned`) |
| 스프라이트 애니메이션 (M19) | 시트 `assets/images/*.sheet.ron`: `(image: (path: "images/ship.png"), grid: (cell: (x: 16.0, y: 16.0), columns: 4, rows: 1), rects: [..], clips: [(name: "idle", frames: [0, 1], fps: 4.0, mode: Loop/Once/PingPong, durations: [..], events: [(frame: 1, name: "step")])])` — 프레임 번호는 격자(행 우선) 뒤 `rects`. 엔티티: `"SpriteAnimator": (sheet: (path: "images/ship.sheet.ron"), clip: "idle")` (`Sprite`의 `image`·`rect`를 바꿈, `clip`을 바꾸면 처음부터, Rust `animator.play("walk")`). 이벤트: `Res<AnimationEvents>`, Luau `on_animation_event(self, name, clip)` (한 번 재생이 끝나면 `end`). `Sprite.rect`로 아틀라스 일부를 직접 그릴 수도 있다. 조사: `anim_status {"entity": "Player"}`(클립·시트 프레임·rect·클립 목록·시트 오류), `anim_play {"entity", "clip", "restart": true}`. 게임 코드가 매 프레임 클립을 정하면 `anim_play`보다 게임이 이긴다 — 입력(`input_key`)으로 바꾼다 |
| 타일맵 (M20) | `cargo run -p tiles`. 엔티티 위치 = 맵 왼쪽 위, 칸 (x, y)는 오른쪽·아래로: `"Tilemap": (tileset: (path: "images/tiles.sheet.ron"), tile_size: (x: 16.0, y: 16.0), legend: [(symbol: "#", frame: 3)], layers: [(name: "ground", collision: true, z: 0.0, color: (..), rows: ["#..#", "####"])])` (`.`·공백 = 빈 칸, 프레임 = M19 시트). 충돌 층(`physics` 기능)은 칸을 사각형으로 합친 `RigidBody::fixed()` 자식(`TileCollider`, 저장 안 됨). Rust `map.set_tile(layer, x, y, '#')`·`fill`, Luau `tilemap.set(map, x, y, "#")`. 조사·편집: `tilemap_get {"entity": "Level", "layer": "ground", "y": 8, "h": 3}`(줄 글자·범례·오류), `tilemap_set`/`tilemap_fill {"entity", "x", "y", "w", "h", "tile": "#"}`(빼면 지움), `tilemap_pick {"entity", "x", "y"}`(월드 → 칸). 에디터: 타일맵 선택 → 인스펙터 타일 붓(T), 왼쪽 끌기 = 칠하기, `editor_tile_paint {"key", "cells": [[x, y]], "tile"}`. 구조체에 `#[reflect(default)]`를 붙이면 목록 안에서도 빠진 필드가 기본값 |
| 파티클 (M21) | 효과 `assets/effects/*.particle.ron`: `(image: (path: "images/spark.png"), rate: 0.0, burst: 24, duration: 0.0, lifetime: (x: 0.35, y: 0.7), speed: (x: 40.0, y: 120.0), angle: 90.0, spread: 360.0, radius, gravity: (x, y), drag, size: (x: 시작, y: 끝), start_color, end_color, max, local)` (빠진 필드 = 기본값). 엔티티 `"ParticleEmitter": (effect: (path: ..))`, Rust `commands.spawn((Transform::from_translation(p), ParticleEmitter::once("effects/kill.particle.ron")))`(끝나면 스스로 지워짐), Luau `particles.spawn(effect, x, y)`. 엔진 시드로 결정적. 조사: `particle_spawn {"effect", "x", "y"}` → `entity`, `particle_stats`(이미터별 `alive`·`time`, 전체 수, µs) |
| 게임 흐름 (M22) | `cargo run -p dodge -- --title` (타이틀 → 게임 → 피격 10 게임 오버 → 다시). Rust `ResMut<SceneFlow>`: `load(path)`(지금 씬을 지우고 읽음, `Persistent` 남김)·`add(path)`·`unload(path)` — 프레임 끝에 처리. `Res<GameState>`: `is("play")`, `just_entered("over")`, `previous()`, `set(name)`(다음 프레임). 저장: 엔티티에 `"Saved": ()` → `save_write {"slot": "a"}`(`saved/saves/a.save.ron`, 씬 형식) / `save_read`(같은 씬 키에 값 넣기)·`save_list`. 조사: `scene_status`(지금 씬·덧붙인 씬·오류·상태), `scene_load {"path", "additive"}`, `state_get`/`state_set {"name"}`. 메뉴 버튼: `"UiButton": (command: "state.set", args: "{\"name\": \"play\"}")`. Luau `scene.load`, `state.set`, `save.write` |
| 자동·애니메이션 타일 (M31) | 범례 `(symbol: "#", auto: [16개 프레임])` — 같은 글자 이웃 위 1·오른쪽 2·아래 4·왼쪽 8의 합 = 번호 (맵 밖 = 다른 칸), `(symbol: "~", frames: [16, 17, 18], fps: 4.0)`. 예: tiles 오른쪽 위 섬 (`images/terrain.sheet.ron`). 조사: `tilemap_pick`의 `tiles[].frame` |
| 씬 전환·저장 버전 (M38) | `flow.change(SceneChange::to("scenes/b.scene.ron").fade(0.5).background(Some("scenes/loading.scene.ron")).min_screen(0.4))` → fade_out → (옛 씬 지움·로딩 화면) reading → preloading(`.png` 미리 읽기) → 새 씬 → fade_in. 로딩 화면 UI는 `"SceneProgress": ()` 엔티티에 `{loading:SceneProgress.progress}`. 페이드는 `Res<ScreenFade>`(월드 위·UI 아래). 저장 버전: `app.insert_resource(SaveVersion::new(2).migrate(1, \|doc\| { doc.rename_field("DodgeSettings", "volume", "volume_db"); Ok(()) }))` (`rename_component`·`remove_component`), 파일 머리 `__save: SaveInfo(version)`, 더 새 버전 거부. 조사: `scene_load {"path", "fade", "background", "loading_screen"}`, `scene_status`의 `loading`(phase·progress)·`fade`, `save_read`의 `version`·`migrated` |
| 길찾기 (M23) | 타일맵 충돌 층이 곧 격자. 엔티티 `"NavAgent": (target: Some((x: 60.0, y: -46.0)), speed: 50.0, arrive: 2.0)` → 벽을 돌아 `Transform`을 옮김 (Rust `agent.target = Some(p)`, `agent.status()`). 질의 `Res<NavGrids>.find_path(from, to)`, Luau `nav.path(x0, y0, x1, y1)`, BT 태스크 `MoveToPath { target, speed, accept_radius }`. 조사: `nav_path {"x0", "y0", "x1", "y1"}`(점·길이·열어 본 칸), `nav_status {"entity"}`(idle·moving·arrived·blocked·남은 점), `nav_debug {"on": true}` → `render_screenshot`(막힌 칸 빨강·길 초록) |
| 오디오 버스 (M35) | 버스 `Res<AudioBuses>`(기본 music·sfx·ui, `bus("voice")`로 추가): `buses.fade_to("music", -12.0, 1.0)`, 덕킹 `buses.bus("music").duck = Some(Ducking::by("sfx", -6.0))`. 소리 보내기: `AudioSource { bus: "music".into(), .. }`·`.on_bus("music")`, `audio.play_on("ui", clip)`, `PlayRequest.bus` (비면 sfx). 마스터는 `AudioSettings`. Luau `audio.play(clip, bus?)`·`audio.bus(name, db, fade?)`. 조사: `audio_bus {"name", "db", "muted", "fade", "duck_by", "duck_db"}`, `audio_status`의 `buses`(ducked·voices)·목소리 `bus`, `audio_play {"bus"}`. 예: swarm 배경 음악 |
| 게임패드 (M25) | `ActionMap::default().bind("left", GamepadAxis::LeftStickX.negative()).bind("jump", GamepadButton::South).deadzone(0.2)` — 액션 세기 `actions.value("right")`(0~1), `actions.axis("left", "right")`(스틱이면 아날로그), `actions.vector("left", "right", "down", "up")`(길이 ≤ 1). 패드 상태 `Res<Gamepads>`(`pressed`·`axis`, 패드별 `get(0)`). 창 모드에서 gilrs로 읽음(엔진 기능 `gamepad`). 합성: `input_gamepad {"axis": "LeftStickX", "value": 0.6}`(유지)·`{"button": "South", "mode": "Press"}` → `input_state`의 `gamepads`·`action_values` |
| 2D 카메라 (M26) | 카메라 엔티티에 `"CameraFollow": (target: "Player", offset: (..), deadzone: (x: 24.0, y: 16.0), smoothing: 0.15, bounds_min: (..), bounds_max: (..))` (카메라는 부모 없는 루트, 경계는 축마다 max > min일 때만), `"Camera2d": (zoom: 3.0, pixel_snap: true)`, 흔들림 `CameraShake`(`add_trauma(0.5)`, 화면에만 더해짐). 화면 좌표 `Res<CameraView2d>`의 `screen_to_world(mouse, *viewport)`·`world_to_screen`·`visible`, 화면 크기 `Res<Viewport>`. 조사: `camera_status {"x"?, "y"?}`(중심·배율·보이는 영역·따라가기·흔들림·`world_at`), `camera_shake {"trauma": 1.0}` |
| 2D 캐릭터 (M27) | `cargo run -p physics_sandbox` (A/D 걷기, W 점프, 노란 Hero). `(Collider::capsule(10.0, 24.0), CharacterController2d::default())` (루트에, 강체 없이) → 게임은 `c.velocity.x = ..`, `if c.grounded() { c.jump(420.0) }` — 엔진이 고정 틱마다 미끄러지며 옮김(중력 `gravity` 기본 (0, -900), `max_slope` 50°, `snap` 4). 한쪽 발판 `Collider::rect(..).one_way()`·타일 층 `one_way: true`. 씬: `"CharacterController2d": (max_slope: 45.0)`, `"Collider": (shape: Capsule(half_height: 7.0, radius: 5.0))`. 조사: `physics_character {"entity": "Hero"}`(grounded·on_wall·on_ceiling·ground·slope_degrees·velocity) |
| 2D 뼈 애니메이션 (M57) | 파일 `assets/anims/*.skel2d.ron`: `(bones: [(name: "hip", position: (x: 0.0, y: 9.0)), (name: "arm_r", parent: "body", position: (..), angle: 8.0)], parts: [(bone: "body", image: None, color: (..), size: (x: 7.0, y: 10.0), offset: (x: 0.0, y: 4.5), order: 1)], clips: [(name: "Wave", duration: 0.8, tracks: [(bone: "arm_r", angle: [(time: 0.0, value: 140.0), ..], position: [..], scale: [..])])])` (Vec2는 x·y 모두 적기). 엔티티 `"Skeleton2d": (skeleton: (path: ..), layer: "foreground", order: 0)` + 같은 엔티티 `"Animator3d": (clip: "Idle", machine: (..))` (3D와 같은 애니메이터·상태 머신·블렌드·IK). 조사 `anim3d_status {"entity": "Keeper", "bone": "hand_r"}`. 다각형 가림막 `"LightOccluder2d": (points: [(x: -4.0, y: -6.0), ..])`, 경사 칸은 `occluders: true`면 자동. 예: lantern Keeper |
| 2D 검증 게임 (M44) | `cargo run -p lantern -- --title` (A/D 이동, Space 점프·짧게 = 낮게, S+Space 발판 아래로, Esc 일시정지). 게임 일시정지 = 배속 0 (`lantern.pause {"paused": true}`) — `time.pause`(디버그 정지)와 달라 `time_step`으로 진행해도 게임은 멈춘 채. 타일 그림자 `(name: "ground", collision: true, occluders: true, ..)`. 광선 거르기 `physics.raycast_filtered(o, d, max, &RayFilter::solid_except(me))` / `physics_raycast {.., "sensors": false, "exclude": "Player"}`. 부족한 점 `docs/notes/M44-gaps.md` |
| 2D 물리 보강 (M41) | 다각형 `Collider::polygon(&[DVec2::new(-20.0, 0.0), ..])`(볼록, 8개까지, 오목하면 껍질) / 씬 `"Collider": (shape: Polygon(points: [(x: -20.0, y: 0.0), ..]))`. 관절 `Joint2d::new("Other", JointKind::Revolute, anchor_a, anchor_b)` — `Distance { length }`(0 = 처음 거리)·`Rope { length }`·`Revolute`·`Spring { length, frequency, damping }`, `other`가 비면 `anchor_b`는 월드 점. 빠른 물체 `RigidBody { bullet: true, .. }`(얇은 벽 안 뚫음). 조사: `physics_joints`(관절별 종류·오차·이어진 대상). 예: physics_sandbox 흔들다리·진자 |
| 2D 제작 도구 (M42) | 경사 타일: 범례 `(symbol: "/", frame: 4, shape: SlopeUp)` (`SlopeDown`·`HalfBottom`·`None` = 충돌 없음). 붓: 에디터 팔레트 점·사각형·채우기, `editor_tile_fill {"key": "level", "x", "y", "w", "h", "tile": "#"}` / `{"mode": "fill"}`(이어진 같은 글자, 4096칸까지). Aseprite: `rengine asset import-aseprite images/x.json`(태그 → 클립, pingpong·프레임 시간). 클립: `editor_sheet_clip {"path": "images/ship.sheet.ron", "name", "frames", "fps", "mode", "remove"}`. 미리 보기: 에셋 더블클릭 또는 `editor_preview {"path": "effects/kill.particle.ron"}`(빈 경로 = 끔) |
| 조작감 (M37) | `CharacterController2d { step_height: 8.0, follow_slopes: true, coyote_time: 0.1, jump_buffer: 0.1, .. }` — 점프는 `c.request_jump(420.0)`(바닥·코요테 안이면 다음 틱, 아니면 버퍼 동안 착지를 기다림), 키를 떼면 `c.cut_jump(0.5)`, 아래+점프 `c.drop_through(0.25)`(한쪽 발판 무시). 기본값은 예전 동작(`step_height` 0, `follow_slopes` 끔). 조사: `physics_character`의 `since_ground`·`jump_pending`·`dropping`·`step_height`. 예: physics_sandbox (W 길게·짧게, S+W, 왼쪽 계단) |
| 트윈 (M28) | `Tween::new(TweenTrack::to("Transform.translation.y", [40.0], 0.3).ease(Ease::OutBack).yoyo().repeat(-1).delay(0.1).relative().named("bob"))` (경로: `Transform.translation`(.x/.y/.z)·`scale`·`angle`(도), `Sprite.color`(.r/.g/.b/.a)·`size`, 그 밖은 등록된 컴포넌트 수 필드 — 리플렉션이라 `#[reflect(skip)]` 필드는 초기화됨). 끝: `Res<TweenEvents>.finished`, Luau `tween.to(e, path, to, dur, ease?, name?)`·`on_tween_done(self, name)`. 조사: `tween_play {"entity", "path", "to": [..], "duration", "ease": "InQuad", "relative": true}`, `tween_status {"entity"}`(진행·끝남·오류·값), `tween_stop` |
| 9-슬라이스·2D 조명 (M29) | `"Sprite": (image: (path: "images/panel.png"), size: (x: 120.0, y: 36.0), slice: (left: 6.0, right: 6.0, top: 6.0, bottom: 6.0))` (테두리는 이미지 픽셀 그대로). 조명: 아무 엔티티에 `"Lighting2d": (ambient: (r: 0.1, g: 0.1, b: 0.2, a: 1.0))`가 있으면 켜짐, 빛 `"Light2d": (color: .., intensity: 1.5, radius: 80.0)` (`Transform` 위치). 화면에 곱해지고 게임 UI는 그대로. `cargo run -p tiles`에서 L = 밤. 조사: `render_graph`의 `lights2d`(그리기 = 빛 수 + 1)·`light2d_apply`, `render_screenshot` |
| 스프라이트 머티리얼 (M36) | 효과 `"SpriteEffects": (flash: 1.0, flash_color: (..), outline: 1.0, outline_color: (..), dissolve: 0.5, dissolve_edge: (..), emissive: true, mask: Inside/Outside)` (트윈 경로 `SpriteEffects.flash`). 사용자 셰이더 `"SpriteMaterial": (shader: (path: "shaders/pulse.wgsl"), params: [8개])` — 파일에는 `fn material(m: MaterialInput) -> vec4<f32>`만 (`m.uv`·`m.local`·`m.color`·`m.params0`·`m.params1`·`m.time`, 이미지 `sample(uv)`), 저장하면 다시 컴파일, 실패하면 내장으로 그림. 마스크: 엔티티에 `"SpriteMask": ()` (그 Sprite 모양 = 스텐실, 그리지 않음). 발광은 조명 뒤(`emissive2d`)에 그려 같은 레이어 위에 보임. 조사: `render_materials`(path·ok·error), `render_graph`의 `mask2d`·`emissive2d`. 예: tiles Crystal |
| 2D 그림자·노멀맵·블룸 (M40) | 그림자: 빛 `"Light2d": (.., shadows: true)` + 가림막 `"LightOccluder2d": (size: (x: 6.0, y: 30.0))`(엔티티 위치·회전의 상자). 노멀맵: `"SpriteNormalMap": (image: (path: "images/dome_n.png"))`(빨강 = 오른쪽, 초록 = 위, `.meta` `srgb: false`), 빛 높이 `Light2d.height`. 블룸: 화면 카메라에 `"Bloom2d": (intensity: 0.6, threshold: 0.75)`. 렌더 그래프 `normals2d → lights2d → light2d_apply → emissive2d → bloom → fade → ui_game`. 예: tiles L 밤·K 블룸 |
| 애니메이션 상태 머신 (M30) | 시트에 `machine: (params: [(name: "speed", value: 0.0)], triggers: ["hit"], start: "idle", states: [(name: "idle", clip: "idle"), (name: "run", clip: "run", speed_param: "speed"), (name: "hit", clip: "hit")], transitions: [(from: "*", to: "hit", trigger: "hit"), (from: "hit", to: "idle", on_end: true), (from: "idle", to: "run", when: [(param: "speed", op: Greater, value: 0.1)])])` — 위에서부터 첫 전이 하나. 게임: `animator.set("speed", v)`·`animator.trigger("hit")`, Luau `anim.set(e, p, v)`·`anim.trigger(e, name)`, 진입 이벤트 `enter:<상태>`. 조사: `anim_status`의 `machine`(state·params·triggers·last_transition), `anim_set {"entity", "param", "value"?}`(값을 빼면 트리거) |
| 그리기 순서·보간 (M33) | 정렬: 레이어(`SortingLayers`, 기본 background·default·foreground, `with("actors", true, Some("foreground"))` = y 정렬 레이어) → `order` → y 정렬(아래가 앞) → z. `"Sprite": (.., layer: "actors", order: 1)`, 타일 층 `sort_layer`·`order`, `ParticleEmitter.layer`·`order`. 렌더 보간: 고정 틱으로 움직이는 루트에 `Interpolate::default()` → 화면(`GlobalTransform`)만 지난 틱 ↔ 이번 틱 사이(최대 한 틱 늦음, 순간 이동 뒤 `teleport()`), `Transform`은 그대로. 픽셀 퍼펙트 `"Camera2d": (resolution: (x: 320.0, y: 180.0))` → 들어가는 가장 큰 정수 배율·위치를 월드 1단위에. 조사: `render_layers {"name", "y_sort", "before"}`(빼면 목록), `render_interpolation {"entity"}`(previous·current·drawn·alpha), `camera_status`의 `zoom`·`pixel_perfect` |
| 게임 UI (M16) | 씬 엔티티 = 위젯 (UMG 대응): `"hud": (components: {"UiNode": (offset: (x: 12.0, y: 12.0), gap: 6.0, padding: (left: 10.0, ..)), "UiPanel": (color: .., radius: 8.0)})`, 자식 `"hud/coins": (parent: "hud", components: {"UiNode": (order: 0), "UiText": (text: "동전 {Player:Player.coins}")})`. 배치 `UiNode.layout: Column/Row/Overlay`, `width/height: Auto/Px(..)/Percent(..)`, `gap`·`padding`·`align`·`justify`·`grow`, 부모가 Overlay(루트는 화면)면 `anchor`·`pivot`·`offset`(0,0 = 왼쪽 위). `UiPanel`·`UiText`(바인딩 `{엔티티:컴포넌트.필드\|자릿수}`)·`UiImage`·`UiProgress {bind: "Player:Player.hits", max: 10.0}`·`UiButton {command: "dodge.reset", args: "{..}"}`(클릭 = 엔진 명령 실행, Rust는 `Res<UiState>`의 `clicked`). 게임 UI는 메인 텍스처에 그려져 **스크린숏에 찍힌다** (렌더 그래프 `ui_game`). 헤드리스에서도 배치·클릭이 돈다. 에디터 뷰포트는 디자인 모드(바인딩 원문, 클릭 안 됨, `UiSettings`) |
| 게임 UI 확장 (M32) | 패드·키보드 메뉴: `"UiButton": (.., focusable: true)` → 방향키·십자·스틱 = 이동, Tab, Enter·Space·South = 누름 (처음엔 첫 버튼). 글자 칸 `"UiTextInput": (placeholder: "이름", max_len: 12, command: "game.rename", args: "{\"name\": \"{text}\"}")` (클릭·포커스 → 입력, Enter 확정 → `UiState.submitted`), 값은 바인딩 `{키:UiTextInput.text}`. 스크롤 `"UiScroll": ()` + 고정 높이 노드 (휠). 글자 이벤트 `Res<TextInput>.chars`. 조사: `ui_tree`의 `focused`·`submitted`·`clip`, `ui_focus {"node"}`, `ui_type {"node", "text", "submit": true}`, `input_text {"text"}`. 예: `cargo run -p dodge -- --title` |
| 게임 UI 완성 (M34) | 값 위젯: `"UiSlider": (min: -40.0, max: 0.0, step: 1.0, bind: "Settings:DodgeSettings.volume_db", command: "audio.volume", args: "{\"db\": {value}}")`, `"UiToggle": (bind: "Settings:DodgeSettings.shake")`, `"UiDropdown": (options: ["쉬움", "보통", "어려움"], bind: "..difficulty")` (bind = 게임 값 양방향: 수·bool·번호·글자·값 없는 enum, 바뀌면 `command`, `{value}`·`{index}`). 마우스(끌기·클릭)·포커스(슬라이더 ←→, 토글 확정, 드롭다운 확정 → ↑↓ → 확정, Esc·East 닫기). 줄바꿈 `"UiText": (.., wrap: true)` (노드나 조상 너비가 정해져야). `UiImage.slice`, 스크롤 막대(`UiScroll.bar`, 끌기)·오른쪽 스틱·포커스 따라 내리기. UI 위 마우스·글자 칸 키는 액션에서 빠짐(`Res<InputCapture>`, 원래 `Keys`·`MouseButtons`는 그대로). 조사: `ui_set {"node", "number"\|"on"\|"option"}`(사람 조작과 같은 경로), `ui_tree`의 `value`·`overflow`·`open`, `input_state`의 `capture`. 예: `cargo run -p dodge -- --title` 설정 |
| 다국어·글꼴 (M39) | 표 `assets/strings/ko.strings.ron`: `(locale: "ko", name: "한국어", strings: {"title.start": "시작", "hello": "어서 와요, {Player:Player.name}"})` (번역문 안 바인딩 가능). UI 글자에 `{@title.start}` (`UiText`·`UiTextInput.placeholder`·`UiDropdown` 옵션). Rust `Res<Localization>.get(key)`·`tr(key)`·`set_locale("en" 또는 "English")`, 시작 로캘 `app.insert_resource(Localization::with_locale("ko"))`. 글꼴 `"UiText": (.., font: Some((path: "fonts/title.ttf")))` (`*.ttf`·`*.otf`, 없는 글자는 기본+한글로). 조사: `locale_status {"key"?}`(로캘·표·빠진 키·오류), `locale_set {"locale"}`. 예: dodge 타이틀 언어 드롭다운 |
| 게임 UI 조사 (MCP) | `ui_tree`(노드 키·`rect` [x,y,w,h] UI 픽셀·채운 글자·진행 비율·버튼 상태, `errors` = 바인딩 오류, `last_command` = 마지막 버튼 명령 결과), `ui_hit {"x": .., "y": ..}`, `ui_click {"node": "hud/reset"}`(합성 마우스: 누름 다음 프레임, 클릭 그다음 → `time_step {"frames": 2}` 뒤 확인), `render_screenshot` |
| 에디터 조작 (MCP) | 에디터를 `--headless --offscreen --remote 0 --game dodge`로 띄우고 `editor_state {"entity": "player"}`(엔티티·컴포넌트 RON·Undo 목록·Play 상태·로그), `editor_open {"path": ..}`, `editor_select`(`{"keys": [..]}` 여럿 — 첫 키가 주 선택, `{"key", "toggle": true}` 넣고 빼기), `editor_set {"key": "player", "component": "Transform", "value": "(translation: (x: 100.0))"}`(준 필드만 덮음, `remove: true`, `selection: true`면 바꾼 필드를 선택 모두에), `editor_create`, `editor_delete`, `editor_duplicate`(키를 빼면 선택 전부), `editor_layout {"left", "right", "bottom"}`(패널 크기 저장), `editor_reparent`, `editor_place {"asset": "images/coin.png", "x": 50, "y": 50}`, `editor_undo`/`editor_redo`, `editor_save`, `editor_play`/`editor_stop`(실행 중 게임은 `.engine/editor/play-remote.json`으로 따로 붙음), `editor_view {"mode": "3d", "frame": true}` → `render_screenshot {"ui": true}`. 프리팹: `editor_place {"asset": "prefabs/slime.prefab.ron", ..}`(위치만 덮어씀), 프리팹 안 엔티티에 `editor_set` = 덮어쓰기(바꾼 필드만), `editor_revert {"key": "slime_a", "component": "Chaser"}`, `editor_prefab_apply {"key": "slime_b", "component": "Sprite"}`(덮어쓰기를 프리팹 파일에 써 넣음 — 다른 인스턴스·실행 중 게임도 따라옴, UE Apply Instance Changes), `editor_prefab_create {"key": "player"}`, `editor_prefab_unpack`, `editor_state`의 `prefab`(instance·local·source·overridden·removed) |
| 출시 구성 (M43) | `rengine package dodge --ship --pak` → `target/ship`에 ship 빌드(원격 제어·개발 도구 없음, `--remote`는 경고만) + `assets.pak` 하나(폴더 없음, 읽기 전용 마운트). 게임 `Cargo.toml`에 `[features] ship = ["engine/ship"]`. 창 아이콘 = 에셋 폴더의 `icon.png`. 터치: `Res<Touches>`(`active` 손가락 → 위치, 이번 프레임 `started`·`ended`, 첫 손가락 = 마우스 왼쪽), 합성 `input_touch {"x", "y", "phase": "Tap"/"Start"/"Move"/"End"}`, `input_state`의 `touches` |
| 웹 빌드 (M63) | `rengine package lantern --web` → `target/dist/lantern-web/` (wasm32 + WebGPU, `assets.pak`, `index.html`). 필요: `rustup target add wasm32-unknown-unknown`, `cargo install wasm-bindgen-cli --version 0.2.130`. 게임마다 `<게임>_web` cdylib 크레이트 (`examples/lantern_web`의 `start(pak)`). 웹: 스레드 없음(에셋 바로 읽기·순차), 로그는 브라우저 콘솔, Luau 불가. 플랫폼 분기는 `engine_platform::{time, task, console, pack::mount_bytes}` |
| 배포 묶음 (M24) | `cargo run -q -p engine_cli -- package dodge` → `target/dist/dodge/`(실행 파일 + `assets` + README) + `dodge-windows.zip`, 묶음을 헤드리스로 돌려 종료 코드·ERROR 로그 검사 (`--debug` 빠른 개발 빌드, `--no-zip`). 데모 전부 `cargo xtask dist`. GitHub Releases 공개는 사용자 승인 후에만. 엔진은 작업 폴더에 `assets`가 없으면 실행 파일 옆을 본다. 사람용 안내 `docs/guide/README.md` |
| 예제 실행 (창) | `cargo run -p hello` |
| M3 데모 게임 | `cargo run -p dodge` (WASD·방향키, **F1** 개발 도구, **F2** 통계, **F3** 충돌 범위). 왼쪽 위 HUD(M16): 동전·피격 바인딩, "처음부터" 버튼 = `dodge.reset` |
| 창 없이 GPU로 그리기 (스크린숏) | `cargo run -p dodge -- --headless --offscreen --remote 0` → `render.screenshot` |
| 헤드리스 N프레임 | `cargo run -p hello -- --headless --frames 120` |
| 크래시 리포트 시연 | `cargo run -p hello -- --headless --crash-at-frame 30` |
| 로그 상세도 | `--log debug` 또는 환경 변수 `RUST_LOG=engine_app=trace` |

엔진 공통 인자 (멀티플레이 `--serve PORT`, `--connect ADDR`): `--headless`, `--frames N`, `--seed N`, `--log FILTER`, `--log-dir DIR`, `--crash-dir DIR`, `--export-schema PATH`, `--remote PORT`(0=자동), `--remote-info PATH`, `--journal-dir DIR`, `--replay PATH`, `--offscreen`, `--size WxH`, `--assets DIR`, `--restore PATH`(라이브 스냅샷으로 시작), `--threads N`(잡 시스템, 0 = 코어 수, 1 = 순차), `--render-thread`(M13).

## 실행 중인 게임 조작 (MCP / 원격 제어)

1. 게임을 `--remote 0`으로 띄운다. 헤드리스여도 원격 제어 중에는 실시간 속도(60fps)로 돈다.
2. MCP 도구는 엔진 명령과 1:1 (`time.step` → `time_step`). 목록은 `cmd_list`, 인자는 `cmd_describe {"name": ...}`.
3. 값을 바꾸기 전에 `time_pause`. 멈춘 상태에서 `time_step {"frames": N}`은 정확히 고정 틱 N회.
4. 명령은 프레임 맨 앞에서 실행되고, 모든 결과에 `frame`이 붙는다. `time_step`·`profile_capture` 뒤의 명령은 진행이 끝난 뒤 실행된다.
5. 엔티티는 이름(`Slime`), 씬 키(`hero/pet`), ID(`3v0`) 중 아무것으로 가리킨다.
6. 실패하면 `code`(예: `ENTITY_NOT_FOUND`)와 `hint`를 읽는다.
7. 직접 붙을 때: TCP `127.0.0.1:<port>`에 한 줄에 JSON-RPC 2.0 메시지 하나.
8. 소리 확인: `audio_capture` (채널별 RMS·최대·0.1초 크기 곡선, `path`를 주면 WAV). 화면 확인: `render_screenshot` → PNG 경로 (UI는 찍히지 않음, 헤드리스 `--offscreen`에서 `{"ui": true}`면 개발 도구·그래프 뷰까지). 위치 짚기: `debug_draw`. 사람에게 보여 주기: `devtools_select`.
9. 입력: `input_key {"key": "Space"}`(한 프레임 누름), `{"mode": "Press"}`/`"Release"`로 누른 채 유지. 실제 키보드와 같은 경로라 게임은 구분하지 못한다. 둘 다 저널에 남는다 (명령 / `input` 줄).

## 실행 결과 읽기

| 무엇 | 어디 | 형식 |
|---|---|---|
| 콘솔 로그 | stderr | `f   120  INFO target: 메시지 key=value` (앞의 숫자 = 프레임 번호) |
| 구조화 로그 | `saved/logs/run-<유닉스ms>.jsonl` | 한 줄에 JSON 하나: `frame`, `elapsed_ms`, `level`, `target`, `message`, `fields` |
| 크래시 리포트 | `saved/crashes/crash-<유닉스ms>.json` | `frame`, `message`, `location`, `backtrace`(줄 배열), `recent_logs`(직전 50줄) |
| 종료 코드 | 프로세스 | 0 정상, 1 창/이벤트 루프 오류, 2 GPU 초기화 실패, 101 패닉 |
| 씬 파일 | `assets/**/*.scene.ron` | RON. 엔티티 키 → (parent, components). 기본값과 같은 필드는 생략 |
| 에셋 참조 (씬 안) | `image: (uid: "img_91be04d2", path: "images/ship.png")` | UID로 먼저 찾고 없으면 경로. 손으로 쓸 때는 `(path: "...")`만 적어도 된다 |
| `.meta` | 소스 옆 `ship.png.meta` | `uid`, `importer`, `settings: (srgb, filter: Nearest/Linear)`. 엔진이 처음 볼 때 만든다 — **git에 함께 커밋**, 파일을 옮길 때 같이 옮긴다 |
| Luau 스크립트 | `assets/scripts/*.luau` (+ `.meta`, UID `scr_`) | 모듈 표를 돌려준다: `on_start(self)`(안에서 `wait(초)`), `on_update(self, dt)`. `task.spawn(fn)`, `math.random`은 엔진 시드. 물리 콜백 `on_collision_start(self, other)`/`on_collision_end`, `physics.raycast(x, y, dx, dy)`·`overlap_circle`·`touching`. 씬: `"Script": (source: (path: "scripts/coin.luau"))`. 저장하면 리로드 (엔티티별 `self.x` 상태 유지) |
| Luau 타입 정의 | `.engine/engine.d.luau` (`--export-schema`와 함께, 또는 `script.types`) | luau-lsp 정의 파일: `type Transform = {..}`, `type Entity`, `declare world/input/time/log` |
| 라이브 스냅샷 | `.engine/live/snapshot.scene.ron` (+ `.meta.json`: 프레임·일시정지·컴포넌트 필드) | `live.snapshot`이 쓰고 `--restore`가 읽는다. 복원 결과·바뀐 필드는 `live.status` |
| 임포트 캐시 | `.cache/imported/<uid>.rgba` (git 제외) | 지워도 다시 만들어진다 |
| 스키마 | `.engine/schema.json` (생성물, git 제외) | 컴포넌트 이름 → 타입 키·기본값, 타입 키 → 필드·변형 |
| rengine 종료 코드 | 프로세스 | 0 문제·차이 없음, 1 문제·차이 있음, 2 사용법·입출력 오류 |
| 원격 서버 주소 | `.engine/remote.json` (`--remote-info`로 변경) | `port`, `pid`, `protocol` |
| 명령 저널 | `saved/journal/run-<유닉스ms>-<pid>.jsonl` | 첫 줄 머리말 `{"journal":2,"seed":N,"clock":"real"}`, 이후 명령 줄(`frame`, `method`, `params` — 상태를 바꾼 명령만), 창 모드는 프레임 줄(`{"frame":N,"dt":µs}`, `{"frame":N,"input":[{"key":"W","down":true}]}`) |
| 프로파일 캡처 | `saved/profiles/capture-<유닉스ms>.json` (`profile.capture`) | Chrome Trace JSON → <https://ui.perfetto.dev>에서 열기 |

헤드리스 모드는 프레임마다 고정 1/60초씩 진행한다. 같은 인자로 실행하면 같은 프레임에 같은 로그가 나온다.

## 구조

```
crates/
  engine            파사드 + DefaultPlugins + prelude  (게임은 이것만 의존)
  engine_app        App, Plugin, Stage, 게임 루프, 명령줄 인자, 헤드리스 러너, FrameStats·SystemStats·캡처
  engine_command    명령 레지스트리, 기본 명령(engine/cmd/time/world/entity/component/log/stats/profile), 저널·재생
  engine_remote     원격 제어 서버 (TCP 줄 단위 JSON-RPC 2.0, 127.0.0.1)
  engine_ecs        World, Entity, 아키타입 저장소, Query, Commands, Name, ChildOf/Children, 시스템 매개변수
  engine_transform  Transform(f64 위치)·GlobalTransform, 계층 전파, 렌더 보간 Interpolate(M33)
  engine_input      키보드·마우스·게임패드, ActionMap/Actions(세기·데드존), input.* 명령 (실제·합성 입력 같은 경로)
  engine_asset      AssetRef(uid+path), .meta, AssetIndex, 로딩(동기·백그라운드), 임포트 캐시, 핫 리로드, asset.* 명령
  engine_script     Luau(mlua): Script 컴포넌트, 비헤이비어 층(self.Transform..), 리로드, script.* 명령, .d.luau 생성, 확장(add_script_function·콜백)
  engine_physics_2d 2D 물리 (f64): Collider(원·상자·캡슐·볼록 다각형, 레이어, 한쪽 발판), 관절 Joint2d·총알(M41), CharacterController2d(M27), 고정 틱 겹침 판정, CollisionEvents·PhysicsWorld(touching·raycast), 강체(RigidBody·Velocity·PhysicsMaterial, 순차 충격량 + 블록 해법, 섬 잠자기), physics.* 명령, Luau on_collision_start
  engine_net        멀티플레이 (M8): UDP + netcode 연결(`--serve`/`--connect`), renet 신뢰성 계층, MemoryNetwork(프로세스 안 가상망)·LinkConditioner(지연·버스트 손실, 시드 고정), Value 바이너리 코덱(비트 보존, 이름 사전), 복제(NetServer/NetClient 리소스, NetId, replicate::<T>(), ack 기반 변경분), 입력(set_input·take_inputs), 보간, 예측(predict::<I>(step) — 서버와 같은 이동 함수), net.* 명령
  engine_graph      도메인 그래프 공용 인프라 (M10): GraphDoc(RON 정규형, 노드 ID 맵 + 정렬된 엣지), Catalog(리플렉션 → 노드 종류·핀·매개변수, `.engine/graphs.json`), check(모르는 노드·핀, 값·변수 타입, 순환, 루트), diff(의미 단위), 레이아웃 사이드카 `*.layout.ron`, graph.* 명령
  engine_anim       애니메이션 (M19): 스프라이트 시트 `*.sheet.ron`, SpriteAnimator, 이벤트, 상태 머신(M30), anim.* 명령, 3D 스켈레탈 Animator3d·BoneAttachment·anim3d.*(M45)
  engine_tilemap    타일맵 (M20): 글자 격자 층, 자동·애니메이션 타일(M31), 32×32 청크 그리기 묶음·충돌, tilemap.* 명령
  engine_particles  파티클 (M21): `*.particle.ron` 효과, ParticleEmitter, 결정적 CPU 시뮬레이션, particle.* 명령, 3D 빌보드 ParticleEmitter3d(M48)
  engine_flow       게임 흐름 (M22): SceneFlow(씬 바꾸기·덧붙이기·페이드·비동기 로딩, M38), GameState, 저장 슬롯(Saved, 버전·마이그레이션 M38), scene/state/save.* 명령
  engine_terrain    지형 (M49): Terrain(높이 맵·스플랫·레이어), 청크 생성 메시·구운 기본색, 높이장 콜라이더, terrain.* 붓 명령
  engine_nav3d      3D 길찾기 (M51): NavMesh3d(정적 콜라이더 → 다층 높이 격자, 침식), A*·시야 다듬기, NavAgent3d, nav3d.* 명령
  engine_tween      트윈 (M28): Tween·TweenTrack(필드 경로·이징·반복·왕복), TweenEvents, tween.* 명령, Luau tween.to
  engine_nav        길찾기 (M23): 타일맵 충돌 층 → 격자 A*·다듬기, NavAgent, nav.* 명령, BT MoveToPath
  engine_ai         비헤이비어 트리 (M10): BehaviorTree·Blackboard 컴포넌트, 그래프 → 실행 트리 컴파일(리플렉션은 로드 때 한 번), 메모리형 실행 + 데코레이터 abort, register_bt_action, 핫 리로드, bt.status
  engine_physics_3d 3D 물리 (M11, rapier3d f32·enhanced-determinism): Collider3d(볼록 껍질·삼각형 메시, MeshCollider3d)·RigidBody3d·Velocity3d·PhysicsMaterial3d, CharacterController3d·Joint3d·CameraFollow3d(M46), 고정 틱 동기화(밖에서 바꾼 Transform·Velocity3d 반영), CollisionEvents3d(impact_speed), PhysicsWorld3d(raycast·overlap_sphere·touching), physics3d.* 명령, 되감기
  engine_audio      오디오 (M11, kira): AudioSource·AudioListener·Audio(한 번 재생), 버스·페이드·덕킹(AudioBuses, M35), 공간 음향(UE식 진폭 직선 감쇠, 리스너 기준 상대 좌표), 출력 = 장치(cpal, 창) / 게임 시간 구동(헤드리스), 녹음 탭 10초 + audio.capture, audio.* 명령, Luau audio.play
  engine_live       라이브 코딩: live.snapshot/status/doctor, --restore 복원, (hotpatch) dx 패치를 프레임 경계에 적용·dirty-schema
  engine_graphics   Sprite(정렬 레이어·order, M33), SortingLayers, Camera2d(따라가기·흔들림·픽셀 스냅·픽셀 퍼펙트·CameraView2d, M26·M33), Color, ClearColor, DebugDraw, 3D(Camera3d·Mesh3d·Material3d·광원·MeshData), debug.draw·render.screenshot·render.graph 명령 (wgpu 없음)
  engine_ui         egui 통합 (컨텍스트·창 입력·결과 전달, wgpu 없음), 게임 UI 프레임(GameUiFrame)·한글 글꼴
  engine_widgets    게임 UI (M16, UMG 대응): UiNode·UiPanel·UiText·UiImage·UiButton·UiProgress·UiTextInput·UiScroll(M32), UiSlider·UiToggle·UiDropdown·줄바꿈·InputCapture(M34), 포커스 내비게이션, 배치(열·행·겹침·앵커), 바인딩, 버튼 = 명령, ui.* 명령
  engine_devtools   월드 트리·인스펙터·콘솔·통계 오버레이 (F1/F2), 그래프 뷰 (F4, egui-snarl: 노드 편집·저장·실행 중 노드 강조), devtools.select·devtools.graph
  engine_time       Time, 고정 틱, 일시정지·단계 진행·배속
  engine_diag       로그(콘솔/JSONL/링버퍼), 프레임 번호, 크래시 리포트, check/ensure, profile_scope!·Tracy
  engine_window     winit 창 + 이벤트 루프 러너, 입력 전달, 이벤트 훅, 게임패드 읽기(gilrs, 기능 gamepad)
  engine_render     wgpu: 3D PBR(노멀·차폐·발광·알파, 해 캐스케이드·스폿·점 그림자, 하늘·IBL 근사·안개, M47), 2D 조명·9-슬라이스(M29), 스프라이트 효과·사용자 셰이더·마스크(M36), 렌더 스레드(선택, pipeline: 한 프레임 앞서 가기·바뀐 에셋만 전달), 렌더 그래프, 3D(그림자 → PBR HDR → ACES 톤매핑), 스프라이트 일괄 처리·디버그 선·egui·스크린숏·GPU 타임스탬프, --offscreen
  engine_platform   OS 의존 코드 (파일 출력, 시계, 스레드, 할당 집계, 잡 워커 풀 `jobs`(rayon, worker-N))
  engine_reflect    Reflect 트레이트, Value 트리, RON 읽기·쓰기 (직접 구현)
  engine_macros     #[derive(Component, Reflect)]
  engine_scene      TypeRegistry, 씬 저장·로드, 스키마 내보내기·검증, 프리팹(펼치기·덮어쓰기·스냅샷 왕복, M15)
  engine_test       TestApp: 헤드리스 게임 시나리오 테스트 도구, port_difftest (Luau ↔ Rust 승격 동등성)
tools/engine_cli    rengine (엔진 없이 씬 검사·조회·비교, `rengine live` 라이브 코딩 감독자)
tools/engine_mcp    MCP 서버 ↔ 원격 제어 브리지 (명령 하나 = MCP 도구 하나)
tools/engine_editor 독립 에디터 rengine-editor (M14): 문서(SceneDoc)+EditOp/Undo, 스키마 인스펙터, 미리 보기 월드, 뷰포트 선택·기즈모, 에셋 브라우저, Play/Stop(게임을 --restore로), editor.* 명령
examples/hello      M0 예제 (창 + 렌더)
examples/server     창·렌더 기능 없이 빌드하는 예제
examples/scene_demo 텍스트 씬 로드 → 시뮬레이션 → 저장
examples/ecs_bench  ECS 성능 측정
examples/dodge      M3 데모 게임 (스프라이트·입력·계층·개발 도구, 일부러 심은 버그: 보이지 않는 Ghost)
examples/physics_sandbox M7 물리 샌드박스 (10단 쌓기, 피라미드, 공, 경사면, 움직이는 발판, `--bodies N` 성능 측정)
examples/guard      M10 경비병 (비헤이비어 트리: 순찰 → 추격 → 조사, 감지 시스템, 게임 태스크 NextWaypoint·LookAround·Catch)
examples/sandbox3d  M11 3D 물리 + 소리 (10단 탑, 경사면 공, 발전기 반복음, Space 던지기, 충돌음)
examples/viewer3d   M9 3D 뷰어 (PBR 구 격자, 그림자, 점광원, 궤도 카메라)
examples/crowd      M12 잡 시스템 (2만 에이전트 흐름장, 열 격자, 배치 병렬 + par_for_each_mut)
examples/tiles      M20 타일맵 (벽돌 벽·돌 발판·풀 바닥 충돌 층 + 배경 층, 공)
examples/third_person M46 3D 캐릭터 (삼각형 메시 지형 계단·경사로, 3인칭 카메라, 발판·문 경첩·진자·목표 센서)
examples/shrine     M52 3D 검증 게임 (3인칭 액션: 지형 골짜기, 불씨 셋, 내비메시로 쫓는 골렘, 칼, 사당)
examples/lantern    M44 2D 검증 게임 (플랫포머: 타이틀·설정·HUD·일시정지·저장, 경사·발판 타일, 등불 그림자, 순찰 슬라임)
examples/lantern_web M63 lantern 웹 진입점 (wasm32 cdylib, `start(pak)`)
examples/swarm      M6 첫 게임 (Rust + Luau, wait() 웨이브, chaser.luau → Rust 승격, 일부러 남긴 버그: 이중 처치)
assets/             텍스트 에셋 (씬, 이미지). 스키마는 게임마다 다르므로 씬은 그 게임의 스키마로 검사한다
xtask               cargo xtask (검사 도구)
docs/               설계, 코딩 표준, 커리큘럼, 계획·결과(plans), 조사(research)
learning/           학습용 코드 (코딩 표준 적용 제외)
```

## 현재 단계

M9 완료 (3D 렌더러: PBR·HDR·ACES, 해 그림자, glTF, 렌더 그래프 `render.graph`; 결과 `docs/plans/renderer3d.md` §6). M8 멀티플레이·M7 2D 물리 완료. 부족한 점 목록은 `docs/notes/M6-gaps.md`. M10 완료 (도메인 그래프 인프라 `engine_graph` + 비헤이비어 트리 `engine_ai` + `examples/guard` + egui-snarl 그래프 뷰 F4; 결과 `docs/plans/graphs.md` §6). M11 완료 (3D 물리 `engine_physics_3d`(rapier3d) + 오디오 `engine_audio`(kira) + `examples/sandbox3d`, swarm 사격·처치음; 결과 `docs/plans/physics3d-audio.md` §6). M12 완료 (잡 시스템: 배치 병렬 스케줄, `par_for_each_mut`, `stats.schedule`·`jobs.threads`, 워커 트랙, `examples/crowd`; 결과 `docs/plans/jobs.md` §6). M13 완료 (파이프라인 렌더 스레드 `engine_render::pipeline`, `render.pipeline`, `--render-thread`; 결과 `docs/plans/render-thread.md` §6). 설계 §8의 계획 마일스톤(M0~M13)을 모두 마쳤다. M14 완료 (독립 에디터 `tools/engine_editor` = `rengine-editor`, `editor.*` 명령, `smoke-m14`; 결과 `docs/plans/editor.md` §6). M15 완료 (프리팹 `*.prefab.ron` + 부분 값 덮어쓰기, CLI·에디터·`editor.prefab_*`, dodge 슬라임·동전, `smoke-m15`; 결과 `docs/plans/prefabs.md` §6). M32 완료 (게임 UI 포커스 내비게이션·`UiTextInput`·`UiScroll`·`ui.focus`/`ui.type`/`input.text`, dodge 타이틀, `smoke-m32`; 결과 `docs/plans/game-ui.md` M32 절) — 2D 보충 M25~M32 끝. M33 완료 (정렬 레이어·y 정렬·렌더 보간·픽셀 퍼펙트, `smoke-m33`; 결과 `docs/plans/render-order.md`) M34 완료 (게임 UI 완성: 입력 차단·줄바꿈·슬라이더·토글·드롭다운·스크롤 막대·`ui.set`, dodge 설정 메뉴, `smoke-m34`; 결과 `docs/plans/game-ui.md` M34 절) M35 완료 (오디오 믹서: 버스·페이드·덕킹·`audio.bus`, swarm 배경 음악, `smoke-m35`; 결과 `docs/plans/audio-mixer.md`) M36 완료 (스프라이트 머티리얼: 효과·사용자 WGSL·발광·마스크·`render.materials`, tiles Crystal, `smoke-m36`; 결과 `docs/plans/sprite-material.md`) M37 완료 (조작감: 계단·발판 내려가기·경사 따라가기·코요테·점프 버퍼·가변 점프, `smoke-m37`; 결과 `docs/plans/character2d.md` M37 절) M38 완료 (씬 전환 페이드·비동기 로딩·로딩 화면·저장 버전·마이그레이션, dodge, `smoke-m38`; 결과 `docs/plans/game-flow.md` M38 절) M39 완료 (다국어 문자열 표·`{@키}`·로캘·글꼴 에셋, dodge 한/영, `smoke-m39`; 결과 `docs/plans/localization.md`) M40 완료 (2D 그림자·노멀맵·블룸, tiles, `smoke-m40`; 결과 `docs/plans/sprite-render.md` M40 절) M41 완료 (볼록 다각형·관절·총알, physics_sandbox 흔들다리, `smoke-m41`; 결과 `docs/plans/physics.md` M41 절) M42 완료 (경사 타일·사각형·채우기 붓·Aseprite 가져오기·시트 클립·에셋 미리 보기, `smoke-m42`; 결과 `docs/plans/editor2d.md`) M43 완료 (ship 빌드·에셋 묶음·창 아이콘·터치, `smoke-m43`; 결과 `docs/plans/packaging.md` M43 절) M44 완료 (2D 검증 게임 `examples/lantern`, 타일 그림자·광선 거르기, `smoke-m44`; 부족한 점 `docs/notes/M44-gaps.md`) — 2D 완성. M45 완료 (스켈레탈 애니메이션: glTF 스킨·클립·`Animator3d`·CPU 스키닝·뼈에 붙이기, viewer3d Hero, `smoke-m45`; 결과 `docs/plans/anim3d.md`) M46 완료 (3D 캐릭터 컨트롤러·메시 콜라이더·관절·3인칭 카메라, `examples/third_person`, `smoke-m46`; 결과 `docs/plans/character3d.md`) M47 완료 (노멀·차폐·발광 텍스처·알파·양면, 스폿·점 그림자·해 캐스케이드, 하늘·IBL 근사·안개, `smoke-m47`; 결과 `docs/plans/render3d-lighting.md`) M48 완료 (인스턴싱·절두체 컬링·LOD·3D 후처리·3D 파티클, `smoke-m48`; 결과 `docs/plans/render3d-post.md`) M49 완료 (지형: 높이 맵·스플랫·청크 생성 메시·높이장 콜라이더·붓 명령, `smoke-m49`; 결과 `docs/plans/terrain.md`) M50 완료 (3D 에디터: 정밀 피킹·표면 스냅·지형 붓·`editor.pick`/`editor.terrain`, `smoke-m50`; 결과 `docs/plans/editor3d.md`) M51 완료 (3D 내비메시: 다층 높이 격자 굽기·A*·`NavAgent3d`·`nav3d.*`, third_person Guide, `smoke-m51`; 결과 `docs/plans/navmesh3d.md`) M52 완료 (3D 검증 게임 `examples/shrine`, 내비메시 다시 굽기, `smoke-m52`; 부족한 점 `docs/notes/M52-gaps.md`) M53 완료 (최종 점검: Unity·UE 대조표 `docs/plans/parity.md`, 상태 배율·에이전트 멈춤·`Persistent` 중복 방지·3D FXAA, `smoke-m53`) — 로드맵 M19~M53 끝. 품질 보강 M54~M58은 `docs/plans/quality.md`. M54 완료 (SSAO·MSAA, shrine 켬, `smoke-m54`). M55 완료 (1D 블렌드 트리·두 뼈 IK·발 IK, `smoke-m55`). M56 완료 (메시 파티클·데칼, shrine 파편·룬, `smoke-m56`). M57 완료 (2D 뼈 애니메이션·다각형 가림막·경사 타일 그림자, lantern Keeper, `smoke-m57`). M58 완료 (지형 초목·지형 LOD, shrine 골짜기, `smoke-m58`) — 품질 보강 M54~M58 끝. M59 완료 (TAA, `smoke-m59`). M60 완료 (반사 프로브, `smoke-m60`). M61 완료 (GPU 파티클·궤적 리본, shrine 불꽃·칼 궤적, `smoke-m61`). M62 완료 (2D 블렌드 스페이스·루트 모션, `smoke-m62`). M63 완료 (웹 빌드 wasm32 + WebGPU, `rengine package --web`, `smoke-m63`; 브라우저 실행 미확인) — 후보 M59~M63 끝. 남은 후보 M60~M63은 `docs/plans/quality.md`. M31 완료 (자동 타일·애니메이션 타일, tiles 섬, `smoke-m31`; 결과 `docs/plans/tilemap.md` M31 절). M30 완료 (스프라이트 애니메이션 상태 머신: 시트 `machine`·`anim.set`·Luau, dodge 우주선, `smoke-m30`; 결과 `docs/plans/anim-state.md`). M29 완료 (9-슬라이스 `Sprite.slice`·2D 조명 `Lighting2d`/`Light2d`, tiles 밤 모드, `smoke-m29`; 결과 `docs/plans/sprite-render.md`). M28 완료 (트윈 `engine_tween`·`tween.*`·Luau, dodge 피격 깜박임, `smoke-m28`; 결과 `docs/plans/tween.md`). M27 완료 (캡슐·한쪽 방향 발판·`CharacterController2d`·`physics.character`, physics_sandbox Hero, `smoke-m27`; 결과 `docs/plans/character2d.md`). M26 완료 (2D 카메라 따라가기·경계·흔들림·픽셀 스냅·화면 좌표 변환·`camera.*`, tiles 카메라, `smoke-m26`; 결과 `docs/plans/camera2d.md`). M25 완료 (게임패드 `gilrs` + 아날로그 액션 세기·데드존·`input.gamepad`, dodge·swarm 패드 바인딩, `smoke-m25`; 결과 `docs/plans/gamepad.md`). M24 완료 (배포 묶음 `rengine package`·`cargo xtask dist`·시작하기 문서, `smoke-m24`; 결과 `docs/plans/packaging.md`). M23 완료 (길찾기 `engine_nav`: 격자 A*·`NavAgent`·`nav.*`·BT `MoveToPath`, tiles Seeker, `smoke-m23`; 결과 `docs/plans/navigation.md`). M22 완료 (게임 흐름 `engine_flow`: 씬 전환·상태·저장 슬롯, dodge `--title`, `smoke-m22`; 결과 `docs/plans/game-flow.md`). M21 완료 (파티클 `engine_particles`: `*.particle.ron`·`ParticleEmitter`·`particle.*`, swarm 처치 효과, `smoke-m21`; 결과 `docs/plans/particles.md`). M20 완료 (타일맵 `engine_tilemap`: 글자 격자·청크 묶음 그리기·충돌 층·`tilemap.*`·에디터 타일 붓, `examples/tiles`, `smoke-m20`; 결과 `docs/plans/tilemap.md`). M19 완료 (스프라이트 애니메이션 `engine_anim`: `*.sheet.ron`·`SpriteAnimator`·`anim.*`, dodge 우주선 플립북, `smoke-m19`; 결과 `docs/plans/sprite-animation.md`). M18 완료 (에디터 다중 선택·다중 편집·패널 배치 저장, `smoke-m18`; 결과 `docs/plans/editor.md` §7). M17 완료 (프리팹에 적용 `editor.prefab_apply` + 실행 중 프리팹 핫 리로드 `prefab.reload`, `smoke-m17`; 결과 `docs/plans/prefabs.md` §7). M16 완료 (게임 UI `engine_widgets`: 씬 위젯·바인딩·버튼 = 명령·`ui.*`, 스크린숏에 찍힘, 에디터 미리 보기, dodge HUD, `smoke-m16`; 결과 `docs/plans/game-ui.md` §6). 마일스톤 전체는 `docs/DESIGN.md` §8. 다음 계획(M19~M31)은 `docs/plans/roadmap.md`.

## 시스템 쓰는 법

```rust
fn movement(time: Res<Time>, mut q: Query<(&mut Pos, &Vel), Without<Frozen>>) {
    for (pos, vel) in &mut q { pos.0 += vel.0 * time.delta_secs(); }
}
fn cleanup(commands: &mut Commands, q: Query<(Entity, &Health)>) {   // 구조 변경은 Commands로 (시스템 끝난 뒤 적용)
    for (e, hp) in &q { if hp.current <= 0.0 { commands.despawn(e); } }
}
app.add_systems(Stage::Update, movement);
```
- 매개변수: `Res<T>`, `ResMut<T>`, `Query<D, F>`, `&mut Commands` (최대 8개). 월드 전체가 필요하면 `fn(&mut World)` (단, 독점 시스템은 병렬 배치에 못 들어간다 — 가능하면 매개변수 시스템으로).
- 병렬: 접근이 겹치지 않는 이웃 시스템은 자동으로 동시에 돈다. 무거운 순회는 `q.par_for_each_mut(|(pos, vel)| pos.0 += vel.0 * dt)`.
- 같은 컴포넌트를 `&mut`와 다른 접근으로 동시에 요청하면 `add_systems`에서 바로 실패한다. 단 두 쿼리가 배타적이면(한쪽 `With<X>`·`&X`, 다른 쪽 `Without<X>`) 허용: `Query<&Transform, With<Player>>` + `Query<&mut Transform, Without<Player>>`.
- 클로저로 쓸 때는 매개변수 타입을 적는다: `|w: &mut World| ...`.

## 컴포넌트를 씬에 저장하려면

```rust
#[derive(Component, Reflect, Default)]
struct Health { current: f32, max: f32 }

app.register_component::<Health>();   // DefaultPlugins 뒤에
```
`Default`가 "기본값 생략·채우기"의 기준이다. 등록하지 않은 컴포넌트는 저장되지 않는다.

## 게임 명령을 추가하려면

```rust
/// 대상의 체력을 최대로 채운다.          ← 첫 줄이 cmd.list 요약, 전체가 MCP 도구 설명
#[derive(Reflect, Default)]
struct Heal {
    /// 이름, 씬 키, 또는 ID              ← 인자 설명 (Option<T>이면 선택 인자)
    entity: String,
}

impl Command for Heal {
    const NAME: &'static str = "game.heal";   // 분류.동사
    const ACCESS: Access = Access::Write;     // Read / Write / Destructive
    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        // ...
        Ok(json!({ "healed": entity.to_string() }))
    }
}

app.register_command::<Heal>();   // DefaultPlugins 뒤에
```
