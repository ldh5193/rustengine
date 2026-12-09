//! 에디터 글꼴: 시스템 한글 글꼴을 egui에 넣는다.

use engine_ui::egui;

/// 시스템 한글 글꼴을 egui에 더한다.
pub(super) fn install_fonts(ctx: &egui::Context) {
    let Some((path, bytes)) = engine_platform::fonts::system_cjk_font() else {
        tracing::warn!("한글 글꼴을 찾지 못했습니다. 에디터의 한글이 네모로 보일 수 있습니다");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("cjk".to_owned());
    }
    ctx.set_fonts(fonts);
    tracing::debug!(path, "에디터 한글 글꼴");
}
