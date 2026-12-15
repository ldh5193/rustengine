//! 도구가 함께 쓰는 프로젝트 기능: `cargo metadata`로 게임 패키지·빌드 폴더·소스 폴더 찾기, 에셋 참조 검사·옮기기.

pub mod assets;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value as Json;

/// 프로젝트를 찾지 못한 이유.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// cargo를 실행하지 못했다.
    #[error("cargo 실행 실패: {0}")]
    Spawn(#[source] std::io::Error),
    /// `cargo metadata`가 실패했다 (Cargo.toml이 없거나 잘못됨).
    #[error("cargo metadata 실패: {0}")]
    Metadata(String),
    /// 메타데이터 JSON을 읽지 못했다.
    #[error("cargo metadata 결과를 읽지 못했습니다: {0}")]
    Json(#[from] serde_json::Error),
    /// 그런 이름의 패키지가 없다.
    #[error("패키지 `{0}`가 이 프로젝트에 없습니다")]
    NoPackage(String),
    /// 게임 패키지를 하나로 정하지 못했다.
    #[error("게임 패키지를 정할 수 없습니다 — 이름을 주세요 (후보: {})", .0.join(", "))]
    Ambiguous(Vec<String>),
    /// 엔진을 쓰는 실행 패키지가 없다.
    #[error("엔진을 쓰는 실행 패키지가 없습니다 (`rengine new <이름>`으로 프로젝트를 만드세요)")]
    NoGame,
}

/// 이 컴퓨터에 소스가 있는 패키지 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// 패키지 이름 (`cargo -p`).
    pub name: String,
    /// `Cargo.toml`이 있는 폴더.
    pub dir: PathBuf,
    /// 실행 파일 이름들.
    pub bins: Vec<String>,
    /// 작업 공간에 속하는지 (경로 의존성은 `false`).
    pub member: bool,
    /// 경로로 의존하는 패키지 이름들.
    pub local_deps: Vec<String>,
    /// `engine` 크레이트에 의존하는지.
    pub uses_engine: bool,
}

/// cargo 작업 공간 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoProject {
    /// 작업 공간 루트.
    pub root: PathBuf,
    /// 빌드 결과 폴더 (`target`).
    pub target_dir: PathBuf,
    /// 소스가 이 컴퓨터에 있는 패키지 (작업 공간 + 경로 의존성).
    pub packages: Vec<Package>,
}

