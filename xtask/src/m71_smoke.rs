//! M71 AI 스모크 (실행 환경 호환성): 이 컴퓨터의 GPU 백엔드마다 같은 화면이 나오는지, 잘못 고른 GPU·장치 손실이 종료 코드 2로 끝나는지, 출시 묶음이 한글 경로·다른 작업 폴더에서 사용자 데이터 폴더에 쓰는지 확인한다.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, exe};
use crate::path_str;
use crate::smoke_util::{game, launch, mean_diff, quiet, shot};

/// 백엔드가 달라도 같은 장면이면 넘지 않아야 하는 평균 밝기 차 (0..255).
const MAX_BACKEND_DIFF: f64 = 4.0;

/// 화면을 찍기 전에 진행하는 틱 수.
const WARMUP: u32 = 20;

/// 게임을 `--gpu` 조건으로 띄워 (쓰인 어댑터, 고를 수 있던 어댑터들, 화면)을 얻는다.
fn capture(
    root: &Path,
    out: &Path,
    name: &str,
    gpu: Option<&str>,
) -> Result<(Json, Json, Vec<u8>)> {
    let label = gpu.unwrap_or("default");
    let dir = out.join(format!("{name}-{label}"));
    let mut args = vec!["--headless", "--offscreen", "--size", "640x360"];
    if let Some(gpu) = gpu {
        args.extend(["--gpu", gpu]);
    }
    let (mut child, mut mcp) = launch(root, &dir, name, "xtask-m71", &args)?;
    mcp.tool("time_step", &json!({ "frames": WARMUP }))?;
    let info = mcp.tool("render_gpu", &json!({}))?;
    let image = shot(&mut mcp, &dir.join("shot.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    Ok((info["adapter"].clone(), info["available"].clone(), image.1))
}

/// 고를 수 있는 어댑터에서 시험할 `--gpu` 값들 (기본으로 쓰인 것 제외, 기능을 다 갖춘 것만).
fn selectors(used: &Json, available: &Json) -> Vec<String> {
    let key = |a: &Json| {
        if a["software"] == true {
            "software".to_owned()
        } else {
            a["backend"].as_str().unwrap_or_default().to_lowercase()
        }
    };
    let mut out: Vec<String> = Vec::new();
    for adapter in available.as_array().into_iter().flatten() {
        let k = key(adapter);
        if adapter["full"] == true && k != key(used) && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// 백엔드마다 같은 장면을 그려 기본 백엔드의 화면과 비교한다.
fn backends(root: &Path, out: &Path, name: &str) -> Result<()> {
    let (used, available, base) = capture(root, out, name, None)?;
    let mut report = Vec::new();
    for selector in selectors(&used, &available) {
        let (adapter, _, image) = capture(root, out, name, Some(&selector))?;
        let software = adapter["software"] == true;
        let backend = adapter["backend"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        if (selector == "software") != software || (!software && backend != selector) {
            bail!("{name}: --gpu {selector}인데 {adapter}가 쓰임");
        }
        let diff = mean_diff(&base, &image);
        if diff > MAX_BACKEND_DIFF {
            bail!("{name}: {selector} 화면이 기본({used})과 다름: 평균 차 {diff:.2}");
        }
        report.push(format!("{selector} 차이 {diff:.2}"));
    }
    if report.is_empty() {
        report.push("다른 백엔드 없음".to_owned());
    }
    println!(
        "    {name}: 기본 {} ({}), {}",
        used["name"].as_str().unwrap_or_default(),
        used["backend"].as_str().unwrap_or_default(),
        report.join(", ")
    );
    Ok(())
}

/// 폴더 안 로그 파일을 모두 이어 붙인다.
fn logs(dir: &Path) -> String {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect()
}

/// 없는 GPU를 고르면 고를 수 있는 목록을 남기고 종료 코드 2로 끝난다.
fn bad_selection(root: &Path, out: &Path) -> Result<()> {
    let dir = out.join("bad-gpu");
    let status = game(root, "viewer3d")
        .args(["--headless", "--offscreen", "--frames", "5"])
        .args(["--gpu", "no-such-gpu", "--log-dir", path_str(&dir)?])
        .status()
        .context("viewer3d 실행")?;
    let log = logs(&dir);
    if status.code() != Some(2) || !log.contains("맞는 GPU 어댑터가 없음") {
        bail!("없는 GPU를 골랐는데 종료 {:?}", status.code());
    }
    Ok(())
}

/// 프로세스가 끝나기를 기다린다 (끝나지 않으면 `None`).
fn wait_exit(child: &mut KillOnDrop, limit: Duration) -> Option<i32> {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.0.try_wait() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// 실행 중 GPU 장치를 잃으면 안내를 남기고 종료 코드 2로 끝난다 (패닉 아님).
fn device_loss(root: &Path, out: &Path) -> Result<()> {
    let dir = out.join("device-loss");
    let (mut child, mut mcp) = launch(
        root,
        &dir,
        "viewer3d",
        "xtask-m71",
        &["--headless", "--offscreen", "--size", "640x360"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    mcp.tool("render_lose_device", &json!({}))?;
    // 게임이 끝나면서 연결이 끊길 수 있다.
    let _ = mcp.tool("time_step", &json!({ "frames": 5 }));
    let code = wait_exit(&mut child, Duration::from_secs(30));
    let log = logs(&dir.join("logs"));
    if code != Some(2) || !log.contains("그래픽 장치와의 연결이 끊어졌습니다") {
        bail!("장치 손실 뒤 종료 {code:?} (2여야 함)");
    }
    Ok(())
}

/// Windows 실행 파일의 서브시스템 번호 (2 = 창, 3 = 콘솔).
fn pe_subsystem(bytes: &[u8]) -> Option<u16> {
    let at = |offset: usize, len: usize| bytes.get(offset..offset + len);
    let header = u32::from_le_bytes(at(0x3C, 4)?.try_into().ok()?) as usize;
    Some(u16::from_le_bytes(
        at(header + 24 + 68, 2)?.try_into().ok()?,
    ))
}

/// 사용자 데이터 폴더를 `base`로 돌렸을 때 게임이 쓰는 폴더.
fn data_dir(base: &Path, game: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        base.join("Library/Application Support").join(game)
    } else {
        base.join(game)
    }
}

/// 출시 묶음: 한글·공백 경로, 다른 작업 폴더에서 실행 → 사용자 데이터 폴더에만 쓴다.
fn shipped(root: &Path, out: &Path) -> Result<()> {
    let dist = out.join("한글 폴더 dist");
    let package = Command::new(exe(root, "rengine"))
        .args([
            "package", "dodge", "--debug", "--no-zip", "--ship", "--pak", "--frames", "30",
        ])
        .args(["--out", path_str(&dist)?])
        .current_dir(root)
        .output()
        .context("rengine package 실행")?;
    let game_dir = dist.join("dodge");
    let program = game_dir.join(format!("dodge{}", std::env::consts::EXE_SUFFIX));
    if !package.status.success() || !program.is_file() {
        bail!(
            "출시 묶음 실패: {}\n{}",
            String::from_utf8_lossy(&package.stdout),
            String::from_utf8_lossy(&package.stderr)
        );
    }
    let mut linking = "";
    if cfg!(windows) {
        let bytes = std::fs::read(&program)?;
        let needs_runtime = bytes
            .windows(12)
            .any(|w| w.eq_ignore_ascii_case(b"VCRUNTIME140"));
        let subsystem = pe_subsystem(&bytes);
        if needs_runtime || subsystem != Some(2) {
            bail!(
                "출시 실행 파일: VC 런타임 필요 {needs_runtime}, 서브시스템 {subsystem:?} (2여야 함)"
            );
        }
        linking = ", VC 런타임 불필요·콘솔 창 없음";
    }
    let elsewhere = out.join("elsewhere");
    let user = out.join("사용자 데이터");
    std::fs::create_dir_all(&elsewhere)?;
    std::fs::create_dir_all(&user)?;
    let run = |args: &[&str]| {
        let mut command = Command::new(&program);
        quiet(&mut command, &elsewhere);
        command
            .args(args)
            .env_remove("RENGINE_DATA_DIR")
            .env("LOCALAPPDATA", &user)
            .env("XDG_DATA_HOME", &user)
            .env("HOME", &user)
            .status()
    };
    let played = run(&["--headless", "--frames", "30"]).context("묶음 실행")?;
    let saved = data_dir(&user, "dodge").join("saved");
    let log = logs(&saved.join("logs"));
    let errors = log
        .lines()
        .filter(|l| l.contains("\"level\":\"ERROR\""))
        .count();
    let strays = elsewhere.join("saved").exists() || game_dir.join("saved").exists();
    if !played.success() || log.is_empty() || errors > 0 || strays {
        bail!(
            "묶음 실행: 종료 {:?}, 로그 {}바이트 ({}), 오류 {errors}줄, 다른 곳에 saved 생김 {strays}",
            played.code(),
            log.len(),
            saved.display()
        );
    }
    let diagnosed = run(&["--diagnose"]).context("--diagnose 실행")?;
    let report = std::fs::read_to_string(saved.join("diagnose.txt")).unwrap_or_default();
    if !diagnosed.success() || !report.contains("GPU 어댑터") || !report.contains("운영체제")
    {
        bail!(
            "--diagnose 보고서가 없음: 종료 {:?}\n{report}",
            diagnosed.code()
        );
    }
    println!(
        "    출시 묶음: 한글 경로·다른 작업 폴더에서 30프레임, 로그는 사용자 데이터 폴더, --diagnose 보고서{linking}"
    );
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "viewer3d",
            "-p",
            "lantern",
            "-p",
            "engine_cli",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m71");
    let _ = std::fs::remove_dir_all(&out);
    backends(root, &out, "viewer3d")?;
    backends(root, &out, "lantern")?;
    bad_selection(root, &out)?;
    device_loss(root, &out)?;
    println!("    없는 GPU 고르기·실행 중 장치 손실: 안내를 남기고 종료 코드 2");
    shipped(root, &out)
}
