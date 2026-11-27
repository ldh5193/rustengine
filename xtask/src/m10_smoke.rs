//! M10 AI 쪽 확인: AI가 MCP로 비헤이비어 트리를 조사·수정한다.
//!
//! ```text
//! guard --headless --offscreen --assets <사본> --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① graph_check: 저장소 그래프 문제 없음, 망가진 사본은 오류 3개
//!   ② graph_diff: 두 파일의 의미 단위 차이
//!   ③ 핫 리로드: 그래프 파일의 순찰 속도 70 → 140 저장 → 같은 0.5초에 두 배 이동
//!   ④ 전이: 플레이어를 경비병 앞에 두면 bt_status 잎이 walk → follow, walk는 aborted
//!   ⑤ 그래프 뷰: devtools_graph로 열고 render_screenshot {ui: true} → 실행 중 노드의 노란 테두리 픽셀
//! ```

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn rgba(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    reader.next_frame(&mut buffer)?;
    Ok(buffer)
}

fn guard_pos(mcp: &mut Mcp) -> Result<(f64, f64)> {
    let guard = mcp.tool("entity_get", &json!({ "entity": "Guard" }))?;
    let at = &guard["components"]["Transform"]["translation"];
    Ok((
        at["x"].as_f64().context("Guard 위치 없음")?,
        at["y"].as_f64().context("Guard 위치 없음")?,
    ))
}

/// 0.5초(30틱) 동안 움직인 거리.
fn walked(mcp: &mut Mcp) -> Result<f64> {
    let (x0, y0) = guard_pos(mcp)?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let (x1, y1) = guard_pos(mcp)?;
    Ok((x1 - x0).hypot(y1 - y0))
}

fn leaf(status: &Json) -> &str {
    status["leaf"].as_str().unwrap_or_default()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "guard", "-p", "engine_mcp"],
    )?;
    let out = out.join("m10");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "guard"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--assets", path_str(&assets)?])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("guard 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m10", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;

    let tree = assets.join("ai/guard.bt.ron");
    let original = std::fs::read_to_string(&tree)?;
    let (faster, diff_line) = check_and_diff(&mut mcp, &out, &original)?;

    // ③ 핫 리로드: 0.5초(30틱) 이동 거리가 두 배
    let slow = walked(&mut mcp)?;
    std::fs::write(&tree, &faster)?;
    std::thread::sleep(Duration::from_millis(1200)); // 감시 주기 + 여유
    mcp.tool("time_step", &json!({ "frames": 2 }))?; // 다시 컴파일 → 처음부터 (다음 지점을 다시 잡음)
    let fast = walked(&mut mcp)?;
    if (slow - 35.0).abs() > 1.0 || (fast - 70.0).abs() > 1.0 {
        bail!("핫 리로드 전후 0.5초 이동: {slow:.1} → {fast:.1} (35 → 70 기대)");
    }

    chase(&mut mcp)?;
    let highlight = view_highlight(&mut mcp, &out)?;

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("guard 종료 상태 {status}");
    }
    println!(
        "    M10 비헤이비어 트리 (AI): graph_check 오류 0 → 망가진 사본 오류 3 → graph_diff {diff_line} → 핫 리로드 0.5초 이동 {slow:.0} → {fast:.0} → 플레이어 등장: walk(aborted) → follow → 그래프 뷰 UI 스크린숏 강조 픽셀 {highlight}개"
    );
    Ok(())
}

