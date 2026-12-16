//! 자동 저장: 저장하지 않은 씬을 주기적으로 `.engine/editor/autosave/`에 써 두고, 다음에 그 씬을 열 때 복구를 묻는다.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use engine_ecs::World;
use engine_scene::SceneDoc;

use crate::doc::{EditorDoc, History};
use crate::project::Project;
use crate::{Dialog, EditorState};

/// 자동 저장 상태.
#[derive(Debug, Default)]
pub struct Autosave {
    /// 마지막으로 쓴 사본과 그때의 문서 `revision`.
    written: Option<(PathBuf, u64)>,
    /// 마지막으로 쓴 때.
    last: Option<Instant>,
    /// 복구를 물어야 하는 사본 (씬을 열 때 찾은 것).
    pub pending: Option<PathBuf>,
}

/// 문서 경로에 맞는 사본 경로 (새 씬은 `untitled`).
#[must_use]
pub fn file_for(project: &Project, doc_path: Option<&Path>) -> PathBuf {
    let name = doc_path.map_or_else(
        || "untitled".to_owned(),
        |p| {
            p.strip_prefix(&project.assets)
                .unwrap_or(p)
                .to_string_lossy()
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '.' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        },
    );
    project
        .editor_dir()
        .join("autosave")
        .join(format!("{name}.autosave"))
}

fn current_file(world: &World) -> Option<PathBuf> {
    let project = world.resource::<Project>()?;
    let doc = world.resource::<EditorDoc>()?;
    Some(file_for(project, doc.path.as_deref()))
}

fn log(world: &mut World, line: String) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

/// 지금 문서를 사본으로 쓴다 (바뀐 게 없으면 쓰지 않는다). 쓴 경로를 돌려준다.
pub fn write_now(world: &mut World) -> Option<PathBuf> {
    let file = current_file(world)?;
    let doc = world.resource::<EditorDoc>()?;
    if !doc.dirty() {
        return None;
    }
    let (text, revision) = (doc.to_text(), doc.revision);
    match engine_platform::fs::write_output_file(&file, text.as_bytes()) {
        Ok(()) => {
            if let Some(auto) = world.resource_mut::<Autosave>() {
                auto.written = Some((file.clone(), revision));
                auto.last = Some(Instant::now());
            }
            Some(file)
        }
        Err(e) => {
            log(world, format!("자동 저장 실패 {}: {e}", file.display()));
            None
        }
    }
}

/// 간격이 지났으면 사본을 쓰고, 문서가 저장됐거나 다른 문서로 바뀌었으면 사본을 지운다 (`Update`).
pub fn tick(world: &mut World) {
    let Some(file) = current_file(world) else {
        return;
    };
    let (dirty, revision) = world
        .resource::<EditorDoc>()
        .map_or((false, 0), |d| (d.dirty(), d.revision));
    let interval = world
        .resource::<EditorState>()
        .map_or(0.0, |s| s.settings.autosave_secs);
    let Some(auto) = world.resource_mut::<Autosave>() else {
        return;
    };
    if let Some((written, _)) = &auto.written
        && (!dirty || *written != file)
    {
        let _ = engine_platform::fs::remove_file(written);
        auto.written = None;
    }
    let unchanged = auto.written.as_ref().is_some_and(|(_, r)| *r == revision);
    let due = auto
        .last
        .is_none_or(|t| t.elapsed() >= Duration::from_secs_f32(interval.max(1.0)));
    if dirty && interval > 0.0 && !unchanged && due {
        write_now(world);
    }
}

/// 방금 연 씬에 저장되지 않은 사본이 남아 있으면 복구를 묻는다.
pub fn offer(world: &mut World) {
    let Some(file) = current_file(world) else {
        return;
    };
    let saved = world.resource::<EditorDoc>().map(EditorDoc::to_text);
    let Ok(text) = engine_platform::fs::read_text(&file) else {
        return;
    };
    if Some(&text) == saved.as_ref() || SceneDoc::parse(&text).is_err() {
        let _ = engine_platform::fs::remove_file(&file);
        return;
    }
    if let Some(auto) = world.resource_mut::<Autosave>() {
        auto.pending = Some(file.clone());
    }
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.dialog = Some(Dialog::Recover);
        s.log(format!(
            "저장되지 않은 자동 저장 사본이 있습니다: {} (editor.autosave {{\"op\": \"recover\"}} 또는 \"discard\")",
            file.display()
        ));
    }
}

/// 복구를 물은 사본을 문서에 넣거나(`accept`) 버린다.
pub fn resolve(world: &mut World, accept: bool) {
    let Some(file) = world
        .resource_mut::<Autosave>()
        .and_then(|a| a.pending.take())
    else {
        log(world, "복구할 자동 저장 사본이 없습니다".to_owned());
        return;
    };
    if let Some(s) = world.resource_mut::<EditorState>()
        && matches!(s.dialog, Some(Dialog::Recover))
    {
        s.dialog = None;
    }
    if !accept {
        let _ = engine_platform::fs::remove_file(&file);
        log(world, "자동 저장 사본을 버렸습니다".to_owned());
        return;
    }
    let parsed = engine_platform::fs::read_text(&file)
        .map_err(|e| e.to_string())
        .and_then(|t| SceneDoc::parse(&t).map_err(|e| e.to_string()));
    let line = match parsed {
        Ok(scene) => {
            if let Some(doc) = world.resource_mut::<EditorDoc>() {
                doc.scene = scene;
                doc.revision += 1;
            }
            if let Some(history) = world.resource_mut::<History>() {
                history.clear();
            }
            "자동 저장 사본을 복구했습니다 (저장하면 씬 파일에 반영됩니다)".to_owned()
        }
        Err(e) => format!("자동 저장 사본 복구 실패 {}: {e}", file.display()),
    };
    log(world, line);
}

/// 자동 저장 상태 JSON (간격, 사본 경로, 사본이 있는지, 복구를 묻는 중인지).
#[must_use]
pub fn status(world: &World) -> serde_json::Value {
    let file = current_file(world);
    serde_json::json!({
        "interval": world.resource::<EditorState>().map(|s| s.settings.autosave_secs),
        "file": file.as_ref().map(|f| f.display().to_string()),
        "exists": file.as_deref().is_some_and(engine_platform::fs::exists),
        "pending": world.resource::<Autosave>().is_some_and(|a| a.pending.is_some()),
    })
}
