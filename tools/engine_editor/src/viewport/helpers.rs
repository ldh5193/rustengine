//! 그림 없는 것의 모양 표시: 콜라이더 외곽, 빛 범위, 카메라가 보는 영역.

use engine_ecs::World;
use engine_reflect::Value;
use engine_transform::GlobalTransform;
use engine_ui::egui;
use glam::{DQuat, DVec3};

use super::Projection;
use crate::doc::EditorDoc;
use crate::preview::Preview;
use crate::schema::EditorSchema;

/// 모양 표시 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HelperMode {
    /// 그리지 않음.
    Off,
    /// 선택한 엔티티만.
    #[default]
    Selected,
    /// 모든 엔티티.
    All,
}

impl HelperMode {
    /// 이름으로 고른다 (`off`·`selected`·`all`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(Self::Off),
            "selected" => Some(Self::Selected),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    /// 설정 파일·명령에 쓰는 이름.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Selected => "selected",
            Self::All => "all",
        }
    }
}

/// 컴포넌트 하나의 모양 표시 (월드 좌표 꺾은선들).
#[derive(Debug, Clone, PartialEq)]
pub struct Helper {
    /// 엔티티 키.
    pub key: String,
    /// 종류 (`collider`·`light`·`camera`).
    pub kind: &'static str,
    /// 꺾은선들.
    pub lines: Vec<Vec<DVec3>>,
}

impl Helper {
    /// 모든 점을 감싸는 상자 (최소, 최대).
    #[must_use]
    pub fn bounds(&self) -> Option<(DVec3, DVec3)> {
        let mut points = self.lines.iter().flatten().copied();
        let first = points.next()?;
        Some(points.fold((first, first), |(min, max), p| (min.min(p), max.max(p))))
    }
}

/// 숫자 값 (없거나 숫자가 아니면 `fallback`).
fn num(value: Option<&Value>, fallback: f64) -> f64 {
    match value {
        Some(Value::F64(v)) => *v,
        Some(Value::F32(v)) => f64::from(*v),
        Some(Value::Int(v)) => i32::try_from(*v).map_or(fallback, f64::from),
        _ => fallback,
    }
}

/// 벡터 값 (`(x: .., y: .., z: ..)` 또는 `(.., ..)`, 빠진 축은 0).
fn vec(value: Option<&Value>) -> DVec3 {
    match value {
        Some(Value::Tuple(items) | Value::List(items)) => DVec3::new(
            num(items.first(), 0.0),
            num(items.get(1), 0.0),
            num(items.get(2), 0.0),
        ),
        Some(v) => DVec3::new(
            num(v.field("x"), 0.0),
            num(v.field("y"), 0.0),
            num(v.field("z"), 0.0),
        ),
        None => DVec3::ZERO,
    }
}

/// `center` 둘레 `u`-`v` 평면의 원.
fn circle(center: DVec3, u: DVec3, v: DVec3, radius: f64) -> Vec<DVec3> {
    (0..=32)
        .map(|i| {
            let a = f64::from(i) / 32.0 * std::f64::consts::TAU;
            center + (u * a.cos() + v * a.sin()) * radius
        })
        .collect()
}

/// `center` 둘레 `u`-`v` 평면의 닫힌 사각형.
fn rect(center: DVec3, u: DVec3, v: DVec3) -> Vec<DVec3> {
    vec![
        center - u - v,
        center + u - v,
        center + u + v,
        center - u + v,
        center - u - v,
    ]
}

/// `center` 둘레 `side`-`up` 평면의 알약 모양 외곽 (`up` 쪽으로 긴).
fn stadium(center: DVec3, side: DVec3, up: DVec3, half_height: f64, radius: f64) -> Vec<DVec3> {
    let arc = |from: f64, lift: f64| {
        (0..=16).map(move |i| {
            let a = from + f64::from(i) / 16.0 * std::f64::consts::PI;
            center + side * (a.cos() * radius) + up * (lift + a.sin() * radius)
        })
    };
    let mut points: Vec<DVec3> = arc(0.0, half_height)
        .chain(arc(std::f64::consts::PI, -half_height))
        .collect();
    points.extend(points.first().copied());
    points
}

