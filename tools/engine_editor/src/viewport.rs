//! 뷰포트: 에디터 카메라, 화면 ↔ 월드 변환(egui 포인트 기준), 클릭 선택, 기즈모.

use engine_asset::{AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::{Camera2d, Camera3d, Mesh3d, MeshSource, Sprite};
use engine_scene::{SceneKey, Transient};
use engine_transform::{GlobalTransform, Transform};
use engine_ui::egui;
use glam::{DMat3, DQuat, DVec2, DVec3, Mat4, Quat, Vec3, Vec4};

/// 보는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// 위에서 본 직교 2D.
    TwoD,
    /// 원근 3D 궤도 카메라.
    ThreeD,
}

/// 기즈모 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GizmoMode {
    /// 이동 (W).
    Move,
    /// 회전 (E).
    Rotate,
    /// 크기 (R).
    Scale,
}

/// 에디터 카메라 상태 (씬 카메라와 별개, 문서에 저장되지 않음).
#[derive(Debug, Clone)]
pub struct EditorCamera {
    /// 보기 방식 (2D 또는 3D).
    pub mode: ViewMode,
    /// 2D 화면 가운데 월드 좌표.
    pub center: DVec2,
    /// 2D 확대 배율.
    pub zoom: f32,
    /// 3D 궤도 중심.
    pub target: DVec3,
    /// 3D 수평 각 (라디안).
    pub yaw: f32,
    /// 3D 위아래 각 (라디안).
    pub pitch: f32,
    /// 3D 거리 (m).
    pub distance: f32,
    /// 3D 시야각 (도).
    pub fov_degrees: f32,
    /// 3D 노출 (씬 카메라에서 가져옴).
    pub exposure_ev100: f32,
    /// 만든 카메라 엔티티.
    pub entity: Option<Entity>,
}

impl Default for EditorCamera {
    fn default() -> Self {
        Self {
            mode: ViewMode::TwoD,
            center: DVec2::ZERO,
            zoom: 1.0,
            target: DVec3::ZERO,
            yaw: 0.6,
            pitch: -0.45,
            distance: 12.0,
            fov_degrees: 60.0,
            exposure_ev100: 9.7,
            entity: None,
        }
    }
}

impl EditorCamera {
    /// 3D 카메라 회전.
    #[must_use]
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(glam::EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }

    /// 3D 카메라 위치.
    #[must_use]
    pub fn eye(&self) -> DVec3 {
        self.target - (self.rotation() * Vec3::NEG_Z).as_dvec3() * f64::from(self.distance)
    }
}

/// 카메라 엔티티를 모드에 맞게 만들고 위치를 맞춘다 (`Update`, 독점 시스템).
pub fn drive_camera(world: &mut World) {
    let Some(camera) = world.resource::<EditorCamera>().cloned() else {
        return;
    };
    let wanted_3d = camera.mode == ViewMode::ThreeD;
    let mut entity = camera.entity.filter(|e| world.contains(*e));
    if let Some(e) = entity
        && (world.has::<Camera3d>(e) != wanted_3d)
    {
        world.despawn(e);
        entity = None;
    }
    let e = entity.unwrap_or_else(|| {
        if wanted_3d {
            world.spawn((
                Camera3d {
                    order: i32::MAX,
                    ..Camera3d::default()
                },
                Transform::default(),
                Transient,
            ))
        } else {
            world.spawn((
                Camera2d {
                    order: i32::MAX,
                    ..Camera2d::default()
                },
                Transform::default(),
                Transient,
            ))
        }
    });
    let transform = if wanted_3d {
        Transform {
            translation: camera.eye(),
            rotation: camera.rotation(),
            scale: Vec3::ONE,
        }
    } else {
        Transform::from_xyz(camera.center.x, camera.center.y, 0.0)
    };
    if let Some(t) = world.get_mut::<Transform>(e) {
        *t = transform;
    }
    if let Some(c) = world.get_mut::<Camera2d>(e) {
        c.zoom = camera.zoom;
    }
    if let Some(c) = world.get_mut::<Camera3d>(e) {
        c.fov_degrees = camera.fov_degrees;
        c.exposure_ev100 = camera.exposure_ev100;
    }
    if let Some(state) = world.resource_mut::<EditorCamera>() {
        state.entity = Some(e);
    }
}

