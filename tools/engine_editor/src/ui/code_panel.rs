//! 코드 편집기 창: 탭, 저장·외부 편집기 버튼, 줄 번호와 구문 강조가 있는 글 편집 칸.

use engine_ecs::World;
use engine_ui::egui;

use crate::actions::Action;
use crate::code::{self, CodeEditor, CodeFile};

/// 코드 편집기 창을 그린다.
pub(super) fn show(ctx: &egui::Context, world: &mut World, actions: &mut Vec<Action>) {
    let Some(mut editor) = world.remove_resource::<CodeEditor>() else {
        return;
    };
    if editor.visible && !editor.files.is_empty() {
        let mut open = true;
        egui::Window::new("코드")
            .id(egui::Id::unique("editor_code"))
            .open(&mut open)
            .default_size([720.0, 520.0])
            .resizable(true)
            .show(ctx, |ui| {
                tabs(ui, &mut editor, actions);
                ui.separator();
                let active = editor.active.min(editor.files.len().saturating_sub(1));
                if let Some(file) = editor.files.get_mut(active) {
                    buttons(ui, file, actions);
                    body(ui, file, actions);
                }
            });
        editor.visible = open;
    }
    world.insert_resource(editor);
}

/// 열린 파일 탭 (가운데 클릭 또는 ×로 닫기).
fn tabs(ui: &mut egui::Ui, editor: &mut CodeEditor, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        for (index, file) in editor.files.iter().enumerate() {
            let name = file.shown.rsplit('/').next().unwrap_or(&file.shown);
            let title = format!("{name}{}", if file.dirty() { " *" } else { "" });
            let tab = ui
                .selectable_label(index == editor.active, title)
                .on_hover_text(&file.shown);
            if tab.clicked() {
                editor.active = index;
            }
            if tab.middle_clicked() || ui.small_button("×").clicked() {
                actions.push(Action::CloseCode(file.path.clone()));
            }
        }
    });
}

/// 저장·외부 편집기 버튼과 문법 오류 줄.
fn buttons(ui: &mut egui::Ui, file: &mut CodeFile, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        if ui
            .add_enabled(file.dirty(), egui::Button::new("저장 (Ctrl+S)"))
            .clicked()
        {
            actions.push(Action::SaveCode(Some(file.path.clone())));
        }
        if ui.button("외부 편집기로 열기").clicked() {
            actions.push(Action::OpenExternal(Some(file.path.clone()), 1));
        }
        ui.weak(&file.shown);
    });
    if let Some((line, message)) = file.error.clone() {
        let text = egui::RichText::new(format!("{line}줄: {message}"))
            .color(egui::Color32::from_rgb(255, 120, 90));
        if ui.link(text).on_hover_text("그 줄로 가기").clicked() {
            file.goto = Some(line);
        }
    }
}

/// 줄 번호 칸과 글 편집 칸.
fn body(ui: &mut egui::Ui, file: &mut CodeFile, actions: &mut Vec<Action>) {
    let language = file.language();
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let id = egui::Id::unique(("editor_code_text", &file.path));
    let save = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
    if save && ui.memory(|m| m.has_focus(id)) {
        actions.push(Action::SaveCode(Some(file.path.clone())));
    }
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let lines = file.text.split('\n').count();
                let numbers = (1..=lines)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(numbers)
                            .font(font.clone())
                            .color(egui::Color32::from_gray(110)),
                    )
                    .selectable(false)
                    .extend(),
                );
                let layout_font = font.clone();
                let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                    let job = code::highlight(text.as_str(), language, &layout_font);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let output = egui::TextEdit::multiline(&mut file.text)
                    .id(id)
                    .code_editor()
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                if let Some(line) = file.goto.take() {
                    go_to_line(ui, &file.text, id, &output, line);
                }
            });
        });
}

/// 커서를 그 줄 맨 앞에 두고 보이게 스크롤한다.
fn go_to_line(
    ui: &egui::Ui,
    text: &str,
    id: egui::Id,
    output: &egui::text_edit::TextEditOutput,
    line: usize,
) {
    let index: usize = text
        .split('\n')
        .take(line.saturating_sub(1))
        .map(|l| l.chars().count() + 1)
        .sum();
    let cursor = egui::text::CCursor::new(index);
    let mut state = output.state.clone();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    state.store(ui.ctx(), id);
    ui.memory_mut(|m| m.request_focus(id));
    let at = output.galley.pos_from_cursor(cursor);
    ui.scroll_to_rect(
        at.translate(output.galley_pos.to_vec2()).expand(40.0),
        Some(egui::Align::Center),
    );
}
