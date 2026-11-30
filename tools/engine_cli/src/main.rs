//! `rengine` — 엔진을 켜지 않고 에셋을 검증·조회·비교하는 CLI (설계 §4.7.6).
//!
//! ```text
//! rengine asset check [경로..]      씬·프리팹 문법 + 스키마 검증(프리팹은 펼쳐서) + 에셋 참조(UID·경로) 검사 (기본 경로: --assets 폴더)
//!         --fix                     바뀐 경로·빠진 UID를 씬 파일에 반영 (주석·줄 배치는 그대로)
//! rengine asset mv <from> <to>      에셋 이름 바꾸기: 파일 + .meta를 옮기고 모든 씬의 경로를 고친다
//!         --dry-run                 바꿀 내용만 보여 준다
//! rengine asset show <파일>         기본값까지 채운 전체 내용 (프리팹 인스턴스는 펼쳐서)
//! rengine asset diff <a> <b>        의미 단위 비교 ("player  Health.max: 100.0 → 120.0")
//! rengine schema [타입]             컴포넌트·타입 스키마 조회
//! rengine graph check [경로..]      도메인 그래프 검사 (모르는 노드·핀, 타입, 끊긴 핀, 순환) — 카탈로그 .engine/graphs.json
//! rengine graph diff <a> <b>        그래프 의미 단위 비교 ("nodes.chase.params.speed: 120.0 → 140.0")
//! rengine graph show <파일>         정규형 + 기본값 + 문제 목록
//!
//! 공통 옵션: --schema <경로> (기본 .engine/schema.json), --assets <폴더> (기본 assets), --json (AI·도구용 출력)
//! 종료 코드: 0 문제 없음, 1 문제 있음(검사 실패·차이 있음), 2 사용법·입출력 오류
//! ```
//!
//! UE와 비교: `.uasset`은 에디터나 커맨드렛을 띄워야 내용을 볼 수 있다. 여기서는 창·GPU 없이 1초 안에 끝난다.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI 도구: 표준 출력이 곧 사용자 인터페이스"
)]

mod assets;
mod graphs;
mod live;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use engine_scene::schema::{KindSchema, Schema};
use engine_scene::{SceneDoc, SceneError, diff};
use serde::Serialize;

struct Options {
    schema_path: PathBuf,
    assets: PathBuf,
    json: bool,
    fix: bool,
    dry_run: bool,
    positional: Vec<String>,
}

fn parse_options(args: &[String]) -> Result<Options> {
    let mut options = Options {
        schema_path: engine_scene::default_schema_path(),
        assets: PathBuf::from("assets"),
        json: false,
        fix: false,
        dry_run: false,
        positional: Vec::new(),
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => options.json = true,
            "--fix" => options.fix = true,
            "--dry-run" => options.dry_run = true,
            "--assets" => {
                options.assets =
                    PathBuf::from(iter.next().context("--assets 뒤에 폴더가 필요합니다")?);
            }
            "--schema" => {
                options.schema_path =
                    PathBuf::from(iter.next().context("--schema 뒤에 경로가 필요합니다")?);
            }
            flag if flag.starts_with("--") => bail!("알 수 없는 옵션: {flag}"),
            other => options.positional.push(other.to_owned()),
        }
    }
    Ok(options)
}

const USAGE_HEAD: &str = "사용법:
  rengine asset check [경로..] [--fix] [--assets <폴더>] [--schema <파일>] [--json]
  rengine asset mv <from> <to> [--dry-run] [--assets <폴더>] [--json]
  rengine asset show <파일> [--schema <파일>] [--json]
  rengine asset diff <a> <b> [--schema <파일>] [--json]
  rengine schema [타입] [--schema <파일>] [--json]
{GRAPH}
  rengine live <패키지> [--release] [-- <게임 인자>..]   라이브 코딩: 저장하면 빌드 → 월드 유지한 채 재시작";

