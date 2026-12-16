//! 프로젝트: 에셋 폴더, 편집할 게임, 게임 스키마 받기.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

use engine_ecs::World;
use engine_scene::TypeRegistry;

use crate::EditorState;
use crate::schema::{EditorSchema, empty_schema, engine_schema};

/// 프로젝트 설정 리소스.
#[derive(Debug, Clone)]
pub struct Project {
    /// 작업 폴더 (프로젝트 루트).
    pub root: PathBuf,
    /// 에셋 폴더.
    pub assets: PathBuf,
    /// cargo 작업 공간 (게임 패키지·빌드 폴더를 찾는다). cargo 프로젝트 밖이면 없음.
    pub cargo: Option<engine_project::CargoProject>,
    /// 편집할 게임 패키지 (`cargo -p` 이름). 없으면 엔진 컴포넌트만.
    pub game: Option<String>,
    /// 스키마 파일을 직접 줄 때.
    pub schema: Option<PathBuf>,
    /// 게임을 돌려 스키마를 갱신할지.
    pub refresh_schema: SchemaRefresh,
}

/// 게임 스키마 갱신 규칙.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaRefresh {
    /// 받아 둔 스키마보다 게임·엔진 소스가 새로울 때만 (기본).
    Auto,
    /// 시작할 때마다.
    Always,
    /// 하지 않음.
    Never,
}

impl Project {
    /// 게임 스키마를 받아 둘 곳.
    #[must_use]
    pub fn schema_path(&self) -> Option<PathBuf> {
        if let Some(p) = &self.schema {
            return Some(p.clone());
        }
        let game = self.game.as_ref()?;
        Some(self.editor_dir().join(format!("{game}.schema.json")))
    }

    /// 빌드된 게임 실행 파일 (개발 빌드).
    #[must_use]
    pub fn game_exe(&self) -> Option<PathBuf> {
        let game = self.game.as_ref()?;
        Some(match &self.cargo {
            Some(cargo) => {
                let bin = cargo
                    .package(game)
                    .and_then(|p| p.bins.first())
                    .unwrap_or(game);
                cargo.exe(bin, "debug")
            }
            None => self
                .root
                .join("target")
                .join("debug")
                .join(format!("{game}{}", std::env::consts::EXE_SUFFIX)),
        })
    }

    /// 게임과 그것이 경로로 의존하는 패키지의 소스 파일 (`src` 아래 `.rs`와 `Cargo.toml`).
    fn game_sources(&self) -> Option<Vec<PathBuf>> {
        let cargo = self.cargo.as_ref()?;
        let game = self.game.as_ref()?;
        cargo.package(game)?;
        let mut files = vec![cargo.root.join("Cargo.lock")];
        for dir in cargo.source_dirs(game) {
            files.push(dir.join("Cargo.toml"));
            files.extend(
                engine_platform::fs::list_files(&dir.join("src"))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|e| e == "rs")),
            );
        }
        Some(files)
    }

    /// 에디터 작업 파일 폴더 (`.engine/editor`).
    #[must_use]
    pub fn editor_dir(&self) -> PathBuf {
        self.root.join(".engine").join("editor")
    }
}

/// 경로를 푼다: 있는 파일이면 그대로, 아니면 에셋 폴더 기준.
#[must_use]
pub fn resolve(assets: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() || engine_platform::fs::exists(path) {
        return path.to_path_buf();
    }
    assets.join(path)
}

/// 백그라운드 스키마 갱신 결과 (스레드 → 에디터).
struct SchemaJob(Mutex<Receiver<Result<String, String>>>);

