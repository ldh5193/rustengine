//! 스키마로 값을 편집하는 위젯. 게임 컴포넌트도 스키마만 있으면 편집된다 (UE의 디테일 패널이 `UPROPERTY`로 그려지는 것처럼).
//!
//! 모든 위젯은 채워진 값(`&mut Value`)을 고치고 "바뀌었다"를 돌려준다. 바뀐 값을 문서 연산으로 만드는 것은 호출한 쪽이다.

use engine_reflect::Value;
use engine_scene::schema::KindSchema;
use engine_ui::egui;
use glam::{EulerRot, Quat};

use crate::schema::{EditorSchema, int_range};

/// 값 하나를 타입에 맞는 위젯으로 그린다. `id`는 위젯 ID 접두사(엔티티·컴포넌트·경로).
pub fn edit_value(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    type_key: &str,
    value: &mut Value,
    id: &str,
) -> bool {
    edit_depth(ui, schema, type_key, value, id, 0)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::F32(v) => Some(f64::from(*v)),
        Value::F64(v) => Some(*v),
        #[expect(clippy::cast_precision_loss, reason = "UI 표시")]
        Value::Int(v) => Some(*v as f64),
        _ => None,
    }
}

#[expect(clippy::cast_possible_truncation, reason = "f32 필드는 f32로 저장")]
fn set_number(value: &mut Value, n: f64, type_key: &str) {
    *value = match type_key {
        "f32" => Value::F32(n as f32),
        "f64" => Value::F64(n),
        _ => Value::Int(n.round() as i128),
    };
}

fn struct_fields(value: &mut Value) -> Option<&mut Vec<(String, Value)>> {
    match value {
        Value::Struct(fields) => Some(fields),
        Value::Enum { data, .. } => match data.as_mut() {
            Value::Struct(fields) => Some(fields),
            _ => None,
        },
        _ => None,
    }
}

fn field_f(fields: &[(String, Value)], name: &str) -> f64 {
    fields
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| number(v))
        .unwrap_or(0.0)
}

/// `(x: .., y: .., ..)` 벡터를 한 줄 드래그 칸들로.
fn vector(ui: &mut egui::Ui, value: &mut Value, axes: &[&str], speed: f64) -> bool {
    let Some(fields) = struct_fields(value) else {
        return false;
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        for axis in axes {
            let Some((_, v)) = fields.iter_mut().find(|(n, _)| n == axis) else {
                continue;
            };
            let kind = if matches!(v, Value::F64(_)) {
                "f64"
            } else {
                "f32"
            };
            let mut n = number(v).unwrap_or(0.0);
            ui.label(*axis);
            if ui
                .add(egui::DragValue::new(&mut n).speed(speed).max_decimals(4))
                .changed()
            {
                set_number(v, n, kind);
                changed = true;
            }
        }
    });
    changed
}

/// 쿼터니언을 오일러 각(도, YXZ = 요·피치·롤)으로 편집하고 전체 쿼터니언을 다시 만든다.
#[expect(clippy::cast_possible_truncation, reason = "쿼터니언 성분은 f32")]
fn rotation(ui: &mut egui::Ui, value: &mut Value) -> bool {
    let Some(fields) = struct_fields(value) else {
        return false;
    };
    let q = Quat::from_xyzw(
        field_f(fields, "x") as f32,
        field_f(fields, "y") as f32,
        field_f(fields, "z") as f32,
        field_f(fields, "w") as f32,
    )
    .normalize();
    let (y, x, z) = q.to_euler(EulerRot::YXZ);
    let mut degrees = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
    let mut changed = false;
    ui.horizontal(|ui| {
        for (label, d) in ["x°", "y°", "z°"].iter().zip(degrees.iter_mut()) {
            ui.label(*label);
            changed |= ui
                .add(egui::DragValue::new(d).speed(0.5).max_decimals(2))
                .changed();
        }
    });
    if changed {
        let q = Quat::from_euler(
            EulerRot::YXZ,
            degrees[1].to_radians(),
            degrees[0].to_radians(),
            degrees[2].to_radians(),
        );
        *fields = vec![
            ("x".to_owned(), Value::F32(q.x)),
            ("y".to_owned(), Value::F32(q.y)),
            ("z".to_owned(), Value::F32(q.z)),
            ("w".to_owned(), Value::F32(q.w)),
        ];
    }
    changed
}

