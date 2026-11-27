//! M10 완료 기준 (설계 §8): RON 그래프 diff와 `graph check`가 엔진 없이 동작한다.
//!
//! ```text
//! guard --headless --frames 1 --export-schema …/schema.json   → …/graphs.json (노드 카탈로그)
//! rengine graph check assets --catalog …/graphs.json           → 저장소의 그래프는 문제 없음
//! (guard.bt.ron을 일부러 망가뜨린 사본)                          → 오류 3개를 정확한 위치로
//! rengine graph diff assets/ai/guard.bt.ron <고친 사본>         → 의미 단위 변경 목록
//! ```

use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

use crate::path_str;

fn rengine(root: &Path, catalog: &Path, args: &[&str]) -> Result<Output> {
    Command::new(env!("CARGO"))
        .args(["run", "--quiet", "-p", "engine_cli", "--", "graph"])
        .args(args)
        .args(["--catalog", path_str(catalog)?])
        .current_dir(root)
        .output()
        .context("rengine 실행 실패")
}

/// 한 군데를 바꾼 사본 (`from`이 정확히 한 번 있어야 함).
fn edited(text: &str, from: &str, to: &str) -> Result<String> {
    if text.matches(from).count() != 1 {
        bail!("guard.bt.ron에 {from:?}가 한 번 있어야 합니다");
    }
    Ok(text.replacen(from, to, 1))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    let out = out.join("graph");
    std::fs::create_dir_all(&out)?;
    let schema = out.join("schema.json");
    let catalog = out.join("graphs.json");
    let status = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "-p",
            "guard",
            "--",
            "--headless",
            "--frames",
            "1",
        ])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--export-schema", path_str(&schema)?])
        .current_dir(root)
        .stderr(Stdio::null())
        .status()
        .context("guard 실행 실패")?;
    if !status.success() || !catalog.exists() {
        bail!("guard 카탈로그 내보내기 실패: {status}");
    }
    let clean = rengine(root, &catalog, &["check", "assets"])?;
    let clean_text = String::from_utf8_lossy(&clean.stdout).into_owned();
    if !clean.status.success() || !clean_text.contains("오류 0개") {
        bail!("저장소 그래프 검사 실패:\n{clean_text}");
    }

    // 일부러 망가뜨린 사본: 종류 오타, 값 타입, 변수 타입 (Vec2 자리에 Entity 키)
    let original = std::fs::read_to_string(root.join("assets/ai/guard.bt.ron"))?;
    let mut broken = edited(&original, "(kind: \"Follow\",", "(kind: \"Folow\",")?;
    broken = edited(
        &broken,
        "params: (seconds: 1.0)",
        "params: (seconds: \"long\")",
    )?;
    broken = edited(
        &broken,
        "(target: \"last_seen\", speed: 110.0)",
        "(target: \"target\", speed: 110.0)",
    )?;
    let broken_path = out.join("broken.bt.ron");
    std::fs::write(&broken_path, &broken)?;
    let check = rengine(root, &catalog, &["check", path_str(&broken_path)?])?;
    let text = String::from_utf8_lossy(&check.stdout).into_owned();
    let expected = [
        "nodes.follow.kind: 모르는 노드 종류 \"Folow\" (혹시 Follow?)",
        "nodes.pause.params.seconds: 실수 값이어야 합니다 (지금: 문자열)",
        "nodes.go_look.params.target: 변수 \"target\"는 Entity 타입인데 여기에는 Vec2가 필요합니다",
    ];
    if check.status.code() != Some(1)
        || expected.iter().any(|e| !text.contains(e))
        || !text.contains("오류 3개")
    {
        bail!(
            "망가진 그래프 검사 결과가 예상과 다름 (종료 {:?}):\n{text}",
            check.status.code()
        );
    }

    // 고친 사본: 매개변수 하나, 노드 하나 추가(+엣지), 주석은 레이아웃처럼 의미가 있으니 diff에 나옴
    let mut tuned = edited(
        &original,
        "speed: 150.0, accept_radius: 22.0",
        "speed: 170.0, accept_radius: 22.0",
    )?;
    tuned = edited(
        &tuned,
        "        \"root\": (kind: \"Root\"),\n",
        "        \"root\": (kind: \"Root\"),\n        \"shout\": (kind: \"Wait\", params: (seconds: 0.3)),\n",
    )?;
    tuned = edited(
        &tuned,
        "        (from: \"chase.2\", to: \"forget_caught.in\"),\n",
        "        (from: \"chase.2\", to: \"forget_caught.in\"),\n        (from: \"chase.3\", to: \"shout.in\"),\n",
    )?;
    let tuned_path = out.join("tuned.bt.ron");
    std::fs::write(&tuned_path, &tuned)?;
    let diff = rengine(
        root,
        &catalog,
        &["diff", "assets/ai/guard.bt.ron", path_str(&tuned_path)?],
    )?;
    let diff_text = String::from_utf8_lossy(&diff.stdout).into_owned();
    let lines: Vec<&str> = diff_text.lines().collect();
    let want = [
        "~ nodes.follow.params.speed: 150.0 → 170.0",
        "+ nodes.shout  Wait",
        "+ edges  chase.3 → shout.in",
    ];
    if lines != want {
        bail!("그래프 diff가 예상과 다름:\n{diff_text}");
    }
    println!(
        "    M10 그래프 (rengine): 저장소 그래프 검사 통과 → 망가진 사본 오류 3개 (종류 오타·값 타입·변수 타입) → diff {}줄: {}",
        lines.len(),
        lines.join(" / ")
    );
    Ok(())
}
