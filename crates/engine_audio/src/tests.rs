//! 게임 시간 구동 출력으로 소리를 "듣는" 테스트.

use std::path::PathBuf;

use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandRegistry, Source};
use engine_ecs::Name;
use engine_time::Time;
use engine_transform::{DVec3, Transform};
use serde_json::{Value as Json, json};

use crate::tap::{encode_wav, levels};
use crate::{
    Audio, AudioBuses, AudioEngine, AudioListener, AudioPlugin, AudioSource, CLOCK_SAMPLE_RATE,
    Ducking, PlayRequest,
};

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "테스트 신호"
)]
fn sine(seconds: f32, hz: f32, amplitude: f32) -> Vec<u8> {
    let rate = 48_000u32;
    let count = (seconds * rate as f32) as usize;
    let frames: Vec<[f32; 2]> = (0..count)
        .map(|i| {
            let v = (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin() * amplitude;
            [v, v]
        })
        .collect();
    encode_wav(&frames, rate)
}

fn assets(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustengine-audio-{tag}-{}", std::process::id()));
    engine_platform::fs::write_output_file(&dir.join("audio/tone.wav"), &sine(2.0, 440.0, 0.5))
        .unwrap();
    engine_platform::fs::write_output_file(&dir.join("audio/beep.wav"), &sine(0.2, 880.0, 0.5))
        .unwrap();
    dir
}

fn app(tag: &str) -> App {
    let root = assets(tag);
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        assets: root.clone(),
        journal_dir: root.join("journal"),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_transform::TransformPlugin)
    .add_plugins(engine_asset::AssetPlugin)
    .add_plugins(AudioPlugin);
    app
}

fn step(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn last(app: &App, seconds: f32) -> Vec<[f32; 2]> {
    let engine = app.world().resource::<AudioEngine>().unwrap();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "테스트"
    )]
    let count = (f64::from(seconds) * f64::from(CLOCK_SAMPLE_RATE)) as usize;
    engine.ring.lock().unwrap().last(count)
}

fn command(app: &mut App, method: &str, params: Json) -> Json {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

#[test]
fn headless_uses_game_clock_and_renders_one_frame_of_audio_per_tick() {
    let mut app = app("clock");
    step(&mut app, 60);
    let engine = app.world().resource::<AudioEngine>().unwrap();
    assert_eq!(engine.mode(), "clock");
    let total = engine.ring.lock().unwrap().total;
    assert_eq!(total, 48_000, "1초 = 48000프레임");
}

#[test]
fn one_shot_plays_centered_and_then_stops() {
    let mut app = app("once");
    step(&mut app, 2);
    app.world_mut()
        .resource_mut::<Audio>()
        .unwrap()
        .play("audio/beep.wav");
    step(&mut app, 6);
    let heard = levels(&last(&app, 0.05));
    assert!(heard.rms[0] > 0.15, "들림: {heard:?}");
    assert!(
        (heard.rms[0] - heard.rms[1]).abs() < 1e-3,
        "가운데: {heard:?}"
    );
    step(&mut app, 30);
    assert_eq!(
        app.world().resource::<AudioEngine>().unwrap().voice_count(),
        0
    );
    let after = levels(&last(&app, 0.1));
    assert!(after.peak[0] < 1e-4, "끝나면 조용: {after:?}");
}

#[test]
fn spatial_source_on_the_left_is_louder_in_the_left_ear_and_quieter_far_away() {
    let mut app = app("spatial");
    app.world_mut()
        .spawn((Name::new("Ears"), AudioListener, Transform::default()));
    let near = app.world_mut().spawn((
        Name::new("Left"),
        Transform::from_xyz(-3.0, 0.0, 0.0),
        AudioSource::looping("audio/tone.wav").distances(1.0, 30.0),
    ));
    step(&mut app, 30);
    let left = levels(&last(&app, 0.2));
    assert!(
        left.rms[0] > left.rms[1] * 1.5,
        "왼쪽 소리는 왼쪽 귀가 크다: {left:?}"
    );
    app.world_mut()
        .get_mut::<Transform>(near)
        .unwrap()
        .translation = DVec3::new(-20.0, 0.0, 0.0);
    step(&mut app, 30);
    let far = levels(&last(&app, 0.2));
    assert!(
        far.rms[0] < left.rms[0] * 0.6,
        "멀면 작다: 가까이 {left:?}, 멀리 {far:?}"
    );
    app.world_mut().despawn(near);
    step(&mut app, 10);
    assert_eq!(
        app.world().resource::<AudioEngine>().unwrap().voice_count(),
        0
    );
}

#[test]
fn paused_game_renders_no_audio() {
    let mut app = app("pause");
    app.world_mut()
        .spawn((Transform::default(), AudioSource::looping("audio/tone.wav")));
    step(&mut app, 10);
    let before = app
        .world()
        .resource::<AudioEngine>()
        .unwrap()
        .ring
        .lock()
        .unwrap()
        .total;
    app.world_mut()
        .resource_mut::<Time>()
        .unwrap()
        .set_paused(true);
    step(&mut app, 10);
    let after = app
        .world()
        .resource::<AudioEngine>()
        .unwrap()
        .ring
        .lock()
        .unwrap()
        .total;
    assert_eq!(before, after, "멈추면 소리도 멈춘다");
}

#[test]
fn same_inputs_give_identical_samples() {
    let run = |tag: &str| {
        let mut app = app(tag);
        app.world_mut().spawn((AudioListener, Transform::default()));
        app.world_mut().spawn((
            Transform::from_xyz(2.0, 0.0, -1.0),
            AudioSource::looping("audio/tone.wav"),
        ));
        step(&mut app, 20);
        app.world_mut().resource_mut::<Audio>().unwrap().play_at(
            "audio/beep.wav",
            DVec3::new(-1.0, 0.0, 0.0),
            -3.0,
        );
        step(&mut app, 20);
        last(&app, 0.5)
    };
    let a = run("det-a");
    let b = run("det-b");
    assert!(a == b, "같은 입력이면 같은 샘플");
}

#[test]
fn commands_report_capture_and_mute() {
    let mut app = app("commands");
    app.world_mut().spawn((
        Name::new("Radio"),
        Transform::from_xyz(1.0, 0.0, 0.0),
        AudioSource::looping("audio/tone.wav"),
    ));
    step(&mut app, 30);
    let status = command(&mut app, "audio.status", json!({}));
    assert_eq!(status["mode"], "clock");
    assert_eq!(status["voices"][0]["name"], "Radio");
    assert_eq!(status["voices"][0]["looping"], true);
    let path =
        std::env::temp_dir().join(format!("rustengine-audio-cap-{}.wav", std::process::id()));
    let capture = command(
        &mut app,
        "audio.capture",
        json!({ "seconds": 0.3, "path": path.to_string_lossy() }),
    );
    assert_eq!(capture["silent"], false, "{capture}");
    assert_eq!(capture["envelope"].as_array().unwrap().len(), 3);
    let wav = engine_platform::fs::read_bytes(&path).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 14_400 * 4, "0.3초 스테레오 16비트");
    command(&mut app, "audio.volume", json!({ "muted": true }));
    step(&mut app, 20);
    let muted = command(&mut app, "audio.capture", json!({ "seconds": 0.1 }));
    assert_eq!(muted["silent"], true, "{muted}");
    command(&mut app, "audio.play", json!({ "clip": "audio/beep.wav" }));
    step(&mut app, 1);
    let status = command(&mut app, "audio.status", json!({}));
    assert_eq!(status["voices"].as_array().unwrap().len(), 2);
}

