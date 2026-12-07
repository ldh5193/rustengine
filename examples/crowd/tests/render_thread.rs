//! 렌더 스레드 (M13) 시나리오. GPU가 없으면 건너뛴다.

use std::path::{Path, PathBuf};

use crowd::CrowdPlugin;
use engine::prelude::*;
use engine_test::TestApp;

fn offscreen() -> TestApp {
    let args = AppArgs {
        offscreen: true,
        size: (320, 180),
        ..AppArgs::default()
    };
    TestApp::with_args(args, |app| {
        app.add_plugins(CrowdPlugin { agents: 2000 });
    })
}

fn pixels(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    reader.next_frame(&mut buffer).ok()?;
    Some(buffer)
}

fn shot(app: &mut TestApp, name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("rustengine-m13-{}-{name}.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let _ = app.command(
        "render.screenshot",
        json!({ "path": path.display().to_string() }),
    );
    wait_png(app, &path);
    path
}

/// 렌더 스레드가 PNG를 다 쓸 때까지 진행한다 (부하가 크면 몇 프레임 늦다).
fn wait_png(app: &mut TestApp, path: &std::path::Path) {
    for _ in 0..60 {
        app.step(1);
        if pixels(path).is_some() {
            return;
        }
    }
}

#[test]
fn render_thread_draws_the_same_picture_and_survives_toggles() {
    let mut app = offscreen();
    app.step(10);
    if app.command("render.pipeline", json!({})).is_err() {
        return;
    }
    app.command("time.pause", json!({})).unwrap();
    app.step(2);
    if app
        .world()
        .resource::<engine::app::FrameStats>()
        .is_some_and(|s| s.cpu_ns == 0)
    {
        return;
    }
    let off = shot(&mut app, "off");
    if !off.exists() {
        return;
    }

    app.command("render.pipeline", json!({ "enabled": true }))
        .unwrap();
    app.step(3);
    let on = shot(&mut app, "on");
    assert!(
        pixels(&off).is_some() && pixels(&off) == pixels(&on),
        "켜도 같은 화면이어야 함"
    );

    let frame = app.frame();
    let stats = app.command("stats.frame", json!({})).unwrap();
    assert_eq!(stats["rendered_frame"].as_u64(), Some(frame - 1), "{stats}");
    assert!(stats["render_thread_ms"].as_f64().is_some(), "{stats}");
    let graph = app.command("render.graph", json!({})).unwrap();
    assert_eq!(graph["rendered_frame"].as_u64(), Some(frame - 1), "{graph}");

    for enabled in [false, true, false, true] {
        app.command("render.pipeline", json!({ "enabled": enabled }))
            .unwrap();
        app.step(3);
    }
    let again = shot(&mut app, "again");
    let same = pixels(&off) == pixels(&again);
    assert!(same, "전환 뒤에도 같은 화면");
    app.command("render.pipeline", json!({ "enabled": false }))
        .unwrap();
    app.step(1);
    let stats = app.command("stats.frame", json!({})).unwrap();
    assert!(
        stats["render_thread_ms"].is_null(),
        "끄면 렌더 스레드 시간이 없음: {stats}"
    );
    assert!(
        stats["rendered_frame"].is_null(),
        "끄면 그린 프레임 번호도 없음: {stats}"
    );
    for path in [off, on, again] {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn dropping_the_app_finishes_the_frame_in_flight() {
    let path = std::env::temp_dir().join(format!("rustengine-m13-{}-drop.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let mut app = offscreen();
        app.step(3);
        if app
            .command("render.pipeline", json!({ "enabled": true }))
            .is_err()
        {
            return;
        }
        app.step(3);
        app.command(
            "render.screenshot",
            json!({ "path": path.display().to_string() }),
        )
        .unwrap();
        app.step(1);
    }
    let rendered = path.exists();
    let _ = std::fs::remove_file(&path);
    if !rendered {
        assert!(engine_gpu_missing());
    }
}

fn engine_gpu_missing() -> bool {
    let mut app = offscreen();
    app.step(2);
    !app.world()
        .contains_resource::<engine::render::RenderInfo>()
}

#[test]
fn render_thread_keeps_unpainted_ui_texture_changes() {
    let mut app = offscreen();
    if app
        .command("render.pipeline", json!({ "enabled": true }))
        .is_err()
    {
        return;
    }
    app.step(10);
    app.command("time.pause", json!({})).unwrap();
    app.command("devtools.select", json!({ "entity": "Camera" }))
        .unwrap();
    app.step(3);
    let plain = shot(&mut app, "ui-plain");
    if !plain.exists() {
        assert!(engine_gpu_missing(), "렌더 스레드가 스크린숏을 써야 함");
        return;
    }
    let path = std::env::temp_dir().join(format!("rustengine-m13-{}-ui.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    app.command(
        "render.screenshot",
        json!({ "path": path.display().to_string(), "ui": true }),
    )
    .unwrap();
    wait_png(&mut app, &path);
    assert!(
        pixels(&path).is_some() && pixels(&path) != pixels(&plain),
        "UI(개발 도구 패널)가 찍혀야 함"
    );
    let before = app.frame();
    app.step(2);
    let stats = app.command("stats.frame", json!({})).unwrap();
    assert!(
        stats["rendered_frame"]
            .as_u64()
            .is_some_and(|f| f >= before),
        "렌더 스레드가 계속 그려야 함: {stats}"
    );
    for p in [plain, path] {
        let _ = std::fs::remove_file(p);
    }
}
