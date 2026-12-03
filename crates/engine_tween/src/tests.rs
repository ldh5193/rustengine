use engine_app::{App, AppArgs, ClockMode};
use engine_ecs::{Component, Entity, Name};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::Transform;

use crate::{Ease, Tween, TweenEvents, TweenPlugin, TweenTrack};

#[derive(Component, Reflect, Default, Clone)]
struct Speed {
    value: f32,
}

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir().join(format!("rustengine-tween-{}", std::process::id())),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_transform::TransformPlugin)
    .add_plugins(engine_graphics::GraphicsPlugin)
    .add_plugins(TweenPlugin)
    .register_component::<Speed>();
    app
}

fn x(app: &App, e: Entity) -> f64 {
    app.world()
        .get::<Transform>(e)
        .map_or(f64::NAN, |t| t.translation.x)
}

#[test]
fn track_follows_the_curve_and_yoyo_returns_with_one_event() {
    let mut app = app();
    let track = TweenTrack::to("Transform.translation.x", [60.0], 0.5)
        .ease(Ease::Linear)
        .yoyo()
        .repeat(1)
        .named("bob");
    let e = app
        .world_mut()
        .spawn((Name::new("A"), Transform::default(), Tween::new(track)));
    let mut seen = Vec::new();
    let mut events = 0;
    for _ in 0..70 {
        app.update();
        seen.push(x(&app, e));
        events += app.world().resource::<TweenEvents>().map_or(0, |ev| {
            ev.finished.iter().filter(|(_, n)| n == "bob").count()
        });
    }
    let peak = seen.iter().copied().fold(f64::MIN, f64::max);
    assert!(
        (seen[14] - 30.0).abs() < 1e-4,
        "0.25초 = 절반: {}",
        seen[14]
    );
    assert!((peak - 60.0).abs() < 1e-4, "끝 값까지: {peak}");
    assert!(seen[69].abs() < 1e-4, "왕복으로 처음 값: {}", seen[69]);
    assert_eq!(events, 1, "끝 이벤트는 한 번");
}

#[test]
fn any_registered_number_field_tweens_through_reflection() {
    let mut app = app();
    let e = app.world_mut().spawn((
        Name::new("B"),
        Speed { value: 10.0 },
        Tween::new(
            TweenTrack::to("Speed.value", [5.0], 0.2)
                .relative()
                .ease(Ease::Linear),
        ),
    ));
    for _ in 0..20 {
        app.update();
    }
    let speed = app.world().get::<Speed>(e).map_or(0.0, |s| s.value);
    assert!((speed - 15.0).abs() < 1e-4, "상대값 10 + 5: {speed}");
    let bad = app.world_mut().spawn((
        Name::new("C"),
        Transform::default(),
        Tween::new(TweenTrack::to("Speed.nope", [1.0], 0.2)),
    ));
    app.update();
    let tween = app.world().get::<Tween>(bad).cloned().unwrap_or_default();
    assert!(
        tween.tracks[0].error().is_some_and(|e| e.contains("nope")),
        "{:?}",
        tween.tracks[0].error()
    );
}
