//! 모듈 경계 검사: 크레이트는 더 낮은 계층에만 의존하고, 렌더러의 2D·3D·공용 모듈은 서로를 모른다.

use std::path::Path;

use anyhow::Result;

/// 크레이트 계층 (아래에서 위로). 의존은 더 낮은 계층으로만 — 같은 계층끼리도 안 된다.
const LAYERS: &[(&str, &[&str])] = &[
    ("기반", &["engine_platform", "engine_time", "engine_macros"]),
    ("진단·리플렉션", &["engine_diag", "engine_reflect"]),
    ("ECS", &["engine_ecs"]),
    ("앱", &["engine_app"]),
    ("씬", &["engine_scene"]),
    ("명령", &["engine_command"]),
    (
        "공유 기반",
        &[
            "engine_asset",
            "engine_input",
            "engine_transform",
            "engine_live",
            "engine_remote",
        ],
    ),
    (
        "데이터·창·스크립트",
        &[
            "engine_graph",
            "engine_graphics",
            "engine_window",
            "engine_script",
            "engine_net",
        ],
    ),
    (
        "기능",
        &[
            "engine_ui",
            "engine_ai",
            "engine_audio",
            "engine_physics_2d",
            "engine_physics_3d",
            "engine_tween",
            "engine_flow",
            "engine_particles",
        ],
    ),
    (
        "통합 기능",
        &[
            "engine_render",
            "engine_anim",
            "engine_widgets",
            "engine_devtools",
            "engine_terrain",
            "engine_nav3d",
            "engine_camera",
        ],
    ),
    ("타일맵", &["engine_tilemap"]),
    ("길찾기", &["engine_nav"]),
    ("파사드", &["engine"]),
    ("테스트 도구", &["engine_test"]),
];

/// 렌더러에서 2D·3D를 함께 아는 파일 (프레임을 묶는 쪽).
const RENDER_ROOTS: &[&str] = &[
    "lib.rs",
    "renderer.rs",
    "extract.rs",
    "pipeline.rs",
    "gpu_tests.rs",
];

fn layer(name: &str) -> Option<usize> {
    LAYERS.iter().position(|(_, crates)| crates.contains(&name))
}

/// 매니페스트의 `[dependencies]`(대상별 포함, dev·build 제외)에 적힌 엔진 크레이트 이름.
fn engine_deps(manifest: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(table) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let normal = table == "dependencies" || table.ends_with(".dependencies");
            in_deps = normal;
            if let Some(name) = table
                .strip_prefix("dependencies.")
                .or_else(|| table.rsplit_once(".dependencies.").map(|(_, n)| n))
                && name.starts_with("engine")
            {
                deps.push(name.to_owned());
            }
            continue;
        }
        if in_deps
            && let Some(name) = line.split(['=', '.', ' ']).next()
            && (name == "engine" || name.starts_with("engine_"))
        {
            deps.push(name.to_owned());
        }
    }
    deps
}

/// 크레이트 하나의 계층 위반.
fn crate_violations(name: &str, manifest: &str) -> Vec<String> {
    let Some(own) = layer(name) else {
        return vec![format!(
            "{name}: 계층표(xtask/src/layers.rs)에 없습니다 — 맞는 계층에 추가하세요"
        )];
    };
    engine_deps(manifest)
        .into_iter()
        .filter_map(|dep| match layer(&dep) {
            Some(other) if other < own => None,
            Some(other) => Some(format!(
                "{name}/Cargo.toml: {dep}에 의존할 수 없습니다 ({name} = '{}' 계층, {dep} = '{}' 계층 — 의존은 더 낮은 계층으로만)",
                LAYERS[own].0, LAYERS[other].0
            )),
            None => Some(format!("{name}/Cargo.toml: {dep}가 계층표에 없습니다")),
        })
        .collect()
}

/// 렌더러 소스 하나의 경계 위반. `path` = `src` 기준 경로 (`/` 구분).
fn render_violation(path: &str, text: &str) -> Option<&'static str> {
    let (two, three) = (text.contains("crate::two"), text.contains("crate::three"));
    if path.starts_with("two/") {
        three.then_some("2D 렌더러(two)는 3D 렌더러(three)를 쓸 수 없습니다")
    } else if path.starts_with("three/") {
        two.then_some("3D 렌더러(three)는 2D 렌더러(two)를 쓸 수 없습니다")
    } else if RENDER_ROOTS.contains(&path) {
        None
    } else {
        (two || three).then_some("렌더러 공용 모듈은 2D·3D 렌더러(two·three)를 쓸 수 없습니다")
    }
}

/// 모든 크레이트의 계층 위반과 렌더러 모듈 경계 위반.
pub(crate) fn violations(root: &Path, crate_dirs: &[std::path::PathBuf]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for dir in crate_dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml"))?;
        out.extend(crate_violations(name, &manifest));
    }
    let src = root.join("crates").join("engine_render").join("src");
    for file in crate::policy::rust_files(&src)? {
        let relative = file
            .strip_prefix(&src)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file)?;
        if let Some(message) = render_violation(&relative, &text) {
            out.push(format!("engine_render/src/{relative}: {message}"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{crate_violations, engine_deps, render_violation};

    #[test]
    fn dependencies_must_point_to_a_lower_layer() {
        let lower = "[dependencies]\nengine_ecs.workspace = true\nglam = \"1\"\n\n[dev-dependencies]\nengine_render.workspace = true\n";
        assert_eq!(
            crate_violations("engine_physics_3d", lower),
            Vec::<String>::new()
        );
        let sideways =
            "[dependencies]\nengine_physics_2d = { workspace = true, optional = true }\n";
        assert_eq!(crate_violations("engine_physics_3d", sideways).len(), 1);
        let upward = "[target.'cfg(windows)'.dependencies]\nengine_render.workspace = true\n";
        assert_eq!(crate_violations("engine_graphics", upward).len(), 1);
        assert_eq!(crate_violations("engine_brand_new", "").len(), 1);
    }

    #[test]
    fn reads_table_form_dependencies() {
        let manifest = "[dependencies.engine_app]\nworkspace = true\n\n[build-dependencies]\nengine_macros.workspace = true\n";
        assert_eq!(engine_deps(manifest), vec!["engine_app".to_owned()]);
    }

    #[test]
    fn renderer_halves_do_not_know_each_other() {
        assert!(render_violation("two/mod.rs", "use crate::three::Renderer3d;").is_some());
        assert!(render_violation("three/sky.rs", "use crate::two::sprite;").is_some());
        assert!(render_violation("gpu.rs", "use crate::three::HDR_FORMAT;").is_some());
        assert!(render_violation("three/sky.rs", "use crate::gpu;").is_none());
        assert!(render_violation("renderer.rs", "use crate::three::Renderer3d;").is_none());
    }
}
