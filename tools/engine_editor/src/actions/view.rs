//! 보기 동작: 패널 크기, 보기 방식, 카메라를 엔티티에 맞추기.

use engine_ecs::World;
use engine_reflect::Reflect;
use engine_transform::Transform;

use crate::doc::EditorDoc;
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, ViewMode};
use crate::{EditorState, PanelLayout, preview, project};

/// 패널 크기를 바꾸고 설정 파일에 쓴다.
pub(super) fn set_layout(world: &mut World, layout: PanelLayout) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.layout = layout;
        s.force_layout = true;
    }
    project::write_settings(world);
}

/// 보기 방식을 바꾼다.
pub(super) fn set_mode(world: &mut World, mode: ViewMode) {
    if let Some(c) = world.resource_mut::<EditorCamera>() {
        c.mode = mode;
    }
}

/// 카메라를 주 선택에 맞춘다.
pub(super) fn frame_selected(world: &mut World) {
    let Some(key) = world
        .resource::<EditorState>()
        .and_then(|s| s.selected.clone())
    else {
        return;
    };
    frame_key(world, &key, false);
}

/// 카메라를 엔티티로. `from_scene_camera`면 씬 카메라 자리·방향에서 본다.
pub(super) fn frame_key(world: &mut World, key: &str, from_scene_camera: bool) {
    let schema = EditorSchema::of(world);
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let transform = doc
        .component(key, "Transform")
        .map(|v| schema.filled("Transform", v))
        .and_then(|v| Transform::from_value(&v).ok())
        .unwrap_or_default();
    let global = world
        .resource::<preview::Preview>()
        .and_then(|p| p.entity(key))
        .and_then(|e| world.get::<engine_transform::GlobalTransform>(e).copied());
    let position = global.map_or(transform.translation, |g| g.translation);
    let rotation = global.map_or(transform.rotation, |g| g.rotation);
    let scene_zoom = world
        .resource::<EditorDoc>()
        .and_then(|d| d.component(key, "Camera2d"))
        .map(|v| schema.filled("Camera2d", v))
        .and_then(|v| match v.field("zoom") {
            Some(engine_reflect::Value::F64(z)) => Some(*z),
            Some(engine_reflect::Value::F32(z)) => Some(f64::from(*z)),
            _ => None,
        });
    let Some(camera) = world.resource_mut::<EditorCamera>() else {
        return;
    };
    match camera.mode {
        ViewMode::TwoD => {
            camera.center = glam::DVec2::new(position.x, position.y);
            if from_scene_camera && let Some(zoom) = scene_zoom {
                #[expect(clippy::cast_possible_truncation, reason = "배율은 f32")]
                let zoom = zoom as f32;
                camera.zoom = zoom.clamp(0.02, 64.0);
            }
        }
        ViewMode::ThreeD => {
            if from_scene_camera {
                let forward = rotation * glam::Vec3::NEG_Z;
                camera.distance = 10.0;
                camera.target = position + forward.as_dvec3() * 10.0;
                let (yaw, pitch, _) = rotation.to_euler(glam::EulerRot::YXZ);
                camera.yaw = yaw;
                camera.pitch = pitch;
            } else {
                camera.target = position;
                camera.distance = camera.distance.clamp(2.0, 30.0);
            }
        }
    }
}

/// 스냅 간격·격자 표시를 바꾸고 설정 파일에 쓴다.
pub(super) fn set_snap(world: &mut World, snap: crate::viewport::Snap) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.snap = snap;
    }
    project::write_settings(world);
}

/// 환경 설정을 바꾸고 설정 파일에 쓴다.
pub(super) fn set_settings(world: &mut World, settings: crate::Settings) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.settings = settings;
    }
    project::write_settings(world);
}
