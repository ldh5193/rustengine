# rustengine 시작하기

처음 쓰는 사람을 위한 안내다. 게임 하나를 만들어 에디터로 꾸미고, 스크립트로 움직이고, 배포 묶음까지 만든다.
기능별 사용법은 `docs/REFERENCE.md`, 작업 규칙은 `AGENTS.md`, 설계는 `docs/DESIGN.md`.

## 1. 설치

1. Rust 설치: <https://rustup.rs> (Windows는 Visual Studio Build Tools의 C++ 도구도 필요).
2. 저장소를 받고 한 번 빌드·실행한다.

```sh
git clone <저장소 주소> rustengine
cd rustengine
cargo run -p dodge            # 예제 게임: WASD로 피하고 동전 먹기, F1 개발 도구
cargo run -p dodge -- --title # 타이틀 → 게임 → 게임 오버 흐름
cargo run -p lantern -- --title # 2D 플랫포머: A/D·Space, Esc 일시정지, 깃발까지
cargo run -p third_person       # 3D 캐릭터: WASD·Space·Shift, 오른쪽 끌기 = 카메라
cargo run -p shrine -- --title  # 3D 액션: 불씨 셋을 모아 사당으로, J = 칼, 골렘은 내비메시로 쫓아온다
```

## 2. 새 게임 만들기

### 저장소 밖 프로젝트 (권장)

도구를 한 번 설치하면 어느 폴더에서든 쓴다.

```sh
cargo xtask install                # rengine·rengine-editor·rengine-mcp → cargo 실행 파일 폴더
rengine new mygame                 # 2D 프로젝트 (3D는 --3d)
cd mygame
cargo run                          # WASD로 움직인다
cargo test                         # 시나리오 테스트 (Rust 이동, Luau 스크립트)
rengine-editor                     # 에디터 (게임 패키지는 알아서 찾는다)
rengine live                       # Rust 저장 → 빌드 → 월드 유지한 채 재시작
rengine package                    # target/dist/mygame/ + zip
```

- 엔진은 git 의존성으로 들어간다. 엔진을 함께 고치며 만들 때는 `rengine new mygame --engine-path <엔진 저장소 폴더>`(경로 의존성), 특정 리비전에 고정하려면 `--engine-rev <리비전>`.
- 만들어지는 것: `src/lib.rs`(게임 로직 `GamePlugin`)·`src/main.rs`, `tests/scenario.rs`, `assets/`(씬·Luau 스크립트), `AGENTS.md`, AI용 `.mcp.json`, VS Code 설정(`.vscode/`: Luau 타입 연결·작업·디버그·권장 확장), 엔진과 같은 의존성 판을 쓰는 `Cargo.lock`.
- 저장소 없이 도구만 설치: `cargo install --locked --git <엔진 저장소 주소> engine_cli engine_editor engine_mcp`.
- `rengine live`·`rengine package`·에디터는 게임 이름을 주지 않으면 지금 폴더의 프로젝트에서 엔진을 쓰는 실행 패키지를 고른다.

### 엔진 저장소 안 (예제와 같은 방식)

`examples/` 아래에 크레이트를 하나 만든다 (워크스페이스가 `examples/*`를 자동으로 포함).

`examples/mygame/Cargo.toml`
```toml
[package]
name = "mygame"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
anyhow.workspace = true
# 필요한 기능만 켠다 (가벼움): render·gamepad·devtools·script·tween·physics·anim·tilemap·particles·flow·nav·audio·ai ..
engine = { workspace = true, features = ["render", "devtools", "script", "physics", "anim"] }

[lints]
workspace = true
```