/// 이번 프레임의 화면 투영 (egui 포인트 기준).
#[derive(Debug, Clone, Copy)]
pub struct Projection {
    /// 화면 크기 (포인트).
    pub screen: egui::Vec2,
    /// 보기 방식 (2D 또는 3D).
    pub mode: ViewMode,
    /// 2D 화면 가운데 월드 좌표.
    center: DVec2,
    /// 월드 1단위당 포인트.
    points_per_unit: f64,
    eye: DVec3,
    rotation: Quat,
    view_proj: Mat4,
    fov: f32,
}

impl Projection {
    /// 카메라와 화면 크기(포인트)에서 만든다. 2D `zoom`은 게임 `Camera2d.zoom`처럼 포인트 기준이다.
    #[must_use]
    pub fn new(camera: &EditorCamera, screen: egui::Vec2) -> Self {
        let aspect = (screen.x / screen.y.max(1.0)).max(1e-4);
        let fov = camera.fov_degrees.to_radians().max(0.01);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, aspect, 0.05);
        let rotation = camera.rotation();
        Self {
            screen,
            mode: camera.mode,
            center: camera.center,
            points_per_unit: f64::from(camera.zoom.max(1e-4)),
            eye: camera.eye(),
            rotation,
            view_proj: proj * Mat4::from_quat(rotation.inverse()),
            fov,
        }
    }

    /// 월드 1단위가 몇 포인트인지 (2D).
    #[must_use]
    pub fn points_per_unit(&self) -> f64 {
        self.points_per_unit
    }

    /// 월드 → 화면. 카메라 뒤면 `None`.
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "화면 좌표는 f32")]
    pub fn to_screen(&self, p: DVec3) -> Option<egui::Pos2> {
        match self.mode {
            ViewMode::TwoD => {
                let d = (DVec2::new(p.x, p.y) - self.center) * self.points_per_unit;
                Some(egui::pos2(
                    self.screen.x * 0.5 + d.x as f32,
                    self.screen.y * 0.5 - d.y as f32,
                ))
            }
            ViewMode::ThreeD => {
                let rel = (p - self.eye).as_vec3();
                let clip = self.view_proj * Vec4::new(rel.x, rel.y, rel.z, 1.0);
                if clip.w <= 1e-5 {
                    return None;
                }
                let ndc = clip / clip.w;
                Some(egui::pos2(
                    f32::midpoint(ndc.x, 1.0) * self.screen.x,
                    (1.0 - ndc.y) * 0.5 * self.screen.y,
                ))
            }
        }
    }

    /// 2D: 화면 → 월드 (z = 0).
    #[must_use]
    pub fn to_world_2d(&self, pos: egui::Pos2) -> DVec2 {
        let dx = f64::from(pos.x - self.screen.x * 0.5);
        let dy = f64::from(self.screen.y * 0.5 - pos.y);
        self.center + DVec2::new(dx, dy) / self.points_per_unit
    }

    /// 3D: 화면 점을 지나는 광선 (시작점 = 카메라, 방향 정규화).
    #[must_use]
    pub fn ray(&self, pos: egui::Pos2) -> (DVec3, DVec3) {
        let ndc_x = pos.x / self.screen.x.max(1.0) * 2.0 - 1.0;
        let ndc_y = 1.0 - pos.y / self.screen.y.max(1.0) * 2.0;
        let half_h = (self.fov * 0.5).tan();
        let aspect = self.screen.x / self.screen.y.max(1.0);
        let dir = self.rotation * Vec3::new(ndc_x * half_h * aspect, ndc_y * half_h, -1.0);
        (self.eye, dir.normalize().as_dvec3())
    }

    /// 3D: 화면 점이 가리키는 바닥(y = 0) 위치. 바닥과 평행하면 카메라 앞 10 m.
    #[must_use]
    pub fn ground(&self, pos: egui::Pos2) -> DVec3 {
        let (origin, dir) = self.ray(pos);
        if dir.y.abs() > 1e-6 {
            let t = -origin.y / dir.y;
            if t > 0.0 {
                return origin + dir * t;
            }
        }
        origin + dir * 10.0
    }

    /// 3D: 카메라 오른쪽·위 (월드).
    #[must_use]
    pub fn camera_axes(&self) -> (DVec3, DVec3) {
        (
            (self.rotation * Vec3::X).as_dvec3(),
            (self.rotation * Vec3::Y).as_dvec3(),
        )
    }

    /// 3D: 점 `p` 근처에서 화면 1포인트가 월드 몇 m인지.
    #[must_use]
    pub fn units_per_point(&self, p: DVec3) -> f64 {
        match self.mode {
            ViewMode::TwoD => 1.0 / self.points_per_unit,
            ViewMode::ThreeD => {
                let depth = (p - self.eye).length().max(0.01);
                depth * f64::from((self.fov * 0.5).tan()) * 2.0 / f64::from(self.screen.y.max(1.0))
            }
        }
    }
}

