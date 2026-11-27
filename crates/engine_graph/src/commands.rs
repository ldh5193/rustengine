//! `graph.*` 명령: 사람(콘솔)·AI(MCP)가 그래프 카탈로그를 보고, 그래프 파일을 검사·비교한다.
//! 같은 검사를 엔진 없이 `rengine graph check`로도 한다.

use engine_asset::AssetServer;
use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use crate::{GraphCatalog, GraphDoc, check, diff};

fn catalog<'a>(ctx: &'a CommandContext<'_>) -> Result<&'a crate::Catalog, CommandError> {
    ctx.world
        .resource::<GraphCatalog>()
        .map(|c| &c.0)
        .ok_or_else(|| {
            CommandError::new(
                codes::INTERNAL,
                "GraphCatalog가 없습니다 (GraphPlugin 필요)",
            )
        })
}

/// 에셋 폴더 기준 경로의 그래프 파일을 읽는다.
fn read(ctx: &CommandContext<'_>, path: &str) -> Result<GraphDoc, CommandError> {
    let full = ctx
        .world
        .resource::<AssetServer>()
        .map_or_else(|| std::path::PathBuf::from(path), |s| s.path(path));
    let text = engine_platform::fs::read_text(&full)
        .map_err(|e| CommandError::new(codes::IO, format!("{}: {e}", full.display())))?;
    GraphDoc::parse(&text).map_err(|e| {
        CommandError::new(codes::INVALID_VALUE, format!("{path}: {e}"))
            .hint("graph.check로 같은 파일을 검사하면 위치가 나옵니다")
    })
}

/// 그래프 노드 카탈로그 (도메인별 노드 종류·핀·매개변수·문서). 인자가 없으면 도메인·노드 이름 목록.
#[derive(Reflect, Default)]
pub struct GraphCatalogCommand {
    /// 도메인 (`behavior_tree`). 주면 그 도메인의 전체 노드 정의
    domain: Option<String>,
    /// 노드 종류 (`MoveTo`). 주면 그 노드 하나
    kind: Option<String>,
}

impl Command for GraphCatalogCommand {
    const NAME: &'static str = "graph.catalog";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let catalog = catalog(ctx)?;
        let Some(name) = self.domain else {
            let domains: Vec<Json> = catalog
                .domains
                .values()
                .map(|d| {
                    json!({
                        "name": d.name, "extension": d.extension, "docs": d.docs,
                        "nodes": d.nodes.values().map(|n| json!({ "name": n.name, "category": n.category, "summary": n.summary() })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            return Ok(json!({ "domains": domains }));
        };
        let domain = catalog.domain(&name).ok_or_else(|| {
            CommandError::new(codes::INVALID_ARGS, format!("모르는 도메인 {name:?}"))
                .hint("graph.catalog를 인자 없이 실행하면 목록이 나옵니다")
        })?;
        let value = match self.kind {
            Some(kind) => {
                let node = domain.node(&kind).ok_or_else(|| {
                    CommandError::new(
                        codes::INVALID_ARGS,
                        format!("{name}에 노드 종류 {kind:?}가 없습니다"),
                    )
                })?;
                serde_json::to_value(node)
            }
            None => serde_json::to_value(domain),
        };
        value.map_err(|e| CommandError::new(codes::INTERNAL, e.to_string()))
    }
}

/// 그래프 파일을 검사한다 (모르는 노드·핀·매개변수, 타입, 끊긴 핀, 순환, 루트). 경로가 없으면 에셋 폴더의 모든 그래프.
#[derive(Reflect, Default)]
pub struct GraphCheck {
    /// 에셋 폴더 기준 경로 (`ai/guard.bt.ron`)
    path: Option<String>,
}

impl Command for GraphCheck {
    const NAME: &'static str = "graph.check";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let paths: Vec<String> = match self.path {
            Some(path) => vec![path],
            None => ctx
                .world
                .resource::<AssetServer>()
                .map_or_else(Vec::new, |s| {
                    s.index()
                        .iter()
                        .filter(|e| e.importer == "graph")
                        .map(|e| e.path.clone())
                        .collect()
                }),
        };
        let catalog = catalog(ctx)?.clone();
        let mut files = Vec::new();
        let mut errors = 0usize;
        for path in &paths {
            let issues: Vec<Json> = match read(ctx, path) {
                Ok(doc) => check(&doc, &catalog).iter().map(|i| json!(i)).collect(),
                Err(e) => {
                    vec![json!({ "severity": "error", "path": "(파일)", "message": e.message })]
                }
            };
            errors += issues.iter().filter(|i| i["severity"] == "error").count();
            files.push(json!({ "path": path, "issues": issues }));
        }
        Ok(json!({ "checked": paths.len(), "errors": errors, "files": files }))
    }
}

/// 두 그래프 파일을 의미 단위로 비교한다 ("nodes.chase.params.speed: 120.0 → 140.0"). 적지 않은 매개변수는 기본값으로 본다.
#[derive(Reflect, Default)]
pub struct GraphDiff {
    /// 이전 파일 (에셋 폴더 기준)
    a: String,
    /// 이후 파일 (에셋 폴더 기준)
    b: String,
}

impl Command for GraphDiff {
    const NAME: &'static str = "graph.diff";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let before = read(ctx, &self.a)?;
        let after = read(ctx, &self.b)?;
        let changes = diff(&before, &after, Some(catalog(ctx)?));
        let text: Vec<String> = changes.iter().map(ToString::to_string).collect();
        Ok(json!({ "changes": changes, "text": text }))
    }
}
