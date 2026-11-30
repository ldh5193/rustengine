//! 배치: 노드 트리 → 화면 사각형. 엔진·egui와 무관한 순수 계산이라 단위 테스트로 확인한다.
//!
//! ```text
//! measure(노드, 부모 내용 크기)   아래에서 위로: 고정(Px)·비율(Percent)·내용(Auto = 글자/이미지/자식 합)
//! arrange(노드, 사각형)          위에서 아래로: Column/Row는 차례로 쌓고 남는 공간을 grow 비율로 나눔,
//!                                Overlay(와 화면의 루트)는 anchor·pivot·offset으로 놓는다 (UMG Canvas 슬롯)
//! ```
//!
//! flexbox의 작은 부분집합이다 (줄바꿈·shrink·min/max 없음). 같은 입력이면 같은 결과 (부동소수 순서 고정).

use glam::Vec2;

use crate::{UiAlign, UiLayout, UiNode, UiSize};

/// 화면 사각형 (왼쪽 위 기준, 픽셀).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// 왼쪽 위.
    pub min: Vec2,
    /// 크기.
    pub size: Vec2,
}

impl Rect {
    /// 사각형.
    #[must_use]
    pub fn new(min: Vec2, size: Vec2) -> Self {
        Self { min, size }
    }

    /// 오른쪽 아래.
    #[must_use]
    pub fn max(&self) -> Vec2 {
        self.min + self.size
    }

    /// 가운데.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        self.min + self.size * 0.5
    }

    /// 점이 안에 있는지 (오른쪽·아래 경계는 밖).
    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.y >= self.min.y && p.x < self.max().x && p.y < self.max().y
    }
}

/// 배치 입력 노드 하나.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    /// 배치 속성.
    pub style: UiNode,
    /// 글자·이미지 같은 자기 내용의 크기 (없으면 0).
    pub content: Vec2,
    /// 자식 (그리는 순서 = 쌓는 순서). 보이지 않는 자식은 넣지 않는다.
    pub children: Vec<usize>,
}

/// 노드마다 사각형을 계산한다. `roots`는 화면(`screen` 크기)에 Overlay 규칙으로 놓인다.
#[must_use]
pub fn layout(nodes: &[LayoutNode], roots: &[usize], screen: Vec2) -> Vec<Rect> {
    layout_in(nodes, roots, Rect::new(Vec2::ZERO, screen))
}

/// [`layout`]과 같지만 루트를 화면 일부(`area`, 예: 에디터 뷰포트)에 놓는다.
#[must_use]
pub fn layout_in(nodes: &[LayoutNode], roots: &[usize], area: Rect) -> Vec<Rect> {
    let mut rects = vec![Rect::default(); nodes.len()];
    for &root in roots {
        let size = measure(nodes, root, area.size);
        let rect = place_overlay(&nodes[root].style, size, area);
        arrange(nodes, root, rect, &mut rects);
    }
    rects
}

fn axis(size: UiSize, parent: f32) -> Option<f32> {
    match size {
        UiSize::Auto => None,
        UiSize::Px(v) => Some(v.max(0.0)),
        UiSize::Percent(p) => Some((parent * p / 100.0).max(0.0)),
    }
}

fn padding(style: &UiNode) -> Vec2 {
    Vec2::new(
        style.padding.left + style.padding.right,
        style.padding.top + style.padding.bottom,
    )
}

/// 원하는 바깥 크기. `parent`는 부모의 내용 크기 (Percent 기준).
fn measure(nodes: &[LayoutNode], index: usize, parent: Vec2) -> Vec2 {
    let node = &nodes[index];
    let style = &node.style;
    let fixed_w = axis(style.width, parent.x);
    let fixed_h = axis(style.height, parent.y);
    // 자식의 Percent 기준: 내 크기를 알면 내 내용 크기, 모르면 부모 것 (근사)
    let inner_parent = Vec2::new(
        fixed_w.map_or(parent.x, |w| w - padding(style).x),
        fixed_h.map_or(parent.y, |h| h - padding(style).y),
    );
    let need = |fixed: Option<f32>| fixed.is_none();
    let children = if need(fixed_w) || need(fixed_h) {
        children_extent(nodes, node, inner_parent)
    } else {
        Vec2::ZERO
    };
    let auto = node.content.max(children) + padding(style);
    Vec2::new(fixed_w.unwrap_or(auto.x), fixed_h.unwrap_or(auto.y))
}