/// 월드 점을 엔티티의 로컬 공간으로.
fn to_local(global: &GlobalTransform, p: DVec3) -> DVec3 {
    let inv = global.rotation.as_dquat().inverse();
    let scale = global.scale.as_dvec3();
    (inv * (p - global.translation)) / scale.max(DVec3::splat(1e-9))
}

fn to_local_dir(global: &GlobalTransform, d: DVec3) -> DVec3 {
    let inv = global.rotation.as_dquat().inverse();
    (inv * d) / global.scale.as_dvec3().max(DVec3::splat(1e-9))
}

/// 씬 키가 있는 가장 가까운 조상(또는 자신) — glTF가 펼친 자식을 클릭하면 뿌리를 고른다.
fn scene_owner(world: &World, mut entity: Entity) -> Option<String> {
    for _ in 0..64 {
        if let Some(key) = world.get::<SceneKey>(entity) {
            return Some(key.key.clone());
        }
        entity = world.parent(entity)?;
    }
    None
}

fn sprite_size(world: &mut World, sprite: &Sprite) -> glam::Vec2 {
    if sprite.size != glam::Vec2::ZERO {
        return sprite.size;
    }
    if !sprite.rect.is_full() {
        return glam::Vec2::new(sprite.rect.w, sprite.rect.h);
    }
    let Some(reference) = &sprite.image else {
        return glam::Vec2::splat(32.0);
    };
    let id = world
        .resource_mut::<AssetServer>()
        .and_then(|s| s.resolve(reference));
    #[expect(clippy::cast_precision_loss, reason = "이미지 크기")]
    id.and_then(|id| {
        world
            .resource::<Assets<Image>>()
            .and_then(|a| a.get(id))
            .map(|i| glam::Vec2::new(i.width as f32, i.height as f32))
    })
    .unwrap_or(glam::Vec2::splat(32.0))
}

