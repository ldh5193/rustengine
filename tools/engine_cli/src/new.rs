//! `rengine new <이름>`: 엔진 저장소 밖에 게임 프로젝트를 만든다 (코드·씬·스크립트·테스트·편집기 설정).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// 엔진 저장소 주소 (이 도구를 빌드한 작업 공간의 `repository`).
const ENGINE_GIT: &str = env!("CARGO_PKG_REPOSITORY");

/// 엔진 저장소의 `Cargo.lock`: 새 프로젝트가 엔진을 검사한 것과 같은 의존성 판으로 시작한다.
const ENGINE_LOCK: &str = include_str!("../../../Cargo.lock");

/// 엔진을 가져오는 곳.
enum EngineSource {
    /// git 저장소 (주소, 고정할 리비전).
    Git(String, Option<String>),
    /// 이 컴퓨터의 엔진 저장소 폴더.
    Path(PathBuf),
}

/// 만들기 설정.
pub struct NewOptions {
    name: String,
    dir: Option<PathBuf>,
    three_d: bool,
    engine: EngineSource,
}

impl NewOptions {
    /// `<이름> [--dir 폴더] [--3d] [--engine-path 엔진 저장소 | --engine-git 주소] [--engine-rev 리비전]`.
    ///
    /// # Errors
    /// 이름이 없거나 패키지 이름으로 쓸 수 없으면.
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut name = None;
        let mut dir = None;
        let mut three_d = false;
        let mut git = ENGINE_GIT.to_owned();
        let mut rev = None;
        let mut path = None;
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let mut value = |what: &str| {
                iter.next()
                    .cloned()
                    .with_context(|| format!("{arg} 뒤에 {what}"))
            };
            match arg.as_str() {
                "--dir" => dir = Some(PathBuf::from(value("폴더")?)),
                "--3d" => three_d = true,
                "--engine-path" => path = Some(PathBuf::from(value("엔진 저장소 폴더")?)),
                "--engine-git" => git = value("저장소 주소")?,
                "--engine-rev" => rev = Some(value("리비전")?),
                flag if flag.starts_with("--") => bail!("알 수 없는 옵션: {flag}"),
                other if name.is_none() => name = Some(other.to_owned()),
                other => bail!("이름은 하나만: {other}"),
            }
        }
        let name = name.context("프로젝트 이름이 필요합니다 (예: rengine new mygame)")?;
        let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !valid {
            bail!("이름은 영문 소문자로 시작하고 소문자·숫자·`_`·`-`만 씁니다: {name}");
        }
        let engine = match path {
            Some(path) => EngineSource::Path(path),
            None => EngineSource::Git(git, rev),
        };
        Ok(Self {
            name,
            dir,
            three_d,
            engine,
        })
    }
}

/// `Cargo.toml`에 적을 의존성 위치 (`path = ".."` 또는 `git = ".."`).
fn source_spec(engine: &EngineSource, krate: &str) -> Result<String> {
    Ok(match engine {
        EngineSource::Git(url, None) => format!("git = \"{url}\""),
        EngineSource::Git(url, Some(rev)) => format!("git = \"{url}\", rev = \"{rev}\""),
        EngineSource::Path(root) => {
            let dir = root.join("crates").join(krate);
            let dir = std::fs::canonicalize(&dir)
                .with_context(|| format!("엔진 크레이트가 없습니다: {}", dir.display()))?;
            let text = dir.to_string_lossy().replace('\\', "/");
            format!("path = \"{}\"", text.trim_start_matches("//?/"))
        }
    })
}

const FEATURES_2D: &str = r#""render", "gamepad", "remote", "devtools", "script", "physics", "anim", "flow", "tween", "audio""#;
const FEATURES_3D: &str = r#""render", "gamepad", "remote", "devtools", "script", "physics3d", "anim", "flow", "tween", "audio""#;

const CARGO_TOML: &str = r#"[package]
name = "{NAME}"
version = "0.1.0"
edition = "2024"
publish = false

# 다른 작업 공간 폴더 안에 두어도 독립 프로젝트로 빌드된다.
[workspace]

[dependencies]
anyhow = "1"
# 필요한 기능만 켠다: tilemap·particles·nav·ai·terrain·nav3d·net .. (엔진 docs/REFERENCE.md)
engine = { {ENGINE}, default-features = false, features = [{FEATURES}] }

[dev-dependencies]
engine_test = { {ENGINE_TEST} }

[features]
# 출시용 묶음 (`rengine package --ship`): 원격 제어·개발 도구 없음
ship = ["engine/ship"]

