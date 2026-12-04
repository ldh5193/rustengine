//! 측정·그리기: 게임 UI 전용 egui 컨텍스트로 글자를 재고 배치 결과를 [`GameUiFrame`]에 그린다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetServer, Assets, Filter, Image};
use engine_ecs::World;
use engine_graphics::Color;
use engine_ui::egui::{self, Color32, FontId, LayerId, Pos2, Stroke, StrokeKind};
use engine_ui::{GameUiFrame, OffscreenUi};
use engine_window::WindowSize;
use glam::Vec2;

use crate::controls::{UiDropdown, UiSlider, UiToggle};
use crate::layout::{LayoutNode, Rect, layout_in};
use crate::{
    DrawnNode, Gathered, UiAlign, UiButton, UiImage, UiPanel, UiScroll, UiState, UiTextInput,
    focus, label_of,
};

/// 화면이 없을 때(헤드리스) 배치에 쓰는 화면 크기.
const DEFAULT_SCREEN: Vec2 = Vec2::new(1280.0, 720.0);
/// 진행 막대의 기본 크기 (크기가 Auto일 때).
const PROGRESS_SIZE: Vec2 = Vec2::new(160.0, 14.0);
/// 슬라이더의 기본 크기.
const SLIDER_SIZE: Vec2 = Vec2::new(160.0, 16.0);
/// 토글 상자의 기본 크기.
const TOGGLE_SIZE: Vec2 = Vec2::new(20.0, 20.0);
/// 드롭다운 화살표 자리.
const ARROW: f32 = 22.0;

/// 게임 UI egui 컨텍스트와 이미지 텍스처.
#[derive(Default)]
pub(crate) struct GameUi {
    ctx: egui::Context,
    fonts_ready: bool,
    /// 에셋 → (egui 텍스처, 올린 버전).
    textures: HashMap<AssetId, (egui::TextureHandle, u32)>,
    /// 지금 글꼴 정의 (기본 + 한글 + 읽은 글꼴 에셋).
    fonts: Option<egui::FontDefinitions>,
    /// 글꼴 에셋 경로 → 읽었는지 (실패도 기록해 다시 읽지 않음).
    font_assets: HashMap<String, bool>,
}

/// 화면 물리 픽셀 크기: 창 → 오프스크린 → 기본값.
pub(crate) fn screen_size(world: &World) -> Vec2 {
    #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
    let to = |w: u32, h: u32| Vec2::new(w as f32, h as f32);
    if let Some(size) = world.resource::<WindowSize>() {
        return to(size.width, size.height);
    }
    world
        .resource::<OffscreenUi>()
        .map_or(DEFAULT_SCREEN, |s| to(s.width, s.height))
}

fn c32(color: Color) -> Color32 {
    egui::Rgba::from_rgba_unmultiplied(color.r, color.g, color.b, color.a.clamp(0.0, 1.0)).into()
}

fn lerp(color: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(
        color.r + (to.r - color.r) * t,
        color.g + (to.g - color.g) * t,
        color.b + (to.b - color.b) * t,
        color.a,
    )
}

fn erect(rect: Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        Pos2::new(rect.min.x, rect.min.y),
        egui::vec2(rect.size.x, rect.size.y),
    )
}

struct Visual {
    galley: Option<Arc<egui::Galley>>,
    text_align: UiAlign,
    image: Option<(egui::TextureId, Vec2)>,
    /// 위젯의 최소 내용 크기 (슬라이더·토글·드롭다운).
    min: Vec2,
}