/// 화면 점 아래의 엔티티 키. 2D는 z가 큰 스프라이트, 3D는 가장 가까운 메시, 그림 없는 엔티티는 위치 표시 근처.
pub fn pick(world: &mut World, proj: &Projection, pos: egui::Pos2) -> Option<String> {
    let mut best: Option<(f64, Entity)> = None;
    match proj.mode {
        ViewMode::TwoD => {
            let p = proj.to_world_2d(pos);
            let p = DVec3::new(p.x, p.y, 0.0);
            let sprites: Vec<(Entity, Sprite, GlobalTransform)> = world
                .query::<(Entity, &Sprite, &GlobalTransform)>()
                .map(|(e, s, g)| (e, s.clone(), *g))
                .collect();
            for (entity, sprite, global) in sprites {
                let size = sprite_size(world, &sprite).as_dvec2();
                let local = to_local(&global, DVec3::new(p.x, p.y, global.translation.z));
                let anchor = sprite.anchor.as_dvec2();
                let min = -anchor * size;
                let max = (DVec2::ONE - anchor) * size;
                if local.x >= min.x && local.x <= max.x && local.y >= min.y && local.y <= max.y {
                    let z = global.translation.z;
                    if best.is_none_or(|(bz, _)| z > bz) {
                        best = Some((z, entity));
                    }
                }
            }
            if let Some((_, e)) = best {
                return scene_owner(world, e);
            }
        }
        ViewMode::ThreeD => {
            if let Some((_, e)) = surface(world, proj, pos) {
                return scene_owner(world, e);
            }
        }
    }
    let mut nearest: Option<(f32, String)> = None;
    let markers: Vec<(String, GlobalTransform)> = world
        .query::<(&SceneKey, &GlobalTransform)>()
        .map(|(k, g)| (k.key.clone(), *g))
        .collect();
    for (key, global) in markers {
        if let Some(screen) = proj.to_screen(global.translation) {
            let d = screen.distance(pos);
            if d < 10.0 && nearest.as_ref().is_none_or(|(bd, _)| d < *bd) {
                nearest = Some((d, key));
            }
        }
    }
    nearest.map(|(_, k)| k)
}

/// 3D: 화면 점 아래 가장 가까운 메시 표면 (월드 위치, 엔티티). glTF·생성 메시(지형)는 실제 삼각형으로.
pub fn surface(world: &mut World, proj: &Projection, pos: egui::Pos2) -> Option<(DVec3, Entity)> {
    let (origin, dir) = proj.ray(pos);
    let meshes: Vec<(Entity, MeshSource, GlobalTransform)> = world
        .query::<(Entity, &Mesh3d, &GlobalTransform)>()
        .map(|(e, m, g)| (e, m.source.clone(), *g))
        .collect();
    let mut best: Option<(f64, Entity)> = None;
    for (entity, source, global) in meshes {
        let o = to_local(&global, origin);
        let d = to_local_dir(&global, dir);
        let hit = match &source {
            MeshSource::Gltf { .. } | MeshSource::Generated { .. } => {
                mesh_data(world, &source).and_then(|m| hit_triangles(&m, o, d))
            }
            _ => hit_local(&source, o, d),
        };
        if let Some(t) = hit
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, entity));
        }
    }
    best.map(|(t, e)| (origin + dir * t, e))
}

/// glTF 프리미티브·생성 메시의 정점 (없으면 `None`).
fn mesh_data(
    world: &mut World,
    source: &MeshSource,
) -> Option<std::sync::Arc<engine_graphics::MeshData>> {
    match source {
        MeshSource::Generated { key } => world
            .resource::<engine_graphics::GeneratedMeshes>()?
            .meshes
            .get(key)
            .map(|m| m.data.clone()),
        MeshSource::Gltf {
            asset,
            mesh,
            primitive,
        } => {
            let id = world.resource_mut::<AssetServer>()?.resolve(asset)?;
            world
                .resource::<Assets<engine_graphics::GltfModel>>()?
                .get(id)?
                .meshes
                .get(*mesh as usize)?
                .get(*primitive as usize)
                .map(|(d, _)| std::sync::Arc::new(d.clone()))
        }
        _ => None,
    }
}

/// 로컬 광선 vs 삼각형들 (양면, Möller–Trumbore). 가장 가까운 t.
#[expect(
    clippy::many_single_char_names,
    reason = "광선·삼각형 교차 공식 (o, d, a, b, c, h, s, q, u, v, t)"
)]
fn hit_triangles(mesh: &engine_graphics::MeshData, o: DVec3, d: DVec3) -> Option<f64> {
    let p = |i: u32| glam::Vec3::from(mesh.positions[i as usize]).as_dvec3();
    let mut best: Option<f64> = None;
    for tri in mesh.indices.as_chunks::<3>().0 {
        if tri.iter().any(|i| *i as usize >= mesh.positions.len()) {
            continue;
        }
        let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
        let (e1, e2) = (b - a, c - a);
        let h = d.cross(e2);
        let det = e1.dot(h);
        if det.abs() < 1e-12 {
            continue;
        }
        let inv = 1.0 / det;
        let s = o - a;
        let u = s.dot(h) * inv;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = e2.dot(q) * inv;
        if t > 1e-9 && best.is_none_or(|b| t < b) {
            best = Some(t);
        }
    }
    best
}