fn usage() -> String {
    USAGE_HEAD.replace("{GRAPH}", graphs::USAGE)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "live") {
        return match live::LiveOptions::parse(&args[1..]).and_then(live::run) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("오류: {error:#}");
                ExitCode::from(2)
            }
        };
    }
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["asset", "check", ..] => parse_options(&args[2..]).and_then(|o| check(&o)),
        ["asset", "mv", ..] => parse_options(&args[2..]).and_then(|o| move_cmd(&o)),
        ["asset", "show", ..] => parse_options(&args[2..]).and_then(|o| show(&o)),
        ["asset", "diff", ..] => parse_options(&args[2..]).and_then(|o| diff_files(&o)),
        ["schema", ..] => parse_options(&args[1..]).and_then(|o| schema_cmd(&o)),
        ["graph", ..] => graphs::run(&args[1..]),
        _ => {
            eprintln!("{}", usage());
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("오류: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn load_schema(path: &Path) -> Result<Option<Schema>> {
    if !path.exists() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("{} 읽기 실패", path.display()))?;
    let schema =
        serde_json::from_str(&text).with_context(|| format!("{} 형식 오류", path.display()))?;
    Ok(Some(schema))
}

fn read_doc(path: &str) -> Result<SceneDoc> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{path} 읽기 실패"))?;
    SceneDoc::parse(&text).map_err(|e| anyhow::anyhow!("{path}: {e}"))
}

fn scene_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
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
            scene_files(&path, out)?;
        } else if path.to_string_lossy().ends_with(".scene.ron")
            || path
                .to_string_lossy()
                .ends_with(engine_scene::prefab::PREFAB_SUFFIX)
        {
            out.push(path);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct CheckIssue {
    file: String,
    path: String,
    message: String,
}

fn move_cmd(options: &Options) -> Result<bool> {
    let [from, to] = options.positional.as_slice() else {
        bail!("옮길 경로 두 개가 필요합니다\n{}", usage());
    };
    let mut scenes = Vec::new();
    scene_files(&options.assets, &mut scenes)?;
    let report = assets::move_asset(&options.assets, from, to, &scenes, options.dry_run)?;
    if options.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let verb = if report.applied {
            "옮김"
        } else {
            "옮길 예정 (--dry-run)"
        };
        println!(
            "{verb}: {} → {}  (UID {}, .meta 포함)",
            report.from, report.to, report.uid
        );
        for (file, count) in &report.updated {
            println!("  {file}: 참조 {count}개 경로 갱신");
        }
        if report.updated.is_empty() {
            println!("  이 에셋을 경로로 가리키는 씬이 없습니다");
        }
    }
    Ok(true)
}

/// `asset check`가 훑을 폴더: 인자가 없으면 색인과 같은 `--assets` 폴더.
fn check_roots(options: &Options) -> Vec<PathBuf> {
    if options.positional.is_empty() {
        vec![options.assets.clone()]
    } else {
        options.positional.iter().map(PathBuf::from).collect()
    }
}

