//! 키보드·게임패드 포커스 이동, 글자 입력 칸 편집, 값 위젯 조작, 휠·스틱·막대 스크롤.

use engine_ecs::{ChildOf, Entity, World};
use engine_input::{GamepadAxis, GamepadButton, Gamepads, KeyCode, Keys, Mouse, TextInput};
use engine_time::Time;
use glam::Vec2;

use crate::controls::{ControlValue, UiDropdown, UiSlider, UiToggle, set_value};
use crate::layout::Rect;
use crate::{OpenList, UiButton, UiScroll, UiState, UiTextInput};

/// 스크롤 막대 두께 (UI 픽셀).
pub(crate) const BAR: f32 = 6.0;

#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "이번 프레임 키 입력 플래그")]
struct Nav {
    dir: Option<Vec2>,
    next: bool,
    prev: bool,
    confirm: bool,
    enter: bool,
    backspace: bool,
    cancel: bool,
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
    nav.cancel = key(KeyCode::Escape) || pad(GamepadButton::East);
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

/// 펼친 목록에서 위·아래·확정·취소.
fn navigate_open(world: &mut World, nav: &Nav) {
    let Some(state) = world.resource_mut::<UiState>() else {
        return;
    };
    let Some(open) = state.open.as_mut() else {
        return;
    };
    let rows = open.rows.len().max(1);
    if let Some(dir) = nav.dir {
        if dir.y > 0.0 {
            open.highlight = (open.highlight + 1).min(rows - 1);
        } else if dir.y < 0.0 {
            open.highlight = open.highlight.saturating_sub(1);
        }
    }
    let (entity, highlight) = (open.entity, open.highlight);
    if nav.cancel {
        state.open = None;
    } else if nav.confirm {
        state.open = None;
        choose(world, entity, highlight);
    }
}

/// 드롭다운에서 `index`를 고른다.
pub(crate) fn choose(world: &mut World, entity: Entity, index: usize) {
    let index = u32::try_from(index).unwrap_or(u32::MAX);
    if let Err(error) = set_value(world, entity, &ControlValue::Choice(index)) {
        tracing::warn!(%error, "드롭다운 고르기 실패");
    }
}

/// 토글은 뒤집고 드롭다운은 펼친다. 값 위젯이었으면 `true`.
pub(crate) fn activate_control(world: &mut World, entity: Entity) -> bool {
    if let Some(on) = world.get::<UiToggle>(entity).map(|t| t.on) {
        if let Err(error) = set_value(world, entity, &ControlValue::Bool(!on)) {
            tracing::warn!(%error, "토글 실패");
        }
        return true;
    }
    if let Some(selected) = world.get::<UiDropdown>(entity).map(|d| d.selected) {
        if let Some(state) = world.resource_mut::<UiState>() {
            state.open = Some(OpenList {
                entity,
                rows: Vec::new(),
                highlight: usize::try_from(selected).unwrap_or(0),
            });
        }
        return true;
    }
    world.has::<UiSlider>(entity)
}

/// 포커스를 옮기고 글자 칸·슬라이더를 조작한다. 확정(Enter·Space·South)된 포커스 노드를 돌려준다.
pub(crate) fn navigate(world: &mut World) -> Option<Entity> {
    let stick_before = world
        .resource::<UiState>()
        .map_or(Vec2::ZERO, |s| s.nav_stick);
    let (nav, stick) = read_nav(world, stick_before);
    let typed: Vec<char> = world
        .resource::<TextInput>()
        .map_or_else(Vec::new, |t| t.chars.clone());
    let (candidates, before, open) = {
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
        (candidates, state.focused, state.open.is_some())
    };
    if open {
        navigate_open(world, &nav);
        return None;
    }
    let mut focused = before.filter(|f| candidates.iter().any(|(e, _)| e == f));
    let editing = focused.is_some_and(|f| world.has::<UiTextInput>(f));
    let sliding = focused.filter(|f| world.has::<UiSlider>(*f));
    let first_button = candidates
        .iter()
        .find(|(e, _)| world.has::<UiButton>(*e))
        .map(|(e, _)| *e);
    let current = focused.or(first_button);
    let mut moved = None;
    if let Some(at) = current {
        let index = candidates.iter().position(|(e, _)| *e == at).unwrap_or(0);
        let from = candidates[index].1;
        let n = candidates.len();
        let sideways = |dir: Vec2| dir.y == 0.0 && (editing || sliding.is_some());
        moved = match nav.dir {
            Some(dir) if !sideways(dir) => nearest(from, dir, &candidates, at),
            _ if nav.next => Some(candidates[(index + 1) % n].0),
            _ if nav.prev => Some(candidates[(index + n - 1) % n].0),
            _ => None,
        };
        focused = moved.or(Some(at));
    }
    if let Some(state) = world.resource_mut::<UiState>() {
        state.focused = focused;
    }
    if let Some(target) = moved {
        ensure_visible(world, target);
    }
    let target = focused?;
    if let (Some(slider), Some(dir)) = (sliding.filter(|s| Some(*s) == focused), nav.dir)
        && dir.x != 0.0
        && let Some(s) = world.get::<UiSlider>(slider).cloned()
    {
        let next = s.value + dir.x.signum() * s.nudge();
        if let Err(error) = set_value(world, slider, &ControlValue::Number(next)) {
            tracing::warn!(%error, "슬라이더 조작 실패");
        }
    }
    if world.has::<UiTextInput>(target) {
        if focused == current && editing {
            edit(world, target, &typed, &nav);
        }
        return None;
    }
    let pressable = world.has::<UiButton>(target)
        || world.has::<UiToggle>(target)
        || world.has::<UiDropdown>(target);
    (nav.confirm && pressable).then_some(target)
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

/// 엔티티를 감싼 가장 가까운 스크롤 영역.
fn scroll_ancestor(world: &World, mut at: Entity) -> Option<Entity> {
    for _ in 0..64 {
        at = world.get::<ChildOf>(at)?.parent();
        if world.has::<UiScroll>(at) {
            return Some(at);
        }
    }
    None
}

/// 포커스한 노드가 스크롤 영역 밖이면 보이도록 내린다.
fn ensure_visible(world: &mut World, entity: Entity) {
    let Some((rect, clip)) = world
        .resource::<UiState>()
        .and_then(|s| s.node(entity))
        .and_then(|n| n.clip.map(|c| (n.rect, c)))
    else {
        return;
    };
    let Some(area) = scroll_ancestor(world, entity) else {
        return;
    };
    let below = rect.max().y - clip.max().y;
    let above = clip.min.y - rect.min.y;
    if let Some(s) = world.get_mut::<UiScroll>(area) {
        if below > 0.0 {
            s.offset += below;
        } else if above > 0.0 {
            s.offset -= above;
        }
    }
}

/// 휠(커서 아래)과 오른쪽 스틱(포커스 또는 커서 아래)으로 가장 가까운 스크롤 영역을 옮긴다.
pub(crate) fn scroll(world: &mut World, cursor: Option<Vec2>) {
    let wheel = world.resource::<Mouse>().map_or(0.0, |m| m.wheel);
    let stick = world
        .resource::<Gamepads>()
        .map_or(0.0, |p| p.axis(GamepadAxis::RightStickY));
    let stick = if stick.abs() > 0.2 { stick } else { 0.0 };
    if wheel == 0.0 && stick == 0.0 {
        return;
    }
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let under = cursor.and_then(|p| {
        world
            .resource::<UiState>()
            .and_then(|s| s.nodes.iter().rev().find(|n| n.shows(p)))
            .map(|n| n.entity)
    });
    let focused = world.resource::<UiState>().and_then(|s| s.focused);
    let start = if wheel == 0.0 {
        focused.or(under)
    } else {
        under
    };
    let Some(at) = start else {
        return;
    };
    let area = if world.has::<UiScroll>(at) {
        Some(at)
    } else {
        scroll_ancestor(world, at)
    };
    if let Some(s) = area.and_then(|a| world.get_mut::<UiScroll>(a)) {
        s.offset -= wheel * s.speed + stick * s.speed * 15.0 * dt;
    }
}

/// 스크롤 막대의 손잡이 길이.
pub(crate) fn thumb(view: Rect, overflow: f32) -> f32 {
    let h = view.size.y.max(1.0);
    (h * h / (h + overflow)).max(12.0).min(h)
}

/// 점 아래 스크롤 막대의 스크롤 영역.
pub(crate) fn scroll_bar_at(state: &UiState, p: Vec2) -> Option<Entity> {
    state
        .nodes
        .iter()
        .rev()
        .find(|n| {
            n.scroll.is_some_and(|(view, overflow)| {
                overflow > 0.0
                    && p.x >= view.max().x - BAR - 2.0
                    && p.x <= view.max().x + 2.0
                    && p.y >= view.min.y
                    && p.y <= view.max().y
            })
        })
        .map(|n| n.entity)
}

/// 끌고 있는 슬라이더·스크롤 막대를 커서로 옮긴다.
pub(crate) fn drag(world: &mut World, p: Vec2) {
    let Some(state) = world.resource::<UiState>() else {
        return;
    };
    let slider = state
        .dragging
        .and_then(|e| state.node(e).map(|n| (e, n.rect)));
    let bar = state
        .scroll_drag
        .and_then(|e| state.node(e).and_then(|n| n.scroll.map(|s| (e, s))));
    if let Some((entity, rect)) = slider
        && let Some(s) = world.get::<UiSlider>(entity).cloned()
    {
        let ratio = ((p.x - rect.min.x) / rect.size.x.max(1.0)).clamp(0.0, 1.0);
        let value = s.min + ratio * (s.max - s.min);
        if let Err(error) = set_value(world, entity, &ControlValue::Number(value)) {
            tracing::warn!(%error, "슬라이더 끌기 실패");
        }
    }
    if let Some((entity, (view, overflow))) = bar {
        let t = thumb(view, overflow);
        let ratio = ((p.y - view.min.y - t * 0.5) / (view.size.y - t).max(1.0)).clamp(0.0, 1.0);
        if let Some(s) = world.get_mut::<UiScroll>(entity) {
            s.offset = ratio * overflow;
        }
    }
}
