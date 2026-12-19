//! 카메라·빛·후처리: 카메라 설정, 해·로컬 빛, 볼륨으로 섞은 후처리 값.

use engine_asset::{AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::{
    AmbientLight, Camera3d, Color, DirectionalLight, Fog3d, PointLight, PostProcess3d, Sky3d,
    SpotLight, Water3d,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};
use glam::Mat4;

use super::{CameraOptions, Fog3dData, Frame3d, Local3d, Sky3dData, Volumetric3dData, Water3dData};
use crate::three::extract::mesh::image_id;
use crate::three::extract::mesh::relative3;

/// 해·점·스폿 빛, 환경광, 하늘, 안개 (카메라 기준).
pub(super) fn fill_lights(
    world: &mut World,
    three: &mut Frame3d,
    (server, images): (&mut AssetServer, &mut Assets<Image>),
    origin: DVec3,
) {
    let color = |c: Color| Vec3::new(c.r, c.g, c.b);
    for (light, global) in world.query::<(&DirectionalLight, &GlobalTransform)>() {
        let toward = (global.rotation * Vec3::Z).normalize_or(Vec3::Y);
        three.suns.push((
            toward,
            color(light.color) * light.illuminance,
            light.shadows,
        ));
    }
    for (light, global) in world.query::<(&PointLight, &GlobalTransform)>() {
        let candela = light.intensity / (4.0 * std::f32::consts::PI);
        three.locals.push(Local3d {
            pos: relative3(global.translation, origin),
            color: color(light.color) * candela,
            range: light.range.max(0.01),
            dir: Vec3::NEG_Z,
            cone: None,
            shadows: light.shadows,
        });
    }
    for (light, global) in world.query::<(&SpotLight, &GlobalTransform)>() {
        let candela = light.intensity / (4.0 * std::f32::consts::PI);
        let outer = light.outer_angle.clamp(1.0, 89.0).to_radians();
        let inner = light.inner_angle.to_radians().clamp(0.0, outer * 0.999);
        three.locals.push(Local3d {
            pos: relative3(global.translation, origin),
            color: color(light.color) * candela,
            range: light.range.max(0.01),
            dir: (global.rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z),
            cone: Some((inner, outer)),
            shadows: light.shadows,
        });
    }
    // 그림자 켠 빛을 앞으로 (층이 모자라면 뒤의 빛부터 그림자 없음)
    three.locals.sort_by_key(|l| !l.shadows);
    three.ambient = world
        .query::<&AmbientLight>()
        .next()
        .map_or(Vec3::ZERO, |a| color(a.color) * a.brightness);
    three.sky = world.query::<&Sky3d>().next().cloned().map(|s| Sky3dData {
        top: color(s.top) * s.brightness,
        horizon: color(s.horizon) * s.brightness,
        bottom: color(s.bottom) * s.brightness,
        image: image_id(server, images, s.image.as_ref()),
        brightness: s.brightness,
        mips: 1.0,
        lighting: s.lighting,
    });
    #[expect(
        clippy::cast_possible_truncation,
        reason = "안개 밀도에 쓰는 카메라 높이는 f32 정밀도면 충분하다"
    )]
    let camera_y = origin.y as f32;
    three.volumetric = world
        .query::<&Fog3d>()
        .next()
        .filter(|f| f.volumetric > 0.0 && f.density > 0.0)
        .map(|f| Volumetric3dData {
            strength: f.volumetric,
            range: f.volumetric_range.max(1.0),
            anisotropy: f.volumetric_anisotropy,
        });
    three.waters = world
        .query::<(&Water3d, &GlobalTransform)>()
        .map(|(w, g)| Water3dData {
            model: Mat4::from_scale_rotation_translation(
                g.scale * Vec3::new(w.size.x, 1.0, w.size.y),
                g.rotation,
                relative3(g.translation, origin),
            ),
            color: w.color.to_array(),
            waves: [w.wave_strength, w.wave_length, w.wave_speed, w.shore_fade],
            refraction: w.refraction.max(0.0),
        })
        .collect();
    three.fog = world.query::<&Fog3d>().next().map(|f| Fog3dData {
        color: color(f.color) * f.brightness,
        density: f.density.max(0.0),
        falloff: f.height_falloff.max(0.0),
        start: f.start.max(0.0),
        camera_y,
    });
}

