//! M63 AI 스모크: `rengine package lantern --web`으로 웹 묶음(wasm32 + WebGPU)을 만들고, wasm 모듈·`start` 내보내기·index.html·에셋 묶음 색인(첫 씬 포함)을 확인한다. wasm32 타깃이나 wasm-bindgen이 없으면 건너뛴다고 알린다.

use std::path::Path;
use std::process::Command;

use anyhow::{Result, bail};

fn has_tools() -> bool {
    let target = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("wasm32-unknown-unknown"));
    let bindgen = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    target && bindgen
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    if !has_tools() {
        println!(
            "    M63 웹 빌드: 건너뜀 — wasm32-unknown-unknown 타깃 또는 wasm-bindgen-cli가 없음 (rustup target add wasm32-unknown-unknown; cargo install wasm-bindgen-cli --version <Cargo.lock 판>)"
        );
        return Ok(());
    }
    let dist = out.join("m63");
    let _ = std::fs::remove_dir_all(&dist);
    crate::cargo(
        root,
        &[
            "run",
            "--quiet",
            "-p",
            "engine_cli",
            "--",
            "package",
            "lantern",
            "--web",
            "--out",
            crate::path_str(&dist)?,
        ],
    )?;
    let dir = dist.join("lantern-web");
    let wasm = std::fs::metadata(dir.join("lantern_web_bg.wasm")).map_or(0, |m| m.len());
    let js = std::fs::read_to_string(dir.join("lantern_web.js")).unwrap_or_default();
    let page = std::fs::read_to_string(dir.join("index.html")).unwrap_or_default();
    let pak = std::fs::read(dir.join("assets.pak")).unwrap_or_default();
    let head = String::from_utf8_lossy(&pak[..pak.len().min(64 * 1024)]).into_owned();
    let files: usize = head
        .lines()
        .nth(1)
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let scene = head.contains("scenes/lantern_1.scene.ron\t");
    if wasm < 1_000_000
        || !js.contains("export function start")
        || !page.contains("navigator.gpu")
        || !page.contains("assets.pak")
        || !head.starts_with("RPAK1\n")
        || !scene
    {
        bail!(
            "M63 웹 묶음 어긋남: wasm {wasm} B, start 내보냄 {}, index.html WebGPU 확인 {}, 묶음 파일 {files} (첫 씬 {scene})",
            js.contains("export function start"),
            page.contains("navigator.gpu")
        );
    }
    println!(
        "    M63 웹 빌드 (AI): lantern → wasm32 + WebGPU — wasm {} KB, JS 바인딩 start 내보냄, index.html(WebGPU 확인·assets.pak 내려받기), 에셋 묶음 {files}파일 {} KB (scenes/lantern_1 포함). 브라우저 실행은 사람이 확인",
        wasm / 1024,
        pak.len() / 1024
    );
    Ok(())
}