fn check(options: &Options) -> Result<bool> {
    let schema = load_schema(&options.schema_path)?;
    // 에셋 색인 (.meta). 검사는 읽기만 한다 — 없는 .meta를 만들지 않는다.
    let index = options
        .assets
        .is_dir()
        .then(|| engine_asset::AssetIndex::scan(&options.assets, false))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let mut files = Vec::new();
    for root in check_roots(options) {
        scene_files(&root, &mut files)?;
    }
    let mut issues = Vec::new();
    for file in &files {
        let name = file.display().to_string();
        let text = std::fs::read_to_string(file).with_context(|| format!("{name} 읽기 실패"))?;
        match SceneDoc::parse(&text) {
            Err(SceneError::Parse(e)) => issues.push(CheckIssue {
                file: name.clone(),
                path: format!("{}:{}", e.line, e.column),
                message: e.message,
            }),
            Err(other) => issues.push(CheckIssue {
                file: name.clone(),
                path: String::new(),
                message: other.to_string(),
            }),
            Ok(doc) => check_doc(
                options,
                schema.as_ref(),
                index.as_ref(),
                file,
                &name,
                &doc,
                &mut issues,
            )?,
        }
    }
    if let Some(index) = &index {
        let root = options.assets.display().to_string();
        issues.extend(index.issues.iter().map(|i| CheckIssue {
            file: format!("{root}/{}", i.path),
            path: String::new(),
            message: i.message.clone(),
        }));
    }
    let unfixed = issues
        .iter()
        .filter(|i| !i.message.ends_with("→ 고침"))
        .count();
    if options.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "files": files.len(),
                "schema": schema.is_some(),
                "issues": issues,
            }))?
        );
    } else {
        if schema.is_none() {
            println!(
                "경고: 스키마 {}가 없어 문법만 검사합니다 (게임을 --export-schema로 실행해 만드세요)",
                options.schema_path.display()
            );
        }
        for issue in &issues {
            println!("{}: {}: {}", issue.file, issue.path, issue.message);
        }
        let fixed = issues.len() - unfixed;
        if fixed > 0 {
            println!(
                "파일 {}개 검사, 문제 {}건 (그중 {fixed}건 고침)",
                files.len(),
                issues.len()
            );
        } else {
            println!("파일 {}개 검사, 문제 {}건", files.len(), issues.len());
        }
    }
    Ok(unfixed == 0)
}

/// 씬·프리팹 문서 하나: 프리팹 루트, 펼친 뒤 스키마, 에셋 참조 (`--fix`면 고침).
fn check_doc(
    options: &Options,
    schema: Option<&Schema>,
    index: Option<&engine_asset::AssetIndex>,
    file: &Path,
    name: &str,
    doc: &SceneDoc,
    issues: &mut Vec<CheckIssue>,
) -> Result<()> {
    let name = name.to_owned();
    if name.ends_with(engine_scene::prefab::PREFAB_SUFFIX)
        && let Err(e) = engine_scene::prefab::prefab_root(doc, "entities")
    {
        issues.push(CheckIssue {
            file: name.clone(),
            path: String::new(),
            message: e.to_string(),
        });
    }
    // 프리팹 인스턴스는 펼쳐서 검사한다: 덮어쓴 값까지 스키마로, 없는 프리팹·로컬 키·순환은 문제로.
    let mut load = assets::prefab_loader(&options.assets, index);
    let flat = match engine_scene::prefab::expand(doc, &mut load) {
        Ok(expanded) => expanded.doc,
        Err(e) => {
            issues.push(CheckIssue {
                file: name.clone(),
                path: String::new(),
                message: e.to_string(),
            });
            doc.clone()
        }
    };
    if let Some(schema) = schema
        && !flat.has_prefabs()
    {
        issues.extend(schema.validate(&flat).into_iter().map(|i| CheckIssue {
            file: name.clone(),
            path: i.path,
            message: i.message,
        }));
    }
    if let Some(index) = index {
        let mut ref_issues = assets::check_refs(&name, doc, index);
        if options.fix {
            assets::apply_fixes(file, &mut ref_issues)?;
        }
        issues.extend(ref_issues.into_iter().map(|i| CheckIssue {
            file: i.file,
            path: i.at,
            message: if i.fixed {
                format!("{} → 고침", i.message)
            } else {
                i.message
            },
        }));
    }
    Ok(())
}