/// 로컬 공간 광선 vs 도형. 맞으면 광선 매개변수 t.
#[expect(
    clippy::many_single_char_names,
    reason = "광선 교차 공식 (o, d, t, a, b, c, r)"
)]
fn hit_local(source: &MeshSource, o: DVec3, d: DVec3) -> Option<f64> {
    match source {
        MeshSource::Cube { size } => slab(o, d, DVec3::splat(f64::from(*size) * 0.5)),
        MeshSource::Sphere { radius, .. } => {
            let r = f64::from(*radius);
            let a = d.length_squared();
            let b = o.dot(d);
            let c = o.length_squared() - r * r;
            let disc = b * b - a * c;
            if disc < 0.0 || a < 1e-12 {
                return None;
            }
            let t = (-b - disc.sqrt()) / a;
            (t > 0.0).then_some(t)
        }
        MeshSource::Plane { size } => {
            if d.y.abs() < 1e-9 {
                return None;
            }
            let t = -o.y / d.y;
            let hit = o + d * t;
            let half = f64::from(*size) * 0.5;
            (t > 0.0 && hit.x.abs() <= half && hit.z.abs() <= half).then_some(t)
        }
        // glTF·코드로 만든 메시는 1 m 상자로 근사한다.
        MeshSource::Gltf { .. } | MeshSource::Generated { .. } => slab(o, d, DVec3::splat(0.5)),
    }
}

fn slab(o: DVec3, d: DVec3, half: DVec3) -> Option<f64> {
    let mut t0 = f64::NEG_INFINITY;
    let mut t1 = f64::INFINITY;
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if o[i].abs() > half[i] {
                return None;
            }
            continue;
        }
        let a = (-half[i] - o[i]) / d[i];
        let b = (half[i] - o[i]) / d[i];
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t1 >= t0.max(0.0)).then_some(t0.max(0.0))
}

/// 기즈모 손잡이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// 축 하나 (0 = X, 1 = Y, 2 = Z).
    Axis(usize),
    /// 가운데 (자유 이동 / 균일 크기 / 화면 축 회전).
    Center,
}

/// 진행 중인 기즈모 드래그.
#[derive(Debug, Clone)]
pub struct GizmoDrag {
    /// 대상 키.
    pub key: String,
    /// 잡은 손잡이.
    pub handle: Handle,
    /// 종류.
    pub mode: GizmoMode,
    /// 시작 마우스 위치.
    pub start_mouse: egui::Pos2,
    /// 시작 로컬 트랜스폼.
    pub start_local: Transform,
    /// 시작 월드 트랜스폼.
    pub start_global: GlobalTransform,
    /// 부모 월드 트랜스폼 (없으면 원점).
    pub parent: GlobalTransform,
    /// 함께 선택해 같이 움직이는 것: (키, 미리 보기 엔티티, 시작 로컬 트랜스폼).
    pub others: Vec<(String, engine_ecs::Entity, Transform)>,
}

/// 주 선택이 `from` → `to`로 바뀐 만큼 다른 선택도 바꾼다 (위치는 더하고, 회전은 곱하고, 크기는 비율로).
#[must_use]
pub fn follow(from: &Transform, to: &Transform, start: &Transform) -> Transform {
    let ratio = |a: f32, b: f32| if a.abs() > 1e-6 { b / a } else { 1.0 };
    let scale = glam::Vec3::new(
        ratio(from.scale.x, to.scale.x),
        ratio(from.scale.y, to.scale.y),
        ratio(from.scale.z, to.scale.z),
    );
    Transform {
        translation: start.translation + (to.translation - from.translation),
        rotation: (to.rotation * from.rotation.inverse() * start.rotation).normalize(),
        scale: start.scale * scale,
    }
}

