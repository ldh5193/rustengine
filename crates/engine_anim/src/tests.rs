use engine_ecs::Entity;
use engine_graphics::ImageRect;

use crate::{PlayMode, Playhead, SpriteSheet};

const SHEET: &str = r#"(
    image: (path: "images/hero.png"),
    grid: (cell: (x: 16.0, y: 16.0), columns: 4, rows: 2, spacing: (x: 1.0, y: 2.0)),
    rects: [(x: 0.0, y: 40.0, w: 8.0, h: 8.0)],
    clips: [
        (name: "walk", frames: [4, 5, 6, 7], fps: 10.0, events: [(frame: 2, name: "step")]),
        (name: "hit", frames: [8, 1], mode: Once, durations: [0.05, 0.1]),
        (name: "blink", frames: [0, 1, 2], mode: PingPong),
    ],
)"#;

fn sheet() -> SpriteSheet {
    SpriteSheet::parse(SHEET).unwrap_or_default()
}

fn run(clip: &str, seconds: f32) -> (Playhead, Vec<String>) {
    let sheet = sheet();
    let clip = sheet.clip(clip).cloned().unwrap_or_default();
    let mut head = Playhead {
        step: 0,
        time: 0.0,
        playing: true,
        cycled: false,
    };
    let mut events = Vec::new();
    let mut left = seconds;
    while left > 1e-6 {
        let dt = left.min(1.0 / 60.0);
        head.advance(Entity::from_raw(1, 0), &clip, dt, &mut events);
        left -= dt;
    }
    (head, events.into_iter().map(|(_, _, n)| n).collect())
}

#[test]
fn grid_and_rects_make_frames_in_row_order() {
    let sheet = sheet();
    let frames = sheet.frames();
    assert_eq!(frames.len(), 9);
    assert_eq!(frames[5], ImageRect::new(17.0, 18.0, 16.0, 16.0));
    assert_eq!(frames[8], ImageRect::new(0.0, 40.0, 8.0, 8.0));
    let blink = sheet.clip("blink").map(|c| (c.fps, c.mode));
    assert_eq!(
        blink,
        Some((10.0, PlayMode::PingPong)),
        "빠진 필드는 기본값"
    );
}

#[test]
fn broken_sheets_report_every_problem() {
    let error = SpriteSheet::parse(
        r#"(image: (path: "a.png"), grid: (cell: (x: 8.0, y: 8.0), columns: 2, rows: 1),
            clips: [(name: "a", frames: [0, 5]), (name: "a", frames: [], durations: [0.1]),
                    (name: "b", frames: [1], events: [(frame: 3, name: "x")])])"#,
    )
    .err()
    .map_or_else(String::new, |e| e.to_string());
    for part in [
        "프레임 5이 없습니다",
        "두 번",
        "frames가 비었습니다",
        "durations 1개",
        "frame 3이 클립 밖",
    ] {
        assert!(error.contains(part), "{part} 없음: {error}");
    }
}

#[test]
fn loop_advances_exactly_by_frame_time_and_fires_events() {
    let (animator, events) = run("walk", 0.25);
    assert_eq!((animator.step, animator.playing), (2, true));
    assert_eq!(events, ["step"]);
    let (animator, events) = run("walk", 0.85);
    assert_eq!(animator.step, 0, "8.5프레임 = 두 바퀴 + 반");
    assert_eq!(events, ["step", "step"]);
}

#[test]
fn once_stops_on_last_frame_with_end_event() {
    let (animator, events) = run("hit", 0.14);
    assert_eq!(
        (animator.step, animator.playing),
        (1, true),
        "프레임별 길이 0.05 + 0.1"
    );
    let (animator, events_after) = run("hit", 1.0);
    assert_eq!((animator.step, animator.playing), (1, false));
    assert_eq!(events, Vec::<String>::new());
    assert_eq!(events_after, ["end"]);
}

#[test]
fn ping_pong_returns_without_repeating_ends() {
    let sheet = sheet();
    let clip = sheet.clip("blink").cloned().unwrap_or_default();
    let order: Vec<usize> = (0..clip.steps()).map(|s| clip.frame_at(s)).collect();
    assert_eq!(order, [0, 1, 2, 1]);
    assert_eq!(
        run("blink", 0.45).0.step,
        0,
        "4.5프레임 = 한 바퀴(4) 뒤 첫 프레임"
    );
}

#[test]
fn machine_errors_name_the_missing_piece() {
    let error = SpriteSheet::parse(
        r#"(image: (path: "a.png"), grid: (cell: (x: 8.0, y: 8.0), columns: 2, rows: 1),
            clips: [(name: "idle", frames: [0])],
            machine: (params: [(name: "speed")], states: [(name: "idle", clip: "idle"), (name: "run", clip: "run")],
                      transitions: [(from: "idle", to: "fly", when: [(param: "sped", value: 1.0)], trigger: "jump")]))"#,
    )
    .unwrap_err()
    .to_string();
    for needle in [
        "클립 `run`",
        "to 상태 `fly`",
        "매개변수 `sped`",
        "트리거 `jump`",
    ] {
        assert!(error.contains(needle), "{needle}: {error}");
    }
}
