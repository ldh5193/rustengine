//! `cargo xtask <명령>` — 사람·AI 에이전트·CI가 똑같이 쓰는 저장소 도구.
//!
//! ```text
//! cargo xtask check    포맷 → clippy → 테스트 → 의존성(cargo-deny) → 정책 → 헤드리스 스모크
//! cargo xtask policy   정책 검사만
//! cargo xtask smoke    헤드리스 스모크 테스트만
//! cargo xtask budget   경량성 예산 (릴리스 크기·의존성 수) + 프레임 비용 측정
//! cargo xtask gen-sounds  예제 효과음(assets/audio/*.wav)을 합성 (M11)
//! ```
//! 코딩 표준(`docs/CODING_STANDARD.md`)의 규칙 중 rustfmt·clippy가 못 잡는 것을 여기서 강제한다.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI 도구: 표준 출력이 곧 사용자 인터페이스"
)]

mod budget;
mod graph_smoke;
mod m10_smoke;
mod m11_smoke;
mod m12_smoke;
mod m13_smoke;
mod m14_smoke;
mod m15_smoke;
mod m16_smoke;
mod m17_smoke;
mod m18_smoke;
mod m3_smoke;
mod m4_smoke;
mod m5_smoke;
mod m6_smoke;
mod m7_smoke;
mod m8_smoke;
mod m9_smoke;
mod mcp_smoke;
mod policy;
mod sounds;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, bail};

fn main() -> Result<()> {
    let root = workspace_root()?;
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "check" => check(&root),
        "policy" => step("policy", || policy::check(&root)),
        "smoke" => step("smoke", || smoke(&root)),
        // 멀티플레이 스모크만 (반복 실행용)
        "smoke-m8" => step("smoke-m8", || {
            m8_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m9" => step("smoke-m9", || {
            m9_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m10" => step("smoke-m10", || {
            m10_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m11" => step("smoke-m11", || {
            m11_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m12" => step("smoke-m12", || {
            m12_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m13" => step("smoke-m13", || {
            m13_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m14" => step("smoke-m14", || {
            m14_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m15" => step("smoke-m15", || {
            m15_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m16" => step("smoke-m16", || {
            m16_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m17" => step("smoke-m17", || {
            m17_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "smoke-m18" => step("smoke-m18", || {
            m18_smoke::run(&root, &root.join("target").join("smoke"))
        }),
        "budget" => step("budget", || budget::check(&root)),
        "gen-sounds" => step("gen-sounds", || sounds::run(&root)),
        _ => {
            eprintln!("사용법: cargo xtask <check|policy|smoke|budget>");
            bail!("알 수 없는 명령: `{task}`")
        }
    }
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

/// 헤드리스 스모크 테스트: 정상 실행과 크래시 리포트 경로를 실제 바이너리로 확인한다.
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

    // 1) 정상 실행: 120프레임 후 종료 코드 0, JSON 로그에 frame 120 종료 기록
    let status = hello(&["--frames", "120"])?;
    if !status.success() {
        bail!("정상 실행이 실패함: {status}");
    }
    let log = single_file(&logs)?;
    let text = std::fs::read_to_string(&log)?;
    let last = text.lines().last().context("로그가 비어 있음")?;
    let value: serde_like::Line = serde_like::parse(last)?;
    if value.frame != 120 || value.message != "종료" {
        bail!("마지막 로그가 예상과 다름: {last}");
    }
    println!(
        "    정상 실행: 종료 코드 0, 로그 {}줄, 마지막 frame={}",
        text.lines().count(),
        value.frame
    );

    // 2) 의도된 크래시: 0이 아닌 종료 코드 + 크래시 리포트 생성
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
    m3_smoke::run(root, &out)?;
    m4_smoke::run(root, &out)?;
    m5_smoke::run(root, &out)?;
    m6_smoke::run(root, &out)?;
    m7_smoke::run(root, &out)?;
    m8_smoke::run(root, &out)?;
    m9_smoke::run(root, &out)?;
    m10_smoke::run(root, &out)?;
    m11_smoke::run(root, &out)?;
    m12_smoke::run(root, &out)?;
    m13_smoke::run(root, &out)?;
    m14_smoke::run(root, &out)?;
    m15_smoke::run(root, &out)?;
    m16_smoke::run(root, &out)?;
    m17_smoke::run(root, &out)?;
    m18_smoke::run(root, &out)
}

/// 씬 왕복: 텍스트 씬 로드 → 120프레임 → 저장, 스키마 내보내기 → rengine으로 검사·비교.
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
    let rengine = |args: &[&str]| -> Result<std::process::Output> {
        Command::new(env!("CARGO"))
            .args(["run", "--quiet", "-p", "engine_cli", "--"])
            .args(args)
            .args(["--schema", path_str(&schema)?])
            .current_dir(root)
            .output()
            .context("rengine 실행 실패")
    };
    // 스키마는 게임마다 다르다 (등록한 컴포넌트가 다름): 각 씬을 그 게임의 스키마로 검사한다.
    check_with_game_schema(root, out, "dodge", "assets/scenes/dodge.scene.ron")?;
    check_with_game_schema(root, out, "swarm", "assets/scenes/swarm.scene.ron")?;
    check_with_game_schema(root, out, "viewer3d", "assets/scenes/viewer3d.scene.ron")?;
    let check = rengine(&["asset", "check", "assets/scenes/demo.scene.ron"])?;
    if !check.status.success() {
        bail!(
            "rengine asset check 실패:\n{}",
            String::from_utf8_lossy(&check.stdout)
        );
    }
    let diff = rengine(&[
        "asset",
        "diff",
        "assets/scenes/demo.scene.ron",
        path_str(&saved)?,
    ])?;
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

/// 게임을 1프레임 돌려 스키마를 내보낸 뒤 그 스키마로 씬을 검사한다.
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
    let check = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "-p",
            "engine_cli",
            "--",
            "asset",
            "check",
            scene,
        ])
        .args(["--schema", path_str(&schema)?])
        .current_dir(root)
        .output()
        .context("rengine 실행 실패")?;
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

/// 의존성을 늘리지 않으려고 로그 한 줄에서 필요한 두 필드만 뽑는 최소 파서.
mod serde_like {
    use anyhow::{Context, Result};

    pub struct Line {
        pub frame: u64,
        pub message: String,
    }

    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        let start = line.find(&format!("\"{key}\":"))? + key.len() + 3;
        let rest = &line[start..];
        if let Some(stripped) = rest.strip_prefix('"') {
            stripped.split('"').next()
        } else {
            rest.split([',', '}']).next()
        }
    }

    pub fn parse(line: &str) -> Result<Line> {
        Ok(Line {
            frame: field(line, "frame").context("frame 없음")?.parse()?,
            message: field(line, "message").context("message 없음")?.to_owned(),
        })
    }
}
