//! `cargo xtask <명령>`: 검사(check·policy·smoke·budget)와 효과음 생성을 하는 저장소 도구.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI 도구: 표준 출력이 곧 사용자 인터페이스"
)]

mod budget;
mod dist;
mod graph_smoke;
mod layers;
mod m10_smoke;
mod m11_smoke;
mod m12_smoke;
mod m13_smoke;
mod m14_smoke;
mod m15_smoke;
mod m16_smoke;
mod m17_smoke;
mod m18_smoke;
mod m19_smoke;
mod m20_smoke;
mod m21_smoke;
mod m22_smoke;
mod m23_smoke;
mod m24_smoke;
mod m25_smoke;
mod m26_smoke;
mod m27_smoke;
mod m28_smoke;
mod m29_smoke;
mod m30_smoke;
mod m31_smoke;
mod m32_smoke;
mod m33_smoke;
mod m34_smoke;
mod m35_smoke;
mod m36_smoke;
mod m37_smoke;
mod m38_smoke;
mod m39_smoke;
mod m3_smoke;
mod m40_smoke;
mod m41_smoke;
mod m42_smoke;
mod m43_smoke;
mod m44_smoke;
mod m45_smoke;
mod m46_smoke;
mod m47_smoke;
mod m48_smoke;
mod m49_smoke;
mod m4_smoke;
mod m50_smoke;
mod m51_smoke;
mod m52_smoke;
mod m53_smoke;
mod m54_smoke;
mod m55_smoke;
mod m56_smoke;
mod m57_smoke;
mod m58_smoke;
mod m59_smoke;
mod m5_smoke;
mod m60_smoke;
mod m61_smoke;
mod m62_smoke;
mod m63_smoke;
mod m64_smoke;
mod m65_smoke;
mod m66_smoke;
mod m67_smoke;
mod m68_smoke;
mod m69_smoke;
mod m6_smoke;
mod m71_smoke;
mod m72_smoke;
mod m73_smoke;
mod m74_smoke;
mod m75_smoke;
mod m76_smoke;
mod m77_smoke;
mod m78_smoke;
mod m7_smoke;
mod m8_smoke;
mod m9_smoke;
mod mcp_smoke;
mod policy;
mod smoke_util;
mod sounds;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, bail};

/// 마일스톤 AI 스모크 (`cargo xtask smoke-mN`, 전체 스모크는 이 순서로).
type SmokeFn = fn(&Path, &Path) -> Result<()>;

