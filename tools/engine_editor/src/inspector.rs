//! 스키마로 값을 편집하는 위젯. 채워진 값을 고치고 바뀌었는지 돌려준다.

use engine_reflect::Value;
use engine_scene::schema::{FieldSchema, KindSchema, VariantSchema};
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

/// 에셋 참조: 경로 표시, 검색해 고르는 메뉴, 에셋 브라우저에서 끌어 놓기.
fn asset(ui: &mut egui::Ui, value: &mut Value, id: &str) -> bool {
    let current = match value {
        Value::Struct(fields) => fields
            .iter()
            .find(|(n, _)| n == "path")
            .and_then(|(_, v)| match v {
                Value::String(path) => Some(path.clone()),
                _ => None,
            })
            .unwrap_or_default(),
        Value::String(path) => path.clone(),
        _ => String::new(),
    };
    let list = ui
        .ctx()
        .data(|d| d.get_temp::<crate::ui::AssetList>(egui::Id::unique("editor_asset_list")))
        .unwrap_or_default();
    let filter_id = egui::Id::unique(("asset_filter", id));
    let mut picked: Option<(String, String)> = None;
    let shown = if current.is_empty() {
        "(없음)"
    } else {
        &current
    };
    let menu = ui.menu_button(shown, |ui| {
        let mut filter = ui
            .data(|d| d.get_temp::<String>(filter_id))
            .unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text("검색"));
        let needle = filter.to_lowercase();
        ui.data_mut(|d| d.insert_temp(filter_id, filter));
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .show(ui, |ui| {
                if ui.button("(없음)").clicked() {
                    picked = Some((String::new(), String::new()));
                    ui.close();
                }
                for (path, uid, _) in list.0.iter() {
                    if !needle.is_empty() && !path.to_lowercase().contains(&needle) {
                        continue;
                    }
                    if ui.selectable_label(*path == current, path).clicked() {
                        picked = Some((path.clone(), uid.clone()));
                        ui.close();
                    }
                }
            });
    });
    let response = menu.response;
    if let Some(dropped) = response.dnd_release_payload::<crate::assets_panel::AssetPayload>() {
        picked = Some((dropped.path.clone(), dropped.uid.clone()));
    }
    if response
        .dnd_hover_payload::<crate::assets_panel::AssetPayload>()
        .is_some()
    {
        ui.painter().rect_stroke(
            response.rect,
            2.0,
            egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 200, 60)),
            egui::StrokeKind::Inside,
        );
    }
    let Some((path, uid)) = picked else {
        return false;
    };
    let uid = if uid.is_empty() {
        Value::Option(None)
    } else {
        Value::String(uid)
    };
    *value = Value::Struct(vec![
        ("uid".to_owned(), uid),
        ("path".to_owned(), Value::String(path)),
    ]);
    true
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
        "Vec2" | "Vec3" | "DVec2" | "DVec3" | "Quat" | "Color" | "Asset"
    ) {
        return true;
    }
    match schema.type_schema(type_key).map(|t| &t.kind) {
        None | Some(KindSchema::Primitive | KindSchema::Unit) => true,
        Some(KindSchema::Enum { variants }) => variants.iter().all(|v| v.shape == "unit"),
        _ => false,
    }
}

/// 이름표와 함께 그리는 필드 하나의 이름·설명·타입.
struct Row<'a> {
    name: &'a str,
    docs: &'a str,
    type_key: &'a str,
}

impl<'a> Row<'a> {
    /// 스키마의 이름 있는 필드.
    fn named(field: &'a FieldSchema) -> Self {
        Self {
            name: &field.name,
            docs: &field.docs,
            type_key: &field.type_key,
        }
    }

    /// 튜플의 `index`번째 필드 (`name`은 그 번호).
    fn indexed(name: &'a str, field: &'a FieldSchema) -> Self {
        Self {
            name,
            docs: &field.docs,
            type_key: &field.type_key,
        }
    }
}

