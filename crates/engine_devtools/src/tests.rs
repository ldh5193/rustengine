//! 인스펙터의 편집이 AI와 같은 명령 경로(`component.set` → 큐 → 저널)로 가는지.

use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandPlugin, Journal, json};
use engine_ecs::Name;
use engine_graphics::{Color, GraphicsPlugin, Sprite};
use engine_scene::ScenePlugin;
use engine_time::Time;

use crate::{DevtoolsState, Outbox, flush, queue_edits};

#[test]
fn inspector_edits_go_through_the_same_command_as_ai() {
    let journal_dir =
        std::env::temp_dir().join(format!("rustengine-devtools-{}", std::process::id()));
    let mut app = App::new();
    app.insert_resource(AppArgs {
        journal_dir,
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(ScenePlugin)
    .add_plugins(CommandPlugin)
    .add_plugins(GraphicsPlugin);
    let ghost = app.world_mut().spawn((
        Name::new("Ghost"),
        Sprite::color(
            Color::WHITE.with_alpha(0.0),
            engine_graphics::Vec2::splat(16.0),
        ),
    ));

    // 사람이 인스펙터에서 a 칸을 1로 바꾼 것과 같은 결과 (editor가 만드는 (경로, 값))
    let mut outbox = Outbox::default();
    queue_edits(
        &mut outbox,
        &ghost.to_string(),
        "Sprite",
        vec![("color.a".to_owned(), json!(1.0))],
    );
    flush(app.world(), &DevtoolsState::default(), outbox);
    app.update(); // 다음 프레임 맨 앞에서 실행

    let sprite = app.world().get::<Sprite>(ghost).unwrap();
    assert!((sprite.color.a - 1.0).abs() < f32::EPSILON);
    assert!(
        (sprite.color.r - 1.0).abs() < f32::EPSILON,
        "다른 성분은 그대로"
    );
    let journal = app.world().resource::<Journal>().unwrap();
    let text = engine_platform::fs::read_text(journal.path().unwrap()).unwrap();
    assert!(
        text.contains("\"component.set\"") && text.contains("color.a"),
        "저널에 기록: {text}"
    );
}
