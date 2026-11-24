//! M3 완료 기준의 AI 쪽 절반을 자동화한 스모크 테스트:
//! "보이지 않는 적이 플레이어를 때린다" — AI가 MCP로 원인을 찾아 고치고, 스크린숏으로 확인한다.
//!
//! ```text
//! dodge --headless --offscreen --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① Chaser를 가진 엔티티 찾기 → ② 각각 entity_get → ③ Sprite.color.a == 0 발견
//!   ④ 고치기 전 스크린숏 → ⑤ component_set color.a = 1 → ⑥ 고친 뒤 스크린숏
//!   ⑦ PNG를 직접 읽어 그 자리 픽셀이 배경색 → 슬라임 초록색으로 바뀌었는지 확인
//! ```
//! 사람 쪽 절반(인스펙터)은 `engine_devtools`의 테스트가 같은 명령 경로를 확인한다.

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::mcp_smoke::{KillOnDrop, exe, start_bridge, wait_for};
use crate::path_str;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m3");
    let info = out.join("remote.json");
    let before_png = out.join("before.png");
    let after_png = out.join("after.png");
    let game = Command::new(exe(root, "dodge"))
        .args([
            "--headless",
            "--offscreen",
            "--size",
            &format!("{WIDTH}x{HEIGHT}"),
        ])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m3", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.request("tools/list", &json!({}))?;

    mcp.tool("time_pause", &json!({}))?;
    let chasers = mcp.tool("world_query", &json!({ "with": ["Chaser"] }))?;
    let mut invisible = None;
    for entity in chasers["entities"].as_array().context("entities")? {
        let id = entity["id"].as_str().context("id")?;
        let detail = mcp.tool("entity_get", &json!({ "entity": id }))?;
        let alpha = detail["components"]["Sprite"]["color"]["a"]
            .as_f64()
            .unwrap_or(1.0);
        if alpha < 0.01 {
            invisible = Some(detail);
        }
    }
    let Some(ghost) = invisible else {
        bail!("알파 0인 추적자를 찾지 못함: {chasers}");
    };
    let name = ghost["name"].as_str().unwrap_or_default().to_owned();
    let position = &ghost["components"]["Transform"]["translation"];
    let (x, y) = (
        position["x"].as_f64().context("x")?,
        position["y"].as_f64().context("y")?,
    );
    let camera = mcp.tool("entity_get", &json!({ "entity": "Camera" }))?;
    let zoom = camera["components"]["Camera2d"]["zoom"]
        .as_f64()
        .unwrap_or(1.0);

    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(&before_png)? }),
    )?;
    mcp.tool(
        "component_set",
        &json!({ "entity": name, "component": "Sprite", "path": "color.a", "value": 1.0 }),
    )?;
    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(&after_png)? }),
    )?;
    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("dodge 종료 상태 {status}");
    }

    // 카메라는 원점 → 화면 가운데. y는 화면에서 아래로 증가.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "화면 좌표 (0..해상도)"
    )]
    let (px, py) = (
        (f64::from(WIDTH) / 2.0 + x * zoom) as u32,
        (f64::from(HEIGHT) / 2.0 - y * zoom) as u32,
    );
    if px == 0 || py == 0 || px >= WIDTH || py >= HEIGHT {
        bail!("{name}({x}, {y})이 화면 밖입니다 (확대 {zoom}, {WIDTH}x{HEIGHT})");
    }
    let before = pixel(&before_png, px, py)?;
    let after = pixel(&after_png, px, py)?;
    if !(before[1] < 80 && after[1] > 150 && after[1] > after[0]) {
        bail!("({px},{py}) 픽셀이 예상과 다름: 고치기 전 {before:?}, 고친 뒤 {after:?}");
    }
    println!(
        "    M3 시나리오 (AI): 추적자 {}개 조사 → {name}의 Sprite.color.a = 0 발견 → 1로 수정 → 스크린숏 ({px},{py}) 픽셀 {before:?} → {after:?}",
        chasers["count"]
    );
    Ok(())
}

/// PNG의 한 픽셀 (RGBA).
pub(crate) fn pixel(path: &Path, x: u32, y: u32) -> Result<[u8; 4]> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    let info = reader.next_frame(&mut buffer)?;
    if info.color_type != png::ColorType::Rgba || x >= info.width || y >= info.height {
        bail!(
            "{}: 예상과 다른 이미지 ({:?} {}x{})",
            path.display(),
            info.color_type,
            info.width,
            info.height
        );
    }
    let i = ((y * info.width + x) * 4) as usize;
    Ok([buffer[i], buffer[i + 1], buffer[i + 2], buffer[i + 3]])
}