/// 타입에 맞는 위젯을 고른다 (`depth`는 중첩 깊이).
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
        "Asset" => return asset(ui, value, id),
        _ => {}
    }
    let Some(t) = schema.type_schema(type_key) else {
        return primitive(ui, type_key, value);
    };
    match &t.kind {
        KindSchema::Primitive => primitive(ui, type_key, value),
        KindSchema::Unit => false,
        KindSchema::Struct { fields } => edit_struct(ui, schema, fields, value, id, depth),
        KindSchema::TupleStruct { fields } => edit_tuple(ui, schema, fields, value, id, depth),
        KindSchema::Option { some } => edit_option(ui, schema, some, value, id, depth),
        KindSchema::List { item } => edit_list(ui, schema, item, value, id, depth),
        KindSchema::Enum { variants } => edit_enum(ui, schema, variants, value, id, depth),
    }
}

/// 구조체: 필드마다 한 줄.
fn edit_struct(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    fields: &[FieldSchema],
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    let mut changed = false;
    if let Some(values) = struct_fields(value) {
        for field in fields {
            let Some((_, v)) = values.iter_mut().find(|(n, _)| *n == field.name) else {
                continue;
            };
            let child = format!("{id}.{}", field.name);
            changed |= field_row(ui, schema, &Row::named(field), v, &child, depth);
        }
    }
    changed
}

/// 튜플 구조체: 한 줄짜리 필드 하나면 이름 없이, 아니면 번호를 이름으로.
fn edit_tuple(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    fields: &[FieldSchema],
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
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
            let index = i.to_string();
            let row = Row::indexed(&index, field);
            changed |= field_row(ui, schema, &row, v, &child, depth);
        }
    }
    changed
}

/// 있음·없음 체크 상자와 안쪽 값.
fn edit_option(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    some: &str,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    // 파일에서는 `Some(..)`을 생략해 쓴다: Option이 아닌 값 = 있음.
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
    if implicit && let Value::Option(Some(inner)) = value {
        let inner = std::mem::replace(inner.as_mut(), Value::Unit);
        *value = inner;
    }
    changed
}

/// 목록: 항목마다 지우기 버튼과 값, 끝에 항목 추가.
fn edit_list(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    item: &str,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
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
                changed |= edit_depth(ui, schema, item, v, &format!("{id}[{i}]"), depth + 1);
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

/// 열거형: 변형 고르기와 고른 변형의 필드.
fn edit_enum(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    variants: &[VariantSchema],
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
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
    changed | variant_data(ui, schema, variant, value, id, depth)
}

/// 고른 변형이 가진 필드(구조체·튜플 모양)를 들여 그린다.
fn variant_data(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    variant: &VariantSchema,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    let mut changed = false;
    if let Value::Enum { data, .. } = value {
        match data.as_mut() {
            Value::Struct(values) => {
                ui.indent(format!("{id}#data"), |ui| {
                    for field in &variant.fields {
                        if let Some((_, v)) = values.iter_mut().find(|(n, _)| *n == field.name) {
                            let child = format!("{id}.{}", field.name);
                            changed |= field_row(ui, schema, &Row::named(field), v, &child, depth);
                        }
                    }
                });
            }
            Value::Tuple(values) => {
                ui.indent(format!("{id}#data"), |ui| {
                    for (i, (field, v)) in variant.fields.iter().zip(values.iter_mut()).enumerate()
                    {
                        let child = format!("{id}.{i}");
                        let index = i.to_string();
                        let row = Row::indexed(&index, field);
                        changed |= field_row(ui, schema, &row, v, &child, depth);
                    }
                });
            }
            _ => {}
        }
    }
    changed
}

/// 필드 하나: 한 줄 타입은 이름 옆에, 아니면 접는 머리말 아래에.
fn field_row(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    row: &Row<'_>,
    value: &mut Value,
    id: &str,
    depth: usize,
) -> bool {
    let (name, docs, type_key) = (row.name, row.docs, row.type_key);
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