/// 시작: 엔진 스키마 + 받아 둔 게임 스키마를 읽고, 게임이 있으면 갱신을 시작한다.
pub fn load_schema(world: &mut World) {
    let Some(project) = world.resource::<Project>().cloned() else {
        return;
    };
    let engine = world
        .resource::<TypeRegistry>()
        .map_or_else(empty_schema, engine_schema);
    let mut schema = EditorSchema::new(engine.clone(), "엔진 컴포넌트");
    let mut lines = Vec::new();
    if let Some(path) = project.schema_path()
        && let Ok(text) = engine_platform::fs::read_text(&path)
    {
        match EditorSchema::parse(&text, path.display().to_string()) {
            Ok(mut game) => {
                game.merge(&engine);
                schema = game;
                lines.push(format!(
                    "스키마: {} (컴포넌트 {}개)",
                    path.display(),
                    schema.schema.components.len()
                ));
            }
            Err(e) => lines.push(format!("스키마 읽기 실패 {}: {e}", path.display())),
        }
    }
    world.insert_resource(schema);
    let fresh = project.refresh_schema == SchemaRefresh::Auto
        && project
            .schema_path()
            .is_some_and(|p| schema_is_fresh(&project, &p));
    if fresh {
        lines.push(
            "게임 스키마 최신: 게임·엔진 소스가 그 뒤로 바뀌지 않아 갱신 생략 (--schema-refresh로 강제)"
                .to_owned(),
        );
    }
    if project.refresh_schema != SchemaRefresh::Never
        && !fresh
        && project.schema.is_none()
        && let (Some(game), Some(path)) = (project.game.clone(), project.schema_path())
    {
        let (sender, receiver) = channel();
        let root = project.root.clone();
        let logs = project.editor_dir().join("logs");
        let spawned = engine_platform::thread::spawn_named("editor-schema", move || {
            let result = export_schema(&root, &game, &path, &logs);
            let _ = sender.send(result);
        });
        match spawned {
            Ok(()) => {
                world.insert_resource(SchemaJob(Mutex::new(receiver)));
                lines.push("게임 스키마 갱신 중 (빌드 포함)…".to_owned());
            }
            Err(e) => lines.push(format!("스키마 갱신 스레드 실패: {e}")),
        }
    }
    if let Some(state) = world.resource_mut::<EditorState>() {
        for line in lines {
            state.log(line);
        }
    }
}

/// 받아 둔 스키마가 게임·엔진 소스와 `Cargo.lock`보다 새로운지.
fn schema_is_fresh(project: &Project, schema: &Path) -> bool {
    let Some((_, written)) = engine_platform::fs::stamp(schema) else {
        return false;
    };
    let Some(sources) = project.game_sources() else {
        return false;
    };
    sources
        .iter()
        .all(|p| engine_platform::fs::stamp(p).is_none_or(|(_, t)| t <= written))
}

/// 게임을 한 프레임 돌려 스키마를 내보낸다.
fn export_schema(root: &Path, game: &str, out: &Path, logs: &Path) -> Result<String, String> {
    let output = std::process::Command::new("cargo")
        .args(["run", "-q", "-p", game, "--", "--headless", "--frames", "1"])
        .arg("--export-schema")
        .arg(out)
        .arg("--log-dir")
        .arg(logs)
        .arg("--journal-dir")
        .arg(logs)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cargo 실행 실패: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(6).collect();
        return Err(format!(
            "`{game}` 실행 실패 ({}): {}",
            output.status,
            tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
        ));
    }
    engine_platform::fs::read_text(out).map_err(|e| format!("{}: {e}", out.display()))
}

/// 스키마 갱신이 끝났으면 반영한다 (`Update`).
pub fn poll_schema(world: &mut World) {
    let result = {
        let Some(job) = world.resource::<SchemaJob>() else {
            return;
        };
        let receiver = job
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match receiver.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("스키마 스레드가 끝났습니다".to_owned())
            }
        }
    };
    world.remove_resource::<SchemaJob>();
    let source = world
        .resource::<Project>()
        .and_then(Project::schema_path)
        .map_or_default(|p| p.display().to_string());
    let engine = world
        .resource::<TypeRegistry>()
        .map_or_else(empty_schema, engine_schema);
    let line = match result.and_then(|text| EditorSchema::parse(&text, source.clone())) {
        Ok(mut schema) => {
            schema.merge(&engine);
            let line = format!(
                "게임 스키마 갱신: {source} (컴포넌트 {}개)",
                schema.schema.components.len()
            );
            world.insert_resource(schema);
            line
        }
        Err(e) => format!("게임 스키마 갱신 실패: {e}"),
    };
    if let Some(state) = world.resource_mut::<EditorState>() {
        state.log(line);
    }
}

fn settings_path(world: &World) -> Option<PathBuf> {
    world
        .resource::<Project>()
        .map(|p| p.editor_dir().join("settings.json"))
}

