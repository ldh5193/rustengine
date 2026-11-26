//! 경량성 예산 검사 (설계 §4.15). 측정 가능한 숫자로 "가벼움"을 지킨다.
//!
//! | 측정 | 강제 여부 |
//! |---|---|
//! | 릴리스 실행 파일 크기 | 예산 초과 시 실패 |
//! | 의존 크레이트 수 | 예산 초과 시 실패 |
//! | 헤드리스 프레임당 엔진 비용 | 보고만 (기기·부하에 따라 흔들려 CI 판정에 부적합) |

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, bail};

const FRAMES: u32 = 1_000_000;
/// 물리 측정: 강체 수와 프레임 수 (떨어져 쌓이는 구간 — 잠들기 전이 가장 무겁다).
const PHYSICS_BODIES: u32 = 1000;
const PHYSICS_FRAMES: u32 = 300;

pub fn check(root: &Path) -> Result<()> {
    let budget = read_budget(root)?;
    let mut over = Vec::new();
    let mut report = |key: &str, actual: f64| match budget.get(key) {
        Some(&limit) => {
            let mark = if actual > limit { "초과" } else { "ok" };
            println!("    {key:<18} {actual:>8.1} / 예산 {limit:>6.1}  {mark}");
            if actual > limit {
                over.push(key.to_owned());
            }
        }
        None => println!("    {key:<18} {actual:>8.1} (예산 없음)"),
    };

    // 패키지마다 따로 빌드해야 기능(feature) 합집합 없이 실제 크기가 나온다.
    for package in ["server", "hello"] {
        crate::cargo(root, &["build", "--quiet", "--release", "-p", package])?;
        let exe = root
            .join("target")
            .join("release")
            .join(format!("{package}{}", std::env::consts::EXE_SUFFIX));
        let bytes = std::fs::metadata(&exe)
            .with_context(|| format!("{} 없음", exe.display()))?
            .len();
        report(&format!("exe.{package}.mb"), megabytes(bytes));
    }
    for package in ["server", "hello", "engine_app"] {
        report(
            &format!("deps.{package}"),
            f64::from(dependency_count(root, package)?),
        );
    }

    let ns = headless_frame_cost(root)?;
    println!("    헤드리스 프레임 비용 {ns:>8.0} ns/frame (server, {FRAMES}프레임, 보고만)");
    let us = physics_frame_cost(root)?;
    println!(
        "    2D 물리 강체 {PHYSICS_BODIES}개 {us:>8.0} µs/frame (physics_sandbox, {PHYSICS_FRAMES}프레임 = 쏟아져 쌓이는 동안, 보고만)"
    );

    match render3d_frame_cost(root) {
        Ok((base, per)) => println!(
            "    3D 상자 {CUBES}개 {per:>8.0} µs/frame 추가 (viewer3d 오프스크린 {RENDER_FRAMES}프레임, 기본 장면 {base:.0} µs/frame, GPU 포함, 보고만)"
        ),
        Err(error) => println!("    3D 프레임 비용: 건너뜀 ({error})"),
    }

    if over.is_empty() {
        Ok(())
    } else {
        bail!("예산 초과: {}", over.join(", "))
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "MB 단위 보고용, 정밀도 손실 무관"
)]
fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn read_budget(root: &Path) -> Result<BTreeMap<String, f64>> {
    let text = std::fs::read_to_string(root.join("xtask").join("budget.txt"))
        .context("xtask/budget.txt 읽기 실패")?;
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .with_context(|| format!("예산 줄 형식 오류: {line}"))?;
        map.insert(key.trim().to_owned(), value.trim().parse()?);
    }
    Ok(map)
}

fn dependency_count(root: &Path, package: &str) -> Result<u32> {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "-p", package, "-e", "normal", "--prefix", "none"])
        .current_dir(root)
        .output()
        .context("cargo tree 실행 실패")?;
    let text = String::from_utf8(output.stdout)?;
    let mut unique: Vec<&str> = text.lines().map(|l| l.trim_end_matches(" (*)")).collect();
    unique.sort_unstable();
    unique.dedup();
    // 첫 줄(패키지 자신)은 의존성이 아니다.
    Ok(u32::try_from(unique.len().saturating_sub(1))?)
}