/// 손잡이를 그릴 위치 (화면): (축 끝 3개, 가운데).
#[must_use]
pub fn handle_points(
    proj: &Projection,
    origin: DVec3,
) -> Option<([Option<egui::Pos2>; 3], egui::Pos2)> {
    let center = proj.to_screen(origin)?;
    let length = 70.0 * proj.units_per_point(origin);
    let axes = [DVec3::X, DVec3::Y, DVec3::Z];
    let mut ends = [None; 3];
    for (i, axis) in axes.iter().enumerate() {
        if proj.mode == ViewMode::TwoD && i == 2 {
            continue;
        }
        ends[i] = proj.to_screen(origin + *axis * length);
    }
    Some((ends, center))
}

/// 축 색 (X 빨강, Y 초록, Z 파랑).
#[must_use]
pub fn axis_color(i: usize, hot: bool) -> egui::Color32 {
    let base = match i {
        0 => egui::Color32::from_rgb(230, 70, 70),
        1 => egui::Color32::from_rgb(90, 210, 90),
        _ => egui::Color32::from_rgb(80, 140, 255),
    };
    if hot {
        egui::Color32::from_rgb(255, 230, 90)
    } else {
        base
    }
}

fn distance_to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// 회전 고리 (월드 축 둘레 원) 화면 점들.
#[must_use]
pub fn ring(proj: &Projection, origin: DVec3, axis: usize) -> Vec<egui::Pos2> {
    let radius = 60.0 * proj.units_per_point(origin);
    let (u, v) = match axis {
        0 => (DVec3::Y, DVec3::Z),
        1 => (DVec3::Z, DVec3::X),
        _ => (DVec3::X, DVec3::Y),
    };
    (0..=48)
        .filter_map(|i| {
            let a = f64::from(i) / 48.0 * std::f64::consts::TAU;
            proj.to_screen(origin + (u * a.cos() + v * a.sin()) * radius)
        })
        .collect()
}

/// 마우스 아래 손잡이.
#[must_use]
pub fn hit_handle(
    proj: &Projection,
    origin: DVec3,
    mode: GizmoMode,
    mouse: egui::Pos2,
) -> Option<Handle> {
    let (ends, center) = handle_points(proj, origin)?;
    if mouse.distance(center) < 9.0 {
        return Some(Handle::Center);
    }
    if mode == GizmoMode::Rotate {
        let axes: &[usize] = if proj.mode == ViewMode::TwoD {
            &[2]
        } else {
            &[0, 1, 2]
        };
        for &axis in axes {
            let points = ring(proj, origin, axis);
            if points
                .windows(2)
                .any(|w| distance_to_segment(mouse, w[0], w[1]) < 6.0)
            {
                return Some(Handle::Axis(axis));
            }
        }
        return None;
    }
    for (i, end) in ends.iter().enumerate() {
        if let Some(end) = end
            && distance_to_segment(mouse, center, *end) < 7.0
        {
            return Some(Handle::Axis(i));
        }
    }
    None
}

