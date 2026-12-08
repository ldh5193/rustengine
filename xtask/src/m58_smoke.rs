//! M58 AI 스모크: shrine 골짜기 초목(종류별 개수, 다시 흩뿌려도 같음, 먼 초목 컬링)과 지형 LOD(먼 청크가 성긴 메시, 끄면 삼각형이 는다)를 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, exe, wait_for};
use crate::path_str;

/// `stats3d` 설명에서 "이름 N" 숫자.
fn stat(graph: &Value, name: &str) -> u64 {
    let desc = graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == json!("stats3d")))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default();
    desc.split(name)
        .nth(1)
        .and_then(|rest| {
            rest.trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "shrine", "-p", "engine_mcp"],
    )?;
    let out = out.join("m58");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("shrine.json");
    let child = Command::new(exe(root, "shrine"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("shrine 실행 실패")?;
    let mut child = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m58")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;

    let first = mcp.tool("terrain_foliage", &json!({ "entity": "Valley" }))?;
    mcp.tool(
        "terrain_foliage",
        &json!({ "entity": "Valley", "rebuild": true }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let again = mcp.tool("terrain_foliage", &json!({ "entity": "Valley" }))?;
    let lod_on = mcp.tool("render_graph", &json!({}))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Valley", "component": "Terrain", "path": "lod_distance", "value": 0.0 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let lod_off = mcp.tool("render_graph", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let counts: Vec<u64> = first["counts"]
        .as_array()
        .map_or_else(Vec::new, |c| c.iter().filter_map(Value::as_u64).collect());
    let (tri_on, tri_off) = (stat(&lod_on, "삼각형"), stat(&lod_off, "삼각형"));
    let (switched, culled) = (stat(&lod_on, "LOD 바꿈"), stat(&lod_on, "거리로 뺌"));
    if counts.len() != 3
        || counts.contains(&0)
        || first["counts"] != again["counts"]
        || first["instances"] != again["instances"]
        || switched == 0
        || culled == 0
        || tri_on * 100 > tri_off * 80
    {
        bail!(
            "M58 어긋남: 초목 {first} → 다시 {again}, LOD 바꿈 {switched}, 거리로 뺌 {culled}, 삼각형 LOD 켬 {tri_on} / 끔 {tri_off}"
        );
    }
    println!(
        "    M58 야외 3D (AI, shrine): 초목 소나무·풀·바위 {counts:?} (다시 흩뿌려도 같음), 먼 초목 {culled}개 컬링 → 지형 LOD 청크 {switched}개 성기게: 삼각형 {tri_off} → {tri_on} ({}% 줄어듦)",
        100 - tri_on * 100 / tri_off.max(1)
    );
    Ok(())
}