`examples/mygame/src/main.rs`
```rust
use engine::prelude::*;

/// 속도로 움직이는 컴포넌트. `Reflect`라서 씬 파일·인스펙터·Luau·AI 명령에서 보인다.
#[derive(Component, Reflect, Default, Clone)]
struct Mover {
    speed: f32,
}

fn movement(time: Res<Time>, actions: Res<Actions>, mut q: Query<(&Mover, &mut Transform)>) {
    let dir = Vec2::new(actions.axis("left", "right"), actions.axis("down", "up"));
    for (mover, transform) in &mut q {
        let step = dir * mover.speed * time.delta_secs();
        transform.translation += DVec3::new(f64::from(step.x), f64::from(step.y), 0.0);
    }
}

fn load(world: &mut World) {
    let path = world.resource::<AssetServer>().map(|a| a.path("scenes/mygame.scene.ron"));
    if let Some(path) = path {
        let _ = engine::scene::load_scene_file(world, &path);
    }
}

fn main() -> anyhow::Result<()> {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(AppArgs::from_env()?).title("mygame"))
        .register_component::<Mover>()
        .insert_resource(
            ActionMap::default()
                .bind("left", KeyCode::A)
                .bind("right", KeyCode::D)
                .bind("up", KeyCode::W)
                .bind("down", KeyCode::S),
        )
        .add_startup_system(load)
        .add_systems(Stage::Update, movement);
    std::process::exit(app.run().code());
}
```

`assets/scenes/mygame.scene.ron` (텍스트라 손으로도, AI로도, 에디터로도 고친다)
```ron
(
    format: 1,
    entities: {
        "camera": (components: {"Camera2d": (zoom: 3.0), "Transform": ()}),
        "hero": (
            components: {
                "Name": ("Hero"),
                "Mover": (speed: 90.0),
                "Sprite": (image: (path: "images/ship.png"), size: (x: 16.0, y: 16.0), rect: (w: 16.0, h: 16.0)),
                "Transform": (),
            },
        ),
    },
)
```

`cargo run -p mygame`으로 실행. 처음 실행하면 엔진이 이미지 옆에 `.meta`(바뀌지 않는 ID)를 만든다 — 함께 커밋한다.

## 3. 에디터

```sh
cargo run -p engine_editor -- --game mygame --scene scenes/mygame.scene.ron
```

- 왼쪽 계층, 오른쪽 인스펙터(필드 편집, `+ 컴포넌트`), 아래 에셋 브라우저(뷰포트로 끌어 놓기).
- 뷰포트: 클릭 선택, W/E/R 이동·회전·크기, Ctrl+클릭 여러 개, F = 선택으로 이동.
- 시트(`*.sheet.ron`)를 끌어 놓으면 애니메이션 엔티티, 파티클(`*.particle.ron`)을 끌어 놓으면 이미터.
- 타일맵을 고르고 T = 타일 붓 (왼쪽 끌기로 칠하기, 붓질 하나 = Undo 한 칸).
- 엔티티를 오른쪽 클릭 → 프리팹으로 만들기. 프리팹 파일을 고치면 실행 중인 게임에도 바로 반영.
- Play = 새 창에서 게임 실행, Ctrl+S = 저장 (바꾼 엔티티 블록만 다시 써서 주석이 남는다).
- 계층: 검색, F2 = 키 바꾸기, Ctrl+C/X/V. 뷰포트: 빈 곳 끌기 = 사각형 선택, 툴바 `스냅` = 간격·격자, 3D는 오른쪽 끌기 + WASD·QE로 날아다닌다.
- 에셋: `+ 새로 만들기`(씬·스크립트), 오른쪽 클릭으로 옮기기·지우기(씬의 참조도 고친다), 바깥 파일은 창에 끌어 놓으면 들어온다.
- 코드: 스크립트를 더블클릭하면 에디터 안 코드 편집기가 열린다 (Ctrl+S, Luau 문법 오류 표시). Play 중 Rust를 고쳤으면 툴바 `코드 반영`. 본격적인 편집은 오른쪽 클릭 → 외부 편집기로 열기 (기본 VS Code, 파일 → 환경 설정).
- 툴바 `모양` = 콜라이더·빛 범위·카메라 영역 선 (선택한 것만·모두·끄기), `월드`/`로컬`(X) = 기즈모 기준 축, Ctrl+P = 엔티티·에셋·동작 빠른 열기.
- 아래 패널 `문제` 탭 = 깨진 참조·값 오류 (누르면 그 엔티티로), `실행 중` 탭 = Play 중인 게임의 엔티티와 값 (고치면 게임에 바로, 씬 파일은 그대로).
- 저장하지 않은 씬은 60초마다 자동 저장되고, 에디터가 죽었다면 다음에 그 씬을 열 때 복구를 묻는다. 파일 → 배포 묶음 만들기 = `rengine package`.
- 로그 탭 아래 입력줄에 엔진 명령을 친다 (`world.query {"with": ["Player"]}`, Play 중에는 게임에서 실행). F1 = 단축키 목록.

