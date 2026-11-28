//! 리플렉션 정보로 편집 칸을 자동으로 만든다 (UE Details 패널이 `UPROPERTY`로 칸을 만드는 것과 같다).
//!
//! 값은 `entity.get`이 준 JSON이고, 바뀐 칸은 (필드 경로, 새 값)으로 모아 `component.set`으로 보낸다.

use engine_command::{Json, json};
use engine_reflect::{TypeInfo, TypeKind};
use engine_ui::egui;
use glam::{DQuat, EulerRot};

/// 편집 중인 글 칸 하나의 버퍼. 칸 값은 매 프레임 `entity.get`에서 다시 오므로, 포커스가 있는 동안은
/// 친 글을 여기에 두었다가 Enter·포커스 잃음에 한 번 보낸다 (Esc는 취소).
#[derive(Debug, Default)]
pub(crate) struct TextBuffer {
    /// 편집 중인 칸 (엔티티/컴포넌트/필드 경로). 없으면 편집 중 아님.
    key: Option<String>,
    text: String,
}

impl TextBuffer {
    /// 이번 프레임 칸에 보여 줄 글: 그 칸이 포커스를 가진 채 편집 중이면 버퍼, 아니면 현재 값.
    pub(crate) fn shown(&self, key: &str, current: &str, focused: bool) -> String {
        if focused && self.key.as_deref() == Some(key) {
            self.text.clone()
        } else {
            current.to_owned()
        }
    }

    /// 칸을 그린 뒤. 포커스 중이면 글을 담아 두고, 이번 프레임에 포커스를 잃었으면(`lost`: Enter·다른 곳 누름)
    /// 바뀐 글을 돌려준다. `cancel`(Esc)이면 버린다. 그 밖에 남은 버퍼(칸이 안 보이는 사이 포커스가 사라짐)는 버린다.
    pub(crate) fn update(
        &mut self,
        key: &str,
        current: &str,
        text: String,
        focused: bool,
        lost: bool,
        cancel: bool,
    ) -> Option<String> {
        if focused {
            self.key = Some(key.to_owned());
            self.text = text;
            return None;
        }
        if self.key.as_deref() != Some(key) {
            return None;
        }
        self.key = None;
        self.text.clear();
        (lost && !cancel && text != current).then_some(text)
    }
}

/// 편집 칸이 모으는 결과 (경로, 새 값)와 글 칸 버퍼.
pub(crate) struct Edits<'a> {
    /// 바뀐 칸.
    pub list: Vec<(String, Json)>,
    text: &'a mut TextBuffer,
    /// 글 칸 키 앞부분 (엔티티/컴포넌트).
    scope: String,
}

impl<'a> Edits<'a> {
    /// `scope`(엔티티/컴포넌트) 안의 편집을 모은다.
    pub(crate) fn new(text: &'a mut TextBuffer, scope: String) -> Self {
        Self {
            list: Vec::new(),
            text,
            scope,
        }
    }

    fn push(&mut self, edit: (String, Json)) {
        self.list.push(edit);
    }
}

fn join(path: &str, field: &str) -> String {
    if path.is_empty() {
        field.to_owned()
    } else {
        format!("{path}.{field}")
    }
}

/// 값 하나의 편집 칸. 바뀌면 `edits`에 (경로, 새 값)을 넣는다.
pub(crate) fn edit(
    ui: &mut egui::Ui,
    value: &Json,
    info: &TypeInfo,
    path: String,
    edits: &mut Edits<'_>,
) {
    match (&info.kind, info.name) {
        (TypeKind::Struct(_), "Color") => color(ui, value, path, edits),
        (TypeKind::Struct(_), "Quat") => rotation(ui, value, path, edits),
        (TypeKind::Struct(fields), "Vec2" | "Vec3" | "Vec4" | "DVec2" | "DVec3") => {
            ui.horizontal(|ui| {
                for field in *fields {
                    ui.label(field.name);
                    number(
                        ui,
                        &value[field.name],
                        &(field.type_info)(),
                        join(&path, field.name),
                        edits,
                    );
                }
            });
        }
        (TypeKind::Struct(fields), _) => edit_struct(ui, value, fields, &path, edits),
        (TypeKind::TupleStruct(fields), _) if fields.len() == 1 => {
            edit(ui, value, &(fields[0].type_info)(), join(&path, "0"), edits);
        }
        (TypeKind::Enum(variants), _)
            if variants
                .iter()
                .all(|v| matches!(v.kind, engine_reflect::VariantKind::Unit)) =>
        {
            let current = value.as_str().unwrap_or_default().to_owned();
            egui::ComboBox::from_id_salt(&path)
                .selected_text(&current)
                .show_ui(ui, |ui| {
                    for variant in *variants {
                        if ui
                            .selectable_label(current == variant.name, variant.name)
                            .clicked()
                            && current != variant.name
                        {
                            edits.push((path.clone(), json!(variant.name)));
                        }
                    }
                });
        }
        (TypeKind::Option(inner), _) => {
            if value.is_null() {
                ui.weak("없음");
            } else {
                edit(ui, value, &inner(), path, edits);
            }
        }
        (TypeKind::List(item), _) => {
            let items = value.as_array().cloned().unwrap_or_default();
            ui.vertical(|ui| {
                ui.weak(format!("{}개", items.len()));
                let item = item();
                for (i, v) in items.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.weak(format!("[{i}]"));
                        edit(ui, v, &item, join(&path, &i.to_string()), edits);
                    });
                }
            });
        }
        (TypeKind::Primitive, "bool") => {
            let mut on = value.as_bool().unwrap_or(false);
            if ui.checkbox(&mut on, "").changed() {
                edits.push((path, json!(on)));
            }
        }
        (TypeKind::Primitive, "String") => {
            let current = value.as_str().unwrap_or_default();
            let key = format!("{}/{path}", edits.scope);
            let id = ui.make_persistent_id(&key);
            let had_focus = ui.memory(|m| m.has_focus(id));
            let mut text = edits.text.shown(&key, current, had_focus);
            let response = ui.add(egui::TextEdit::singleline(&mut text).id(id));
            let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let lost = response.lost_focus();
            if let Some(text) =
                edits
                    .text
                    .update(&key, current, text, response.has_focus(), lost, cancel)
            {
                edits.push((path, json!(text)));
            }
        }
        (TypeKind::Primitive, _) => number(ui, value, info, path, edits),
        _ => {
            ui.monospace(value.to_string());
        }
    }
}

