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
    pub refresh_schema: bool,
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
    if project.refresh_schema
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

/// 에셋 폴더의 씬 파일 목록을 다시 읽는다.
pub fn scan_scenes(world: &mut World) {
    let Some(assets) = world.resource::<Project>().map(|p| p.assets.clone()) else {
        return;
    };
    let scenes: Vec<String> = engine_platform::fs::list_files(&assets)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(".scene.ron"))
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