/// 서로 수직인 세 원 (구).
fn sphere(center: DVec3, radius: f64) -> Vec<Vec<DVec3>> {
    vec![
        circle(center, DVec3::X, DVec3::Y, radius),
        circle(center, DVec3::Y, DVec3::Z, radius),
        circle(center, DVec3::Z, DVec3::X, radius),
    ]
}

/// 위아래 고리와 네 기둥 (원기둥 몸통).
fn barrel(center: DVec3, half_height: f64, radius: f64) -> Vec<Vec<DVec3>> {
    let lift = DVec3::Y * half_height;
    let mut lines = vec![
        circle(center + lift, DVec3::X, DVec3::Z, radius),
        circle(center - lift, DVec3::X, DVec3::Z, radius),
    ];
    for side in [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z] {
        lines.push(vec![
            center + side * radius + lift,
            center + side * radius - lift,
        ]);
    }
    lines
}

/// 모양 enum의 변형 이름과 필드.
fn variant(shape: Option<&Value>) -> Option<(&str, &Value)> {
    match shape {
        Some(Value::Enum { variant, data }) => Some((variant.as_str(), data)),
        _ => None,
    }
}

/// 2D 콜라이더 외곽 (엔티티 기준).
fn collider_2d(value: &Value) -> Vec<Vec<DVec3>> {
    let offset = vec(value.field("offset"));
    let Some((name, data)) = variant(value.field("shape")) else {
        return Vec::new();
    };
    let outline = match name {
        "Circle" => circle(offset, DVec3::X, DVec3::Y, num(data.field("radius"), 8.0)),
        "Box" => {
            let half = vec(data.field("half"));
            rect(offset, DVec3::X * half.x, DVec3::Y * half.y)
        }
        "Capsule" => stadium(
            offset,
            DVec3::X,
            DVec3::Y,
            num(data.field("half_height"), 0.0),
            num(data.field("radius"), 0.0),
        ),
        "Polygon" => {
            let Some(Value::List(points)) = data.field("points") else {
                return Vec::new();
            };
            let mut outline: Vec<DVec3> = points.iter().map(|p| offset + vec(Some(p))).collect();
            outline.extend(outline.first().copied());
            outline
        }
        _ => return Vec::new(),
    };
    vec![outline]
}

/// 3D 콜라이더 외곽 (엔티티 기준). 메시·높이장은 그리지 않는다.
fn collider_3d(value: &Value) -> Vec<Vec<DVec3>> {
    let offset = vec(value.field("offset"));
    let Some((name, data)) = variant(value.field("shape")) else {
        return Vec::new();
    };
    let radius = num(data.field("radius"), 0.5);
    let half_height = num(data.field("half_height"), 0.5);
    match name {
        "Ball" => sphere(offset, radius),
        "Cuboid" => {
            let half = vec(data.field("half"));
            let (x, y, z) = (DVec3::X * half.x, DVec3::Y * half.y, DVec3::Z * half.z);
            let mut lines = vec![rect(offset + y, x, z), rect(offset - y, x, z)];
            for corner in [x + z, x - z, -x + z, -x - z] {
                lines.push(vec![offset + corner + y, offset + corner - y]);
            }
            lines
        }
        "Capsule" => {
            let mut lines = barrel(offset, half_height, radius);
            lines.push(stadium(offset, DVec3::X, DVec3::Y, half_height, radius));
            lines.push(stadium(offset, DVec3::Z, DVec3::Y, half_height, radius));
            lines
        }
        "Cylinder" => barrel(offset, half_height, radius),
        _ => Vec::new(),
    }
}