/// 기즈모를 그린다.
pub fn paint_gizmo(
    painter: &egui::Painter,
    proj: &Projection,
    origin: DVec3,
    mode: GizmoMode,
    hot: Option<Handle>,
) {
    let Some((ends, center)) = handle_points(proj, origin) else {
        return;
    };
    match mode {
        GizmoMode::Rotate => {
            let axes: &[usize] = if proj.mode == ViewMode::TwoD {
                &[2]
            } else {
                &[0, 1, 2]
            };
            for &axis in axes {
                let points = ring(proj, origin, axis);
                let color = axis_color(axis, hot == Some(Handle::Axis(axis)));
                painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, color)));
            }
        }
        GizmoMode::Move | GizmoMode::Scale => {
            for (i, end) in ends.iter().enumerate() {
                let Some(end) = end else {
                    continue;
                };
                let color = axis_color(i, hot == Some(Handle::Axis(i)));
                painter.line_segment([center, *end], egui::Stroke::new(3.0, color));
                if mode == GizmoMode::Move {
                    painter.circle_filled(*end, 5.0, color);
                } else {
                    painter.rect_filled(
                        egui::Rect::from_center_size(*end, egui::vec2(9.0, 9.0)),
                        0.0,
                        color,
                    );
                }
            }
        }
    }
    let center_color = if hot == Some(Handle::Center) {
        egui::Color32::from_rgb(255, 230, 90)
    } else {
        egui::Color32::from_gray(230)
    };
    painter.rect_stroke(
        egui::Rect::from_center_size(center, egui::vec2(12.0, 12.0)),
        0.0,
        egui::Stroke::new(2.0, center_color),
        egui::StrokeKind::Middle,
    );
}

/// 드래그 중 마우스 위치 → 새 로컬 트랜스폼.
#[must_use]
#[expect(clippy::cast_possible_truncation, reason = "회전·크기는 f32")]
#[expect(clippy::too_many_lines, reason = "기즈모 종류별 계산")]
#[expect(clippy::many_single_char_names, reason = "화면 축 끝점 a, b와 배율 f")]
pub fn drag_transform(
    drag: &GizmoDrag,
    proj: &Projection,
    mouse: egui::Pos2,
    snap: bool,
) -> Transform {
    let origin = drag.start_global.translation;
    let delta = mouse - drag.start_mouse;
    let mut local = drag.start_local;
    let parent_rot = drag.parent.rotation.as_dquat();
    let parent_scale = drag.parent.scale.as_dvec3().max(DVec3::splat(1e-9));
    match drag.mode {
        GizmoMode::Move => {
            let world_delta = match drag.handle {
                Handle::Center => match proj.mode {
                    ViewMode::TwoD => {
                        DVec3::new(f64::from(delta.x), f64::from(-delta.y), 0.0)
                            / proj.points_per_unit()
                    }
                    ViewMode::ThreeD => {
                        let (right, up) = proj.camera_axes();
                        let k = proj.units_per_point(origin);
                        (right * f64::from(delta.x) - up * f64::from(delta.y)) * k
                    }
                },
                Handle::Axis(i) => {
                    let axis = [DVec3::X, DVec3::Y, DVec3::Z][i];
                    let (Some(a), Some(b)) =
                        (proj.to_screen(origin), proj.to_screen(origin + axis))
                    else {
                        return local;
                    };
                    let screen_axis = b - a;
                    let per_unit = screen_axis.length();
                    if per_unit < 1e-4 {
                        return local;
                    }
                    let along = delta.dot(screen_axis / per_unit) / per_unit;
                    axis * f64::from(along)
                }
            };
            let mut target = origin + world_delta;
            if snap {
                let step = if proj.mode == ViewMode::TwoD {
                    8.0
                } else {
                    0.25
                };
                target = (target / step).round() * step;
            }
            let world_move = target - origin;
            local.translation =
                drag.start_local.translation + (parent_rot.inverse() * world_move) / parent_scale;
        }
        GizmoMode::Rotate => {
            let Some(center) = proj.to_screen(origin) else {
                return local;
            };
            let a0 = (drag.start_mouse - center).angle();
            let a1 = (mouse - center).angle();
            let mut angle = f64::from(a1 - a0);
            let axis = match drag.handle {
                Handle::Axis(i) => [DVec3::X, DVec3::Y, DVec3::Z][i],
                Handle::Center => match proj.mode {
                    ViewMode::TwoD => DVec3::Z,
                    ViewMode::ThreeD => -(proj.camera_axes().0.cross(proj.camera_axes().1)),
                },
            };
            // 화면 y가 아래로 커지므로 축이 카메라를 향하면 반대로.
            let toward_camera = match proj.mode {
                ViewMode::TwoD => true,
                ViewMode::ThreeD => {
                    let (right, up) = proj.camera_axes();
                    axis.dot(right.cross(up)) > 0.0
                }
            };
            if toward_camera {
                angle = -angle;
            }
            if snap {
                let step = 15f64.to_radians();
                angle = (angle / step).round() * step;
            }
            let spin = DQuat::from_axis_angle(axis.normalize_or(DVec3::Z), angle);
            let world_rot = spin * drag.start_global.rotation.as_dquat();
            local.rotation = (parent_rot.inverse() * world_rot).normalize().as_quat();
        }
        GizmoMode::Scale => {
            let factor = |d: f32| (1.0 + f64::from(d) / 80.0).max(0.01);
            match drag.handle {
                Handle::Center => {
                    let f = factor(delta.x - delta.y);
                    local.scale = (drag.start_local.scale.as_dvec3() * f).as_vec3();
                }
                Handle::Axis(i) => {
                    let axis = [DVec3::X, DVec3::Y, DVec3::Z][i];
                    let (Some(a), Some(b)) =
                        (proj.to_screen(origin), proj.to_screen(origin + axis))
                    else {
                        return local;
                    };
                    let dir = (b - a).normalized();
                    let f = factor(delta.dot(dir));
                    let mut s = drag.start_local.scale;
                    s[i] = (f64::from(s[i]) * f) as f32;
                    local.scale = s;
                }
            }
            if snap {
                local.scale = (local.scale * 10.0).round() / 10.0;
            }
        }
    }
    local
}