/// 시작할 때 설정을 읽는다 (없거나 깨졌으면 빈 설정).
pub fn load_settings(world: &mut World) {
    let Some(path) = settings_path(world) else {
        return;
    };
    let settings = engine_platform::fs::read_text(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_default();
    let recent: Vec<String> = settings["recent"].as_array().map_or_default(|a| {
        a.iter()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect()
    });
    let mut layout = crate::PanelLayout::default();
    #[expect(clippy::cast_possible_truncation, reason = "패널 크기 (포인트)")]
    let size = |name: &str, fallback: f32| {
        settings["layout"][name]
            .as_f64()
            .map_or(fallback, |v| (v as f32).clamp(80.0, 2000.0))
    };
    layout.left = size("left", layout.left);
    layout.right = size("right", layout.right);
    layout.bottom = size("bottom", layout.bottom);
    let number = |section: &str, name: &str| settings[section][name].as_f64();
    let mut snap = crate::viewport::Snap::default();
    snap.always = settings["snap"]["always"].as_bool().unwrap_or(snap.always);
    snap.grid = settings["snap"]["grid"].as_bool().unwrap_or(snap.grid);
    snap.move_2d = number("snap", "move_2d").unwrap_or(snap.move_2d);
    snap.move_3d = number("snap", "move_3d").unwrap_or(snap.move_3d);
    snap.angle = number("snap", "angle").unwrap_or(snap.angle);
    #[expect(clippy::cast_possible_truncation, reason = "크기 간격·배율은 f32")]
    let small = |section: &str, name: &str, fallback: f32| {
        number(section, name).map_or(fallback, |v| v as f32)
    };
    snap.scale = small("snap", "scale", snap.scale);
    let mut prefs = crate::Settings::default();
    if let Some(command) = settings["external_editor"].as_str() {
        command.clone_into(&mut prefs.external_editor);
    }
    prefs.ui_scale = small("ui", "scale", prefs.ui_scale).clamp(0.5, 3.0);
    prefs.autosave_secs = small("autosave", "secs", prefs.autosave_secs).clamp(0.0, 3600.0);
    let helpers = settings["view"]["helpers"]
        .as_str()
        .and_then(crate::viewport::HelperMode::parse)
        .unwrap_or_default();
    if let Some(state) = world.resource_mut::<EditorState>() {
        state.recent = recent;
        state.layout = layout;
        state.snap = snap;
        state.settings = prefs;
        state.helpers = helpers;
    }
}

/// 설정 파일을 쓴다 (최근 파일·패널 크기). 실패는 무시한다.
pub fn write_settings(world: &mut World) {
    let Some(file) = settings_path(world) else {
        return;
    };
    let Some(state) = world.resource_mut::<EditorState>() else {
        return;
    };
    state.layout_dirty = false;
    let settings = serde_json::json!({
        "recent": state.recent,
        "layout": {
            "left": state.layout.left,
            "right": state.layout.right,
            "bottom": state.layout.bottom,
        },
        "snap": {
            "always": state.snap.always,
            "grid": state.snap.grid,
            "move_2d": state.snap.move_2d,
            "move_3d": state.snap.move_3d,
            "angle": state.snap.angle,
            "scale": state.snap.scale,
        },
        "external_editor": state.settings.external_editor,
        "ui": { "scale": state.settings.ui_scale },
        "autosave": { "secs": state.settings.autosave_secs },
        "view": { "helpers": state.helpers.name() },
    });
    if let Ok(text) = serde_json::to_string_pretty(&settings) {
        let _ = engine_platform::fs::write_output_file(&file, text.as_bytes());
    }
}

/// 최근 파일 맨 앞에 넣고 설정을 쓴다.
pub fn remember(world: &mut World, path: &Path) {
    let Some(assets) = world.resource::<Project>().map(|p| p.assets.clone()) else {
        return;
    };
    let shown = path.strip_prefix(&assets).map_or_else(
        |_| path.display().to_string(),
        |r| r.to_string_lossy().replace('\\', "/"),
    );
    let Some(state) = world.resource_mut::<EditorState>() else {
        return;
    };
    state.recent.retain(|p| *p != shown);
    state.recent.insert(0, shown);
    state.recent.truncate(10);
    write_settings(world);
}

/// 에셋 폴더의 씬 파일 목록을 다시 읽는다.
pub fn scan_scenes(world: &mut World) {
    let Some(assets) = world.resource::<Project>().map(|p| p.assets.clone()) else {
        return;
    };
    let scenes: Vec<String> = engine_platform::fs::list_files(&assets)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            let name = p.to_string_lossy();
            name.ends_with(".scene.ron") || name.ends_with(engine_scene::prefab::PREFAB_SUFFIX)
        })
        .filter_map(|p| {
            p.strip_prefix(&assets)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    if let Some(state) = world.resource_mut::<EditorState>() {
        state.scenes = scenes;
    }
}
