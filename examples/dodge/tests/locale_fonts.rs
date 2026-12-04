//! 다국어 문자열 표와 UI 글꼴 에셋: 로캘을 바꾸면 `{@키}` 글자가 바뀌고, 글꼴 에셋이 글자 폭을 바꾼다.

use engine::prelude::*;
use engine_test::TestApp;

fn write(root: &std::path::Path, path: &str, bytes: &[u8]) {
    let file = root.join(path);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let written = std::fs::write(&file, bytes);
    assert!(written.is_ok(), "{}: {written:?}", file.display());
}

fn app() -> TestApp {
    let root = std::env::temp_dir().join(format!("rustengine-locale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    write(
        &root,
        "strings/ko.strings.ron",
        "(locale: \"ko\", name: \"한국어\", strings: {\"start\": \"시작\", \"hp\": \"체력 {Hero:Hero.hp}\"})".as_bytes(),
    );
    write(
        &root,
        "strings/en.strings.ron",
        "(locale: \"en\", name: \"English\", strings: {\"start\": \"Start\"})".as_bytes(),
    );
    let mono = egui::FontDefinitions::default()
        .font_data
        .get("Hack")
        .map_or_else(Vec::new, |d| (*d.font).as_ref().to_vec());
    write(&root, "fonts/mono.ttf", &mono);
    let mut app = TestApp::with_args(
        AppArgs {
            assets: root,
            ..AppArgs::default()
        },
        |app| {
            app.register_component::<Hero>()
                .insert_resource(Localization::with_locale("ko"));
        },
    );
    app.world().spawn((Name::new("Hero"), Hero { hp: 7 }));
    app
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Hero {
    hp: u32,
}

fn text(app: &mut TestApp, name: &str) -> (String, f64) {
    let tree = app.command("ui.tree", json!({})).unwrap_or_default();
    let node = tree["nodes"]
        .as_array()
        .and_then(|n| n.iter().find(|n| n["key"] == name))
        .cloned()
        .unwrap_or_default();
    (
        node["text"].as_str().unwrap_or_default().to_owned(),
        node["rect"][2].as_f64().unwrap_or_default(),
    )
}

#[test]
fn locale_switch_changes_translated_text_and_reports_missing_keys() {
    let mut app = app();
    for (name, template) in [("start", "{@start}"), ("hp", "{@hp}"), ("gone", "{@nope}")] {
        app.world().spawn((
            Name::new(name),
            UiNode::default(),
            UiText {
                text: template.to_owned(),
                ..UiText::default()
            },
        ));
    }
    app.step(2);
    assert_eq!(text(&mut app, "start").0, "시작");
    assert_eq!(
        text(&mut app, "hp").0,
        "체력 7",
        "번역문 안의 바인딩도 채운다"
    );
    assert_eq!(text(&mut app, "gone").0, "{?@nope}");
    assert!(
        app.command("locale.set", json!({ "locale": "English" }))
            .is_ok()
    );
    app.step(1);
    assert_eq!(text(&mut app, "start").0, "Start");
    assert_eq!(text(&mut app, "hp").0, "{?@hp}", "영어 표에는 없다");
    let status = app.command("locale.status", json!({})).unwrap_or_default();
    let missing: Vec<(String, String)> =
        status["missing"].as_array().map_or_else(Vec::new, |list| {
            list.iter()
                .map(|m| {
                    (
                        m["locale"].as_str().unwrap_or_default().to_owned(),
                        m["key"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        });
    assert!(
        missing.contains(&("en".into(), "hp".into()))
            && missing.contains(&("ko".into(), "nope".into())),
        "{status}"
    );
    assert!(
        app.command("locale.set", json!({ "locale": "fr" }))
            .is_err()
    );
}

#[test]
fn font_asset_changes_glyph_widths() {
    let mut app = app();
    for (name, font) in [
        ("plain", None),
        ("mono", Some(AssetRef::path("fonts/mono.ttf"))),
    ] {
        app.world().spawn((
            Name::new(name),
            UiNode::default(),
            UiText {
                text: "iiiiiiii".to_owned(),
                font,
                ..UiText::default()
            },
        ));
    }
    app.step(3);
    let (plain, mono) = (text(&mut app, "plain").1, text(&mut app, "mono").1);
    assert!(
        mono > plain * 1.5,
        "고정폭 글꼴은 i가 넓다: 기본 {plain}, 글꼴 {mono}"
    );
}