/// 선형 RGBA 색 (`Color`).
#[expect(clippy::cast_possible_truncation, reason = "색 성분은 f32")]
fn color(ui: &mut egui::Ui, value: &mut Value) -> bool {
    let Some(fields) = struct_fields(value) else {
        return false;
    };
    let mut rgba = egui::Rgba::from_rgba_unmultiplied(
        field_f(fields, "r") as f32,
        field_f(fields, "g") as f32,
        field_f(fields, "b") as f32,
        field_f(fields, "a") as f32,
    );
    let changed = egui::color_picker::color_edit_button_rgba(
        ui,
        &mut rgba,
        egui::color_picker::Alpha::OnlyBlend,
    )
    .changed();
    if changed {
        let [r, g, b, a] = rgba.to_rgba_unmultiplied();
        *fields = vec![
            ("r".to_owned(), Value::F32(r)),
            ("g".to_owned(), Value::F32(g)),
            ("b".to_owned(), Value::F32(b)),
            ("a".to_owned(), Value::F32(a)),
        ];
    }
    changed
}

fn primitive(ui: &mut egui::Ui, type_key: &str, value: &mut Value) -> bool {
    match (type_key, &mut *value) {
        (_, Value::String(s)) => ui
            .add(egui::TextEdit::singleline(s).desired_width(f32::INFINITY))
            .changed(),
        (_, Value::Bool(b)) => ui.checkbox(b, "").changed(),
        _ => {
            let Some(mut n) = number(value) else {
                ui.weak(engine_reflect::ron::to_string(value));
                return false;
            };
            let response = if let Some((lo, hi)) = int_range(type_key) {
                ui.add(
                    egui::DragValue::new(&mut n)
                        .speed(0.2)
                        .range(lo..=hi)
                        .max_decimals(0),
                )
            } else {
                ui.add(egui::DragValue::new(&mut n).speed(0.1).max_decimals(4))
            };
            if response.changed() {
                set_number(value, n, type_key);
                true
            } else {
                false
            }
        }
    }
}

fn labeled(
    ui: &mut egui::Ui,
    name: &str,
    docs: &str,
    body: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let label = ui.label(name);
        if !docs.is_empty() {
            label.on_hover_text(docs);
        }
        changed = body(ui);
    });
    changed
}

/// 한 줄에 들어가는 타입인지 (머리말 없이 이름 옆에 바로 그림).
fn is_inline(schema: &EditorSchema, type_key: &str) -> bool {
    if matches!(
        type_key,
        "Vec2" | "Vec3" | "DVec2" | "DVec3" | "Quat" | "Color"
    ) {
        return true;
    }
    match schema.type_schema(type_key).map(|t| &t.kind) {
        None | Some(KindSchema::Primitive | KindSchema::Unit) => true,
        Some(KindSchema::Enum { variants }) => variants.iter().all(|v| v.shape == "unit"),
        _ => false,
    }
}