impl CargoProject {
    /// `dir`(또는 그 위)의 작업 공간을 읽는다.
    ///
    /// # Errors
    /// cargo가 없거나 `Cargo.toml`을 찾지 못하면.
    pub fn discover(dir: &Path) -> Result<Self, ProjectError> {
        let output = Command::new("cargo")
            .args(["metadata", "--format-version", "1"])
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map_err(ProjectError::Spawn)?;
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr);
            let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            return Err(ProjectError::Metadata(line.trim().to_owned()));
        }
        Self::parse(&String::from_utf8_lossy(&output.stdout))
    }

    /// `cargo metadata --format-version 1` 결과를 읽는다.
    ///
    /// # Errors
    /// JSON이 아니면.
    pub fn parse(metadata: &str) -> Result<Self, ProjectError> {
        let json: Json = serde_json::from_str(metadata)?;
        let text = |v: &Json| v.as_str().unwrap_or_default().to_owned();
        let members: Vec<&str> = json["workspace_members"]
            .as_array()
            .map_or_default(|a| a.iter().filter_map(Json::as_str).collect());
        let packages = json["packages"]
            .as_array()
            .map_or_default(Vec::as_slice)
            .iter()
            .filter(|p| p["source"].is_null())
            .map(|p| {
                let deps = p["dependencies"].as_array().map_or_default(Vec::as_slice);
                Package {
                    name: text(&p["name"]),
                    dir: Path::new(p["manifest_path"].as_str().unwrap_or_default())
                        .parent()
                        .map_or_default(Path::to_path_buf),
                    bins: p["targets"]
                        .as_array()
                        .map_or_default(Vec::as_slice)
                        .iter()
                        .filter(|t| {
                            t["kind"]
                                .as_array()
                                .is_some_and(|k| k.iter().any(|k| k == "bin"))
                        })
                        .map(|t| text(&t["name"]))
                        .collect(),
                    member: p["id"].as_str().is_some_and(|id| members.contains(&id)),
                    local_deps: deps
                        .iter()
                        .filter(|d| d["path"].is_string())
                        .map(|d| text(&d["name"]))
                        .collect(),
                    uses_engine: deps.iter().any(|d| d["name"] == "engine"),
                }
            })
            .collect();
        Ok(Self {
            root: PathBuf::from(text(&json["workspace_root"])),
            target_dir: PathBuf::from(text(&json["target_directory"])),
            packages,
        })
    }

    /// 이름으로 패키지를 찾는다.
    #[must_use]
    pub fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.name == name)
    }

    /// 게임 후보: 작업 공간 안에서 엔진을 쓰는 실행 패키지.
    #[must_use]
    pub fn games(&self) -> Vec<&Package> {
        self.packages
            .iter()
            .filter(|p| p.member && p.uses_engine && !p.bins.is_empty())
            .collect()
    }

    /// 게임 패키지를 정한다: 이름을 주면 그 패키지, 아니면 하나뿐인 후보.
    ///
    /// # Errors
    /// 이름이 없는 패키지거나, 후보가 없거나 여럿이면.
    pub fn game(&self, name: Option<&str>) -> Result<&Package, ProjectError> {
        if let Some(name) = name {
            return self
                .package(name)
                .ok_or_else(|| ProjectError::NoPackage(name.to_owned()));
        }
        match self.games().as_slice() {
            [] => Err(ProjectError::NoGame),
            [one] => Ok(one),
            many => Err(ProjectError::Ambiguous(
                many.iter().map(|p| p.name.clone()).collect(),
            )),
        }
    }

    /// 빌드된 실행 파일 경로 (`profile` = `debug`·`release`).
    #[must_use]
    pub fn exe(&self, bin: &str, profile: &str) -> PathBuf {
        self.target_dir
            .join(profile)
            .join(format!("{bin}{}", std::env::consts::EXE_SUFFIX))
    }

    /// 패키지와 그것이 경로로 의존하는 패키지들의 폴더 (소스 변경 감시용).
    #[must_use]
    pub fn source_dirs(&self, name: &str) -> Vec<PathBuf> {
        let mut seen: Vec<&Package> = Vec::new();
        let mut queue: Vec<&str> = vec![name];
        while let Some(next) = queue.pop() {
            let Some(package) = self.package(next) else {
                continue;
            };
            if seen.iter().any(|p| p.name == package.name) {
                continue;
            }
            seen.push(package);
            queue.extend(package.local_deps.iter().map(String::as_str));
        }
        seen.into_iter().map(|p| p.dir.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METADATA: &str = r#"{
        "workspace_root": "/work/mygame",
        "target_directory": "/work/mygame/target",
        "workspace_members": ["path+file:///work/mygame#0.1.0", "path+file:///work/mygame/tools/gen#0.1.0"],
        "packages": [
            {"name": "mygame", "id": "path+file:///work/mygame#0.1.0", "source": null,
             "manifest_path": "/work/mygame/Cargo.toml",
             "targets": [{"kind": ["lib"], "name": "mygame"}, {"kind": ["bin"], "name": "mygame"}],
             "dependencies": [{"name": "engine", "path": "/engine/crates/engine"}, {"name": "anyhow"}]},
            {"name": "gen", "id": "path+file:///work/mygame/tools/gen#0.1.0", "source": null,
             "manifest_path": "/work/mygame/tools/gen/Cargo.toml",
             "targets": [{"kind": ["bin"], "name": "gen"}], "dependencies": []},
            {"name": "engine", "id": "path+file:///engine/crates/engine#0.1.0", "source": null,
             "manifest_path": "/engine/crates/engine/Cargo.toml",
             "targets": [{"kind": ["lib"], "name": "engine"}],
             "dependencies": [{"name": "engine_ecs", "path": "/engine/crates/engine_ecs"}]},
            {"name": "engine_ecs", "id": "path+file:///engine/crates/engine_ecs#0.1.0", "source": null,
             "manifest_path": "/engine/crates/engine_ecs/Cargo.toml", "targets": [], "dependencies": []},
            {"name": "anyhow", "id": "registry+anyhow", "source": "registry+https://example",
             "manifest_path": "/cargo/anyhow/Cargo.toml", "targets": [], "dependencies": []}
        ]
    }"#;

    #[test]
    fn the_only_engine_binary_in_the_workspace_is_the_game() {
        let project = CargoProject::parse(METADATA).unwrap();
        let game = project.game(None).unwrap();
        assert_eq!(game.name, "mygame");
        assert!(
            project
                .exe("mygame", "debug")
                .starts_with("/work/mygame/target/debug")
        );
        assert!(matches!(
            project.game(Some("nope")),
            Err(ProjectError::NoPackage(_))
        ));
    }

    #[test]
    fn source_dirs_follow_path_dependencies_only() {
        let project = CargoProject::parse(METADATA).unwrap();
        let dirs = project.source_dirs("mygame");
        assert_eq!(dirs.len(), 3);
        assert!(dirs.contains(&PathBuf::from("/engine/crates/engine_ecs")));
        assert!(!dirs.contains(&PathBuf::from("/work/mygame/tools/gen")));
    }
}