/// 구조체: 필드마다 한 줄 (이름 + 편집 칸). 필드 문서 주석은 이름에 마우스를 올리면 보인다.
fn edit_struct(
    ui: &mut egui::Ui,
    value: &Json,
    fields: &[engine_reflect::FieldInfo],
    path: &str,
    edits: &mut Edits<'_>,
) {
    egui::Grid::new(path)
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for field in fields {
                let label = ui.label(field.name);
                if !field.docs.is_empty() {
                    label.on_hover_text(field.docs);
                }
                let child = (field.type_info)();
                let child_path = join(path, field.name);
                if matches!(child.kind, TypeKind::Struct(_)) && !is_inline(&child) {
                    ui.vertical(|ui| edit(ui, &value[field.name], &child, child_path, edits));
                } else {
                    edit(ui, &value[field.name], &child, child_path, edits);
                }
                ui.end_row();
            }
        });
}

fn is_inline(info: &TypeInfo) -> bool {
    matches!(
        info.name,
        "Color" | "Quat" | "Vec2" | "Vec3" | "Vec4" | "DVec2" | "DVec3"
    )
}

fn number(ui: &mut egui::Ui, value: &Json, info: &TypeInfo, path: String, edits: &mut Edits<'_>) {
    let float = matches!(info.name, "f32" | "f64");
    if float {
        let mut v = value.as_f64().unwrap_or(0.0);
        let speed = if path.contains("translation") {
            1.0
        } else {
            0.1
        };
        if ui
            .add(egui::DragValue::new(&mut v).speed(speed).max_decimals(3))
            .changed()
        {
            edits.push((path, json!(v)));
        }
    } else {
        let mut v = value.as_i64().unwrap_or(0);
        let range = if info.name.starts_with('u') {
            0..=i64::MAX
        } else {
            i64::MIN..=i64::MAX
        };
        if ui.add(egui::DragValue::new(&mut v).range(range)).changed() {
            edits.push((path, json!(v)));
        }
    }
}

/// 색 선택 버튼 (선형 RGBA).
fn color(ui: &mut egui::Ui, value: &Json, path: String, edits: &mut Edits<'_>) {
    #[expect(clippy::cast_possible_truncation, reason = "색 성분 0..1")]
    let get = |k: &str| value[k].as_f64().unwrap_or(1.0) as f32;
    let mut rgba = [get("r"), get("g"), get("b"), get("a")];
    ui.horizontal(|ui| {
        // 버튼에는 사본을 준다: egui는 알파를 곱했다 되돌리므로 a=0이면 rgb가 0으로 지워진다.
        let mut picked = rgba;
        let mut changed = false;
        if ui
            .color_edit_button_rgba_unmultiplied(&mut picked)
            .changed()
        {
            rgba = picked;
            changed = true;
        }
        for (label, value) in ["r", "g", "b", "a"].iter().zip(rgba.iter_mut()) {
            ui.label(*label);
            changed |= ui
                .add(
                    egui::DragValue::new(value)
                        .speed(0.01)
                        .range(0.0..=1.0)
                        .max_decimals(2),
                )
                .changed();
        }
        if changed {
            edits.push((
                path,
                json!({ "r": rgba[0], "g": rgba[1], "b": rgba[2], "a": rgba[3] }),
            ));
        }
    });
}