/// 자식을 쌓은 크기 (padding 제외).
fn children_extent(nodes: &[LayoutNode], node: &LayoutNode, inner: Vec2) -> Vec2 {
    let gaps = gap_total(node.style.gap, node.children.len());
    let mut out = Vec2::ZERO;
    for &child in &node.children {
        let size = measure(nodes, child, inner);
        match node.style.layout {
            UiLayout::Column => out = Vec2::new(out.x.max(size.x), out.y + size.y),
            UiLayout::Row => out = Vec2::new(out.x + size.x, out.y.max(size.y)),
            UiLayout::Overlay => out = out.max(size),
        }
    }
    match node.style.layout {
        UiLayout::Column => out.y += gaps,
        UiLayout::Row => out.x += gaps,
        UiLayout::Overlay => {}
    }
    out
}

/// 자식 `n`개 사이 간격의 합.
fn gap_total(gap: f32, n: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "자식 수는 작다")]
    let between = n.saturating_sub(1) as f32;
    gap * between
}

/// Overlay(또는 화면)에 놓기: `부모 + anchor × 부모 크기 - pivot × 내 크기 + offset`.
fn place_overlay(style: &UiNode, size: Vec2, parent: Rect) -> Rect {
    let min = parent.min + style.anchor * parent.size - style.pivot * size + style.offset;
    Rect::new(min, size)
}