/// 배치하고(항상) 그린다(화면이 있을 때). 그린 노드를 그리는 순서로 돌려준다.
pub(crate) fn layout_and_paint(
    world: &mut World,
    gathered: &[Gathered],
    screen: Vec2,
    area: Rect,
    scale: f32,
) -> Vec<DrawnNode> {
    let Some(mut ui) = world.remove_resource::<GameUi>() else {
        return Vec::new();
    };
    let paint = engine_ui::has_screen(world);
    begin(world, &mut ui, screen, scale);

    let mut visuals: Vec<Visual> = gathered.iter().map(|g| visual(world, &mut ui, g)).collect();
    let (mut nodes, mut roots) = tree(gathered, &visuals);
    let mut rects = layout_in(&nodes, &roots, area);
    if rewrap(&mut ui, gathered, &mut visuals, &rects) {
        (nodes, roots) = tree(gathered, &visuals);
        rects = layout_in(&nodes, &roots, area);
    }
    let (clips, bars) = scroll_and_clip(world, gathered, &nodes, &roots, &mut rects);

    let mut order = Vec::with_capacity(nodes.len());
    let mut stack: Vec<usize> = roots.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        order.push(i);
        stack.extend(nodes[i].children.iter().rev());
    }
    let (hovered, pressed, focused) = world
        .resource::<UiState>()
        .map_or((None, None, None), |s| (s.hovered, s.pressed, s.focused));
    let painter = ui.ctx.layer_painter(LayerId::background());
    let mut drawn = Vec::with_capacity(order.len());
    for &i in &order {
        let g = &gathered[i];
        let rect = rects[i];
        let style = &g.style;
        let content = Rect::new(
            rect.min + Vec2::new(style.padding.left, style.padding.top),
            (rect.size
                - Vec2::new(
                    style.padding.left + style.padding.right,
                    style.padding.top + style.padding.bottom,
                ))
            .max(Vec2::ZERO),
        );
        let button = world.get::<UiButton>(g.entity);
        let enabled_button = button.is_some_and(|b| !b.disabled);
        let control = world.has::<UiSlider>(g.entity)
            || world.has::<UiToggle>(g.entity)
            || world.has::<UiDropdown>(g.entity);
        let focusable = (enabled_button && button.is_some_and(|b| b.focusable))
            || control
            || world.has::<UiTextInput>(g.entity);
        let blocks = focusable
            || button.is_some()
            || world.has::<UiPanel>(g.entity)
            || world.has::<UiImage>(g.entity)
            || world.has::<UiScroll>(g.entity);
        if paint {
            let painter =
                clips[i].map_or_else(|| painter.clone(), |c| painter.with_clip_rect(erect(c)));
            let state = (
                hovered == Some(g.entity) || focused == Some(g.entity),
                pressed == Some(g.entity),
            );
            paint_node(world, &painter, g, &visuals[i], rect, content, state);
            if focused == Some(g.entity) {
                focus_ring(&painter, rect);
            }
        }
        drawn.push(DrawnNode {
            entity: g.entity,
            label: label_of(world, g.entity),
            parent: g.parent.map(|p| gathered[p].entity),
            rect,
            text: g.text.as_ref().map(|(filled, _)| filled.clone()),
            progress: g.progress,
            button: enabled_button,
            focusable,
            clip: clips[i],
            blocks,
            scroll: bars[i],
        });
    }
    if paint {
        for n in &drawn {
            let show = world.get::<UiScroll>(n.entity).is_some_and(|s| s.bar);
            if let (true, Some((view, overflow))) = (show, n.scroll) {
                scroll_bar(world, &painter, n.entity, view, overflow);
            }
        }
    }
    open_list(world, &mut ui, &painter, &drawn, paint);
    finish(world, &mut ui, paint);
    world.insert_resource(ui);
    drawn
}

fn begin(world: &World, ui: &mut GameUi, screen: Vec2, scale: f32) {
    if !ui.fonts_ready {
        let (fonts, _) = engine_ui::cjk_font_definitions();
        ui.ctx.set_fonts(fonts.clone());
        ui.fonts = Some(fonts);
        ui.fonts_ready = true;
    }
    #[expect(clippy::cast_precision_loss, reason = "프레임 수 → 초")]
    let time = world
        .resource::<engine_time::Time>()
        .map_or(0.0, |t| t.frame() as f64 / 60.0);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            Pos2::ZERO,
            egui::vec2(screen.x, screen.y),
        )),
        time: Some(time),
        ..egui::RawInput::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    ui.ctx.begin_pass(input);
}

