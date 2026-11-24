//! 리플렉션 정보로 편집 칸을 자동으로 만든다 (UE Details 패널이 `UPROPERTY`로 칸을 만드는 것과 같다).
//!
//! 값은 `entity.get`이 준 JSON이고, 바뀐 칸은 (필드 경로, 새 값)으로 모아 `component.set`으로 보낸다.

use engine_command::{Json, json};
use engine_reflect::{TypeInfo, TypeKind};
use engine_ui::egui;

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
    edits: &mut Vec<(String, Json)>,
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
            let mut text = value.as_str().unwrap_or_default().to_owned();
            if ui.text_edit_singleline(&mut text).lost_focus()
                && text != value.as_str().unwrap_or_default()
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
    edits: &mut Vec<(String, Json)>,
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

fn number(
    ui: &mut egui::Ui,
    value: &Json,
    info: &TypeInfo,
    path: String,
    edits: &mut Vec<(String, Json)>,
) {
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
fn color(ui: &mut egui::Ui, value: &Json, path: String, edits: &mut Vec<(String, Json)>) {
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

/// 회전은 쿼터니언 대신 z축 각도(도)로 보여 준다 (UE의 Rotator 표시처럼).
fn rotation(ui: &mut egui::Ui, value: &Json, path: String, edits: &mut Vec<(String, Json)>) {
    let z = value["z"].as_f64().unwrap_or(0.0);
    let w = value["w"].as_f64().unwrap_or(1.0);
    let mut degrees = (2.0 * z.atan2(w)).to_degrees();
    ui.horizontal(|ui| {
        ui.label("z°");
        if ui
            .add(
                egui::DragValue::new(&mut degrees)
                    .speed(1.0)
                    .max_decimals(1),
            )
            .changed()
        {
            let half = degrees.to_radians() / 2.0;
            edits.push((
                path,
                json!({ "x": 0.0, "y": 0.0, "z": half.sin(), "w": half.cos() }),
            ));
        }
    });
}