const MILESTONE_SMOKES: &[(&str, SmokeFn)] = &[
    ("smoke-m3", m3_smoke::run),
    ("smoke-m4", m4_smoke::run),
    ("smoke-m5", m5_smoke::run),
    ("smoke-m6", m6_smoke::run),
    ("smoke-m7", m7_smoke::run),
    ("smoke-m8", m8_smoke::run),
    ("smoke-m9", m9_smoke::run),
    ("smoke-m10", m10_smoke::run),
    ("smoke-m11", m11_smoke::run),
    ("smoke-m12", m12_smoke::run),
    ("smoke-m13", m13_smoke::run),
    ("smoke-m14", m14_smoke::run),
    ("smoke-m15", m15_smoke::run),
    ("smoke-m16", m16_smoke::run),
    ("smoke-m17", m17_smoke::run),
    ("smoke-m18", m18_smoke::run),
    ("smoke-m19", m19_smoke::run),
    ("smoke-m20", m20_smoke::run),
    ("smoke-m21", m21_smoke::run),
    ("smoke-m22", m22_smoke::run),
    ("smoke-m23", m23_smoke::run),
    ("smoke-m24", m24_smoke::run),
    ("smoke-m25", m25_smoke::run),
    ("smoke-m26", m26_smoke::run),
    ("smoke-m27", m27_smoke::run),
    ("smoke-m28", m28_smoke::run),
    ("smoke-m29", m29_smoke::run),
    ("smoke-m30", m30_smoke::run),
    ("smoke-m31", m31_smoke::run),
    ("smoke-m32", m32_smoke::run),
    ("smoke-m33", m33_smoke::run),
    ("smoke-m34", m34_smoke::run),
    ("smoke-m35", m35_smoke::run),
    ("smoke-m36", m36_smoke::run),
    ("smoke-m37", m37_smoke::run),
    ("smoke-m38", m38_smoke::run),
    ("smoke-m39", m39_smoke::run),
    ("smoke-m40", m40_smoke::run),
    ("smoke-m41", m41_smoke::run),
    ("smoke-m42", m42_smoke::run),
    ("smoke-m43", m43_smoke::run),
    ("smoke-m44", m44_smoke::run),
    ("smoke-m45", m45_smoke::run),
    ("smoke-m46", m46_smoke::run),
    ("smoke-m47", m47_smoke::run),
    ("smoke-m48", m48_smoke::run),
    ("smoke-m49", m49_smoke::run),
    ("smoke-m50", m50_smoke::run),
    ("smoke-m51", m51_smoke::run),
    ("smoke-m52", m52_smoke::run),
    ("smoke-m53", m53_smoke::run),
    ("smoke-m54", m54_smoke::run),
    ("smoke-m55", m55_smoke::run),
    ("smoke-m56", m56_smoke::run),
    ("smoke-m57", m57_smoke::run),
    ("smoke-m58", m58_smoke::run),
    ("smoke-m59", m59_smoke::run),
    ("smoke-m60", m60_smoke::run),
    ("smoke-m61", m61_smoke::run),
    ("smoke-m62", m62_smoke::run),
    ("smoke-m63", m63_smoke::run),
    ("smoke-m64", m64_smoke::run),
    ("smoke-m65", m65_smoke::run),
    ("smoke-m66", m66_smoke::run),
    ("smoke-m67", m67_smoke::run),
    ("smoke-m68", m68_smoke::run),
    ("smoke-m69", m69_smoke::run),
    ("smoke-m71", m71_smoke::run),
    ("smoke-m72", m72_smoke::run),
    ("smoke-m73", m73_smoke::run),
    ("smoke-m74", m74_smoke::run),
    ("smoke-m75", m75_smoke::run),
    ("smoke-m76", m76_smoke::run),
    ("smoke-m77", m77_smoke::run),
    ("smoke-m78", m78_smoke::run),
];

fn milestone(name: &str) -> Option<SmokeFn> {
    MILESTONE_SMOKES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, run)| *run)
}

fn main() -> Result<()> {
    let root = workspace_root()?;
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "check" => check(&root),
        "policy" => step("policy", || policy::check(&root)),
        "smoke" => step("smoke", || smoke(&root)),
        name if milestone(name).is_some() => {
            let run = milestone(name).context("스모크 없음")?;
            step(name, || run(&root, &root.join("target").join("smoke")))
        }
        "dist" => step("dist", || dist::run(&root)),
        "budget" => step("budget", || budget::check(&root)),
        "gen-sounds" => step("gen-sounds", || sounds::run(&root)),
        "install" => step("install", || install(&root)),
        _ => {
            eprintln!(
                "사용법: cargo xtask <check|policy|smoke|smoke-m3..smoke-m78|dist|budget|gen-sounds|install>"
            );
            bail!("알 수 없는 명령: `{task}`")
        }
    }
}

/// 도구(`rengine`·`rengine-editor`·`rengine-mcp`)를 cargo 실행 파일 폴더에 설치한다.
fn install(root: &Path) -> Result<()> {
    for tool in ["engine_cli", "engine_editor", "engine_mcp"] {
        let path = format!("tools/{tool}");
        cargo(root, &["install", "--locked", "--path", &path])?;
    }
    Ok(())
}

fn workspace_root() -> Result<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .context("xtask 상위 디렉터리를 찾을 수 없음")
}