fn headless_frame_cost(root: &Path) -> Result<f64> {
    let exe = root
        .join("target")
        .join("release")
        .join(format!("server{}", std::env::consts::EXE_SUFFIX));
    let out_dir = root.join("target").join("budget");
    let mut best = f64::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let status = Command::new(&exe)
            .args([
                "--frames",
                &FRAMES.to_string(),
                "--log",
                "warn",
                "--log-dir",
            ])
            .arg(&out_dir)
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            bail!("server 실행 실패: {status}");
        }
        best = best.min(started.elapsed().as_secs_f64() * 1e9 / f64::from(FRAMES));
    }
    Ok(best)
}

/// `physics_sandbox --bodies 1000`을 헤드리스로 돌려 프레임당 시간(µs)을 잰다 (시작·종료 포함, 3번 중 최소).
fn physics_frame_cost(root: &Path) -> Result<f64> {
    crate::cargo(
        root,
        &["build", "--quiet", "--release", "-p", "physics_sandbox"],
    )?;
    let exe = root
        .join("target")
        .join("release")
        .join(format!("physics_sandbox{}", std::env::consts::EXE_SUFFIX));
    let out_dir = root.join("target").join("budget");
    let mut best = f64::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        let status = Command::new(&exe)
            .args(["--headless", "--frames", &PHYSICS_FRAMES.to_string()])
            .args(["--bodies", &PHYSICS_BODIES.to_string(), "--log", "warn"])
            .arg("--log-dir")
            .arg(&out_dir)
            .arg("--journal-dir")
            .arg(&out_dir)
            .current_dir(root)
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            bail!("physics_sandbox 실행 실패: {status}");
        }
        best = best.min(started.elapsed().as_secs_f64() * 1e6 / f64::from(PHYSICS_FRAMES));
    }
    Ok(best)
}

const CUBES: u32 = 1000;
const RENDER_FRAMES: u32 = 300;

/// `viewer3d --offscreen`을 상자 0개 / 1000개로 돌려 (기본 장면 µs/frame, 상자 1000개가 더하는 µs/frame).
/// 시작 비용(GPU 초기화·파이프라인)은 둘의 차이에서 빠진다. GPU가 없으면 에러 → 건너뜀.
fn render3d_frame_cost(root: &Path) -> Result<(f64, f64)> {
    crate::cargo(root, &["build", "--quiet", "--release", "-p", "viewer3d"])?;
    let exe = root
        .join("target")
        .join("release")
        .join(format!("viewer3d{}", std::env::consts::EXE_SUFFIX));
    let out_dir = root.join("target").join("budget");
    let run = |cubes: u32, frames: u32| -> Result<f64> {
        let mut best = f64::MAX;
        for _ in 0..3 {
            let started = Instant::now();
            let status = Command::new(&exe)
                .args(["--headless", "--offscreen", "--size", "1280x720"])
                .args(["--frames", &frames.to_string(), "--log", "warn"])
                .args(["--cubes", &cubes.to_string()])
                .arg("--log-dir")
                .arg(&out_dir)
                .arg("--journal-dir")
                .arg(&out_dir)
                .current_dir(root)
                .stderr(Stdio::null())
                .status()?;
            if !status.success() {
                bail!("viewer3d 실행 실패: {status}");
            }
            best = best.min(started.elapsed().as_secs_f64() * 1e6);
        }
        Ok(best)
    };
    // 프레임 수를 달리해 시작 비용을 뺀다: (긴 실행 - 짧은 실행) / 프레임 차이
    let per_frame = |cubes: u32| -> Result<f64> {
        let short = run(cubes, 10)?;
        let long = run(cubes, RENDER_FRAMES + 10)?;
        Ok((long - short) / f64::from(RENDER_FRAMES))
    };
    let base = per_frame(0)?;
    let with = per_frame(CUBES)?;
    Ok((base, with - base))
}
