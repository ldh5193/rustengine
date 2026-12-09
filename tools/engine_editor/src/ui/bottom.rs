//! 아래 패널: 에셋 브라우저와 로그 탭.

use engine_ecs::World;
use engine_ui::egui;

use super::PanelCx;
use crate::{BottomTab, assets_panel};

/// 탭 줄과 고른 탭의 내용을 그린다.
pub(super) fn show(ui: &mut egui::Ui, world: &mut World, cx: &mut PanelCx<'_>) {
    let state = &mut *cx.state;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Assets, "에셋");
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Log, "로그");
    });
    ui.separator();
    match state.bottom_tab {
        BottomTab::Assets => assets_panel::show(ui, world, state, cx.actions),
        BottomTab::Log => {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &state.log {
                        ui.monospace(line);
                    }
                });
        }
    }
}
