//! 도메인 그래프 공용 인프라 (설계 §4.10, M10).
//!
//! 비헤이비어 트리·상태 머신·셰이더 그래프처럼 **도메인 전용** 노드 그래프가 함께 쓰는 바닥.
//! 범용 비주얼 스크립팅(블루프린트 이벤트 그래프)은 만들지 않는다.
//!
//! ```text
//!  guard.bt.ron (텍스트, git diff)        guard.bt.layout.ron (노드 위치, 의미 없음)
//!       │ GraphDoc::parse                          │ Layout::parse (없으면 auto_layout)
//!       ▼                                          ▼
//!   GraphDoc ──check(doc, catalog)──► [Issue]   에디터 뷰 (engine_devtools, F4)
//!       │      diff(a, b, catalog) ──► [Change]
//!       ▼
//!   도메인 컴파일러 (engine_ai: 비헤이비어 트리) → 실행용 자료구조
//! ```
//!
//! - [`Catalog`]: 도메인별 노드 종류(핀·매개변수·문서). 매개변수는 리플렉션에서 자동 생성
//!   ([`NodeSpec::of`]). `--export-schema`가 `.engine/graphs.json`으로 내보낸다.
//! - [`check()`]: 엔진 없이 카탈로그만으로 검사 — `rengine graph check`, `graph.check` 명령, 에디터가 같은 함수.
//! - [`diff()`]: 의미 단위 비교 — `rengine graph diff`, `graph.diff`.
//!
//! UE 대응: `UEdGraph`/`UEdGraphNode`/`UEdGraphPin` + 에셋별 컴파일러(`UBehaviorTree`, 머티리얼 번역기).
//! 차이: 저장이 텍스트(RON)이고, 검사·비교를 에디터 없이 한다.

mod catalog;
mod check;
mod commands;
mod diff;
mod doc;
mod layout;

use std::path::Path;

use engine_app::{App, AppArgs, Plugin};
use engine_command::CommandAppExt;
use engine_ecs::World;

pub use catalog::{
    CATALOG_FORMAT, Catalog, DomainSpec, KeyAny, KeyBool, KeyEntity, KeyFloat, KeyInt, KeyVec2,
    NodeSpec, ParamSpec, ParamType, PinSpec, param_type, var_types,
};
pub use check::{Issue, Severity, check, has_errors, key_name};
pub use commands::{GraphCatalogCommand, GraphCheck, GraphDiff};
pub use diff::{Change, diff};
pub use doc::{Edge, FORMAT, GraphDoc, GraphError, NodeDoc, PinRef};
pub use layout::{COLUMN, Layout, ROW, auto_layout, layout_path};

/// 실행 중인 엔진의 카탈로그 (도메인 플러그인이 채운다).
#[derive(Debug, Clone, Default)]
pub struct GraphCatalog(pub Catalog);

/// 그래프 기능: [`GraphCatalog`] 리소스, `graph.*` 명령, `--export-schema` 옆에 `graphs.json`.
#[derive(Debug, Clone, Copy, Default)]
pub struct GraphPlugin;

impl Plugin for GraphPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<GraphCatalog>() {
            app.insert_resource(GraphCatalog(Catalog::new()));
        }
        app.register_command::<GraphCatalogCommand>()
            .register_command::<GraphCheck>()
            .register_command::<GraphDiff>();
        let export = app
            .world()
            .resource::<AppArgs>()
            .and_then(|a| a.export_schema.clone());
        if let Some(schema) = export {
            let path = schema.with_file_name("graphs.json");
            // 시작 시스템: 게임이 build 단계에서 더한 노드가 모두 들어간 뒤
            app.add_startup_system(move |world: &mut World| write_catalog(world, &path));
        }
    }
}

/// 카탈로그 파일의 기본 위치 (`rengine graph`가 읽는 곳).
#[must_use]
pub fn default_catalog_path() -> std::path::PathBuf {
    std::path::PathBuf::from(".engine/graphs.json")
}

fn write_catalog(world: &World, path: &Path) {
    let Some(catalog) = world.resource::<GraphCatalog>() else {
        return;
    };
    let written = serde_json::to_vec_pretty(&catalog.0)
        .map_err(std::io::Error::other)
        .and_then(|bytes| engine_platform::fs::write_output_file(path, &bytes));
    match written {
        Ok(()) => tracing::info!(
            path = %path.display(),
            domains = catalog.0.domains.len(),
            "그래프 카탈로그를 내보냈습니다"
        ),
        Err(error) => {
            tracing::error!(path = %path.display(), %error, "그래프 카탈로그 내보내기 실패");
        }
    }
}

/// App에 그래프 도메인·노드를 더하는 함수.
pub trait GraphAppExt {
    /// 도메인을 더한다 (이미 있으면 노드는 유지하고 설정만 바꾼다).
    fn add_graph_domain(&mut self, spec: DomainSpec) -> &mut Self;
    /// 도메인에 노드 종류를 더한다. 도메인이 없으면 경고하고 무시.
    fn add_graph_node(&mut self, domain: &str, spec: NodeSpec) -> &mut Self;
}

impl GraphAppExt for App {
    fn add_graph_domain(&mut self, spec: DomainSpec) -> &mut Self {
        if !self.world().contains_resource::<GraphCatalog>() {
            self.insert_resource(GraphCatalog(Catalog::new()));
        }
        if let Some(catalog) = self.world_mut().resource_mut::<GraphCatalog>() {
            let entry = catalog.0.domains.entry(spec.name.clone()).or_default();
            let nodes = std::mem::take(&mut entry.nodes);
            *entry = spec;
            for (name, node) in nodes {
                entry.nodes.entry(name).or_insert(node);
            }
        }
        self
    }

    fn add_graph_node(&mut self, domain: &str, spec: NodeSpec) -> &mut Self {
        let found = self
            .world_mut()
            .resource_mut::<GraphCatalog>()
            .and_then(|c| c.0.domains.get_mut(domain))
            .map(|d| d.add_node(spec));
        engine_diag::engine_ensure!(
            found.is_some(),
            "그래프 도메인 {domain:?}이 없습니다 (도메인 플러그인을 먼저 추가)"
        );
        self
    }
}

#[cfg(test)]
mod tests;