fn finish(world: &mut World, ui: &mut GameUi, paint: bool) {
    let mut output = ui.ctx.end_pass();
    if paint {
        let primitives = ui.ctx.tessellate(output.shapes, output.pixels_per_point);
        if !world.contains_resource::<GameUiFrame>() {
            world.insert_resource(GameUiFrame::default());
        }
        if let Some(frame) = world.resource_mut::<GameUiFrame>() {
            frame.0.primitives = primitives;
            frame.0.pixels_per_point = output.pixels_per_point;
            frame.0.textures_delta.append(output.textures_delta);
        }
    } else {
        output.textures_delta.clear();
    }
}

/// 노드 하나를 그린다. `(hovered, pressed)`는 버튼 상태.
fn focus_ring(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        erect(rect),
        4.0,
        Stroke::new(2.0, Color32::from_rgb(255, 210, 90)),
        StrokeKind::Outside,
    );
}

fn scroll_bar(
    world: &World,
    painter: &egui::Painter,
    entity: engine_ecs::Entity,
    view: Rect,
    overflow: f32,
) {
    if overflow <= 0.0 {
        return;
    }
    let offset = world.get::<UiScroll>(entity).map_or(0.0, |s| s.offset);
    let x = view.max().x - focus::BAR;
    let track = Rect::new(Vec2::new(x, view.min.y), Vec2::new(focus::BAR, view.size.y));
    painter.rect_filled(erect(track), 3.0, Color32::from_black_alpha(90));
    let t = focus::thumb(view, overflow);
    let y = view.min.y + (offset / overflow).clamp(0.0, 1.0) * (view.size.y - t);
    let handle = Rect::new(Vec2::new(x, y), Vec2::new(focus::BAR, t));
    painter.rect_filled(erect(handle), 3.0, Color32::from_white_alpha(150));
}

/// 펼친 드롭다운 목록을 맨 위에 그리고 줄 사각형을 `UiState.open`에 적는다.
fn open_list(
    world: &mut World,
    ui: &mut GameUi,
    painter: &egui::Painter,
    drawn: &[DrawnNode],
    paint: bool,
) {
    let Some((entity, highlight)) = world
        .resource::<UiState>()
        .and_then(|s| s.open.as_ref())
        .map(|o| (o.entity, o.highlight))
    else {
        return;
    };
    let (Some(node), Some(drop)) = (
        drawn.iter().find(|n| n.entity == entity),
        world.get::<UiDropdown>(entity).cloned(),
    ) else {
        if let Some(state) = world.resource_mut::<UiState>() {
            state.open = None;
        }
        return;
    };
    let font = FontId::proportional(drop.size.max(1.0));
    let mut ignored = Vec::new();
    let galleys: Vec<Arc<egui::Galley>> = drop
        .options
        .iter()
        .map(|o| {
            let shown = crate::fill(world, o, false, &mut ignored);
            ui.ctx
                .fonts_mut(|f| f.layout_no_wrap(shown, font.clone(), Color32::WHITE))
        })
        .collect();
    let widest = galleys.iter().map(|g| g.size().x).fold(0.0_f32, f32::max);
    let row_h = drop.size * 1.5;
    let width = node.rect.size.x.max(widest + 16.0);
    let mut rows = Vec::with_capacity(galleys.len());
    for i in 0..galleys.len() {
        #[expect(clippy::cast_precision_loss, reason = "목록 줄 수")]
        let y = node.rect.max().y + 2.0 + row_h * i as f32;
        rows.push(Rect::new(
            Vec2::new(node.rect.min.x, y),
            Vec2::new(width, row_h),
        ));
    }
    if paint && !rows.is_empty() {
        let bottom = rows.last().map_or(rows[0].max().y, |r| r.max().y);
        let all = Rect::new(rows[0].min, Vec2::new(width, bottom - rows[0].min.y));
        painter.rect(
            erect(all),
            4.0,
            c32(drop.background),
            Stroke::new(1.0, Color32::from_white_alpha(60)),
            StrokeKind::Inside,
        );
        for (i, (row, galley)) in rows.iter().zip(&galleys).enumerate() {
            if i == highlight {
                painter.rect_filled(
                    erect(*row),
                    3.0,
                    Color32::from_rgba_unmultiplied(90, 130, 255, 110),
                );
            }
            let at = row.min + Vec2::new(8.0, (row_h - galley.size().y) * 0.5);
            painter.galley(Pos2::new(at.x, at.y), galley.clone(), c32(drop.color));
        }
    }
    if let Some(open) = world
        .resource_mut::<UiState>()
        .and_then(|s| s.open.as_mut())
    {
        open.highlight = highlight.min(rows.len().saturating_sub(1));
        open.rows = rows;
    }
}