# 의존성(wgpu 등)은 최적화해서 개발 빌드에서도 프레임이 나오게 한다.
[profile.dev.package."*"]
opt-level = 2
"#;

const MAIN_RS: &str = r#"//! {NAME}: 실행 파일.

use engine::prelude::*;
use {CRATE}::GamePlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("{NAME}"))
        .add_plugins(GamePlugin);
    std::process::exit(app.run().code());
}
"#;

const LIB_HEAD: &str = r#"//! {NAME}: 게임 로직.

use engine::prelude::*;
use engine::scene::load_scene_file;

/// 시작 씬 (에셋 폴더 기준).
pub const START_SCENE: &str = "scenes/main.scene.ron";

/// 키보드·패드로 움직이는 주인공. `Reflect`라서 씬 파일·에디터·Luau·AI 명령에서 보인다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Player {
    /// 이동 속도 (월드 단위/초)
    pub speed: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self { speed: {SPEED} }
    }
}

fn load(world: &mut World) {
    let Some(path) = world.resource::<AssetServer>().map(|a| a.path(START_SCENE)) else {
        return;
    };
    if let Err(error) = load_scene_file(world, &path) {
        error!(%error, "씬 로드 실패");
        request_exit(world, AppExit::Error(3));
    }
}
"#;

const STEER_2D: &str = r#"
fn steer(time: Res<Time>, actions: Res<Actions>, mut players: Query<(&Player, &mut Transform)>) {
    let dir = actions.vector("left", "right", "down", "up");
    for (player, transform) in &mut players {
        let step = dir * player.speed * time.delta_secs();
        transform.translation += DVec3::new(f64::from(step.x), f64::from(step.y), 0.0);
    }
}
"#;

const STEER_3D: &str = r#"
fn steer(time: Res<Time>, actions: Res<Actions>, mut players: Query<(&Player, &mut Transform)>) {
    let dir = actions.vector("left", "right", "down", "up");
    for (player, transform) in &mut players {
        let step = dir * player.speed * time.delta_secs();
        transform.translation += DVec3::new(f64::from(step.x), 0.0, f64::from(-step.y));
    }
}
"#;

const LIB_TAIL: &str = r#"
/// 게임 기능: 컴포넌트·입력·시스템을 등록한다.
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Player>()
            .insert_resource(
                ActionMap::default()
                    .bind("left", KeyCode::A)
                    .bind("right", KeyCode::D)
                    .bind("up", KeyCode::W)
                    .bind("down", KeyCode::S)
                    .bind("left", GamepadAxis::LeftStickX.negative())
                    .bind("right", GamepadAxis::LeftStickX.positive())
                    .bind("down", GamepadAxis::LeftStickY.negative())
                    .bind("up", GamepadAxis::LeftStickY.positive()),
            )
            .add_startup_system(load)
            .add_systems(Stage::Update, steer);
    }
}
"#;

const TEST_RS: &str = r#"//! 시나리오 테스트: 실제 씬을 헤드리스로 돌려 결과를 확인한다.

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::TestApp;
use {CRATE}::GamePlugin;

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    TestApp::with_args(
        AppArgs {
            assets,
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(GamePlugin);
        },
    )
}

#[test]
fn player_moves_right_while_d_is_held() {
    let mut app = game();
    app.step(1);
    let start = app.get::<Transform>("Player").translation.x;
    app.hold(KeyCode::D).step(30);
    let moved = app.get::<Transform>("Player").translation.x - start;
    assert!(moved > {MOVED}, "오른쪽으로 {moved} 이동");
}

#[test]
fn bob_script_moves_the_gem() {
    let mut app = game();
    app.step(1);
    let before = app.get::<Transform>("Gem").translation.y;
    app.step(20);
    let after = app.get::<Transform>("Gem").translation.y;
    assert!((after - before).abs() > {BOBBED}, "스크립트가 Gem을 {before} → {after}로 움직인다");
}
"#;

const SCENE_2D: &str = r#"// 시작 씬. 위치 단위 = 월드 단위 (카메라 zoom 3 → 1단위가 화면 3픽셀), y는 위가 +, z가 클수록 앞.
(
    format: 1,
    entities: {
        "camera": (
            components: {
                "Camera2d": (zoom: 3.0),
                "Name": ("Camera"),
                "Transform": (),
            },
        ),
        "player": (
            components: {
                "Name": ("Player"),
                "Player": (),
                "Sprite": (color: (r: 0.3, g: 0.8, b: 1.0, a: 1.0), size: (x: 16.0, y: 16.0)),
                "Transform": (translation: (x: 0.0, y: -30.0, z: 1.0)),
            },
        ),
        "gem": (
            components: {
                "Name": ("Gem"),
                "Script": (source: (uid: "{SCRIPT_UID}", path: "scripts/bob.luau")),
                "Sprite": (color: (r: 1.0, g: 0.8, b: 0.2, a: 1.0), size: (x: 10.0, y: 10.0)),
                "Transform": (translation: (x: 0.0, y: 30.0)),
            },
        ),
    },
)
"#;