## 4. 스크립트 (Luau)

`assets/scripts/spin.luau`
```lua
--!strict
local Spin = {}

function Spin.on_start(self: Entity)
    self.angle = 0 -- 컴포넌트가 아닌 이름 = 엔티티별 스크립트 상태
end

function Spin.on_update(self: Entity, dt: number)
    self.angle += dt
    local transform = self.Transform :: Transform
    -- z축 회전 쿼터니언: (0, 0, sin(a/2), cos(a/2))
    transform.rotation.z = math.sin(self.angle / 2)
    transform.rotation.w = math.cos(self.angle / 2)
end

function Spin.on_animation_event(self: Entity, name: string, clip: string)
    log.info("애니메이션 이벤트 " .. name)
end

return Spin
```

씬에서 `"Script": (source: (path: "scripts/spin.luau"))`. 저장하면 실행 중에 바로 다시 읽힌다.
쓸 수 있는 함수·타입은 `.engine/engine.d.luau` (게임을 `--export-schema .engine/schema.json`으로 한 번 실행하면 생김).
VS Code에서는 권장 확장(luau-lsp)을 설치하면 `.vscode/settings.json`이 이 파일을 타입 정의로 연결한다 — 작업 "Luau 타입·스키마 갱신"으로 다시 만든다.

## 5. 콘텐츠 빠른 참고