/// ① 검사 + ② 비교. 고친 사본(순찰 속도 140)의 텍스트와 diff 줄을 돌려준다.
fn check_and_diff(mcp: &mut Mcp, out: &Path, original: &str) -> Result<(String, String)> {
    // ① 검사
    let clean = mcp.tool("graph_check", &json!({}))?;
    if clean["errors"] != 0 || clean["checked"].as_u64().unwrap_or(0) < 1 {
        bail!("저장소 그래프 검사: {clean}");
    }
    let broken = original
        .replace("(kind: \"Follow\",", "(kind: \"Folow\",")
        .replace("params: (seconds: 1.0)", "params: (seconds: \"long\")")
        .replace(
            "(target: \"last_seen\", speed: 110.0)",
            "(target: \"target\", speed: 110.0)",
        );
    std::fs::write(out.join("broken.bt.ron"), &broken)?;
    let report = mcp.tool(
        "graph_check",
        &json!({ "path": path_str(&out.join("broken.bt.ron"))? }),
    )?;
    let paths: Vec<&str> = report["files"][0]["issues"]
        .as_array()
        .map_or_else(Vec::new, |a| {
            a.iter().filter_map(|i| i["path"].as_str()).collect()
        });
    if paths
        != [
            "nodes.follow.kind",
            "nodes.go_look.params.target",
            "nodes.pause.params.seconds",
        ]
    {
        bail!("망가진 그래프 검사 결과: {report}");
    }

    // ② 비교
    let faster = original.replace(
        "(target: \"patrol_point\", speed: 70.0)",
        "(target: \"patrol_point\", speed: 140.0)",
    );
    if faster == original {
        bail!("guard.bt.ron에서 walk 속도를 찾지 못함");
    }
    std::fs::write(out.join("faster.bt.ron"), &faster)?;
    let diff = mcp.tool(
        "graph_diff",
        &json!({ "a": "ai/guard.bt.ron", "b": path_str(&out.join("faster.bt.ron"))? }),
    )?;
    if diff["text"] != json!(["~ nodes.walk.params.speed: 70.0 → 140.0"]) {
        bail!("graph_diff: {diff}");
    }
    let line = diff["text"][0].as_str().unwrap_or_default().to_owned();
    Ok((faster, line))
}

/// ④ 전이: 걷는 경비병 앞 150에 플레이어 → 추격.
fn chase(mcp: &mut Mcp) -> Result<()> {
    // ④ 전이: 걷는 경비병 앞 150에 플레이어
    let status = mcp.tool("bt_status", &json!({ "entity": "Guard" }))?;
    if leaf(&status) != "walk" {
        bail!("순찰 중이어야 함: {status}");
    }
    // 경비병이 바라보는 방향 = 다음 지점 쪽
    let (gx, gy) = guard_pos(mcp)?;
    let goal = &status["blackboard"]["patrol_point"];
    let (tx, ty) = (
        goal[0].as_f64().unwrap_or(gx),
        goal[1].as_f64().unwrap_or(gy),
    );
    let len = (tx - gx).hypot(ty - gy).max(1e-6);
    let (px, py) = (gx + (tx - gx) / len * 150.0, gy + (ty - gy) / len * 150.0);
    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Transform", "value": { "translation": { "x": px, "y": py } } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let chase = mcp.tool("bt_status", &json!({ "entity": "Guard", "history": 1 }))?;
    if leaf(&chase) != "follow"
        || chase["nodes"]["walk"] != "aborted"
        || chase["history"][0]["from"] != "walk"
    {
        bail!("추격 전이: {chase}");
    }
    Ok(())
}

/// ⑤ 그래프 뷰 (UI 스크린숏): 실행 중 노드 테두리 픽셀 수.
fn view_highlight(mcp: &mut Mcp, out: &Path) -> Result<usize> {
    // ⑤ 그래프 뷰 (UI 스크린숏)
    mcp.tool(
        "devtools_graph",
        &json!({ "path": "ai/guard.bt.ron", "entity": "Guard" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let shot = out.join("graph-view.png");
    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(&shot)?, "ui": true }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&shot, Duration::from_secs(10))?;
    let pixels = rgba(&shot)?;
    // 실행 중 노드 테두리 (255, 210, 60)
    let highlight = pixels
        .chunks(4)
        .filter(|p| p[0] > 235 && (190..=230).contains(&p[1]) && p[2] < 100)
        .count();
    if highlight < 200 {
        bail!(
            "그래프 뷰에 실행 강조 픽셀 {highlight}개 (200 이상): {}",
            shot.display()
        );
    }
    Ok(highlight)
}