fn check(root: &Path) -> Result<()> {
    let started = Instant::now();
    step("fmt", || cargo(root, &["fmt", "--all", "--", "--check"]))?;
    step("clippy", || {
        cargo(
            root,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )
    })?;
    step("clippy (all features)", || {
        cargo(
            root,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--",
                "-D",
                "warnings",
            ],
        )
    })?;
    step("test", || cargo(root, &["test", "--workspace", "--quiet"]))?;
    step("deny", || {
        cargo(root, &["deny", "--log-level", "error", "check"])
    })?;
    step("policy", || policy::check(root))?;
    step("smoke", || smoke(root))?;
    println!(
        "\n모든 검사 통과 ({:.1}초)",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn step(name: &str, f: impl FnOnce() -> Result<()>) -> Result<()> {
    println!("==> {name}");
    let started = Instant::now();
    f().with_context(|| format!("검사 단계 `{name}` 실패"))?;
    println!("    ok ({:.1}초)", started.elapsed().as_secs_f64());
    Ok(())
}

pub(crate) fn cargo(root: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new(env!("CARGO"))
        .args(args)
        .current_dir(root)
        .status()
        .with_context(|| format!("cargo {} 실행 실패", args.join(" ")))?;
    if !status.success() {
        bail!("cargo {} → {status}", args.join(" "));
    }
    Ok(())
}

fn smoke(root: &Path) -> Result<()> {
    let out = root.join("target").join("smoke");
    if out.exists() {
        std::fs::remove_dir_all(&out).context("이전 스모크 결과 삭제 실패")?;
    }
    let logs = out.join("logs");
    let crashes = out.join("crashes");
    let hello = |extra: &[&str]| -> Result<std::process::ExitStatus> {
        let mut args = vec!["run", "--quiet", "-p", "hello", "--", "--headless"];
        args.extend_from_slice(&["--log-dir", path_str(&logs)?]);
        args.extend_from_slice(&["--crash-dir", path_str(&crashes)?]);
        args.extend_from_slice(extra);
        Command::new(env!("CARGO"))
            .args(&args)
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .status()
            .context("hello 실행 실패")
    };

    let status = hello(&["--frames", "120"])?;
    if !status.success() {
        bail!("정상 실행이 실패함: {status}");
    }
    let log = single_file(&logs)?;
    let text = std::fs::read_to_string(&log)?;
    let last = text.lines().last().context("로그가 비어 있음")?;
    let value: serde_json::Value = serde_json::from_str(last)?;
    if value["frame"] != 120 || value["message"] != "종료" {
        bail!("마지막 로그가 예상과 다름: {last}");
    }
    println!(
        "    정상 실행: 종료 코드 0, 로그 {}줄, 마지막 frame={}",
        text.lines().count(),
        value["frame"]
    );

    let status = hello(&["--crash-at-frame", "30"])?;
    if status.success() {
        bail!("크래시 데모가 성공 코드로 끝남");
    }
    let report = single_file(&crashes)?;
    let report_text = std::fs::read_to_string(&report)?;
    if !report_text.contains("\"frame\": 30") {
        bail!("크래시 리포트에 frame 30이 없음: {}", report.display());
    }
    println!("    크래시 실행: {status}, 리포트 {}", report.display());

    scene_smoke(root, &out)?;
    graph_smoke::run(root, &out)?;
    mcp_smoke::run(root, &out)?;
    for (_, run) in MILESTONE_SMOKES {
        run(root, &out)?;
    }
    Ok(())
}

fn scene_smoke(root: &Path, out: &Path) -> Result<()> {
    let schema = out.join("schema.json");
    let saved = out.join("demo.scene.ron");
    let status = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "-p",
            "scene_demo",
            "--",
            "--headless",
            "--frames",
            "120",
        ])
        .args(["--log-dir", path_str(&out.join("scene_logs"))?])
        .args(["--crash-dir", path_str(&out.join("scene_crashes"))?])
        .args([
            "--export-schema",
            path_str(&schema)?,
            "--save",
            path_str(&saved)?,
        ])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .status()
        .context("scene_demo 실행 실패")?;
    if !status.success() || !schema.exists() || !saved.exists() {
        bail!(
            "scene_demo 실패: {status}, 스키마 {}, 저장 {}",
            schema.exists(),
            saved.exists()
        );
    }
    check_with_game_schema(root, out, "dodge", "assets/scenes/dodge.scene.ron")?;
    check_with_game_schema(root, out, "swarm", "assets/scenes/swarm.scene.ron")?;
    check_with_game_schema(root, out, "viewer3d", "assets/scenes/viewer3d.scene.ron")?;
    check_with_game_schema(root, out, "lantern", "assets/scenes/lantern_1.scene.ron")?;
    check_with_game_schema(root, out, "shrine", "assets/scenes/shrine_1.scene.ron")?;
    check_with_game_schema(root, out, "shrine", "assets/scenes/shrine_title.scene.ron")?;
    check_with_game_schema(root, out, "shrine", "assets/scenes/shrine_clear.scene.ron")?;
    check_with_game_schema(root, out, "third_person", "assets/scenes/terrain.scene.ron")?;
    check_with_game_schema(
        root,
        out,
        "third_person",
        "assets/scenes/third_person.scene.ron",
    )?;
    let check = rengine(
        root,
        &schema,
        &["asset", "check", "assets/scenes/demo.scene.ron"],
    )?;
    if !check.status.success() {
        bail!(
            "rengine asset check 실패:\n{}",
            String::from_utf8_lossy(&check.stdout)
        );
    }
    let diff = rengine(
        root,
        &schema,
        &[
            "asset",
            "diff",
            "assets/scenes/demo.scene.ron",
            path_str(&saved)?,
        ],
    )?;
    let diff_text = String::from_utf8_lossy(&diff.stdout);
    if diff_text.trim() != "~ slime  Health.current: 30.0 → 21.999893" {
        bail!("씬 diff가 예상과 다름:\n{diff_text}");
    }
    println!(
        "    씬 왕복: 로드 → 120프레임 → 저장, rengine check 통과, diff = {}",
        diff_text.trim()
    );
    Ok(())
}

