//! `rengine`: 엔진을 켜지 않고 에셋·스키마·그래프를 검사·조회·비교하는 CLI.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI 도구: 표준 출력이 곧 사용자 인터페이스"
)]

mod aseprite;
mod graphs;
mod live;
mod new;
mod package;

use engine_project::assets;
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
  rengine new <이름> [--dir <폴더>] [--3d] [--engine-path <엔진 저장소> | --engine-git <주소>] [--engine-rev <리비전>]   새 게임 프로젝트 (엔진 저장소 밖)
  rengine live [패키지] [--release] [-- <게임 인자>..]   라이브 코딩: 저장하면 빌드 → 월드 유지한 채 재시작
  rengine package [게임] [--out <폴더>] [--debug] [--no-zip] [--frames N] [--ship] [--pak] [--web]   배포 묶음: 실행 파일 + assets + 안내문, 헤드리스 검사, zip
게임·패키지 이름을 빼면 지금 폴더의 프로젝트에서 엔진을 쓰는 실행 패키지 하나를 고른다.";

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
        ["asset", "import-aseprite", json, rest @ ..] => import_aseprite(json, rest),
        ["asset", "show", ..] => parse_options(&args[2..]).and_then(|o| show(&o)),
        ["asset", "diff", ..] => parse_options(&args[2..]).and_then(|o| diff_files(&o)),
        ["schema", ..] => parse_options(&args[1..]).and_then(|o| schema_cmd(&o)),
        ["graph", ..] => graphs::run(&args[1..]),
        ["new", ..] => new::NewOptions::parse(&args[1..]).and_then(|o| new::run(&o)),
        ["package", ..] => {
            package::PackageOptions::parse(&args[1..]).and_then(|o| package::run(&o))
        }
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

/// `asset import-aseprite <json> [--assets DIR] [--out FILE]`.
fn import_aseprite(json: &str, rest: &[&str]) -> Result<bool> {
    let flag = |name: &str| {
        rest.iter()
            .position(|a| *a == name)
            .and_then(|i| rest.get(i + 1))
            .map(|v| PathBuf::from(*v))
    };
    let assets = flag("--assets").unwrap_or_else(|| PathBuf::from("assets"));
    let out = flag("--out");
    let made = aseprite::import(Path::new(json), &assets, out.as_deref())?;
    println!("{} 만듦", made.display());
    Ok(true)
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

/// 씬·프리팹 파일. 파일을 직접 주면 시트가 아닌 한 씬으로 본다.
fn scene_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if root.is_file() {
        let name = root.to_string_lossy();
        if !name.ends_with(engine_asset::SHEET_SUFFIX)
            && !name.ends_with(engine_asset::PARTICLE_SUFFIX)
            && !name.ends_with(engine_asset::SKELETON_SUFFIX)
        {
            out.push(root.to_path_buf());
        }
        return Ok(());
    }
    files_ending(
        root,
        &[".scene.ron", engine_scene::prefab::PREFAB_SUFFIX],
        out,
    )
}

fn sheet_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    files_ending(
        root,
        &[engine_asset::SHEET_SUFFIX, engine_asset::PARTICLE_SUFFIX],
        out,
    )
}

fn files_ending(root: &Path, suffixes: &[&str], out: &mut Vec<PathBuf>) -> Result<()> {
    if root.is_file() {
        if suffixes.iter().any(|s| root.to_string_lossy().ends_with(s)) {
            out.push(root.to_path_buf());
        }
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("{} 읽기 실패", root.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_ending(&path, suffixes, out)?;
        } else if suffixes.iter().any(|s| path.to_string_lossy().ends_with(s)) {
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
    sheet_files(&options.assets, &mut scenes)?;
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

fn check_roots(options: &Options) -> Vec<PathBuf> {
    if options.positional.is_empty() {
        vec![options.assets.clone()]
    } else {
        options.positional.iter().map(PathBuf::from).collect()
    }
}

fn check(options: &Options) -> Result<bool> {
    let schema = load_schema(&options.schema_path)?;
    let index = options
        .assets
        .is_dir()
        .then(|| engine_asset::AssetIndex::scan(&options.assets, false))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let mut files = Vec::new();
    let mut sheets = Vec::new();
    for root in check_roots(options) {
        scene_files(&root, &mut files)?;
        sheet_files(&root, &mut sheets)?;
    }
    let mut issues = Vec::new();
    for file in &sheets {
        check_sheet(file, index.as_ref(), &mut issues)?;
    }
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
    files.extend(sheets);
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

fn check_sheet(
    file: &Path,
    index: Option<&engine_asset::AssetIndex>,
    issues: &mut Vec<CheckIssue>,
) -> Result<()> {
    let name = file.display().to_string();
    let text = std::fs::read_to_string(file).with_context(|| format!("{name} 읽기 실패"))?;
    let image = if name.ends_with(engine_asset::PARTICLE_SUFFIX) {
        engine_particles::ParticleEffect::parse(&text)
            .map(|e| e.image)
            .map_err(|e| e.to_string())
    } else {
        engine_anim::SpriteSheet::parse(&text)
            .map(|s| Some(s.image))
            .map_err(|e| e.to_string())
    };
    match image {
        Err(message) => issues.push(CheckIssue {
            file: name,
            path: String::new(),
            message,
        }),
        Ok(None) => {}
        Ok(Some(image)) => {
            let image = &image;
            let found = index.is_none_or(|index| {
                image.uid.as_ref().and_then(|u| index.by_uid(u)).is_some()
                    || index.by_path(&image.path).is_some()
            });
            if !found {
                issues.push(CheckIssue {
                    file: name,
                    path: "image".to_owned(),
                    message: format!("이미지 {}를 찾을 수 없습니다", image.path),
                });
            }
        }
    }
    Ok(())
}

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