/// 스포트라이트 원뿔 (-Z 방향).
fn cone(range: f64, half_angle_degrees: f64) -> Vec<Vec<DVec3>> {
    let radius = range * half_angle_degrees.to_radians().tan();
    let end = DVec3::NEG_Z * range;
    let mut lines = vec![circle(end, DVec3::X, DVec3::Y, radius)];
    for side in [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y] {
        lines.push(vec![DVec3::ZERO, end + side * radius]);
    }
    lines
}

/// 3D 카메라 시야 (-Z 방향, 16:9, 깊이 `depth`).
fn frustum(fov_degrees: f64, depth: f64) -> Vec<Vec<DVec3>> {
    let half_h = (fov_degrees.to_radians() * 0.5).tan() * depth;
    let half_w = half_h * 16.0 / 9.0;
    let end = DVec3::NEG_Z * depth;
    let (u, v) = (DVec3::X * half_w, DVec3::Y * half_h);
    let mut lines = vec![rect(end, u, v)];
    for corner in [u + v, u - v, -u + v, -u - v] {
        lines.push(vec![DVec3::ZERO, end + corner]);
    }
    lines
}

/// 2D 카메라가 보는 영역 (기준 해상도가 없으면 1280×720).
fn view_2d(value: &Value) -> Vec<Vec<DVec3>> {
    let zoom = num(value.field("zoom"), 1.0).max(1e-4);
    let resolution = vec(value.field("resolution"));
    let (w, h) = if resolution.x > 0.0 && resolution.y > 0.0 {
        (resolution.x, resolution.y)
    } else {
        (1280.0, 720.0)
    };
    vec![rect(
        DVec3::ZERO,
        DVec3::X * (w * 0.5 / zoom),
        DVec3::Y * (h * 0.5 / zoom),
    )]
}

/// 컴포넌트의 모양: (종류, 엔티티 기준 꺾은선, 엔티티 스케일을 따르는지).
fn shape_of(name: &str, value: &Value) -> Option<(&'static str, Vec<Vec<DVec3>>, bool)> {
    Some(match name {
        "Collider" => ("collider", collider_2d(value), true),
        "Collider3d" => ("collider", collider_3d(value), true),
        "PointLight" => (
            "light",
            sphere(DVec3::ZERO, num(value.field("range"), 0.0)),
            false,
        ),
        "SpotLight" => (
            "light",
            cone(
                num(value.field("range"), 0.0),
                num(value.field("outer_angle"), 30.0).clamp(0.0, 89.0),
            ),
            false,
        ),
        "DirectionalLight" => (
            "light",
            vec![
                vec![DVec3::ZERO, DVec3::NEG_Z * 2.0],
                vec![
                    DVec3::new(0.25, 0.0, -1.6),
                    DVec3::NEG_Z * 2.0,
                    DVec3::new(-0.25, 0.0, -1.6),
                ],
            ],
            false,
        ),
        "Camera3d" => (
            "camera",
            frustum(num(value.field("fov_degrees"), 60.0).clamp(1.0, 170.0), 2.0),
            false,
        ),
        "Camera2d" => ("camera", view_2d(value), false),
        _ => return None,
    })
}

/// 엔티티에 붙은 컴포넌트들의 모양 표시 (월드 좌표).
#[must_use]
pub fn helpers_of(
    doc: &EditorDoc,
    schema: &EditorSchema,
    key: &str,
    global: &GlobalTransform,
) -> Vec<Helper> {
    let Some(entity) = doc.entity(key) else {
        return Vec::new();
    };
    let rotation: DQuat = global.rotation.as_dquat();
    let scale = global.scale.as_dvec3();
    entity
        .components
        .iter()
        .filter_map(|(name, stored)| {
            let (kind, local, scaled) = shape_of(name, &schema.filled(name, stored))?;
            let place =
                |p: DVec3| global.translation + rotation * if scaled { p * scale } else { p };
            let lines: Vec<Vec<DVec3>> = local
                .into_iter()
                .map(|line| line.into_iter().map(place).collect())
                .collect();
            (!lines.is_empty()).then(|| Helper {
                key: key.to_owned(),
                kind,
                lines,
            })
        })
        .collect()
}