/// 게임 스키마로 `rengine`을 돌린다.
fn rengine(root: &Path, schema: &Path, args: &[&str]) -> Result<std::process::Output> {
    Command::new(env!("CARGO"))
        .args(["run", "--quiet", "-p", "engine_cli", "--"])
        .args(args)
        .args(["--schema", path_str(schema)?])
        .current_dir(root)
        .output()
        .context("rengine 실행 실패")
}

fn check_with_game_schema(root: &Path, out: &Path, game: &str, scene: &str) -> Result<()> {
    let schema = out.join(format!("{game}.schema.json"));
    let status = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "-p",
            game,
            "--",
            "--headless",
            "--frames",
            "1",
        ])
        .args(["--log-dir", path_str(&out.join(format!("{game}_logs")))?])
        .args(["--export-schema", path_str(&schema)?])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .status()
        .with_context(|| format!("{game} 실행 실패"))?;
    let check = rengine(root, &schema, &["asset", "check", scene])?;
    if !status.success() || !check.status.success() {
        bail!(
            "{scene} 검사 실패 ({game} {status}):\n{}",
            String::from_utf8_lossy(&check.stdout)
        );
    }
    Ok(())
}

fn path_str(path: &Path) -> Result<&str> {
    path.to_str().context("경로가 UTF-8이 아님")
}

fn single_file(dir: &Path) -> Result<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("{} 읽기 실패", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    if files.len() != 1 {
        bail!("{}에 파일이 {}개 (1개 예상)", dir.display(), files.len());
    }
    files.pop().context("파일 없음")
}
