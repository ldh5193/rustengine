//! M9 3D 뷰어: 텍스트 씬의 도형·광원을 PBR과 그림자로 그린다.

use engine::graphics::GltfScene;
use engine::prelude::*;

/// 씬 파일 (에셋 폴더 기준).
pub const SCENE: &str = "scenes/viewer3d.scene.ron";

/// 궤도 카메라: `target` 둘레를 `yaw`·`pitch`로 돌며 `distance`만큼 떨어져 본다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// 바라보는 점
    pub target: DVec3,
    /// 좌우 각 (라디안)
    pub yaw: f32,
    /// 위아래 각 (라디안, 위가 +)
    pub pitch: f32,
    /// 거리 (m)
    pub distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            target: DVec3::new(0.0, 0.8, 0.0),
            yaw: 0.6,
            pitch: 0.45,
            distance: 11.0,
        }
    }
}

impl Orbit {
    /// 이 궤도의 카메라 위치·방향.
    #[must_use]
    pub fn transform(&self) -> Transform {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let offset = DVec3::new(f64::from(sy * cp), f64::from(sp), f64::from(cy * cp))
            * f64::from(self.distance);
        Transform::from_translation(self.target + offset).looking_at(self.target, Vec3::Y)
    }
}

fn orbit(
    buttons: Res<MouseButtons>,
    mouse: Res<Mouse>,
    keys: Res<Keys>,
    mut cameras: Query<(&mut Orbit, &mut Transform)>,
) {
    for (orbit, transform) in &mut cameras {
        if keys.just_pressed(KeyCode::R) {
            *orbit = Orbit::default();
        }
        if buttons.pressed(MouseButton::Left) {
            orbit.yaw -= mouse.delta.x * 0.008;
            orbit.pitch = (orbit.pitch + mouse.delta.y * 0.008).clamp(-1.45, 1.45);
        }
        orbit.distance = (orbit.distance * (1.0 - mouse.wheel * 0.1)).clamp(1.5, 80.0);
        *transform = orbit.transform();
    }
}

/// 코드로 만든 기본 장면 (`--write-scene`이 RON으로 저장한다).
pub fn build_scene(world: &mut World) {
    let orbit = Orbit::default();
    let camera = Camera3d {
        exposure_ev100: 10.7,
        ..Camera3d::default()
    };
    world.spawn((Name::new("Camera"), camera, orbit, orbit.transform()));
    world.spawn((
        Name::new("Sun"),
        DirectionalLight::default(),
        Transform::from_xyz(-7.0, 8.0, 2.0).looking_at(DVec3::ZERO, Vec3::Y),
    ));
    world.spawn((
        Name::new("Lamp"),
        PointLight {
            color: Color::rgba(1.0, 0.55, 0.2, 1.0),
            intensity: 250_000.0,
            range: 8.0,
            ..PointLight::default()
        },
        Transform::from_xyz(-3.0, 1.5, 2.5),
    ));
    world.spawn((
        Name::new("Sky"),
        AmbientLight {
            color: Color::rgba(0.55, 0.7, 1.0, 1.0),
            brightness: 400.0,
        },
    ));
    world.spawn((
        Name::new("Floor"),
        Mesh3d::plane(20.0),
        Material3d {
            roughness: 0.9,
            ..Material3d::color(Color::rgba(0.45, 0.45, 0.45, 1.0))
        },
        Transform::default(),
    ));
    world.spawn((
        Name::new("Pillar"),
        Mesh3d::cube(1.0),
        Material3d::color(Color::rgba(0.8, 0.15, 0.1, 1.0)),
        Transform::from_xyz(-2.5, 1.5, -1.5).with_scale(Vec3::new(1.0, 3.0, 1.0)),
    ));
    world.spawn((
        Name::new("Crate"),
        Mesh3d::cube(1.0),
        Material3d::color(Color::rgba(0.2, 0.35, 0.8, 1.0)),
        Transform::from_xyz(2.8, 0.5, 1.8).with_rotation(Quat::from_rotation_y(0.5)),
    ));
    world.spawn((
        Name::new("Lantern"),
        Transform::from_xyz(2.4, 0.0, -1.8).with_scale(Vec3::splat(1.6)),
        GltfScene {
            asset: AssetRef::path("models/lantern.gltf"),
        },
    ));
    for row in 0..3u8 {
        for col in 0..4u8 {
            let metallic = f32::from(col) / 3.0;
            let roughness = 0.1 + f32::from(row) * 0.4;
            world.spawn((
                Name::new(format!("Ball{row}{col}")),
                Mesh3d::sphere(0.45),
                Material3d {
                    metallic,
                    roughness,
                    ..Material3d::color(Color::rgba(0.95, 0.75, 0.3, 1.0))
                },
                Transform::from_xyz(
                    f64::from(col) * 1.1 - 1.65,
                    0.45,
                    f64::from(row) * 1.1 - 1.1,
                ),
            ));
        }
    }
}

