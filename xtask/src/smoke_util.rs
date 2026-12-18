//! 스모크 공용 도구: 게임 실행·MCP 연결, 스크린숏과 픽셀 비교, 픽스처 복사·수정.

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

/// 스크린숏 (너비, RGBA 바이트).
pub(crate) type Shot = (u32, Vec<u8>);

/// 2D 스모크가 쓰는 화면 크기 (픽셀).
pub(crate) const SCREEN_SIZE: (u32, u32) = (960, 540);
/// 2D 스모크 화면의 가운데 (픽셀).
pub(crate) const SCREEN_CENTER: (f64, f64) = (480.0, 270.0);
/// 2D 스모크 카메라 배율.
pub(crate) const SCREEN_ZOOM: f64 = 3.0;
/// 이웃 픽셀과 이만큼 넘게 밝기가 다르면 날카로운 경계로 센다.
pub(crate) const EDGE_THRESHOLD: u32 = 60;

/// 원격 제어로 띄울 때 스모크마다 달라지는 것.
pub(crate) struct Remote<'a> {
    /// MCP 클라이언트 이름.
    pub client: &'a str,
    /// 원격 주소 파일 이름 (`out` 기준).
    pub info: &'a str,
    /// 로그 폴더 (`out` 기준).
    pub logs: &'a str,
    /// 저널 폴더 (`out` 기준).
    pub journal: &'a str,
    /// 주소 파일을 기다리는 시간.
    pub timeout: Duration,
}

impl<'a> Remote<'a> {
    /// 기본 경로(`remote.json`·`logs`·`journal`)와 60초 대기.
    pub(crate) fn new(client: &'a str) -> Self {
        Self {
            client,
            info: "remote.json",
            logs: "logs",
            journal: "journal",
            timeout: Duration::from_secs(60),
        }
    }
}

/// 저장소 루트에서 표준 입출력 없이 도는 빌드된 실행 파일 명령.
pub(crate) fn game(root: &Path, name: &str) -> Command {
    let mut command = Command::new(exe(root, name));
    quiet(&mut command, root);
    command
}

/// 작업 폴더를 정하고 표준 입출력을 끊는다.
pub(crate) fn quiet(command: &mut Command, dir: &Path) {
    command
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

/// 명령에 원격 제어·로그·저널 인자를 붙여 띄우고 MCP로 연결한다.
pub(crate) fn spawn_remote(
    command: &mut Command,
    root: &Path,
    out: &Path,
    remote: &Remote<'_>,
) -> Result<(KillOnDrop, Mcp)> {
    let info = out.join(remote.info);
    let _ = std::fs::remove_file(&info);
    let program = command.get_program().to_string_lossy().into_owned();
    let child = command
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join(remote.logs))?])
        .args(["--journal-dir", path_str(&out.join(remote.journal))?])
        .spawn()
        .with_context(|| format!("{program} 실행 실패"))?;
    let child = KillOnDrop(child);
    wait_for(&info, remote.timeout)?;
    let mcp = connect(root, &info, remote.client)?;
    Ok((child, mcp))
}

/// 게임을 원격 제어로 띄우고 연결한 뒤 멈춘다.
pub(crate) fn launch(
    root: &Path,
    out: &Path,
    name: &str,
    client: &str,
    args: &[&str],
) -> Result<(KillOnDrop, Mcp)> {
    let (child, mut mcp) = launch_running(root, out, name, client, args)?;
    mcp.tool("time_pause", &json!({}))?;
    Ok((child, mcp))
}

/// 게임을 원격 제어로 띄우고 연결한다 (멈추지 않음).
pub(crate) fn launch_running(
    root: &Path,
    out: &Path,
    name: &str,
    client: &str,
    args: &[&str],
) -> Result<(KillOnDrop, Mcp)> {
    spawn_remote(game(root, name).args(args), root, out, &Remote::new(client))
}

