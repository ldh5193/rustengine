//! 프로젝트: 에셋 폴더, 편집할 게임, 게임 스키마 가져오기.
//!
//! 스키마는 게임을 `--headless --frames 1 --export-schema`로 한 번 돌려 받는다 (백그라운드, 처음 한 번 빌드 포함).
//! 그동안은 지난번에 받아 둔 파일과 엔진 컴포넌트만으로 편집한다.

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
    /// 작업 폴더 (저장소 루트).
    pub root: PathBuf,
    /// 에셋 폴더.
    pub assets: PathBuf,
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
    /// 받아 둔 스키마보다 게임·엔진 소스(`.rs`·`.toml`, `Cargo.lock`)가 새로울 때만 (기본).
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

/// 게임 패키지 폴더 (`examples/<게임>`, `tools/<게임>`, `crates/<게임>` 중 이름이 맞는 것).
fn package_dir(root: &Path, game: &str) -> Option<PathBuf> {
    ["examples", "tools", "crates"].iter().find_map(|group| {
        let dir = root.join(group).join(game);
        let manifest = engine_platform::fs::read_text(&dir.join("Cargo.toml")).ok()?;
        manifest
            .lines()
            .any(|l| l.replace(' ', "") == format!("name=\"{game}\""))
            .then_some(dir)
    })
}

/// 받아 둔 스키마가 게임·엔진 소스보다 새로운지 (그러면 게임을 다시 돌려도 같은 스키마가 나온다).
/// 컴포넌트는 게임 크레이트와 엔진 크레이트(`crates/`)에서만 등록되므로 그 둘과 `Cargo.lock`만 본다.
fn schema_is_fresh(project: &Project, schema: &Path) -> bool {
    let Some((_, written)) = engine_platform::fs::stamp(schema) else {
        return false;
    };
    let Some(dir) = project
        .game
        .as_ref()
        .and_then(|g| package_dir(&project.root, g))
    else {
        return false;
    };
    let mut sources = vec![project.root.join("Cargo.lock")];
    for folder in [dir, project.root.join("crates")] {
        sources.extend(
            engine_platform::fs::list_files(&folder)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "rs" || e == "toml")),
        );
    }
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
    // 에디터 설정 파일 `{"recent": [..], "layout": {"left": .., "right": .., "bottom": ..}}` (최근 것이 앞)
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
    if let Some(state) = world.resource_mut::<EditorState>() {
        state.recent = recent;
        state.layout = layout;
    }
}

/// 설정 파일을 쓴다 (최근 파일·패널 크기). 실패는 편집을 막지 않는다 (다음 실행 때 기본값).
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
    });
    if let Ok(text) = serde_json::to_string_pretty(&settings) {
        let _ = engine_platform::fs::write_output_file(&file, text.as_bytes());
    }
}

/// 최근 파일 맨 앞에 넣고 설정을 쓴다 (에셋 폴더 안이면 에셋 폴더 기준 경로로).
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
