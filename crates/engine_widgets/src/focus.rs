//! 키보드·게임패드 포커스 이동, 글자 입력 칸 편집, 휠 스크롤.

use engine_ecs::{ChildOf, Entity, World};
use engine_input::{GamepadAxis, GamepadButton, Gamepads, KeyCode, Keys, Mouse, TextInput};
use glam::Vec2;

use crate::{UiButton, UiScroll, UiState, UiTextInput};

#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "이번 프레임 키 입력 플래그")]
struct Nav {
    dir: Option<Vec2>,
    next: bool,
    prev: bool,
    confirm: bool,
    enter: bool,
    backspace: bool,
}

fn read_nav(world: &World, stick_before: Vec2) -> (Nav, Vec2) {
    let mut nav = Nav::default();
    let key = |k: KeyCode| {
        world
            .resource::<Keys>()
            .is_some_and(|keys| keys.just_pressed(k))
    };
    let held = |k: KeyCode| world.resource::<Keys>().is_some_and(|keys| keys.pressed(k));
    let pad = |b: GamepadButton| {
        world
            .resource::<Gamepads>()
            .is_some_and(|p| p.just_pressed(b))
    };
    let stick = world.resource::<Gamepads>().map_or(Vec2::ZERO, |p| {
        Vec2::new(
            p.axis(GamepadAxis::LeftStickX),
            -p.axis(GamepadAxis::LeftStickY),
        )
    });
    let tilted = |v: Vec2| v.length() > 0.5;
    for (pressed, dir) in [
        (
            key(KeyCode::ArrowUp) || pad(GamepadButton::DPadUp),
            Vec2::NEG_Y,
        ),
        (
            key(KeyCode::ArrowDown) || pad(GamepadButton::DPadDown),
            Vec2::Y,
        ),
        (
            key(KeyCode::ArrowLeft) || pad(GamepadButton::DPadLeft),
            Vec2::NEG_X,
        ),
        (
            key(KeyCode::ArrowRight) || pad(GamepadButton::DPadRight),
            Vec2::X,
        ),
    ] {
        if pressed {
            nav.dir = Some(dir);
        }
    }
    if tilted(stick) && !tilted(stick_before) {
        nav.dir = Some(if stick.x.abs() > stick.y.abs() {
            Vec2::new(stick.x.signum(), 0.0)
        } else {
            Vec2::new(0.0, stick.y.signum())
        });
    }
    let shift = held(KeyCode::ShiftLeft) || held(KeyCode::ShiftRight);
    nav.next = key(KeyCode::Tab) && !shift;
    nav.prev = key(KeyCode::Tab) && shift;
    nav.enter = key(KeyCode::Enter);
    nav.confirm = nav.enter || key(KeyCode::Space) || pad(GamepadButton::South);
    nav.backspace = key(KeyCode::Backspace);
    (nav, stick)
}

