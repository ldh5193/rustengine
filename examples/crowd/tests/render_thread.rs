//! 렌더 스레드 (M13): 켜도 화면이 같고, 실행 중에 여러 번 켜고 꺼도 렌더러가 살아 있다.
//! GPU(또는 소프트웨어 Vulkan)가 없으면 건너뛴다.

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
    // 켜져 있으면 다음 프레임 동기화 때 써진다.
    app.step(2);
    path
}

#[test]
fn render_thread_draws_the_same_picture_and_survives_toggles() {
    let mut app = offscreen();
    app.step(10);
    if app.command("render.pipeline", json!({})).is_err() {
        return; // 렌더러 없음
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
        return; // GPU 없음 — 스크린숏이 써지지 않는다
    }

    app.command("render.pipeline", json!({ "enabled": true }))
        .unwrap();
    app.step(3);
    let on = shot(&mut app, "on");
    assert!(on.exists(), "렌더 스레드에서 스크린숏이 써져야 함");
    assert!(
        pixels(&off).is_some() && pixels(&off) == pixels(&on),
        "켜도 같은 화면이어야 함"
    );

    // 그린 프레임 번호 = 게임 프레임 - 1 (한 프레임 앞서 감)
    let frame = app.frame();
    let stats = app.command("stats.frame", json!({})).unwrap();
    assert_eq!(stats["rendered_frame"].as_u64(), Some(frame - 1), "{stats}");
    assert!(stats["render_thread_ms"].as_f64().is_some(), "{stats}");
    let graph = app.command("render.graph", json!({})).unwrap();
    assert_eq!(graph["rendered_frame"].as_u64(), Some(frame - 1), "{graph}");

    // 여러 번 켜고 끄기 → 렌더러가 그대로 (다시 초기화 없음)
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

/// 켜진 채로 끝나도 진행 중인 프레임(스크린숏)을 끝까지 그린다.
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
        app.step(1); // 보냈지만 아직 기다리지 않음
    }
    let rendered = path.exists();
    let _ = std::fs::remove_file(&path);
    // GPU가 없으면 렌더러가 없어 파일도 없다 — 그 경우만 허용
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

/// 렌더 스레드가 켜진 채로 egui가 돌면, 그리지 않은 프레임의 텍스처 변경(글꼴 아틀라스)을 다음 프레임으로 넘긴다.
/// 예전에는 버려져서 `ui: true` 스크린숏에 UI가 빠지거나 egui-wgpu가 패닉해 렌더 스레드가 죽었다.
#[test]
fn render_thread_keeps_unpainted_ui_texture_changes() {
    let mut app = offscreen();
    // 첫 egui 프레임(글꼴 아틀라스가 실리는 프레임)부터 렌더 스레드로 보낸다
    if app
        .command("render.pipeline", json!({ "enabled": true }))
        .is_err()
    {
        return; // 렌더러 없음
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
    app.step(2);
    assert!(path.exists(), "렌더 스레드가 살아서 UI 스크린숏을 써야 함");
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