const SCENE_3D: &str = r#"// 시작 씬. 단위 = m, y가 위, 카메라는 -z를 본다.
(
    format: 1,
    entities: {
        "camera": (
            components: {
                "Camera3d": (exposure_ev100: 10.7),
                "Name": ("Camera"),
                "Transform": (translation: (x: 0.0, y: 4.0, z: 8.0), rotation: (x: -0.2298, y: 0.0, z: 0.0, w: 0.9732)),
            },
        ),
        "sun": (
            components: {
                "DirectionalLight": (),
                "Name": ("Sun"),
                "Transform": (translation: (x: -7.0, y: 8.0, z: 2.0), rotation: (x: -0.32279044, y: -0.550778, z: -0.24348131, w: 0.7301828)),
            },
        ),
        "sky": (
            components: {
                "AmbientLight": (color: (r: 0.55, g: 0.7), brightness: 150.0),
                "Name": ("Sky"),
                "Sky3d": (),
            },
        ),
        "floor": (
            components: {
                "Material3d": (base_color: (r: 0.45, g: 0.45, b: 0.45), roughness: 0.9),
                "Mesh3d": (source: Plane(size: 20.0)),
                "Name": ("Floor"),
                "Transform": (),
            },
        ),
        "player": (
            components: {
                "Material3d": (base_color: (r: 0.2, g: 0.35, b: 0.8)),
                "Mesh3d": (),
                "Name": ("Player"),
                "Player": (),
                "Transform": (translation: (x: 0.0, y: 0.5, z: 0.0)),
            },
        ),
        "gem": (
            components: {
                "Material3d": (base_color: (r: 1.0, g: 0.8, b: 0.2)),
                "Mesh3d": (source: Sphere(radius: 0.35, segments: 24)),
                "Name": ("Gem"),
                "Script": (source: (uid: "{SCRIPT_UID}", path: "scripts/bob.luau")),
                "Transform": (translation: (x: 2.0, y: 1.2, z: 0.0)),
            },
        ),
    },
)
"#;

const BOB_LUAU: &str = r"--!strict
-- 위아래로 떠다닌다. 실행 중에 이 파일을 고쳐 저장하면 바로 다시 읽힌다 (self.* 상태는 유지).

local Bob = {}

function Bob.on_start(self: Entity)
	self.time = 0
	self.base = (self.Transform :: Transform).translation.y
end

function Bob.on_update(self: Entity, dt: number)
	self.time += dt
	local t = (self.Transform :: Transform).translation
	t.y = self.base + math.sin(self.time * 3) * {HEIGHT}
end

return Bob
";

const GITIGNORE: &str = "target/\nsaved/\n.engine/\n.cache/\n";

const GITATTRIBUTES: &str =
    "* text=auto eol=lf\n*.png binary\n*.jpg binary\n*.ogg binary\n*.wav binary\n*.glb binary\n";

const EDITORCONFIG: &str =
    "root = true\n\n[*]\ncharset = utf-8\nend_of_line = lf\ninsert_final_newline = true\n";

/// 엔진과 같은 툴체인 (빌드 결과와 설치된 툴체인을 함께 쓴다).
const TOOLCHAIN: &str = include_str!("../../../rust-toolchain.toml");

const MCP_JSON: &str = r#"{
  "mcpServers": {
    "rustengine": {
      "command": "rengine-mcp",
      "args": []
    }
  }
}
"#;

const VSCODE_MCP: &str = r#"{
  "servers": {
    "rustengine": {
      "type": "stdio",
      "command": "rengine-mcp",
      "args": []
    }
  }
}
"#;

const VSCODE_SETTINGS: &str = r#"{
  "files.eol": "\n",
  "files.encoding": "utf8",
  "files.insertFinalNewline": true,
  "rust-analyzer.check.command": "clippy",
  "luau-lsp.platform.type": "standard",
  "luau-lsp.sourcemap.enabled": false,
  "luau-lsp.types.definitionFiles": [".engine/engine.d.luau"]
}
"#;

const VSCODE_EXTENSIONS: &str = r#"{
  "recommendations": [
    "rust-lang.rust-analyzer",
    "JohnnyMorganz.luau-lsp",
    "tamasfe.even-better-toml",
    "vadimcn.vscode-lldb"
  ]
}
"#;