/// 키들의 모양 표시를 미리 보기 월드의 위치로 모은다.
#[must_use]
pub fn collect_helpers(
    world: &World,
    doc: &EditorDoc,
    schema: &EditorSchema,
    keys: &[String],
) -> Vec<Helper> {
    let Some(preview) = world.resource::<Preview>() else {
        return Vec::new();
    };
    keys.iter()
        .flat_map(|key| {
            let global = preview
                .entity(key)
                .and_then(|e| world.get::<GlobalTransform>(e).copied())
                .unwrap_or_default();
            helpers_of(doc, schema, key, &global)
        })
        .collect()
}

/// 모양 표시를 그린다 (카메라 뒤로 넘어간 점에서 선을 끊는다).
pub fn paint_helpers(painter: &egui::Painter, proj: &Projection, helpers: &[Helper]) {
    for helper in helpers {
        let color = match helper.kind {
            "collider" => egui::Color32::from_rgb(110, 230, 130),
            "light" => egui::Color32::from_rgb(255, 215, 90),
            _ => egui::Color32::from_rgb(130, 190, 255),
        };
        let stroke = egui::Stroke::new(1.0, color);
        for line in &helper.lines {
            let mut run: Vec<egui::Pos2> = Vec::with_capacity(line.len());
            for point in line {
                match proj.to_screen(*point) {
                    Some(p) => run.push(p),
                    None if run.len() > 1 => {
                        painter.add(egui::Shape::line(std::mem::take(&mut run), stroke));
                    }
                    None => run.clear(),
                }
            }
            if run.len() > 1 {
                painter.add(egui::Shape::line(run, stroke));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use engine_scene::SceneDoc;
    use glam::{Quat, Vec3};

    use super::*;

    fn doc(components: &str) -> EditorDoc {
        let text = format!("(format: 1, entities: {{\"e\": (components: {{{components}}})}})");
        let scene = SceneDoc::parse(&text).unwrap_or_default();
        assert_eq!(scene.entities.len(), 1, "{text}");
        EditorDoc {
            scene,
            ..EditorDoc::default()
        }
    }

    fn bounds(components: &str, global: &GlobalTransform) -> (DVec3, DVec3) {
        let helpers = helpers_of(&doc(components), &EditorSchema::default(), "e", global);
        assert_eq!(helpers.len(), 1, "{components}");
        helpers[0].bounds().unwrap_or_default()
    }

    #[test]
    fn box_collider_outline_follows_offset_rotation_and_scale() {
        let global = GlobalTransform {
            translation: DVec3::new(100.0, 50.0, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::new(2.0, 1.0, 1.0),
        };
        let (min, max) = bounds(
            r#""Collider": (shape: Box(half: (x: 8.0, y: 4.0)), offset: (x: 1.0, y: 0.0))"#,
            &global,
        );
        assert!((min - DVec3::new(96.0, 36.0, 0.0)).length() < 1e-4, "{min}");
        assert!(
            (max - DVec3::new(104.0, 68.0, 0.0)).length() < 1e-4,
            "{max}"
        );
    }

    #[test]
    fn light_range_ignores_entity_scale() {
        let global = GlobalTransform {
            translation: DVec3::new(0.0, 2.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::splat(10.0),
        };
        let (min, max) = bounds(r#""PointLight": (range: 3.0)"#, &global);
        assert!(
            (min - DVec3::new(-3.0, -1.0, -3.0)).length() < 1e-4,
            "{min}"
        );
        assert!((max - DVec3::new(3.0, 5.0, 3.0)).length() < 1e-4, "{max}");
    }

    #[test]
    fn camera_2d_shows_reference_resolution_divided_by_zoom() {
        let (min, max) = bounds(
            r#""Camera2d": (zoom: 2.0, resolution: (x: 320.0, y: 180.0))"#,
            &GlobalTransform::IDENTITY,
        );
        assert_eq!(
            (min, max),
            (DVec3::new(-80.0, -45.0, 0.0), DVec3::new(80.0, 45.0, 0.0))
        );
    }
}