/// 줄바꿈 글자를 배치된 너비로 다시 잰다. 바뀐 것이 있으면 `true` (다시 배치).
fn rewrap(ui: &mut GameUi, gathered: &[Gathered], visuals: &mut [Visual], rects: &[Rect]) -> bool {
    let inner = |i: usize| {
        let p = &gathered[i].style.padding;
        (rects[i].size.x - p.left - p.right).max(1.0)
    };
    let mut changed = false;
    for (i, g) in gathered.iter().enumerate() {
        let Some((filled, text)) = g.text.as_ref().filter(|(_, t)| t.wrap) else {
            continue;
        };
        let width = g.parent.map_or(inner(i), |p| inner(i).min(inner(p)));
        let natural = visuals[i].galley.as_ref().map_or(0.0, |g| g.size().x);
        if natural <= width + 0.5 {
            continue;
        }
        let family = visuals[i]
            .galley
            .as_ref()
            .and_then(|g| {
                g.job
                    .sections
                    .first()
                    .map(|s| s.format.font_id.family.clone())
            })
            .unwrap_or(egui::FontFamily::Proportional);
        let galley = ui.ctx.fonts_mut(|f| {
            f.layout(
                filled.clone(),
                FontId::new(text.size.max(1.0), family),
                Color32::WHITE,
                width,
            )
        });
        visuals[i].galley = Some(galley);
        changed = true;
    }
    changed
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let min = a.min.max(b.min);
    let max = a.max().min(b.max());
    Rect::new(min, (max - min).max(Vec2::ZERO))
}

/// 노드마다 (잘라 그릴 사각형, 스크롤 막대: 보이는 사각형·넘친 길이).
type ClipsAndBars = (Vec<Option<Rect>>, Vec<Option<(Rect, f32)>>);

/// 스크롤 영역의 자식을 내린 만큼 옮기고 (범위 안으로 맞춰 컴포넌트에 되씀), 노드마다 잘라 그릴 사각형을 돌려준다.
fn scroll_and_clip(
    world: &mut World,
    gathered: &[Gathered],
    nodes: &[LayoutNode],
    roots: &[usize],
    rects: &mut [Rect],
) -> ClipsAndBars {
    fn bottom(nodes: &[LayoutNode], rects: &[Rect], i: usize) -> f32 {
        nodes[i]
            .children
            .iter()
            .map(|&c| rects[c].max().y.max(bottom(nodes, rects, c)))
            .fold(f32::MIN, f32::max)
    }
    fn shift(nodes: &[LayoutNode], rects: &mut [Rect], i: usize, dy: f32) {
        for &c in &nodes[i].children {
            rects[c].min.y += dy;
            shift(nodes, rects, c, dy);
        }
    }
    let mut clips = vec![None; nodes.len()];
    let mut bars = vec![None; nodes.len()];
    let mut stack: Vec<(usize, Option<Rect>)> = roots.iter().map(|&r| (r, None)).collect();
    while let Some((i, clip)) = stack.pop() {
        clips[i] = clip;
        let mut inner = clip;
        if let Some(scroll) = world.get::<UiScroll>(gathered[i].entity).cloned() {
            let p = &nodes[i].style.padding;
            let view = Rect::new(
                rects[i].min + Vec2::new(p.left, p.top),
                (rects[i].size - Vec2::new(p.left + p.right, p.top + p.bottom)).max(Vec2::ZERO),
            );
            let overflow = (bottom(nodes, rects, i) - view.max().y).max(0.0);
            let offset = scroll.offset.clamp(0.0, overflow);
            if (offset - scroll.offset).abs() > f32::EPSILON
                && let Some(s) = world.get_mut::<UiScroll>(gathered[i].entity)
            {
                s.offset = offset;
            }
            shift(nodes, rects, i, -offset);
            bars[i] = Some((view, overflow));
            inner = Some(clip.map_or(view, |c| intersect(c, view)));
        }
        stack.extend(nodes[i].children.iter().map(|&c| (c, inner)));
    }
    (clips, bars)
}

