//! 에셋 파일 동작: 새 씬·스크립트, 옮기기, 지우기, 바깥 파일 들여오기, 바깥 프로그램으로 열기.

use std::path::{Path, PathBuf};

use engine_ecs::World;

use super::common::log;
use super::{Action, apply_one};
use crate::doc::EditorDoc;
use crate::project::{self, Project};
use crate::{AssetKind, EditorState, external};

const SCRIPT_TEMPLATE: &str = "--!strict
local M = {}

function M.on_start(self: Entity)
end

function M.on_update(self: Entity, dt: number)
end

return M
";

fn assets_dir(world: &World) -> Option<PathBuf> {
    world.resource::<Project>().map(|p| p.assets.clone())
}

/// 에셋 폴더 기준 경로로 다듬는다 (`\` → `/`, 앞뒤 `/` 제거).
fn relative(path: &str) -> String {
    path.trim().replace('\\', "/").trim_matches('/').to_owned()
}

/// 색인과 씬 목록을 다시 읽는다 (새 소스에는 `.meta`가 생긴다).
fn rescan(world: &mut World) {
    if let Some(server) = world.resource_mut::<engine_asset::AssetServer>() {
        server.rescan();
    }
    project::scan_scenes(world);
}

/// 새 씬이나 스크립트 파일을 만든다 (스크립트는 코드 편집기로 연다).
pub(super) fn create(world: &mut World, kind: AssetKind, path: &str) {
    let Some(assets) = assets_dir(world) else {
        return;
    };
    let (suffix, text) = match kind {
        AssetKind::Scene => (".scene.ron", EditorDoc::default().to_text()),
        AssetKind::Script => (".luau", SCRIPT_TEMPLATE.to_owned()),
    };
    let mut name = relative(path);
    if name.is_empty() {
        log(world, "만들 에셋의 경로가 비어 있습니다");
        return;
    }
    if !name.ends_with(suffix) {
        name.push_str(suffix);
    }
    let file = assets.join(&name);
    if engine_platform::fs::exists(&file) {
        log(world, format!("`{name}`가 이미 있습니다"));
        return;
    }
    if let Err(e) = engine_platform::fs::write_output_file(&file, text.as_bytes()) {
        log(world, format!("`{name}` 만들기 실패: {e}"));
        return;
    }
    rescan(world);
    log(world, format!("만듦: {name}"));
    if kind == AssetKind::Script {
        apply_one(world, Action::OpenCode(file, None));
    }
}

/// 에셋과 `.meta`를 옮기고 씬들의 참조 경로를 고친다. 열린 씬이 고쳐졌으면 다시 연다.
pub(super) fn move_asset(world: &mut World, from: &str, to: &str) {
    let Some(assets) = assets_dir(world) else {
        return;
    };
    let (from, to) = (relative(from), relative(to));
    if from == to || to.is_empty() {
        return;
    }
    if world.resource::<EditorDoc>().is_some_and(EditorDoc::dirty) {
        log(
            world,
            "에셋을 옮기기 전에 씬을 저장하세요 (씬 파일의 참조 경로를 고칩니다)",
        );
        return;
    }
    let open = world.resource::<EditorDoc>().and_then(|d| d.path.clone());
    let is_scene = from.ends_with(".scene.ron");
    let moved = if is_scene {
        if engine_platform::fs::exists(&assets.join(&to)) {
            Err(format!("`{to}`가 이미 있습니다"))
        } else {
            engine_platform::fs::move_file(&assets.join(&from), &assets.join(&to))
                .map(|()| 0)
                .map_err(|e| e.to_string())
        }
    } else {
        engine_project::assets::reference_files(&assets)
            .and_then(|files| {
                engine_project::assets::move_asset(&assets, &from, &to, &files, false)
            })
            .map(|report| report.updated.len())
            .map_err(|e| format!("{e:#}"))
    };
    match moved {
        Ok(updated) => {
            rescan(world);
            log(
                world,
                format!("옮김: {from} → {to} (참조를 고친 파일 {updated}개)"),
            );
            let reopen = match open {
                Some(path) if is_scene && path == assets.join(&from) => Some(assets.join(&to)),
                Some(path) if updated > 0 => Some(path),
                _ => None,
            };
            if let Some(path) = reopen {
                apply_one(world, Action::Open(path));
            }
        }
        Err(e) => log(world, format!("옮기기 실패 ({from}): {e}")),
    }
}

/// 에셋과 `.meta`를 지운다.
pub(super) fn delete(world: &mut World, path: &str) {
    let Some(assets) = assets_dir(world) else {
        return;
    };
    let name = relative(path);
    let file = assets.join(&name);
    if name.is_empty() || !engine_platform::fs::exists(&file) {
        log(world, format!("`{name}`가 없습니다"));
        return;
    }
    let result = engine_platform::fs::remove_file(&file)
        .and_then(|()| engine_platform::fs::remove_file(&engine_asset::meta_path(&file)));
    match result {
        Ok(()) => {
            rescan(world);
            log(world, format!("지움: {name}"));
        }
        Err(e) => log(world, format!("`{name}` 지우기 실패: {e}")),
    }
}

/// 바깥 파일들을 에셋 폴더의 `folder`로 복사한다 (같은 이름이 있으면 건너뛴다).
pub(super) fn import(world: &mut World, files: &[PathBuf], folder: &str) {
    let Some(assets) = assets_dir(world) else {
        return;
    };
    let folder = relative(folder);
    let mut lines = Vec::new();
    let mut copied = 0;
    for file in files {
        let Some(name) = file.file_name() else {
            continue;
        };
        let target = assets.join(&folder).join(name);
        if engine_platform::fs::exists(&target) {
            lines.push(format!("들여오기 건너뜀 (이미 있음): {}", target.display()));
            continue;
        }
        match engine_platform::fs::copy_file(file, &target) {
            Ok(()) => copied += 1,
            Err(e) => lines.push(format!("들여오기 실패 {}: {e}", file.display())),
        }
    }
    rescan(world);
    let place = if folder.is_empty() { "assets" } else { &folder };
    lines.push(format!("들여옴: 파일 {copied}개 → {place}"));
    for line in lines {
        log(world, line);
    }
}

/// 외부 편집기로 파일을 연다 (`None` = 프로젝트 폴더).
pub(super) fn open_external(world: &mut World, path: Option<PathBuf>, line: usize) {
    let template = world
        .resource::<EditorState>()
        .map_or_default(|s| s.settings.external_editor.clone());
    let Some(target) = path.or_else(|| world.resource::<Project>().map(|p| p.root.clone())) else {
        return;
    };
    match external::open_in_editor(&template, &target, line) {
        Ok(()) => log(world, format!("외부 편집기: {}", target.display())),
        Err(e) => log(world, format!("외부 편집기 실패: {e}")),
    }
}

/// 파일 탐색기에서 보여 준다.
pub(super) fn reveal(world: &mut World, path: &Path) {
    if let Err(e) = external::reveal(path) {
        log(world, format!("탐색기 열기 실패: {e}"));
    }
}
