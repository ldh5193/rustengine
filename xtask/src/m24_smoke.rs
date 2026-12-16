//! M24 스모크: `rengine package`로 묶고, zip만 깨끗한 폴더에 풀어 다른 작업 폴더에서 실행한다.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::mcp_smoke::exe;
use crate::path_str;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(root, &["build", "--quiet", "-p", "engine_cli"])?;
    let out = out.join("m24");
    let _ = std::fs::remove_dir_all(&out);
    let packed = out.join("packed");
    let report = Command::new(exe(root, "rengine"))
        .args(["package", "dodge", "--debug", "--out", path_str(&packed)?])
        .current_dir(root)
        .output()
        .context("rengine package 실행")?;
    let text = String::from_utf8_lossy(&report.stdout).into_owned();
    if !report.status.success() || !text.contains("오류 로그 0줄") {
        bail!(
            "묶기 실패:\n{text}{}",
            String::from_utf8_lossy(&report.stderr)
        );
    }
    let zip = packed.join(format!("dodge-{}.zip", std::env::consts::OS));
    let clean = out.join("clean");
    std::fs::create_dir_all(&clean)?;
    let unpacked = Command::new("tar")
        .args(["-x", "-f", path_str(&zip)?])
        .current_dir(&clean)
        .status()
        .context("zip 풀기")?;
    if !unpacked.success() {
        bail!("zip 풀기 실패");
    }
    let game = clean
        .join("dodge")
        .join(format!("dodge{}", std::env::consts::EXE_SUFFIX));
    let elsewhere = out.join("elsewhere");
    std::fs::create_dir_all(&elsewhere)?;
    let ran = Command::new(&game)
        .args(["--headless", "--frames", "90", "--title"])
        .args(["--log-dir", "logs", "--data-dir", "."])
        .current_dir(&elsewhere)
        .output()
        .context("푼 게임 실행")?;
    let logs: String = std::fs::read_dir(elsewhere.join("logs"))?
        .filter_map(Result::ok)
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect();
    let errors = logs
        .lines()
        .filter(|l| l.contains("\"level\":\"ERROR\""))
        .count();
    if !ran.status.success() || errors > 0 || !logs.contains("씬 바꿈") {
        bail!(
            "푼 게임이 제대로 돌지 않음: 종료 {:?}, 오류 {errors}줄",
            ran.status.code()
        );
    }
    let size = std::fs::metadata(&zip)?.len() / 1024;
    println!(
        "    M24 배포 묶음: rengine package dodge → 검사 통과 → zip {size} KB를 깨끗한 폴더에 풀기 → 다른 작업 폴더에서 --title 실행: 에셋은 실행 파일 옆에서, 타이틀 씬 바꿈, 오류 0줄"
    );
    Ok(())
}