fn paint_node(
    world: &World,
    painter: &egui::Painter,
    g: &Gathered,
    visual: &Visual,
    rect: Rect,
    content: Rect,
    (hovered, pressed): (bool, bool),
) {
    let button = world.get::<UiButton>(g.entity);
    let fade = if button.is_some_and(|b| b.disabled) {
        0.5
    } else {
        1.0
    };
    if let Some(panel) = world.get::<UiPanel>(g.entity) {
        let mut color = panel.color;
        if let Some(b) = button.filter(|b| !b.disabled) {
            if pressed {
                color = lerp(color, Color::BLACK, b.press);
            } else if hovered {
                color = lerp(color, Color::WHITE, b.hover);
            }
        }
        color.a *= fade;
        let stroke = if panel.border > 0.0 {
            Stroke::new(panel.border, c32(panel.border_color))
        } else {
            Stroke::NONE
        };
        painter.rect(
            erect(rect),
            panel.radius,
            c32(color),
            stroke,
            StrokeKind::Inside,
        );
    }
    if let (Some(p), Some(ratio)) = (world.get::<crate::UiProgress>(g.entity), g.progress) {
        painter.rect_filled(erect(content), 2.0, c32(p.background));
        let fill = Rect::new(
            content.min,
            Vec2::new(content.size.x * ratio, content.size.y),
        );
        painter.rect_filled(erect(fill), 2.0, c32(p.fill));
    }
    if let (Some((texture, size)), Some(image)) = (visual.image, world.get::<UiImage>(g.entity)) {
        let mut tint = image.tint;
        tint.a *= fade;
        for (dest, uv) in slices(content, size, &image.slice) {
            painter.image(texture, erect(dest), uv, c32(tint));
        }
    }
    paint_control(world, painter, g.entity, content, fade);
    if let (Some(galley), Some((_, text))) = (&visual.galley, &g.text) {
        let size = Vec2::new(galley.size().x, galley.size().y);
        let free = content.size - size;
        let x = match visual.text_align {
            UiAlign::Start | UiAlign::Stretch => 0.0,
            UiAlign::Center => free.x * 0.5,
            UiAlign::End => free.x,
        };
        let at = content.min + Vec2::new(x, free.y * 0.5);
        let mut color = text.color;
        color.a *= fade;
        painter.galley(Pos2::new(at.x, at.y), galley.clone(), c32(color));
    }
}

/// 9-슬라이스 조각 (그릴 사각형, UV). 테두리가 없으면 한 조각.
fn slices(dest: Rect, image: Vec2, slice: &engine_graphics::NineSlice) -> Vec<(Rect, egui::Rect)> {
    let full = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    if slice.left + slice.right + slice.top + slice.bottom <= 0.0
        || image.x <= 0.0
        || image.y <= 0.0
    {
        return vec![(dest, full)];
    }
    let xs = [0.0, slice.left, dest.size.x - slice.right, dest.size.x];
    let ys = [0.0, slice.top, dest.size.y - slice.bottom, dest.size.y];
    let us = [0.0, slice.left / image.x, 1.0 - slice.right / image.x, 1.0];
    let vs = [0.0, slice.top / image.y, 1.0 - slice.bottom / image.y, 1.0];
    let mut out = Vec::with_capacity(9);
    for row in 0..3 {
        for col in 0..3 {
            let min = dest.min + Vec2::new(xs[col], ys[row]);
            let size = Vec2::new(xs[col + 1] - xs[col], ys[row + 1] - ys[row]);
            if size.x <= 0.0 || size.y <= 0.0 {
                continue;
            }
            let uv = egui::Rect::from_min_max(
                Pos2::new(us[col], vs[row]),
                Pos2::new(us[col + 1], vs[row + 1]),
            );
            out.push((Rect::new(min, size), uv));
        }
    }
    out
}

