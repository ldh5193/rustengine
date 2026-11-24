//! M0 예제: 게임 루프를 돌리며 배경색을 시간에 따라 바꾸고, 1초마다 로그를 남긴다.
//!
//! ```text
//! cargo run -p hello                                   # 창 모드
//! cargo run -p hello -- --headless --frames 120        # 헤드리스 120프레임
//! cargo run -p hello -- --headless --crash-at-frame 30 # 크래시 리포트 시연
//! ```

use engine::prelude::*;

/// 이 예제 전용 설정 (엔진이 모르는 인자에서 읽음).
struct Demo {
    crash_at_frame: Option<u64>,
}

fn parse_demo_args(rest: &[String]) -> anyhow::Result<Demo> {
    let mut crash_at_frame = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--crash-at-frame" => {
                let value = iter
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--crash-at-frame 뒤에 값이 필요합니다"))?;
                crash_at_frame = Some(value.parse()?);
            }
            other => anyhow::bail!("알 수 없는 인자: {other}"),
        }
    }
    Ok(Demo { crash_at_frame })
}

fn setup(_world: &mut World) {
    info!("hello: 시작 시스템 실행");
}

/// 고정 틱(60Hz)마다 실행. 60틱 = 1초마다 로그.
fn report_every_second(world: &mut World) {
    let Some(time) = world.resource::<Time>() else {
        return;
    };
    let tick = time.fixed_tick();
    if tick % 60 == 0 {
        info!(tick, elapsed_secs = time.elapsed_secs(), "1초 경과");
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "색상 성분은 0..1 범위라 f32 정밀도로 충분"
)]
fn animate_clear_color(world: &mut World) {
    let Some(t) = world.resource::<Time>().map(Time::elapsed_secs) else {
        return;
    };
    if let Some(clear) = world.resource_mut::<ClearColor>() {
        clear.0.r = (0.5 + 0.5 * t.sin()) as f32 * 0.3;
        clear.0.g = (0.5 + 0.5 * (t * 0.7).sin()) as f32 * 0.3;
        clear.0.b = 0.25;
    }
}

fn crash_on_demand(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    if let Some(target) = world.resource::<Demo>().and_then(|d| d.crash_at_frame) {
        engine_check!(
            frame != target,
            "데모: --crash-at-frame {target}에 도달했습니다"
        );
    }
}

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let demo = parse_demo_args(&args.rest)?;

    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — hello"))
        .insert_resource(demo)
        .add_startup_system(setup)
        .add_systems(Stage::FixedUpdate, report_every_second)
        .add_systems(Stage::Update, animate_clear_color)
        .add_systems(Stage::Update, crash_on_demand);

    let exit = app.run();
    std::process::exit(exit.code());
}