const VSCODE_TASKS: &str = r#"{
  "version": "2.0.0",
  "tasks": [
    { "label": "게임 실행", "type": "shell", "command": "cargo run", "group": { "kind": "build", "isDefault": true }, "problemMatcher": ["$rustc"] },
    { "label": "게임 실행 (AI 원격 제어)", "type": "shell", "command": "cargo run -- --remote 0", "problemMatcher": ["$rustc"] },
    { "label": "라이브 코딩 (저장하면 다시 빌드, 월드 유지)", "type": "shell", "command": "rengine live", "isBackground": true, "problemMatcher": ["$rustc"] },
    { "label": "에디터", "type": "shell", "command": "rengine-editor", "isBackground": true, "problemMatcher": [] },
    { "label": "Luau 타입·스키마 갱신", "type": "shell", "command": "cargo run -- --headless --frames 1 --export-schema .engine/schema.json", "problemMatcher": ["$rustc"] },
    { "label": "에셋 검사", "type": "shell", "command": "rengine asset check assets", "problemMatcher": [] },
    { "label": "테스트", "type": "shell", "command": "cargo test", "group": "test", "problemMatcher": ["$rustc"] },
    { "label": "배포 묶음", "type": "shell", "command": "rengine package", "problemMatcher": ["$rustc"] }
  ]
}
"#;

const VSCODE_LAUNCH: &str = r#"{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "게임 디버그",
      "type": "lldb",
      "request": "launch",
      "cargo": { "args": ["build", "--bin={NAME}"] },
      "args": [],
      "cwd": "${workspaceFolder}"
    }
  ]
}
"#;

const AGENTS_MD: &str = r#"# AGENTS.md — {NAME} 작업 규칙 (사람·AI 에이전트 공용)

rustengine으로 만드는 게임. 엔진 기능·씬 형식·명령은 엔진 저장소의 `docs/REFERENCE.md`와 `docs/guide/README.md`에 있다.

## 구조

```
src/lib.rs      게임 로직 (GamePlugin: 컴포넌트·시스템·명령 등록)
src/main.rs     실행 파일
tests/          시나리오 테스트 (engine_test::TestApp, 헤드리스)
assets/         씬(.scene.ron)·프리팹·스크립트(.luau)·이미지·소리 — 소스 옆 .meta(UID)도 함께 커밋
```

## 자주 쓰는 명령

| 하는 일 | 명령 |
|---|---|
| 실행 (창) | `cargo run` |
| 헤드리스 + 원격 제어 + GPU | `cargo run -- --headless --offscreen --remote 0` |
| 테스트 | `cargo test` |
| 에디터 | `rengine-editor` (씬 지정: `--scene scenes/main.scene.ron`) |
| 에셋·씬 검사 | `rengine asset check assets` |
| 라이브 코딩 | `rengine live` (Rust 저장 → 빌드 → 월드 유지한 채 재시작) |
| Luau 타입·스키마 갱신 | `cargo run -- --headless --frames 1 --export-schema .engine/schema.json` |
| 배포 묶음 | `rengine package` (`--ship --pak`) |

도구 설치 (엔진 저장소에서): `cargo xtask install` — `rengine`·`rengine-editor`·`rengine-mcp`.

## 규칙

1. 커밋 전에 `cargo fmt`, `cargo clippy --all-targets`, `cargo test`, `rengine asset check assets`.
2. 새 컴포넌트는 `#[derive(Component, Reflect, Default)]` + `app.register_component::<T>()`, 새 명령은 `impl Command` + `app.register_command::<T>()`.
3. 씬에 에셋 참조를 적을 때는 `(uid: "...", path: "...")` — UID는 소스 옆 `.meta`에 있다.
4. Luau 스크립트(`assets/scripts/*.luau`)는 저장하면 실행 중인 게임에 바로 반영된다. Rust는 `rengine live`.
5. 모든 텍스트 파일은 BOM 없는 UTF-8, 줄 끝 LF.

## AI 에이전트가 게임을 다루는 법

1. 게임을 `--remote 0`으로 띄우면 MCP(`rengine-mcp`, `.mcp.json`에 등록됨)로 붙는다. 주소는 `.engine/remote.json`.
2. 명령으로 조작하고 명령으로 확인한다: `world_query`·`entity_get`·`render_screenshot`·`stats_*`. 목록은 `cmd_list`, 인자는 `cmd_describe`.
3. 값을 바꾸기 전에 `time_pause`, 진행은 `time_step {"frames": N}`.
4. 입력은 합성 입력(`input_key {"key": "Space"}`)으로. 사용자의 실제 마우스·키보드는 쓰지 않는다.
5. 확인은 숫자로 (테스트·스크린숏 픽셀·통계). 확인하지 못한 것은 확인하지 못했다고 보고한다.
"#;