/// 슬라이더·토글·드롭다운 화살표.
fn paint_control(
    world: &World,
    painter: &egui::Painter,
    entity: engine_ecs::Entity,
    content: Rect,
    fade: f32,
) {
    let faded = |mut c: Color| {
        c.a *= fade;
        c32(c)
    };
    if let Some(s) = world.get::<UiSlider>(entity) {
        let h = (content.size.y * 0.35).max(3.0);
        let track = Rect::new(
            content.min + Vec2::new(0.0, (content.size.y - h) * 0.5),
            Vec2::new(content.size.x, h),
        );
        painter.rect_filled(erect(track), h * 0.5, faded(s.track));
        let fill = Rect::new(track.min, Vec2::new(track.size.x * s.ratio(), h));
        painter.rect_filled(erect(fill), h * 0.5, faded(s.fill));
        let knob = Pos2::new(
            content.min.x + content.size.x * s.ratio(),
            content.min.y + content.size.y * 0.5,
        );
        painter.circle_filled(knob, content.size.y * 0.5, faded(s.knob));
    }
    if let Some(t) = world.get::<UiToggle>(entity) {
        let side = content.size.y.min(content.size.x);
        let body = Rect::new(content.min, Vec2::splat(side));
        painter.rect_filled(erect(body), 4.0, faded(t.background));
        if t.on {
            let inset = side * 0.22;
            let mark = Rect::new(
                body.min + Vec2::splat(inset),
                Vec2::splat(side - inset * 2.0),
            );
            painter.rect_filled(erect(mark), 2.0, faded(t.color));
        }
    }
    if let Some(d) = world.get::<UiDropdown>(entity) {
        let s = d.size * 0.3;
        let c = Pos2::new(
            content.max().x - ARROW * 0.5,
            content.min.y + content.size.y * 0.5,
        );
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(c.x - s, c.y - s * 0.5),
                Pos2::new(c.x + s, c.y - s * 0.5),
                Pos2::new(c.x, c.y + s * 0.6),
            ],
            faded(d.color),
            Stroke::NONE,
        ));
    }
}

/// 글꼴 에셋을 egui 글꼴로 등록하고 그 이름을 돌려준다 (등록은 다음 배치부터 쓰인다).
fn font_family(
    world: &mut World,
    ui: &mut GameUi,
    font: &engine_asset::AssetRef,
) -> egui::FontFamily {
    let name = font.path.clone();
    if !ui.font_assets.contains_key(&name) {
        let bytes = world.resource_mut::<AssetServer>().and_then(|server| {
            let id = server.resolve(font)?;
            server
                .read_bytes(id)
                .map_err(|e| tracing::warn!(path = %name, error = %e, "글꼴을 읽지 못했습니다"))
                .ok()
        });
        let loaded = bytes.is_some();
        if let (Some((bytes, _)), Some(defs)) = (bytes, ui.fonts.as_mut()) {
            defs.font_data
                .insert(name.clone(), Arc::new(egui::FontData::from_owned(bytes)));
            let mut list = vec![name.clone()];
            list.extend(
                defs.families
                    .get(&egui::FontFamily::Proportional)
                    .cloned()
                    .unwrap_or_default(),
            );
            defs.families
                .insert(egui::FontFamily::Name(name.clone().into()), list);
            ui.ctx.set_fonts(defs.clone());
        }
        ui.font_assets.insert(name.clone(), loaded);
    }
    let ready = ui.font_assets.get(&name).copied().unwrap_or(false)
        && ui.ctx.fonts(|f| {
            f.families()
                .contains(&egui::FontFamily::Name(name.clone().into()))
        });
    if ready {
        egui::FontFamily::Name(name.into())
    } else {
        egui::FontFamily::Proportional
    }
}