/// `from`에서 `dir` 쪽으로 가장 가까운 후보 (옆으로 벗어난 거리는 두 배로 친다).
fn nearest(from: Vec2, dir: Vec2, candidates: &[(Entity, Vec2)], skip: Entity) -> Option<Entity> {
    candidates
        .iter()
        .filter(|(e, _)| *e != skip)
        .filter_map(|&(e, at)| {
            let d = at - from;
            let along = d.dot(dir);
            (along > 1.0).then(|| (e, along + 2.0 * (d - dir * along).length()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(e, _)| e)
}

/// 포커스를 옮기고 글자 칸을 편집한다. 확정(Enter·Space·South)된 포커스 버튼을 돌려준다.
pub(crate) fn navigate(world: &mut World) -> Option<Entity> {
    let stick_before = world
        .resource::<UiState>()
        .map_or(Vec2::ZERO, |s| s.nav_stick);
    let (nav, stick) = read_nav(world, stick_before);
    let typed: Vec<char> = world
        .resource::<TextInput>()
        .map_or_else(Vec::new, |t| t.chars.clone());
    let (candidates, before) = {
        let state = world.resource_mut::<UiState>()?;
        state.nav_stick = stick;
        let candidates: Vec<(Entity, Vec2)> = state
            .nodes
            .iter()
            .filter(|n| n.focusable)
            .map(|n| (n.entity, n.rect.center()))
            .collect();
        if candidates.is_empty() {
            state.focused = None;
            return None;
        }
        (candidates, state.focused)
    };
    let mut focused = before.filter(|f| candidates.iter().any(|(e, _)| e == f));
    let editing = focused.is_some_and(|f| world.has::<UiTextInput>(f));
    let first_button = candidates
        .iter()
        .find(|(e, _)| world.has::<UiButton>(*e))
        .map(|(e, _)| *e);
    let current = focused.or(first_button);
    if let Some(at) = current {
        let index = candidates.iter().position(|(e, _)| *e == at).unwrap_or(0);
        let from = candidates[index].1;
        let n = candidates.len();
        let moved = match nav.dir {
            Some(dir) if !(editing && dir.y == 0.0) => nearest(from, dir, &candidates, at),
            _ if nav.next => Some(candidates[(index + 1) % n].0),
            _ if nav.prev => Some(candidates[(index + n - 1) % n].0),
            _ => None,
        };
        focused = moved.or(Some(at));
    }
    if let Some(state) = world.resource_mut::<UiState>() {
        state.focused = focused;
    }
    let target = focused?;
    if world.has::<UiTextInput>(target) {
        if focused == current && editing {
            edit(world, target, &typed, &nav);
        }
        return None;
    }
    (nav.confirm && world.has::<UiButton>(target)).then_some(target)
}

fn edit(world: &mut World, entity: Entity, typed: &[char], nav: &Nav) {
    let Some(input) = world.get_mut::<UiTextInput>(entity) else {
        return;
    };
    if nav.backspace {
        input.text.pop();
    }
    let limit = usize::try_from(input.max_len).unwrap_or(usize::MAX);
    for &c in typed {
        if limit == 0 || input.text.chars().count() < limit {
            input.text.push(c);
        }
    }
    if !nav.enter {
        return;
    }
    let (text, command, args) = (
        input.text.clone(),
        input.command.clone(),
        input.args.clone(),
    );
    let summary = if command.is_empty() {
        None
    } else {
        let escaped = serde_json::to_string(&text).unwrap_or_default();
        let args = args.replace("{text}", escaped.trim_matches('"'));
        let label = crate::label_of(world, entity);
        Some(match crate::run_command(world, &command, &args) {
            Ok(_) => format!("{label} → {command}: ok"),
            Err(error) => {
                tracing::warn!(input = %label, %command, %error, "UI 글자 칸 명령 실패");
                format!("{label} → {command}: {error}")
            }
        })
    };
    if let Some(state) = world.resource_mut::<UiState>() {
        state.submitted.push((entity, text));
        if summary.is_some() {
            state.last_command = summary;
        }
    }
}

/// 커서 아래에서 가장 가까운 스크롤 조상을 휠만큼 옮긴다.
pub(crate) fn scroll(world: &mut World, cursor: Option<Vec2>) {
    let wheel = world.resource::<Mouse>().map_or(0.0, |m| m.wheel);
    if wheel == 0.0 {
        return;
    }
    let Some(mut at) = cursor.and_then(|p| {
        world
            .resource::<UiState>()
            .and_then(|s| s.nodes.iter().rev().find(|n| n.shows(p)))
            .map(|n| n.entity)
    }) else {
        return;
    };
    for _ in 0..64 {
        if let Some(s) = world.get_mut::<UiScroll>(at) {
            s.offset -= wheel * s.speed;
            return;
        }
        match world.get::<ChildOf>(at) {
            Some(parent) => at = parent.parent(),
            None => return,
        }
    }
}