/// 쿼터니언 `[x, y, z, w]` → 축별 각도 `[x°, y°, z°]`. 순서는 YXZ (Y 먼저 → X → Z): 2D 회전(z축만)은 `[0, 0, 각]`.
pub(crate) fn quat_to_degrees(q: [f64; 4]) -> [f64; 3] {
    let q = DQuat::from_xyzw(q[0], q[1], q[2], q[3]);
    let q = if q.length_squared() > 0.0 {
        q.normalize()
    } else {
        DQuat::IDENTITY
    };
    let (y, x, z) = q.to_euler(EulerRot::YXZ);
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

/// 축별 각도 `[x°, y°, z°]` → 쿼터니언 `[x, y, z, w]` ([`quat_to_degrees`]의 반대).
pub(crate) fn degrees_to_quat(d: [f64; 3]) -> [f64; 4] {
    let q = DQuat::from_euler(
        EulerRot::YXZ,
        d[1].to_radians(),
        d[0].to_radians(),
        d[2].to_radians(),
    );
    [q.x, q.y, q.z, q.w]
}

/// 회전은 쿼터니언 대신 축별 각도(도) 셋으로 보여 준다 (UE의 Rotator 표시처럼). 한 칸을 바꿔도 나머지 축은 그대로.
fn rotation(ui: &mut egui::Ui, value: &Json, path: String, edits: &mut Edits<'_>) {
    let get = |k: &str, default: f64| value[k].as_f64().unwrap_or(default);
    let mut degrees = quat_to_degrees([get("x", 0.0), get("y", 0.0), get("z", 0.0), get("w", 1.0)]);
    ui.horizontal(|ui| {
        let mut changed = false;
        for (label, v) in ["x°", "y°", "z°"].iter().zip(degrees.iter_mut()) {
            ui.label(*label);
            changed |= ui
                .add(egui::DragValue::new(v).speed(1.0).max_decimals(1))
                .changed();
        }
        if changed {
            let [x, y, z, w] = degrees_to_quat(degrees);
            edits.push((path, json!({ "x": x, "y": y, "z": z, "w": w })));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn rotation_round_trip_keeps_all_axes() {
        for d in [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 90.0],
            [30.0, 45.0, 60.0],
            [-20.0, 170.0, -35.0],
        ] {
            let back = quat_to_degrees(degrees_to_quat(d));
            assert!(close(back, d), "{d:?} → {back:?}");
        }
        // 2D 회전 (z축만): 예전 표시와 같은 각도
        let half = 40f64.to_radians() / 2.0;
        assert!(close(
            quat_to_degrees([0.0, 0.0, half.sin(), half.cos()]),
            [0.0, 0.0, 40.0]
        ));
        // z만 바꿔도 x·y 회전이 지워지지 않는다
        let mut d = quat_to_degrees(degrees_to_quat([10.0, 20.0, 30.0]));
        d[2] = 50.0;
        assert!(close(
            quat_to_degrees(degrees_to_quat(d)),
            [10.0, 20.0, 50.0]
        ));
    }

    #[test]
    fn text_buffer_keeps_typing_until_focus_is_lost() {
        let mut buffer = TextBuffer::default();
        let key = "3v0/Name/0";
        // 첫 프레임: 포커스를 얻고 한 글자
        let shown = buffer.shown(key, "Ghost", false);
        assert_eq!(shown, "Ghost");
        assert_eq!(
            buffer.update(key, "Ghost", "Ghosts".to_owned(), true, false, false),
            None
        );
        // 다음 프레임: 값은 여전히 "Ghost"지만 친 글이 보인다
        let shown = buffer.shown(key, "Ghost", true);
        assert_eq!(shown, "Ghosts");
        assert_eq!(
            buffer.update(key, "Ghost", format!("{shown}!"), true, false, false),
            None
        );
        // 다른 칸은 영향 없음
        assert_eq!(buffer.shown("3v0/Name/1", "x", false), "x");
        // Enter (포커스 잃음) → 한 번 보낸다
        let shown = buffer.shown(key, "Ghost", true);
        assert_eq!(
            buffer.update(key, "Ghost", shown, false, true, false),
            Some("Ghosts!".to_owned())
        );
        assert_eq!(buffer.shown(key, "Ghosts!", true), "Ghosts!", "버퍼 비움");
        // Esc → 취소
        buffer.update(key, "a", "ab".to_owned(), true, false, false);
        assert_eq!(
            buffer.update(key, "a", "ab".to_owned(), false, true, true),
            None
        );
        // 바뀌지 않았으면 보내지 않음
        buffer.update(key, "a", "a".to_owned(), true, false, false);
        assert_eq!(
            buffer.update(key, "a", "a".to_owned(), false, true, false),
            None
        );
    }
}