/// 엔티티 키의 (로컬, 월드, 부모 월드) 트랜스폼.
#[must_use]
pub fn transforms_of(
    world: &World,
    entity: Entity,
) -> Option<(Transform, GlobalTransform, GlobalTransform)> {
    let local = *world.get::<Transform>(entity)?;
    let global = world
        .get::<GlobalTransform>(entity)
        .copied()
        .unwrap_or_default();
    let parent = world
        .parent(entity)
        .and_then(|p| world.get::<GlobalTransform>(p).copied())
        .unwrap_or_default();
    Some((local, global, parent))
}

/// 선택 표시 (2D 스프라이트 외곽 / 위치 십자).
pub fn paint_selection(
    painter: &egui::Painter,
    world: &mut World,
    proj: &Projection,
    entity: Entity,
) {
    let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 200, 60));
    let Some(global) = world.get::<GlobalTransform>(entity).copied() else {
        return;
    };
    if proj.mode == ViewMode::TwoD
        && let Some(sprite) = world.get::<Sprite>(entity).cloned()
    {
        let size = sprite_size(world, &sprite).as_dvec2();
        let anchor = sprite.anchor.as_dvec2();
        let min = -anchor * size;
        let max = (DVec2::ONE - anchor) * size;
        let rot = DMat3::from_quat(global.rotation.as_dquat());
        let scale = global.scale.as_dvec3();
        let corners: Vec<egui::Pos2> = [
            DVec2::new(min.x, min.y),
            DVec2::new(max.x, min.y),
            DVec2::new(max.x, max.y),
            DVec2::new(min.x, max.y),
            DVec2::new(min.x, min.y),
        ]
        .iter()
        .filter_map(|c| {
            proj.to_screen(global.translation + rot * (DVec3::new(c.x, c.y, 0.0) * scale))
        })
        .collect();
        painter.add(egui::Shape::line(corners, stroke));
        return;
    }
    if let Some(p) = proj.to_screen(global.translation) {
        painter.circle_stroke(p, 8.0, stroke);
    }
}

/// 그림 없는 엔티티(그룹·광원·씬 카메라) 위치 표시.
pub fn paint_markers(painter: &egui::Painter, world: &mut World, proj: &Projection) {
    let markers: Vec<GlobalTransform> = world
        .query_filtered::<&GlobalTransform, (engine_ecs::With<SceneKey>, engine_ecs::Without<Sprite>)>()
        .copied()
        .collect();
    for global in markers {
        if let Some(p) = proj.to_screen(global.translation) {
            painter.circle_stroke(
                p,
                4.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(170)),
            );
        }
    }
}