/// 순서가 가장 높은 3D 카메라 값을 넣고 그 위치·방향을 돌려준다 (카메라가 없으면 3D를 끈다).
pub(super) fn fill_camera(world: &mut World, three: &mut Frame3d) -> Option<GlobalTransform> {
    let found = world
        .query::<(&Camera3d, &GlobalTransform)>()
        .max_by_key(|(c, _)| c.order)
        .map(|(c, t)| (*c, *t));
    three.active = found.is_some();
    let (camera, eye) = found?;
    three.view = Mat4::from_quat(eye.rotation.inverse());
    three.fov = camera.fov_degrees.to_radians();
    three.near = camera.near.max(1e-4);
    three.exposure = camera.exposure();
    three.options = CameraOptions {
        antialias: camera.antialias,
        msaa: if camera.msaa > 1 { 4 } else { 1 },
        taa: camera.taa,
        occlusion: camera.occlusion_culling,
        scale: camera.render_scale,
        sharpen: camera.sharpen.clamp(0.0, 1.0),
    };
    three.eye = eye.translation;
    Some(eye)
}

/// 카메라 위치에서 후처리 볼륨을 우선순위대로 섞는다.
pub(super) fn blend_post(world: &mut World, camera: DVec3) -> PostProcess3d {
    let found: Vec<(Entity, PostProcess3d)> = world
        .query::<(Entity, &PostProcess3d)>()
        .map(|(e, v)| (e, v.clone()))
        .collect();
    let mut volumes: Vec<(PostProcess3d, f32)> = found
        .into_iter()
        .map(|(e, v)| {
            let g = world.get::<GlobalTransform>(e).copied().unwrap_or_default();
            let weight = if v.extent == Vec3::ZERO {
                1.0
            } else {
                let local = g.rotation.inverse() * relative3(camera, g.translation);
                let outside = (local.abs() - v.extent).max(Vec3::ZERO).length();
                if v.blend_distance > 0.0 {
                    (1.0 - outside / v.blend_distance).clamp(0.0, 1.0)
                } else if outside > 0.0 {
                    0.0
                } else {
                    1.0
                }
            };
            (v, weight)
        })
        .filter(|(_, w)| *w > 0.0)
        .collect();
    volumes.sort_by_key(|(v, _)| v.priority);
    let mut out = PostProcess3d::default();
    for (v, w) in volumes {
        let mix = |a: f32, b: f32| a + (b - a) * w;
        out.bloom_intensity = mix(out.bloom_intensity, v.bloom_intensity);
        out.bloom_threshold = mix(out.bloom_threshold, v.bloom_threshold);
        out.exposure_compensation = mix(out.exposure_compensation, v.exposure_compensation);
        out.adapt_speed = mix(out.adapt_speed, v.adapt_speed);
        out.auto_range = [
            mix(out.auto_range[0], v.auto_range[0]),
            mix(out.auto_range[1], v.auto_range[1]),
        ];
        out.contrast = mix(out.contrast, v.contrast);
        out.saturation = mix(out.saturation, v.saturation);
        out.temperature = mix(out.temperature, v.temperature);
        out.vignette = mix(out.vignette, v.vignette);
        out.ambient_occlusion = mix(out.ambient_occlusion, v.ambient_occlusion);
        out.ao_radius = mix(out.ao_radius, v.ao_radius);
        out.ao_direct = mix(out.ao_direct, v.ao_direct);
        out.screen_reflections = mix(out.screen_reflections, v.screen_reflections);
        if w >= 0.5 {
            out.auto_exposure = v.auto_exposure;
        }
    }
    out
}
