//! 아래 패널: 에셋 브라우저, 로그, 문제 목록, 실행 중 보기 탭.

use engine_ecs::World;
use engine_ui::egui;

use super::PanelCx;
use crate::actions::Action;
use crate::{BottomTab, EditorState, assets_panel};

/// 탭 줄과 고른 탭의 내용을 그린다.
pub(super) fn show(ui: &mut egui::Ui, world: &mut World, cx: &mut PanelCx<'_>) {
    let state = &mut *cx.state;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Assets, "에셋");
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Log, "로그");
        let problems = world
            .resource::<crate::problems::Problems>()
            .map_or(0, |p| p.list.len());
        let label = if problems == 0 {
            "문제".to_owned()
        } else {
            format!("문제 ({problems})")
        };
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Problems, label);
        ui.selectable_value(&mut state.bottom_tab, BottomTab::Live, "실행 중");
    });
    ui.separator();
    match state.bottom_tab {
        BottomTab::Assets => assets_panel::show(ui, world, state, cx.actions),
        BottomTab::Log => log_tab(ui, state, cx.actions),
        BottomTab::Problems => super::tabs::problems_tab(ui, world, cx.actions),
        BottomTab::Live => super::tabs::live_tab(ui, world, cx.actions),
    }
}

/// `[빌드] 경로:줄:칸: …` 꼴 줄에서 파일과 줄 번호를 뽑는다.
fn source_location(line: &str) -> Option<(std::path::PathBuf, usize)> {
    let rest = line.strip_prefix("[빌드] ")?;
    let (file, rest) = rest.split_once(".rs:")?;
    let number = rest.split(':').next()?.parse().ok()?;
    Some((format!("{file}.rs").into(), number))
}

/// 로그 탭: 검색·지우기, 줄 목록(빌드 오류는 눌러서 코드로), 명령 입력줄.
fn log_tab(ui: &mut egui::Ui, state: &mut EditorState, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.log_filter)
                .hint_text("검색")
                .desired_width(160.0),
        );
        if ui.button("지우기").clicked() {
            actions.push(Action::ClearLog);
        }
        let console = ui.add(
            egui::TextEdit::singleline(&mut state.console)
                .hint_text(
                    "명령 (예: world.query {\"with\": [\"Player\"]}) — Play 중에는 게임에서 실행",
                )
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY),
        );
        if console.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            actions.push(Action::Console(std::mem::take(&mut state.console)));
            console.request_focus();
        }
    });
    let filter = state.log_filter.to_lowercase();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &state.log {
                if !filter.is_empty() && !line.to_lowercase().contains(&filter) {
                    continue;
                }
                match source_location(line) {
                    Some((file, number)) => {
                        if ui.link(egui::RichText::new(line).monospace()).clicked() {
                            actions.push(Action::OpenCode(file, Some(number)));
                        }
                    }
                    None => {
                        ui.monospace(line);
                    }
                }
            }
        });
}
