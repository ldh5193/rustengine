//! M9 완료 기준의 AI 쪽 확인: AI가 MCP로 3D 뷰어를 조사한다.
//!
//! ```text
//! viewer3d --headless --offscreen --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① render_graph: 패스 순서 shadow → opaque3d → tonemap → main2d, 물체 수
//!   ② glTF: 랜턴의 자식 프리미티브 `Glow#0`이 glTF 메시를 그린다
//!   ③ 그림자: 해 그림자를 켠 화면과 끈 화면을 비교 → 켠 쪽에만 어두운 자리가 넉넉히 있고, 밝아진 곳은 없다.
//!      끄면 render_graph에서 shadow 패스가 "그릴 것 없음"으로 빠진다
//!   ④ 조명: 해를 끄면(0 lux) 화면 평균 밝기가 크게 떨어진다
//! ```

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

fn rgba(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    reader.next_frame(&mut buffer)?;
    Ok(buffer)
}

/// 밝기 (0..255, 사람 눈 가중치).
fn luma(p: &[u8]) -> f64 {
    0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])
}

fn shot(mcp: &mut Mcp, dir: &Path, name: &str) -> Result<Vec<u8>> {
    let path = dir.join(format!("{name}.png"));
    mcp.tool("render_screenshot", &json!({ "path": path_str(&path)? }))?;
    // 스크린숏은 다음 렌더에서 써진다
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&path, Duration::from_secs(10))?;
    rgba(&path)
}

fn passes(graph: &Json) -> Vec<String> {
    graph["passes"].as_array().map_or_else(Vec::new, |p| {
        p.iter()
            .filter_map(|x| x["name"].as_str().map(str::to_owned))
            .collect()
    })
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m9");
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "viewer3d"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("viewer3d 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m9", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?; // glTF 펼치기 + 첫 렌더

    // ① 렌더 그래프
    let graph = mcp.tool("render_graph", &json!({}))?;
    let order = passes(&graph);
    if order != ["shadow", "opaque3d", "tonemap", "main2d"] {
        bail!("패스 순서: {graph}");
    }
    let objects = graph["passes"][1]["draws"].as_u64().unwrap_or(0);
    if objects < 17 {
        bail!("물체 수 {objects} (바닥·기둥·상자·구 12·glTF 2 = 17 이상)");
    }

    // ② glTF
    let glow = mcp.tool("entity_get", &json!({ "entity": "Glow#0" }))?;
    if glow["components"]["Mesh3d"]["source"]["Gltf"]["asset"]["path"] != "models/lantern.gltf" {
        bail!("glTF 프리미티브가 아님: {glow}");
    }

    // ③ 그림자 켬/끔
    let lit = shot(&mut mcp, &out, "shadows-on")?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Sun", "component": "DirectionalLight", "value": { "shadows": false } }),
    )?;
    let flat = shot(&mut mcp, &out, "shadows-off")?;
    let (mut darker, mut brighter) = (0u32, 0u32);
    for (a, b) in lit.chunks(4).zip(flat.chunks(4)) {
        let d = luma(b) - luma(a);
        if d > 25.0 {
            darker += 1;
        } else if d < -25.0 {
            brighter += 1;
        }
    }
    if darker < 3000 || brighter > 50 {
        bail!(
            "그림자: 켠 쪽이 어두운 픽셀 {darker}개 (3000 이상), 밝은 픽셀 {brighter}개 (50 이하)"
        );
    }
    let culled = mcp.tool("render_graph", &json!({}))?;
    if passes(&culled).contains(&"shadow".to_owned()) {
        bail!("그림자를 끄면 shadow 패스가 빠져야 함: {culled}");
    }

    // ④ 해를 끄면 어두워진다
    mcp.tool(
        "component_set",
        &json!({ "entity": "Sun", "component": "DirectionalLight", "value": { "illuminance": 0.0 } }),
    )?;
    let dark = shot(&mut mcp, &out, "sun-off")?;
    let mean = |img: &[u8]| {
        let count = f64::from(u32::try_from(img.len() / 4).unwrap_or(u32::MAX));
        img.chunks(4).map(luma).sum::<f64>() / count
    };
    let (with_sun, without) = (mean(&flat), mean(&dark));
    if with_sun < without + 40.0 {
        bail!("해를 끄면 크게 어두워져야 함: {with_sun:.1} → {without:.1}");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("viewer3d 종료 상태 {status}");
    }
    println!(
        "    M9 3D (AI): render_graph {} (물체 {objects}) → glTF 프리미티브 Glow#0 → 그림자 켬/끔 차이: 어두운 픽셀 {darker}개, 밝아진 픽셀 {brighter}개, 끄면 shadow 패스 빠짐 → 해 끔: 평균 밝기 {with_sun:.0} → {without:.0}",
        order.join(" → ")
    );
    Ok(())
}