| 하고 싶은 것 | 방법 |
|---|---|
| 플립북 애니메이션 | 시트 `images/x.sheet.ron` (격자·클립) + `"SpriteAnimator": (sheet: (path: ..), clip: "walk")` |
| 애니메이션 상태 머신 | 시트에 `machine: (params, triggers, states, transitions)`, 게임은 `animator.set("speed", v)`·`animator.trigger("jump")` |
| 타일 레벨 | `"Tilemap": (tileset: .., legend: [(symbol: "#", frame: 3)], layers: [(collision: true, rows: ["#..#"])])` |
| 자동·애니메이션 타일 | 범례 `(symbol: "#", auto: [16개])`·`(symbol: "~", frames: [..], fps: 4.0)` |
| 이펙트 | `effects/x.particle.ron` + Rust `ParticleEmitter::once(..)` / Luau `particles.spawn(..)` |
| HUD·메뉴 | 씬 위젯 `UiNode`·`UiText`(`{Player:Player.coins}` 바인딩)·`UiButton`(명령 실행) |
| 패드 메뉴·글자 입력·스크롤 | `"UiButton": (.., focusable: true)`, `"UiTextInput": (placeholder: "이름")`, `"UiScroll": ()` |
| 설정 메뉴 (슬라이더·체크·목록) | `"UiSlider": (min: 0.0, max: 1.0, bind: "Settings:MySettings.volume")`, `"UiToggle": (bind: "..fullscreen")`, `"UiDropdown": (options: ["한국어", "English"], bind: "..language")`, 긴 글은 `"UiText": (.., wrap: true)` |
| 화면 흐름·저장 | `SceneFlow::load/add`, `GameState::set("play")`, `"Saved": ()` + `save.write` |
| 길찾기 | `"NavAgent": (target: Some((x: .., y: ..)))` (타일맵 충돌 층을 돌아감) |
| 카메라 따라가기·흔들림 | 카메라에 `"CameraFollow": (target: "Hero", deadzone: (x: 24.0, y: 16.0), bounds_min: .., bounds_max: ..)`, 흔들기 `CameraShake::add_trauma(0.5)` |
| 게임패드 | `ActionMap::default().bind("left", GamepadAxis::LeftStickX.negative())` + `actions.vector("left", "right", "down", "up")` |
| 플랫포머 캐릭터 | `"Collider": (shape: Capsule(half_height: 7.0, radius: 5.0))` + `"CharacterController2d": ()`, Rust `c.velocity.x = ..`·`c.jump(420.0)`, 한쪽 발판 `"Collider": (.., one_way: true)` |
| 플랫포머 손맛 | `CharacterController2d { step_height: 8.0, follow_slopes: true, .. }`, 점프 `c.request_jump(420.0)`(코요테 타임·점프 버퍼 자동), 키를 떼면 `c.cut_jump(0.5)`, 아래+점프 `c.drop_through(0.25)` |
| 씬 전환 페이드·로딩 화면·저장 버전 | `flow.change(SceneChange::to("scenes/level2.scene.ron").fade(0.5).background(Some("scenes/loading.scene.ron")))`, 옛 저장 고치기 `SaveVersion::new(2).migrate(1, \|doc\| { doc.rename_component("Hp", "Health"); Ok(()) })` |
| 여러 언어·게임 글꼴 | `assets/strings/en.strings.ron` 표 + UI 글자 `"{@title.start}"`, 언어 바꾸기 `Localization::set_locale("English")`·명령 `locale.set`, 글꼴 `UiText.font: Some((path: "fonts/title.ttf"))` |
| 2D 그림자·입체감·번짐 | 빛 `shadows: true` + `"LightOccluder2d": (size: ..)`, 노멀맵 `"SpriteNormalMap": (image: (path: "images/x_n.png"))`, 카메라에 `"Bloom2d": ()` |
| 다각형·관절·빠른 물체 | `Collider::polygon(&[..])`, `Joint2d::new("Other", JointKind::Revolute, a, b)`, `RigidBody { bullet: true, .. }` |
| 경사 타일·Aseprite | 범례 `shape: SlopeUp`, `rengine asset import-aseprite images/x.json` |
| 출시용 묶음 | `rengine package <게임> --ship --pak` (원격 제어 없음, 에셋 파일 하나), 창 아이콘은 `assets/icon.png` |
| 3D 캐릭터 애니메이션 | glTF 모델 엔티티에 `"Animator3d": (clip: "Idle", machine: (..))`, 손에 들기 `"BoneAttachment": (model: "Hero", bone: "ArmR")` |
| 3D 하늘·안개·스폿 라이트 | `"Sky3d": (image: Some((path: "images/sky.png")))`, `"Fog3d": (density: 0.01)`, `"SpotLight": (shadows: true)` |
| 3D 후처리·파티클·LOD | `"PostProcess3d": (bloom_intensity: 0.3, auto_exposure: true)`, `"ParticleEmitter3d": (effect: (path: "effects/fire.particle.ron"))`, `"Lod3d": (levels: [..], cull: 80.0)` |
| 지형 | `"Terrain": (size: (x: 128.0, y: 128.0), height: 20.0, heightmap: Some((path: "terrain/h.png")), layers: [..])`, 붓 명령 `terrain_raise`·`terrain_paint` |
| 3D 레벨 편집 | 에디터 3D 뷰: 모델을 끌어 놓으면 표면 위에, 지형 선택 후 B = 지형 붓 (Shift 낮추기·Ctrl 평평하게·Alt 칠하기) |
| 3D NPC 길찾기 | 장면에 `"NavMesh3d": (size: ..)` 영역, NPC에 `"NavAgent3d": ()` + 캐릭터 컨트롤러, `nav3d_move {"entity", "to"}` |
| 트윈 (연출) | `Tween::new(TweenTrack::to("Sprite.color.a", [0.0], 0.3))`, 씬 `"Tween": (tracks: [(path: "Transform.scale", to: [1.2], yoyo: true, repeat: -1)])`, Luau `tween.to(self, "Transform.angle", 360, 1.0)` |
| 피격 번쩍임·외곽선·사라지기·셰이더 | `"SpriteEffects": (flash: 1.0)`(트윈으로 `SpriteEffects.flash`를 1 → 0), `outline: 1.0`, `dissolve: 0.5`, 밤에도 빛나기 `emissive: true`, 창 안에만 보이기 `mask: Inside` + 창 엔티티에 `"SpriteMask": ()`, 셰이더 `"SpriteMaterial": (shader: (path: "shaders/pulse.wgsl"))` |
| 배경 음악·효과음 크기 따로 | `"AudioSource": (clip: (path: "audio/music.wav"), looping: true, spatial: false, bus: "music")`, 설정 슬라이더 `command: "audio.bus", args: "{\"name\": \"music\", \"db\": {value}}"`, 효과음 때 음악 줄이기 `buses.bus("music").duck = Some(Ducking::by("sfx", -6.0))` |
| 그리기 순서·보간·픽셀 퍼펙트 | `app.insert_resource(SortingLayers::default().with("actors", true, Some("foreground")))`, `"Sprite": (.., layer: "actors", order: 1)`, 고정 틱으로 움직이는 루트에 `Interpolate::default()`, `"Camera2d": (resolution: (x: 320.0, y: 180.0))` |
| 9-슬라이스·2D 조명 | `"Sprite": (.., slice: (left: 6.0, right: 6.0, top: 6.0, bottom: 6.0))`, `"Lighting2d": (ambient: ..)` + `"Light2d": (radius: 80.0)` |
| 물리 | `"Collider": (shape: Circle(radius: 6.0))`, `"RigidBody": (kind: Dynamic)` |