fn show(options: &Options) -> Result<bool> {
    let [file] = options.positional.as_slice() else {
        bail!("파일 하나가 필요합니다\n{}", usage());
    };
    let doc = read_doc(file)?;
    // 프리팹 인스턴스는 펼쳐서 보여 준다 (덮어쓴 값이 반영된 실제 내용).
    let index = options
        .assets
        .is_dir()
        .then(|| engine_asset::AssetIndex::scan(&options.assets, false))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let mut load = assets::prefab_loader(&options.assets, index.as_ref());
    let expanded = engine_scene::prefab::expand(&doc, &mut load)
        .map_err(|e| anyhow::anyhow!("{file}: {e}"))?;
    let links = expanded.links.clone();
    let doc = expanded.doc;
    let doc = match load_schema(&options.schema_path)? {
        Some(schema) => schema.fill_defaults(&doc),
        None => doc,
    };
    if options.json {
        let entities: Vec<serde_json::Value> = doc
            .entities
            .iter()
            .zip(&links)
            .map(|(e, link)| {
                serde_json::json!({
                    "key": e.key,
                    "parent": e.parent,
                    "prefab": link.as_ref().map(|l| serde_json::json!({"instance": l.instance, "local": l.local})),
                    "components": e.components.iter()
                        .map(|(n, v)| (n.clone(), serde_json::Value::String(engine_reflect::ron::to_string(v))))
                        .collect::<serde_json::Map<_, _>>(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&entities)?);
    } else {
        print!("{}", doc.to_ron());
    }
    Ok(true)
}

fn diff_files(options: &Options) -> Result<bool> {
    let [a, b] = options.positional.as_slice() else {
        bail!("파일 두 개가 필요합니다\n{}", usage());
    };
    let (mut before, mut after) = (read_doc(a)?, read_doc(b)?);
    if let Some(schema) = load_schema(&options.schema_path)? {
        // 기본값을 채운 뒤 비교: "생략"과 "기본값을 직접 적음"을 같은 것으로 본다.
        before = schema.fill_defaults(&before);
        after = schema.fill_defaults(&after);
    }
    let changes = diff::diff(&before, &after);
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

fn schema_cmd(options: &Options) -> Result<bool> {
    let schema = load_schema(&options.schema_path)?.with_context(|| {
        format!(
            "스키마 {}가 없습니다 (게임을 --export-schema로 실행해 만드세요)",
            options.schema_path.display()
        )
    })?;
    match options.positional.as_slice() {
        [] => {
            if options.json {
                println!("{}", serde_json::to_string_pretty(&schema.components)?);
            } else {
                for (name, component) in &schema.components {
                    println!("{name:<16} 기본값 {}", component.default);
                }
            }
        }
        [name] => {
            let key = schema
                .components
                .get(name)
                .map_or(name.as_str(), |c| c.type_key.as_str());
            let ty = schema
                .types
                .get(key)
                .with_context(|| format!("타입 `{name}`가 스키마에 없습니다"))?;
            if options.json {
                println!("{}", serde_json::to_string_pretty(ty)?);
            } else {
                println!("{key}  ({})", ty.path);
                if !ty.docs.is_empty() {
                    println!("  {}", ty.docs);
                }
                match &ty.kind {
                    KindSchema::Struct { fields } | KindSchema::TupleStruct { fields } => {
                        for f in fields {
                            println!("  {:<12} {:<12} {}", f.name, f.type_key, f.docs);
                        }
                    }
                    KindSchema::Enum { variants } => {
                        for v in variants {
                            println!("  {:<12} ({}) {}", v.name, v.shape, v.docs);
                        }
                    }
                    other => println!("  {other:?}"),
                }
                if let Some(component) = schema.components.get(name) {
                    println!("  기본값: {}", component.default);
                }
            }
        }
        _ => bail!("타입 이름은 하나만\n{}", usage()),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{check_roots, parse_options};

    #[test]
    fn check_defaults_to_assets_folder() {
        let args = ["--assets".to_owned(), "game/data".to_owned()];
        let options = parse_options(&args).unwrap();
        assert_eq!(check_roots(&options), [PathBuf::from("game/data")]);
        let options = parse_options(&[]).unwrap();
        assert_eq!(check_roots(&options), [PathBuf::from("assets")]);
        let options = parse_options(&["a".to_owned(), "b".to_owned()]).unwrap();
        assert_eq!(
            check_roots(&options),
            [PathBuf::from("a"), PathBuf::from("b")]
        );
    }
}