#[test]
fn clock_output_reports_fixed_sample_rate() {
    let mut app = app("rate");
    step(&mut app, 30);
    let engine = app.world().resource::<AudioEngine>().unwrap();
    assert_eq!(engine.sample_rate(), CLOCK_SAMPLE_RATE);
    let status = command(&mut app, "audio.status", json!({}));
    assert_eq!(status["sample_rate"], CLOCK_SAMPLE_RATE);
    let capture = command(&mut app, "audio.capture", json!({ "seconds": 0.25 }));
    assert_eq!(capture["sample_rate"], CLOCK_SAMPLE_RATE);
}

fn music_rms(app: &App) -> f32 {
    levels(&last(app, 0.1)).rms[0]
}

#[test]
fn bus_volume_fades_and_ducking_lowers_music_while_trigger_bus_plays() {
    let mut app = app("bus");
    app.world_mut().spawn(AudioSource {
        spatial: false,
        ..AudioSource::looping("audio/tone.wav").on_bus("music")
    });
    step(&mut app, 30);
    let full = music_rms(&app);
    assert!(full > 0.2, "음악 들림: {full}");

    command(
        &mut app,
        "audio.bus",
        json!({ "name": "music", "db": -12.0 }),
    );
    step(&mut app, 12);
    let ratio = music_rms(&app) / full;
    assert!(
        (ratio - 0.251).abs() < 0.02,
        "-12 dB = 진폭 0.251배: {ratio}"
    );

    command(
        &mut app,
        "audio.bus",
        json!({ "name": "music", "db": 0.0, "fade": 1.0 }),
    );
    step(&mut app, 30);
    let halfway = music_rms(&app) / full;
    step(&mut app, 40);
    let done = music_rms(&app) / full;
    assert!(
        halfway > 0.35 && halfway < 0.95 && done > 0.98,
        "1초에 걸쳐 돌아옴: {halfway} → {done}"
    );

    {
        let world = app.world_mut();
        let buses = world.resource_mut::<AudioBuses>().unwrap();
        buses.bus("music").duck = Some(Ducking::by("sfx", -20.0));
        buses.bus("sfx").muted = true;
    }
    app.world_mut()
        .resource_mut::<Audio>()
        .unwrap()
        .play_with(PlayRequest {
            looping: true,
            ..PlayRequest::new("audio/beep.wav")
        });
    step(&mut app, 15);
    let ducked = music_rms(&app) / full;
    assert!(
        (ducked - 0.1).abs() < 0.02,
        "음소거한 sfx에도 소리가 있으면 -20 dB: {ducked}"
    );
    let status = command(&mut app, "audio.status", json!({}));
    let music = status["buses"]
        .as_array()
        .and_then(|b| b.iter().find(|b| b["name"] == "music"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(music["ducked"], true, "{status}");
}