## 6. AI와 함께 만들기

게임을 `--remote 0`으로 띄우면 Claude Code 같은 AI가 MCP로 붙는다 (`.mcp.json`에 등록됨).
AI는 사람과 같은 명령을 쓴다: 멈추고(`time_pause`), 값을 보고 바꾸고(`entity_get`·`component_set`), 한 프레임씩 진행(`time_step`), 스크린숏 픽셀로 확인(`render_screenshot`).

## 7. 배포 묶음

```sh
cargo run -p engine_cli -- package mygame        # target/dist/mygame/ + mygame-windows.zip
```

- 릴리스 빌드 → 실행 파일 + `assets` + 안내문 → 묶은 게임을 헤드리스로 돌려 오류가 없는지 검사 → zip.
- 받은 사람은 zip을 풀고 실행 파일을 더블클릭하면 된다 (에셋은 실행 파일 옆에서 찾는다).
- 출시 빌드에서는 원격 제어(`remote`)·개발 도구(`devtools`) 기능을 빼는 것을 권한다.
- 묶음으로 실행하면 로그·크래시 리포트·저장 파일은 사용자 데이터 폴더(`%LOCALAPPDATA%/mygame/saved` 등)에 쓴다. 설치 폴더가 쓰기 금지여도 된다.
- 받은 사람의 컴퓨터에서 안 뜨면: `mygame --gpu dx12`(또는 `vulkan`, `software`)로 다른 그래픽 백엔드를 시도하고, `mygame --diagnose`가 만든 `saved/diagnose.txt`(운영체제·GPU·드라이버)를 받아 본다. 전체 화면은 `--fullscreen` 또는 Alt+Enter.

### 웹 (WebGPU)

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130        # Cargo.lock의 wasm-bindgen 판과 같게
cargo run -p engine_cli -- package lantern --web        # target/dist/lantern-web/
python -m http.server -d target/dist/lantern-web        # 브라우저로 http://127.0.0.1:8000
```

- 게임마다 웹 진입 크레이트 `<게임>_web`(cdylib)이 필요하다 — `examples/lantern_web`을 본뜬다 (`start(pak)`이 묶음을 `assets`에 붙이고 앱을 돈다).
- 브라우저는 WebGPU가 되는 최신 Chrome·Edge. 에셋은 `assets.pak` 하나를 내려받는다.
- 웹에서는 스레드가 없어 에셋·씬을 그 자리에서 읽고, 로그는 개발자 도구 콘솔로, 파일 로그·저장 파일은 쓰지 않는다. Luau 스크립트(`script` 기능)는 웹에서 쓸 수 없다.