/// 주소 파일의 게임에 MCP 브리지를 붙이고 초기화한다.
pub(crate) fn connect(root: &Path, info: &Path, name: &str) -> Result<Mcp> {
    let mut mcp = start_bridge(root, info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": name, "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    Ok(mcp)
}

/// `editor_state`가 조건을 채울 때까지 기다린다.
pub(crate) fn wait_state(
    mcp: &mut Mcp,
    what: &str,
    timeout: Duration,
    done: impl Fn(&Json) -> bool,
) -> Result<Json> {
    let started = Instant::now();
    loop {
        let state = mcp.tool("editor_state", &json!({}))?;
        if done(&state) {
            return Ok(state);
        }
        if started.elapsed() > timeout {
            bail!("{what}: {timeout:?} 안에 되지 않음 — {state}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 폴더를 통째로 복사한다.
pub(crate) fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// 픽스처에 정확히 한 번 나오는 `from`을 `to`로 바꾼다.
pub(crate) fn edited(text: &str, from: &str, to: &str) -> Result<String> {
    if text.matches(from).count() != 1 {
        bail!("픽스처에 {from:?}가 한 번 있어야 합니다");
    }
    Ok(text.replacen(from, to, 1))
}

/// 컴포넌트 값(`path`를 주면 그 필드만)을 바꾼다.
pub(crate) fn set_component(
    mcp: &mut Mcp,
    entity: &str,
    component: &str,
    path: Option<&str>,
    value: Json,
) -> Result<()> {
    let mut args = json!({ "entity": entity, "component": component, "value": value });
    if let Some(path) = path {
        args["path"] = json!(path);
    }
    mcp.tool("component_set", &args)?;
    Ok(())
}

/// 스크린숏을 요청하고 `flush` 명령이 끝난 뒤 파일이 생기기를 기다린다.
pub(crate) fn shot_after(
    mcp: &mut Mcp,
    path: &Path,
    ui: bool,
    flush: &str,
    args: &Json,
) -> Result<()> {
    let _ = std::fs::remove_file(path);
    let mut request = json!({ "path": path_str(path)? });
    if ui {
        request["ui"] = json!(true);
    }
    mcp.tool("render_screenshot", &request)?;
    mcp.tool(flush, args)?;
    wait_for(path, Duration::from_secs(10))
}

/// 스크린숏을 요청하고 `frames`틱 진행해 파일로 받는다.
pub(crate) fn shot_file(mcp: &mut Mcp, path: &Path, frames: u32) -> Result<()> {
    shot_after(mcp, path, false, "time_step", &json!({ "frames": frames }))
}

/// 스크린숏을 `frames`틱 진행해 찍고 픽셀로 읽는다.
pub(crate) fn shot(mcp: &mut Mcp, path: &Path, frames: u32) -> Result<Shot> {
    shot_file(mcp, path, frames)?;
    rgba(path)
}

/// 두 RGBA 화면의 평균 밝기 차 (0..255).
pub(crate) fn mean_diff(a: &[u8], b: &[u8]) -> f64 {
    let (la, lb) = (gray(a), gray(b));
    let sum: u64 = la
        .iter()
        .zip(&lb)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "픽셀 수")]
    let mean = sum as f64 / la.len().max(1) as f64;
    mean
}

/// PNG를 (너비, RGBA 바이트)로 읽는다.
pub(crate) fn rgba(path: &Path) -> Result<Shot> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    let info = reader.next_frame(&mut buffer)?;
    buffer.truncate(info.buffer_size());
    Ok((info.width, buffer))
}

/// 픽셀의 빨강 + 초록 + 파랑 (0~765).
pub(crate) fn luma(pixel: &[u8]) -> u32 {
    u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2])
}

/// 픽셀마다 밝기 평균 (0~255).
pub(crate) fn gray(pixels: &[u8]) -> Vec<u32> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| luma(p) / 3)
        .collect()
}

/// 가로·세로 이웃과 밝기가 `EDGE_THRESHOLD` 넘게 차이 나는 픽셀 수.
pub(crate) fn hard_edges(width: usize, gray: &[u32]) -> usize {
    let rows = gray.len() / width;
    let at = |x: usize, y: usize| gray[y * width + x];
    let mut count = 0;
    for y in 0..rows - 1 {
        for x in 0..width - 1 {
            let c = at(x, y);
            if c.abs_diff(at(x + 1, y)) > EDGE_THRESHOLD
                || c.abs_diff(at(x, y + 1)) > EDGE_THRESHOLD
            {
                count += 1;
            }
        }
    }
    count
}

/// 화면에서 영역(x0, y0, x1, y1)만 잘라 낸다.
pub(crate) fn crop(image: &Shot, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> Shot {
    let width = image.0 as usize;
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&image.1[(y * width + x0) * 4..(y * width + x1) * 4]);
    }
    (u32::try_from(x1 - x0).unwrap_or(0), out)
}

/// 화면 영역(x0, y0, x1, y1)의 평균 (빨강, 초록, 파랑).
pub(crate) fn region_mean(
    image: &Shot,
    (x0, y0, x1, y1): (usize, usize, usize, usize),
) -> [f64; 3] {
    let width = image.0 as usize;
    let mut sum = [0.0; 3];
    let mut n = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * width + x) * 4;
            for (c, s) in sum.iter_mut().enumerate() {
                *s += f64::from(image.1[i + c]);
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n)
}

/// 어느 채널이든 `threshold` 넘게 달라진 픽셀 수.
pub(crate) fn changed(a: &Shot, b: &Shot, threshold: u8) -> usize {
    a.1.chunks(4)
        .zip(b.1.chunks(4))
        .filter(|(p, q)| {
            p.iter()
                .zip(q.iter())
                .any(|(x, y)| x.abs_diff(*y) > threshold)
        })
        .count()
}

/// 카메라가 원점일 때 월드 (x, y)의 화면 픽셀 좌표.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표 (0..해상도)"
)]
pub(crate) fn screen(size: (u32, u32), zoom: f64, x: f64, y: f64) -> (u32, u32) {
    (
        (f64::from(size.0) / 2.0 + x * zoom) as u32,
        (f64::from(size.1) / 2.0 - y * zoom) as u32,
    )
}

/// 기본 2D 화면(`SCREEN_SIZE`·`SCREEN_ZOOM`, 카메라 원점)에서 월드 (x, y)의 색.
pub(crate) fn world_pixel(image: &Shot, x: f64, y: f64) -> [u8; 3] {
    let (sx, sy) = screen(SCREEN_SIZE, SCREEN_ZOOM, x, y);
    let i = (sy as usize * image.0 as usize + sx as usize) * 4;
    [image.1[i], image.1[i + 1], image.1[i + 2]]
}

/// `rengine package`가 만든 묶음의 실행 파일을 그 폴더에서 도는 명령 (저장 폴더도 그 안).
pub(crate) fn packaged(dist: &Path, name: &str) -> Command {
    let dir = dist.join(name);
    let mut command = Command::new(dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
    quiet(&mut command, &dir);
    command.args(["--data-dir", "."]);
    command
}

/// 컴포넌트 필드를 바꾸고 두 틱 진행한다.
pub(crate) fn set_component_step(
    mcp: &mut Mcp,
    entity: &str,
    component: &str,
    path: &str,
    value: Json,
) -> Result<()> {
    set_component(mcp, entity, component, Some(path), value)?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    Ok(())
}