#[expect(clippy::too_many_lines, reason = "스키마 모양별 위젯")]
fn edit_depth(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    type_key: &str,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    if depth > 12 {
        ui.weak("…");
        return false;
    }
    match type_key {
        "Vec2" | "DVec2" => return vector(ui, value, &["x", "y"], 0.5),
        "Vec3" | "DVec3" => return vector(ui, value, &["x", "y", "z"], 0.5),
        "Quat" => return rotation(ui, value),
        "Color" => return color(ui, value),
        _ => {}
    }
    let Some(t) = schema.type_schema(type_key) else {
        return primitive(ui, type_key, value);
    };
    match &t.kind {
        KindSchema::Primitive => primitive(ui, type_key, value),
        KindSchema::Unit => false,
        KindSchema::Struct { fields } => {
            let mut changed = false;
            if let Some(values) = struct_fields(value) {
                for field in fields {
                    let Some((_, v)) = values.iter_mut().find(|(n, _)| *n == field.name) else {
                        continue;
                    };
                    let child = format!("{id}.{}", field.name);
                    changed |= field_row(
                        ui,
                        schema,
                        &field.name,
                        &field.docs,
                        &field.type_key,
                        v,
                        &child,
                        depth,
                    );
                }
            }
            changed
        }
        KindSchema::TupleStruct { fields } => {
            if !matches!(value, Value::Tuple(_)) {
                let inner = std::mem::replace(value, Value::Unit);
                *value = Value::Tuple(vec![inner]);
            }
            let Value::Tuple(items) = value else {
                return false;
            };
            let mut changed = false;
            for (i, (field, v)) in fields.iter().zip(items.iter_mut()).enumerate() {
                let child = format!("{id}.{i}");
                if fields.len() == 1 && is_inline(schema, &field.type_key) {
                    changed |= edit_depth(ui, schema, &field.type_key, v, &child, depth + 1);
                } else {
                    changed |= field_row(
                        ui,
                        schema,
                        &i.to_string(),
                        &field.docs,
                        &field.type_key,
                        v,
                        &child,
                        depth,
                    );
                }
            }
            changed
        }
        KindSchema::Option { some } => {
            // 파일에서는 `Some(..)`을 생략해 쓴다 (`image: (uid: .., path: ..)`): Option이 아닌 값 = 있음
            let implicit = !matches!(value, Value::Option(_) | Value::Unit);
            if implicit {
                let inner = std::mem::replace(value, Value::Unit);
                *value = Value::Option(Some(Box::new(inner)));
            }
            let mut on = matches!(value, Value::Option(Some(_)));
            let mut changed = false;
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, "").changed() {
                    *value = if on {
                        Value::Option(Some(Box::new(schema.zero(some))))
                    } else {
                        Value::Option(None)
                    };
                    changed = true;
                }
                if !on {
                    ui.weak("없음");
                }
            });
            if let Value::Option(Some(inner)) = value {
                ui.indent(format!("{id}?"), |ui| {
                    changed |= edit_depth(ui, schema, some, inner, &format!("{id}?"), depth + 1);
                });
            }
            // 원래 생략형이었으면 생략형으로 되돌린다 (파일 모양 유지)
            if implicit && let Value::Option(Some(inner)) = value {
                let inner = std::mem::replace(inner.as_mut(), Value::Unit);
                *value = inner;
            }
            changed
        }
        KindSchema::List { item } => {
            let Value::List(items) = value else {
                ui.weak(engine_reflect::ron::to_string(value));
                return false;
            };
            let mut changed = false;
            let mut remove = None;
            for (i, v) in items.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("✕").on_hover_text("항목 지우기").clicked() {
                        remove = Some(i);
                    }
                    ui.label(format!("[{i}]"));
                    ui.vertical(|ui| {
                        changed |=
                            edit_depth(ui, schema, item, v, &format!("{id}[{i}]"), depth + 1);
                    });
                });
            }
            if let Some(i) = remove {
                items.remove(i);
                changed = true;
            }
            if ui.small_button("+ 항목").clicked() {
                items.push(schema.zero(item));
                changed = true;
            }
            changed
        }
        KindSchema::Enum { variants } => {
            let current = match value {
                Value::Enum { variant, .. } => variant.clone(),
                Value::String(s) => s.clone(),
                _ => String::new(),
            };
            let mut chosen = current.clone();
            egui::ComboBox::from_id_salt(format!("{id}#variant"))
                .selected_text(&chosen)
                .show_ui(ui, |ui| {
                    for v in variants {
                        ui.selectable_value(&mut chosen, v.name.clone(), &v.name)
                            .on_hover_text(&v.docs);
                    }
                });
            let mut changed = false;
            if chosen != current
                && let Some(v) = variants.iter().find(|v| v.name == chosen)
            {
                *value = schema.variant_zero(&v.name, &v.shape, &v.fields, depth);
                changed = true;
            }
            let Some(variant) = variants.iter().find(|v| v.name == chosen) else {
                return changed;
            };
            if let Value::Enum { data, .. } = value {
                match data.as_mut() {
                    Value::Struct(values) => {
                        ui.indent(format!("{id}#data"), |ui| {
                            for field in &variant.fields {
                                if let Some((_, v)) =
                                    values.iter_mut().find(|(n, _)| *n == field.name)
                                {
                                    let child = format!("{id}.{}", field.name);
                                    changed |= field_row(
                                        ui,
                                        schema,
                                        &field.name,
                                        &field.docs,
                                        &field.type_key,
                                        v,
                                        &child,
                                        depth,
                                    );
                                }
                            }
                        });
                    }
                    Value::Tuple(values) => {
                        ui.indent(format!("{id}#data"), |ui| {
                            for (i, (field, v)) in
                                variant.fields.iter().zip(values.iter_mut()).enumerate()
                            {
                                let child = format!("{id}.{i}");
                                changed |= field_row(
                                    ui,
                                    schema,
                                    &i.to_string(),
                                    &field.docs,
                                    &field.type_key,
                                    v,
                                    &child,
                                    depth,
                                );
                            }
                        });
                    }
                    _ => {}
                }
            }
            changed
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "재귀 위젯의 문맥")]
fn field_row(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    name: &str,
    docs: &str,
    type_key: &str,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    if is_inline(schema, type_key) {
        labeled(ui, name, docs, |ui| {
            edit_depth(ui, schema, type_key, value, id, depth + 1)
        })
    } else {
        let mut changed = false;
        let header = egui::CollapsingHeader::new(name)
            .id_salt(id)
            .default_open(depth < 1)
            .show(ui, |ui| {
                changed = edit_depth(ui, schema, type_key, value, id, depth + 1);
            });
        if !docs.is_empty() {
            header.header_response.on_hover_text(docs);
        }
        changed
    }
}