/// 뷰어 기능: 궤도 카메라 등록과 씬 로드 (`--write-scene`이면 코드 장면을 저장하고 끝).
#[derive(Debug, Clone, Copy, Default)]
pub struct ViewerPlugin;

impl Plugin for ViewerPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Orbit>()
            .insert_resource(ClearColor(Color::srgb(0.08, 0.09, 0.12)))
            .add_startup_system(load)
            .add_systems(Stage::Update, orbit);
    }
}

fn load(world: &mut World) {
    let write = world
        .resource::<AppArgs>()
        .is_some_and(|a| a.rest.iter().any(|r| r == "--write-scene"));
    let path = world.resource::<AssetServer>().map_or_else(
        || std::path::PathBuf::from("assets").join(SCENE),
        |assets| assets.path(SCENE),
    );
    if write {
        build_scene(world);
        match engine::scene::save_scene_file(world, &path) {
            Ok(()) => info!(path = %path.display(), "장면 저장"),
            Err(error) => error!(%error, "장면 저장 실패"),
        }
        request_exit(world, AppExit::Success);
        return;
    }
    match engine::scene::load_scene_file(world, &path) {
        Ok(report) => info!(entities = report.entities.len(), "3D 장면 로드"),
        Err(error) => {
            warn!(%error, "씬 파일이 없어 코드 장면을 씁니다 (--write-scene으로 만들 수 있음)");
            build_scene(world);
        }
    }
    let cubes = world.resource::<AppArgs>().and_then(|a| {
        let at = a.rest.iter().position(|r| r == "--cubes")?;
        a.rest.get(at + 1)?.parse::<u32>().ok()
    });
    if let Some(count) = cubes {
        spawn_cubes(world, count);
    }
    let forest = world.resource::<AppArgs>().and_then(|a| {
        let at = a.rest.iter().position(|r| r == "--forest")?;
        a.rest.get(at + 1)?.parse::<u32>().ok()
    });
    if let Some(count) = forest {
        spawn_forest(world, count);
    }
}

/// 측정용 숲: 3 m 간격 격자의 나무(구), 20 m 너머는 거친 구, 80 m 너머는 그리지 않음.
pub fn spawn_forest(world: &mut World, count: u32) {
    let side = (1..=count).find(|s| s * s >= count).unwrap_or(1);
    let half = f64::from(side) * 1.5;
    let far = Lod3d {
        levels: vec![LodLevel {
            distance: 20.0,
            source: MeshSource::Sphere {
                radius: 0.6,
                segments: 8,
            },
        }],
        cull: 80.0,
    };
    for i in 0..count {
        let (x, z) = (
            f64::from(i % side) * 3.0 - half,
            f64::from(i / side) * 3.0 - half,
        );
        world.spawn((
            Mesh3d::sphere(0.6),
            far.clone(),
            Material3d::color(Color::rgba(0.2, 0.55, 0.25, 1.0)),
            Transform::from_xyz(x, 0.6, z),
        ));
    }
    info!(count, "측정용 숲");
}

/// 측정용 상자 격자.
pub fn spawn_cubes(world: &mut World, count: u32) {
    let side = (1..=count).find(|s| s * s >= count).unwrap_or(1);
    for i in 0..count {
        let (x, z) = (f64::from(i % side), f64::from(i / side));
        let shade = f32::from(u16::try_from(i % 7).unwrap_or(0)) / 7.0;
        world.spawn((
            Mesh3d::cube(0.3),
            Material3d::color(Color::rgba(0.3 + shade * 0.6, 0.4, 0.9 - shade * 0.6, 1.0)),
            Transform::from_xyz(x * 0.4 - 6.0, 0.15, z * 0.4 - 6.0),
        ));
    }
    info!(count, "측정용 상자");
}
