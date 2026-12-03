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

use crate::layout::{LayoutNode, Rect, layout_in};
use crate::{
    DrawnNode, Gathered, UiAlign, UiButton, UiImage, UiPanel, UiScroll, UiState, UiTextInput,
    label_of,
};

/// 화면이 없을 때(헤드리스) 배치에 쓰는 화면 크기.
const DEFAULT_SCREEN: Vec2 = Vec2::new(1280.0, 720.0);
/// 진행 막대의 기본 크기 (크기가 Auto일 때).
const PROGRESS_SIZE: Vec2 = Vec2::new(160.0, 14.0);

/// 게임 UI egui 컨텍스트와 이미지 텍스처.
#[derive(Default)]
pub(crate) struct GameUi {
    ctx: egui::Context,
    fonts_ready: bool,
    /// 에셋 → (egui 텍스처, 올린 버전).
    textures: HashMap<AssetId, (egui::TextureHandle, u32)>,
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
    if !ui.fonts_ready {
        engine_ui::install_cjk_fonts(&ui.ctx);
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

    let visuals: Vec<Visual> = gathered.iter().map(|g| visual(world, &mut ui, g)).collect();
    let (nodes, roots) = tree(gathered, &visuals);
    let mut rects = layout_in(&nodes, &roots, area);
    let clips = scroll_and_clip(world, gathered, &nodes, &roots, &mut rects);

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
        let focusable = (enabled_button && button.is_some_and(|b| b.focusable))
            || world.has::<UiTextInput>(g.entity);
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
        });
    }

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
    world.insert_resource(ui);
    drawn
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

fn intersect(a: Rect, b: Rect) -> Rect {
    let min = a.min.max(b.min);
    let max = a.max().min(b.max());
    Rect::new(min, (max - min).max(Vec2::ZERO))
}

/// 스크롤 영역의 자식을 내린 만큼 옮기고 (범위 안으로 맞춰 컴포넌트에 되씀), 노드마다 잘라 그릴 사각형을 돌려준다.
fn scroll_and_clip(
    world: &mut World,
    gathered: &[Gathered],
    nodes: &[LayoutNode],
    roots: &[usize],
    rects: &mut [Rect],
) -> Vec<Option<Rect>> {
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
            inner = Some(clip.map_or(view, |c| intersect(c, view)));
        }
        stack.extend(nodes[i].children.iter().map(|&c| (c, inner)));
    }
    clips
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
    if let (Some((texture, _)), Some(image)) = (visual.image, world.get::<UiImage>(g.entity)) {
        let mut tint = image.tint;
        tint.a *= fade;
        painter.image(
            texture,
            erect(content),
            egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            c32(tint),
        );
    }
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

fn visual(world: &mut World, ui: &mut GameUi, g: &Gathered) -> Visual {
    let galley = g.text.as_ref().map(|(filled, t)| {
        ui.ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                filled.clone(),
                FontId::proportional(t.size.max(1.0)),
                Color32::WHITE,
            )
        })
    });
    let image = world
        .get::<UiImage>(g.entity)
        .and_then(|i| i.image.clone())
        .and_then(|reference| image_texture(world, ui, &reference));
    Visual {
        galley,
        text_align: g.text.as_ref().map_or(UiAlign::Start, |(_, t)| t.align),
        image,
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
                content: text.max(image).max(progress),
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