fn visual(world: &mut World, ui: &mut GameUi, g: &Gathered) -> Visual {
    let family = g
        .text
        .as_ref()
        .and_then(|(_, t)| t.font.clone())
        .map_or(egui::FontFamily::Proportional, |f| {
            font_family(world, ui, &f)
        });
    let galley = g.text.as_ref().map(|(filled, t)| {
        ui.ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                filled.clone(),
                FontId::new(t.size.max(1.0), family.clone()),
                Color32::WHITE,
            )
        })
    });
    let image = world
        .get::<UiImage>(g.entity)
        .and_then(|i| i.image.clone())
        .and_then(|reference| image_texture(world, ui, &reference));
    let min = if world.has::<UiSlider>(g.entity) {
        SLIDER_SIZE
    } else if world.has::<UiToggle>(g.entity) {
        TOGGLE_SIZE
    } else if let Some(d) = world.get::<UiDropdown>(g.entity) {
        let font = FontId::proportional(d.size.max(1.0));
        let widest = d
            .options
            .iter()
            .map(|o| {
                ui.ctx
                    .fonts_mut(|f| f.layout_no_wrap(o.clone(), font.clone(), Color32::WHITE))
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max);
        Vec2::new(widest + ARROW, d.size * 1.3)
    } else {
        Vec2::ZERO
    };
    Visual {
        galley,
        text_align: g.text.as_ref().map_or(UiAlign::Start, |(_, t)| t.align),
        image,
        min,
    }
}

/// 이미지 에셋을 요청하고, 읽혔으면 egui 텍스처로 올린다.
fn image_texture(
    world: &mut World,
    ui: &mut GameUi,
    reference: &engine_asset::AssetRef,
) -> Option<(egui::TextureId, Vec2)> {
    let mut server = world.remove_resource::<AssetServer>()?;
    let mut images = world.remove_resource::<Assets<Image>>().unwrap_or_default();
    let result = server.resolve(reference).and_then(|id| {
        server.request(id, &mut images);
        let image = images.get(id)?;
        #[expect(clippy::cast_precision_loss, reason = "이미지 크기(픽셀)")]
        let size = Vec2::new(image.width as f32, image.height as f32);
        let fresh = ui
            .textures
            .get(&id)
            .is_some_and(|(_, version)| *version == image.version);
        if !fresh {
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [image.width as usize, image.height as usize],
                &image.rgba,
            );
            let options = match image.settings.filter {
                Filter::Nearest => egui::TextureOptions::NEAREST,
                Filter::Linear => egui::TextureOptions::LINEAR,
            };
            let handle = ui
                .ctx
                .load_texture(format!("ui-image-{}", id.0), color, options);
            ui.textures.insert(id, (handle, image.version));
        }
        ui.textures.get(&id).map(|(h, _)| (h.id(), size))
    });
    world.insert_resource(server);
    world.insert_resource(images);
    result
}

/// 배치 입력 트리 (보이는 노드만, 형제는 층·순서·파일 순서로 정렬).
fn tree(gathered: &[Gathered], visuals: &[Visual]) -> (Vec<LayoutNode>, Vec<usize>) {
    let mut nodes: Vec<LayoutNode> = gathered
        .iter()
        .zip(visuals)
        .map(|(g, v)| {
            let text = v
                .galley
                .as_ref()
                .map_or(Vec2::ZERO, |g| Vec2::new(g.size().x, g.size().y));
            let image = v.image.map_or(Vec2::ZERO, |(_, s)| s);
            let progress = if g.progress.is_some() {
                PROGRESS_SIZE
            } else {
                Vec2::ZERO
            };
            LayoutNode {
                style: g.style.clone(),
                content: text.max(image).max(progress).max(v.min),
                children: Vec::new(),
            }
        })
        .collect();
    let visible = |mut i: usize| -> bool {
        loop {
            if !gathered[i].style.visible {
                return false;
            }
            match gathered[i].parent {
                Some(p) => i = p,
                None => return true,
            }
        }
    };
    let mut roots = Vec::new();
    for (i, g) in gathered.iter().enumerate() {
        if !visible(i) {
            continue;
        }
        match g.parent {
            Some(p) => nodes[p].children.push(i),
            None => roots.push(i),
        }
    }
    let key = |i: &usize| gathered[*i].sort;
    roots.sort_by_key(key);
    for node in &mut nodes {
        node.children.sort_by_key(key);
    }
    (nodes, roots)
}