const README_MD: &str = r"# {NAME}

rustengine으로 만든 게임.

```sh
cargo run                 # 실행 (WASD로 이동)
cargo test                # 시나리오 테스트
rengine-editor            # 에디터
rengine live              # 라이브 코딩
rengine package           # 배포 묶음 (target/dist)
```

작업 규칙과 명령은 `AGENTS.md`.
";

fn write(root: &Path, path: &str, text: &str) -> Result<()> {
    let file = root.join(path);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, text).with_context(|| format!("{} 쓰기", file.display()))
}

/// 프로젝트를 만든다. 성공하면 `true`.
///
/// # Errors
/// 폴더가 이미 차 있거나 파일을 쓰지 못하면.
pub fn run(options: &NewOptions) -> Result<bool> {
    let name = &options.name;
    let root = options
        .dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(name.as_str()));
    if root.exists() && std::fs::read_dir(&root)?.next().is_some() {
        bail!("{}가 이미 있고 비어 있지 않습니다", root.display());
    }
    let krate = name.replace('-', "_");
    let three_d = options.three_d;
    let fill = |text: &str| text.replace("{NAME}", name).replace("{CRATE}", &krate);

    let cargo = fill(CARGO_TOML)
        .replace("{ENGINE}", &source_spec(&options.engine, "engine")?)
        .replace(
            "{ENGINE_TEST}",
            &source_spec(&options.engine, "engine_test")?,
        )
        .replace(
            "{FEATURES}",
            if three_d { FEATURES_3D } else { FEATURES_2D },
        );
    write(&root, "Cargo.toml", &cargo)?;
    write(&root, "Cargo.lock", ENGINE_LOCK)?;
    let lib = [
        LIB_HEAD,
        if three_d { STEER_3D } else { STEER_2D },
        LIB_TAIL,
    ]
    .concat();
    let speed = if three_d { "4.0" } else { "90.0" };
    write(&root, "src/lib.rs", &fill(&lib).replace("{SPEED}", speed))?;
    write(&root, "src/main.rs", &fill(MAIN_RS))?;
    let (moved, bobbed) = if three_d {
        ("1.0", "0.05")
    } else {
        ("30.0", "1.0")
    };
    let test = fill(TEST_RS)
        .replace("{MOVED}", moved)
        .replace("{BOBBED}", bobbed);
    write(&root, "tests/scenario.rs", &test)?;

    let height = if three_d { "0.4" } else { "8" };
    write(
        &root,
        "assets/scripts/bob.luau",
        &BOB_LUAU.replace("{HEIGHT}", height),
    )?;
    let assets = root.join("assets");
    let index = engine_asset::AssetIndex::scan(&assets, true).map_err(anyhow::Error::msg)?;
    let uid = index
        .by_path("scripts/bob.luau")
        .map(|e| e.uid.clone())
        .context("스크립트 UID를 만들지 못했습니다")?;
    let scene = if three_d { SCENE_3D } else { SCENE_2D };
    write(
        &root,
        "assets/scenes/main.scene.ron",
        &scene.replace("{SCRIPT_UID}", &uid),
    )?;

    write(&root, ".gitignore", GITIGNORE)?;
    write(&root, ".gitattributes", GITATTRIBUTES)?;
    write(&root, ".editorconfig", EDITORCONFIG)?;
    write(&root, "rust-toolchain.toml", TOOLCHAIN)?;
    write(&root, "AGENTS.md", &fill(AGENTS_MD))?;
    write(&root, "CLAUDE.md", "@AGENTS.md\n")?;
    write(&root, "README.md", &fill(README_MD))?;
    write(&root, ".mcp.json", MCP_JSON)?;
    write(&root, ".vscode/mcp.json", VSCODE_MCP)?;
    write(&root, ".vscode/settings.json", VSCODE_SETTINGS)?;
    write(&root, ".vscode/extensions.json", VSCODE_EXTENSIONS)?;
    write(&root, ".vscode/tasks.json", VSCODE_TASKS)?;
    write(&root, ".vscode/launch.json", &fill(VSCODE_LAUNCH))?;

    println!("{name}: 프로젝트를 만들었습니다 → {}", root.display());
    println!("  cd {} && cargo run", root.display());
    Ok(true)
}