fn arrange(nodes: &[LayoutNode], index: usize, rect: Rect, rects: &mut [Rect]) {
    rects[index] = rect;
    let node = &nodes[index];
    let style = &node.style;
    let content = Rect::new(
        rect.min + Vec2::new(style.padding.left, style.padding.top),
        (rect.size - padding(style)).max(Vec2::ZERO),
    );
    let sizes: Vec<Vec2> = node
        .children
        .iter()
        .map(|&c| measure(nodes, c, content.size))
        .collect();
    let main_axis = match style.layout {
        UiLayout::Overlay => {
            for (&child, &size) in node.children.iter().zip(&sizes) {
                let placed = place_overlay(&nodes[child].style, size, content);
                arrange(nodes, child, placed, rects);
            }
            return;
        }
        UiLayout::Column => 1,
        UiLayout::Row => 0,
    };
    let cross_axis = 1 - main_axis;
    let gaps = gap_total(style.gap, node.children.len());
    let used: f32 = sizes.iter().map(|s| s[main_axis]).sum::<f32>() + gaps;
    let free = content.size[main_axis] - used;
    let grow_total: f32 = node
        .children
        .iter()
        .map(|&c| nodes[c].style.grow.max(0.0))
        .sum();
    // 남는 공간: grow가 있으면 비율로 나누고, 없으면 justify로 시작 위치를 민다
    let mut cursor = if grow_total > 0.0 || free <= 0.0 {
        0.0
    } else {
        match style.justify {
            UiAlign::Start | UiAlign::Stretch => 0.0,
            UiAlign::Center => free * 0.5,
            UiAlign::End => free,
        }
    };
    for (&child, &size) in node.children.iter().zip(&sizes) {
        let child_style = &nodes[child].style;
        let mut size = size;
        if grow_total > 0.0 && free > 0.0 {
            size[main_axis] += free * child_style.grow.max(0.0) / grow_total;
        }
        let cross_free = content.size[cross_axis] - size[cross_axis];
        let cross_auto = match cross_axis {
            0 => child_style.width == UiSize::Auto,
            _ => child_style.height == UiSize::Auto,
        };
        let cross = match style.align {
            UiAlign::Start => 0.0,
            UiAlign::Center => cross_free * 0.5,
            UiAlign::End => cross_free,
            UiAlign::Stretch => {
                if cross_auto {
                    size[cross_axis] = content.size[cross_axis];
                }
                0.0
            }
        };
        let mut min = content.min;
        min[main_axis] += cursor;
        min[cross_axis] += cross;
        arrange(nodes, child, Rect::new(min, size), rects);
        cursor += size[main_axis] + style.gap;
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::{LayoutNode, Rect, layout};
    use crate::{UiAlign, UiEdges, UiLayout, UiNode, UiSize};

    fn node(style: UiNode, content: Vec2, children: Vec<usize>) -> LayoutNode {
        LayoutNode {
            style,
            content,
            children,
        }
    }

    fn leaf(w: f32, h: f32) -> LayoutNode {
        node(UiNode::default(), Vec2::new(w, h), vec![])
    }

    const SCREEN: Vec2 = Vec2::new(800.0, 600.0);

    #[test]
    fn column_stacks_with_gap_and_padding() {
        let root = UiNode {
            gap: 4.0,
            padding: UiEdges::all(10.0),
            offset: Vec2::new(12.0, 12.0),
            ..UiNode::default()
        };
        let nodes = vec![
            node(root, Vec2::ZERO, vec![1, 2]),
            leaf(50.0, 20.0),
            leaf(80.0, 10.0),
        ];
        let r = layout(&nodes, &[0], SCREEN);
        assert_eq!(
            r[0],
            Rect::new(Vec2::new(12.0, 12.0), Vec2::new(100.0, 54.0))
        );
        assert_eq!(
            r[1],
            Rect::new(Vec2::new(22.0, 22.0), Vec2::new(50.0, 20.0))
        );
        assert_eq!(
            r[2],
            Rect::new(Vec2::new(22.0, 46.0), Vec2::new(80.0, 10.0))
        );
    }

    #[test]
    fn row_grow_shares_free_space_and_align_centers() {
        let root = UiNode {
            layout: UiLayout::Row,
            width: UiSize::Px(200.0),
            height: UiSize::Px(40.0),
            align: UiAlign::Center,
            ..UiNode::default()
        };
        let grow = |g: f32| UiNode {
            grow: g,
            ..UiNode::default()
        };
        let nodes = vec![
            node(root, Vec2::ZERO, vec![1, 2, 3]),
            leaf(20.0, 10.0),
            node(grow(1.0), Vec2::new(0.0, 20.0), vec![]),
            node(grow(3.0), Vec2::new(20.0, 40.0), vec![]),
        ];
        let r = layout(&nodes, &[0], SCREEN);
        // 남는 160 = 1:3 → 40, 120
        assert_eq!(r[1], Rect::new(Vec2::new(0.0, 15.0), Vec2::new(20.0, 10.0)));
        assert_eq!(
            r[2],
            Rect::new(Vec2::new(20.0, 10.0), Vec2::new(40.0, 20.0))
        );
        assert_eq!(
            r[3],
            Rect::new(Vec2::new(60.0, 0.0), Vec2::new(140.0, 40.0))
        );
    }

    #[test]
    fn anchors_place_roots_on_screen_corners() {
        let bottom_right = UiNode {
            anchor: Vec2::ONE,
            pivot: Vec2::ONE,
            offset: Vec2::new(-10.0, -10.0),
            ..UiNode::default()
        };
        let centered = UiNode {
            anchor: Vec2::splat(0.5),
            pivot: Vec2::splat(0.5),
            width: UiSize::Percent(50.0),
            ..UiNode::default()
        };
        let nodes = vec![
            node(bottom_right, Vec2::new(100.0, 30.0), vec![]),
            node(centered, Vec2::new(0.0, 60.0), vec![]),
        ];
        let r = layout(&nodes, &[0, 1], SCREEN);
        assert_eq!(
            r[0],
            Rect::new(Vec2::new(690.0, 560.0), Vec2::new(100.0, 30.0))
        );
        assert_eq!(
            r[1],
            Rect::new(Vec2::new(200.0, 270.0), Vec2::new(400.0, 60.0))
        );
    }

    #[test]
    fn stretch_fills_cross_axis_but_keeps_fixed_size() {
        let root = UiNode {
            width: UiSize::Px(120.0),
            align: UiAlign::Stretch,
            justify: UiAlign::End,
            height: UiSize::Px(100.0),
            ..UiNode::default()
        };
        let fixed = UiNode {
            width: UiSize::Px(30.0),
            ..UiNode::default()
        };
        let nodes = vec![
            node(root, Vec2::ZERO, vec![1, 2]),
            leaf(10.0, 20.0),
            node(fixed, Vec2::new(0.0, 20.0), vec![]),
        ];
        let r = layout(&nodes, &[0], SCREEN);
        // justify End: 남는 60을 앞에 둔다
        assert_eq!(
            r[1],
            Rect::new(Vec2::new(0.0, 60.0), Vec2::new(120.0, 20.0))
        );
        assert_eq!(r[2], Rect::new(Vec2::new(0.0, 80.0), Vec2::new(30.0, 20.0)));
    }

    #[test]
    fn overlay_children_use_parent_content_box() {
        let root = UiNode {
            layout: UiLayout::Overlay,
            width: UiSize::Px(100.0),
            height: UiSize::Px(50.0),
            padding: UiEdges::all(5.0),
            ..UiNode::default()
        };
        let child = UiNode {
            anchor: Vec2::new(1.0, 0.5),
            pivot: Vec2::new(1.0, 0.5),
            ..UiNode::default()
        };
        let nodes = vec![
            node(root, Vec2::ZERO, vec![1]),
            node(child, Vec2::new(20.0, 10.0), vec![]),
        ];
        let r = layout(&nodes, &[0], SCREEN);
        assert_eq!(
            r[1],
            Rect::new(Vec2::new(75.0, 20.0), Vec2::new(20.0, 10.0))
        );
    }
}
