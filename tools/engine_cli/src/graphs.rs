//! `rengine graph …` — 엔진 없이 도메인 그래프 파일(`*.bt.ron` ..)을 검사·비교·조회한다 (M10).
//!
//! 노드 종류는 카탈로그 파일(기본 `.engine/graphs.json`, 게임을 `--export-schema`로 실행하면 생김)에서 읽는다.
//! 카탈로그가 없으면 문법·모양만 검사한다.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use engine_graph::{Catalog, GraphDoc, Severity, check, diff};
use serde::Serialize;

pub const USAGE: &str =
    "  rengine graph check [경로..] [--catalog <파일>] [--json]   그래프 검사 (기본 경로: assets)
  rengine graph diff <a> <b> [--catalog <파일>] [--json]      의미 단위 비교
  rengine graph show <파일> [--catalog <파일>]                 정규형 + 기본값 채움 + 문제 목록";

struct Options {
    catalog: PathBuf,
    json: bool,
    positional: Vec<String>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        catalog: engine_graph::default_catalog_path(),
        json: false,
        positional: Vec::new(),
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => options.json = true,
            "--catalog" => {
                options.catalog =
                    PathBuf::from(iter.next().context("--catalog 뒤에 경로가 필요합니다")?);
            }
            flag if flag.starts_with("--") => bail!("알 수 없는 옵션: {flag}"),
            other => options.positional.push(other.to_owned()),
        }
    }
    Ok(options)
}

/// `rengine graph <하위 명령> ..`. `Ok(true)` = 문제·차이 없음.
pub fn run(args: &[String]) -> Result<bool> {
    let Some((command, rest)) = args.split_first() else {
        bail!("하위 명령이 필요합니다\n{USAGE}");
    };
    let options = parse(rest)?;
    match command.as_str() {
        "check" => check_cmd(&options),
        "diff" => diff_cmd(&options),
        "show" => show_cmd(&options),
        other => bail!("알 수 없는 graph 하위 명령: {other}\n{USAGE}"),
    }
}

fn load_catalog(path: &Path) -> Result<Option<Catalog>> {
    if !path.exists() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("{} 읽기 실패", path.display()))?;
    let catalog =
        serde_json::from_str(&text).with_context(|| format!("{} 형식 오류", path.display()))?;
    Ok(Some(catalog))
}

fn read(path: &str) -> Result<GraphDoc> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{path} 읽기 실패"))?;
    GraphDoc::parse(&text).map_err(|e| anyhow::anyhow!("{path}: {e}"))
}

fn is_graph(path: &Path, catalog: Option<&Catalog>) -> bool {
    let name = path.to_string_lossy();
    engine_asset::GRAPH_SUFFIXES
        .iter()
        .any(|s| name.ends_with(s))
        || catalog.is_some_and(|c| c.domain_for_path(&name).is_some())
}

fn graph_files(root: &Path, catalog: Option<&Catalog>, out: &mut Vec<PathBuf>) -> Result<()> {
    if root.is_file() {
        out.push(root.to_path_buf());
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("{} 읽기 실패", root.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            graph_files(&path, catalog, out)?;
        } else if is_graph(&path, catalog) {
            out.push(path);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct FileIssue {
    file: String,
    severity: Severity,
    path: String,
    message: String,
}

fn check_cmd(options: &Options) -> Result<bool> {
    let catalog = load_catalog(&options.catalog)?;
    let roots: Vec<PathBuf> = if options.positional.is_empty() {
        vec![PathBuf::from("assets")]
    } else {
        options.positional.iter().map(PathBuf::from).collect()
    };
    let mut files = Vec::new();
    for root in &roots {
        graph_files(root, catalog.as_ref(), &mut files)?;
    }
    let mut issues = Vec::new();
    for file in &files {
        let name = file.display().to_string().replace('\\', "/");
        match read(&name) {
            Err(error) => issues.push(FileIssue {
                file: name.clone(),
                severity: Severity::Error,
                path: "(파일)".to_owned(),
                message: format!("{error:#}"),
            }),
            Ok(doc) => {
                if let Some(catalog) = &catalog {
                    issues.extend(check(&doc, catalog).into_iter().map(|i| FileIssue {
                        file: name.clone(),
                        severity: i.severity,
                        path: i.path,
                        message: i.message,
                    }));
                }
            }
        }
    }
    let errors = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    if options.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "files": files.len(), "errors": errors, "catalog": catalog.is_some(), "issues": issues,
            }))?
        );
    } else {
        if catalog.is_none() {
            eprintln!(
                "참고: 카탈로그 {}가 없어 문법만 검사합니다 (게임을 --export-schema .engine/schema.json으로 한 번 실행하세요)",
                options.catalog.display()
            );
        }
        for issue in &issues {
            let mark = if issue.severity == Severity::Error {
                "오류"
            } else {
                "경고"
            };
            println!("{mark} {}  {}: {}", issue.file, issue.path, issue.message);
        }
        println!(
            "그래프 {}개 검사, 오류 {errors}개, 경고 {}개",
            files.len(),
            issues.len() - errors
        );
    }
    Ok(errors == 0)
}

fn diff_cmd(options: &Options) -> Result<bool> {
    let [a, b] = options.positional.as_slice() else {
        bail!("파일 두 개가 필요합니다\n{USAGE}");
    };
    let catalog = load_catalog(&options.catalog)?;
    let changes = diff(&read(a)?, &read(b)?, catalog.as_ref());
    if options.json {
        println!("{}", serde_json::to_string_pretty(&changes)?);
    } else if changes.is_empty() {
        println!("차이 없음");
    } else {
        for change in &changes {
            println!("{change}");
        }
    }
    Ok(changes.is_empty())
}

fn show_cmd(options: &Options) -> Result<bool> {
    let [file] = options.positional.as_slice() else {
        bail!("파일 하나가 필요합니다\n{USAGE}");
    };
    let mut doc = read(file)?;
    let catalog = load_catalog(&options.catalog)?;
    let mut ok = true;
    if let Some(catalog) = &catalog {
        if let Some(domain) = catalog.domain(&doc.domain) {
            for node in doc.nodes.values_mut() {
                let Some(spec) = domain.node(&node.kind) else {
                    continue;
                };
                for param in &spec.params {
                    if node.param(&param.name).is_none()
                        && let Ok(value) = engine_reflect::ron::from_str(&param.default)
                    {
                        node.params.push((param.name.clone(), value));
                    }
                }
            }
        }
        let issues = check(&doc, catalog);
        ok = !engine_graph::has_errors(&issues);
        print!("{}", doc.to_ron());
        for issue in issues {
            println!("// {issue}");
        }
    } else {
        print!("{}", doc.to_ron());
    }
    Ok(ok)
}
