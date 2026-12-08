//! 2D 뼈 애니메이션: `*.skel2d.ron`(뼈·조각·클립)을 3D 애니메이터와 같은 모델로 바꿔 뼈 엔티티에 스프라이트 조각을 붙인다. 재생·상태 머신·블렌드·IK는 `Animator3d`를 그대로 쓴다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{
    ChannelPath, Color, GltfAnimation, GltfChannel, GltfModel, GltfNode, GltfNodes, Sprite,
};
use engine_reflect::{Reflect, ron};
use engine_scene::Transient;
use engine_transform::{DVec3, Quat, Transform};
use glam::Vec2;

/// 뼈 하나 (부모 기준 위치·각도).
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Bone2d {
    /// 이름
    pub name: String,
    /// 부모 뼈 (비면 뿌리)
    pub parent: String,
    /// 부모 기준 위치 (월드 단위)
    pub position: Vec2,
    /// 각도 (도, 반시계)
    pub angle: f32,
    /// 크기
    pub scale: Vec2,
}

impl Default for Bone2d {
    fn default() -> Self {
        Self {
            name: String::new(),
            parent: String::new(),
            position: Vec2::ZERO,
            angle: 0.0,
            scale: Vec2::ONE,
        }
    }
}

/// 뼈에 붙는 스프라이트 조각.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Part2d {
    /// 붙을 뼈
    pub bone: String,
    /// 이미지 (비면 단색)
    pub image: Option<AssetRef>,
    /// 색
    pub color: Color,
    /// 크기
    pub size: Vec2,
    /// 뼈 기준 위치
    pub offset: Vec2,
    /// 뼈 기준 각도 (도)
    pub angle: f32,
    /// 그리는 순서 (클수록 앞, `Skeleton2d.order`에 더함)
    pub order: i32,
}

impl Default for Part2d {
    fn default() -> Self {
        Self {
            bone: String::new(),
            image: None,
            color: Color::WHITE,
            size: Vec2::splat(8.0),
            offset: Vec2::ZERO,
            angle: 0.0,
            order: 0,
        }
    }
}

/// 수 키 하나 (시간 초, 값).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
#[reflect(default)]
pub struct Key1 {
    /// 시간 (초)
    pub time: f32,
    /// 값
    pub value: f32,
}

/// 2D 벡터 키 하나.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
#[reflect(default)]
pub struct Key2 {
    /// 시간 (초)
    pub time: f32,
    /// 값
    pub value: Vec2,
}

/// 뼈 하나의 키들 (빈 것은 움직이지 않음, 키 사이는 선형).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Track2d {
    /// 뼈
    pub bone: String,
    /// 각도 (도, 쉬는 자세 기준이 아니라 부모 기준 절대값)
    pub angle: Vec<Key1>,
    /// 위치 (부모 기준 절대값)
    pub position: Vec<Key2>,
    /// 크기
    pub scale: Vec<Key2>,
}

/// 클립.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Clip2d {
    /// 이름 (`Animator3d`의 클립·상태 `clip`)
    pub name: String,
    /// 길이 (초, 0이면 마지막 키)
    pub duration: f32,
    /// 뼈별 키
    pub tracks: Vec<Track2d>,
}

/// `*.skel2d.ron` 파일.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Skeleton2dFile {
    /// 뼈 (부모가 먼저)
    pub bones: Vec<Bone2d>,
    /// 조각
    pub parts: Vec<Part2d>,
    /// 클립
    pub clips: Vec<Clip2d>,
}

fn quat_z(degrees: f32) -> [f32; 4] {
    Quat::from_rotation_z(degrees.to_radians()).to_array()
}

impl Skeleton2dFile {
    /// RON 글을 읽고 검사한다.
    ///
    /// # Errors
    /// 문법·필드 오류나 모르는 뼈 이름.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value = ron::from_str(text).map_err(|e| e.to_string())?;
        let file = Self::from_value(&value).map_err(|e| e.to_string())?;
        let problems = file.check();
        if problems.is_empty() {
            Ok(file)
        } else {
            Err(problems.join("; "))
        }
    }

    fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// 문제 목록 (모르는 뼈, 부모가 뒤에 있음).
    #[must_use]
    pub fn check(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (i, b) in self.bones.iter().enumerate() {
            if !b.parent.is_empty() && self.bone(&b.parent).is_none_or(|p| p >= i) {
                problems.push(format!(
                    "뼈 `{}`: 부모 `{}`가 앞에 없습니다",
                    b.name, b.parent
                ));
            }
        }
        for p in &self.parts {
            if self.bone(&p.bone).is_none() {
                problems.push(format!("조각: 뼈 `{}`가 없습니다", p.bone));
            }
        }
        for c in &self.clips {
            for t in &c.tracks {
                if self.bone(&t.bone).is_none() {
                    problems.push(format!("클립 `{}`: 뼈 `{}`가 없습니다", c.name, t.bone));
                }
            }
        }
        problems
    }

    /// 3D 애니메이터가 쓰는 모델 (뼈 = 노드, 클립 = 애니메이션, z 회전).
    #[must_use]
    pub fn to_model(&self, version: u32) -> GltfModel {
        let mut nodes: Vec<GltfNode> = self
            .bones
            .iter()
            .map(|b| GltfNode {
                name: b.name.clone(),
                translation: [b.position.x, b.position.y, 0.0],
                rotation: quat_z(b.angle),
                scale: [b.scale.x, b.scale.y, 1.0],
                mesh: None,
                skin: None,
                children: Vec::new(),
            })
            .collect();
        let mut roots = Vec::new();
        for (i, b) in self.bones.iter().enumerate() {
            match self.bone(&b.parent) {
                Some(p) if !b.parent.is_empty() => nodes[p].children.push(i),
                _ => roots.push(i),
            }
        }
        let animations = self
            .clips
            .iter()
            .map(|c| {
                let mut channels = Vec::new();
                let mut last = 0.0f32;
                for t in &c.tracks {
                    let Some(node) = self.bone(&t.bone) else {
                        continue;
                    };
                    let mut push = |path, keys: Vec<(f32, [f32; 4])>| {
                        if let Some(&(end, _)) = keys.last() {
                            last = last.max(end);
                            channels.push(GltfChannel {
                                node,
                                path,
                                times: keys.iter().map(|k| k.0).collect(),
                                values: keys.iter().map(|k| k.1).collect(),
                                step: false,
                            });
                        }
                    };
                    push(
                        ChannelPath::Rotation,
                        t.angle.iter().map(|k| (k.time, quat_z(k.value))).collect(),
                    );
                    push(
                        ChannelPath::Translation,
                        t.position
                            .iter()
                            .map(|k| (k.time, [k.value.x, k.value.y, 0.0, 0.0]))
                            .collect(),
                    );
                    push(
                        ChannelPath::Scale,
                        t.scale
                            .iter()
                            .map(|k| (k.time, [k.value.x, k.value.y, 1.0, 0.0]))
                            .collect(),
                    );
                }
                GltfAnimation {
                    name: c.name.clone(),
                    duration: if c.duration > 0.0 { c.duration } else { last },
                    channels,
                }
            })
            .collect();
        GltfModel {
            nodes,
            roots,
            animations,
            version,
            ..GltfModel::default()
        }
    }
}

/// 2D 뼈대: 이 엔티티 아래에 뼈 엔티티(뼈 이름)와 스프라이트 조각을 펼친다. 같은 엔티티에 `Animator3d`를 붙여 움직인다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Skeleton2d {
    /// 뼈대 파일 (`*.skel2d.ron`)
    pub skeleton: AssetRef,
    /// 조각을 그릴 정렬 레이어 (비면 default)
    pub layer: String,
    /// 조각 순서에 더할 값
    pub order: i32,
}

/// 펼친 뼈대 엔티티 표시 (다시 펼칠 때 지운다).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkeletonPart;

/// 펼친 상태.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct Expanded2d {
    asset: AssetId,
    version: u32,
}

/// 읽은 뼈대 파일 (에셋 번호 → 파일, 판).
#[derive(Debug, Default)]
pub struct Skeletons {
    files: HashMap<AssetId, Result<(Arc<Skeleton2dFile>, u32), String>>,
}

impl Skeletons {
    /// 읽기 오류 (있으면).
    #[must_use]
    pub fn error(&self, id: AssetId) -> Option<&str> {
        self.files
            .get(&id)
            .and_then(|r| r.as_ref().err())
            .map(String::as_str)
    }

    fn load(&mut self, server: &mut AssetServer, models: &mut Assets<GltfModel>, id: AssetId) {
        let version = match self.files.get(&id) {
            Some(Ok((_, v))) => v + 1,
            _ => 1,
        };
        let loaded = server
            .read_text(id)
            .and_then(|t| Skeleton2dFile::parse(&t))
            .map(Arc::new);
        match loaded {
            Ok(file) => {
                models.insert(id, file.to_model(version));
                self.files.insert(id, Ok((file, version)));
            }
            Err(error) => {
                tracing::error!(%error, "2D 뼈대 읽기 실패");
                if !matches!(self.files.get(&id), Some(Ok(_))) {
                    self.files.insert(id, Err(error));
                }
            }
        }
    }
}

fn parent_of(world: &World, entity: Entity) -> Option<Entity> {
    world
        .get::<engine_ecs::ChildOf>(entity)
        .map(engine_ecs::ChildOf::parent)
}

fn despawn_parts(world: &mut World, root: Entity) {
    let all: Vec<Entity> = world
        .query::<(Entity, &SkeletonPart)>()
        .map(|(e, _)| e)
        .collect();
    let parts: Vec<Entity> = all
        .into_iter()
        .filter(|e| parent_of(world, *e) == Some(root))
        .collect();
    for e in parts {
        world.despawn_recursive(e);
    }
}

fn spawn_parts(
    world: &mut World,
    root: Entity,
    (skeleton, file): (&Skeleton2d, &Skeleton2dFile),
) -> Vec<Option<Entity>> {
    let mut bones: Vec<Option<Entity>> = Vec::with_capacity(file.bones.len());
    for b in &file.bones {
        let entity = world.spawn((
            engine_ecs::Name::new(b.name.clone()),
            Transform {
                translation: DVec3::new(f64::from(b.position.x), f64::from(b.position.y), 0.0),
                rotation: Quat::from_rotation_z(b.angle.to_radians()),
                scale: glam::Vec3::new(b.scale.x, b.scale.y, 1.0),
            },
            Transient,
            SkeletonPart,
        ));
        let parent = file
            .bone(&b.parent)
            .and_then(|p| bones.get(p).copied().flatten())
            .unwrap_or(root);
        // 방금 만든 엔티티라 순환이 생길 수 없다.
        let _ = world.set_parent(entity, parent);
        bones.push(Some(entity));
    }
    for p in &file.parts {
        let Some(bone) = file.bone(&p.bone).and_then(|i| bones[i]) else {
            continue;
        };
        let piece = world.spawn((
            Transform {
                translation: DVec3::new(f64::from(p.offset.x), f64::from(p.offset.y), 0.0),
                rotation: Quat::from_rotation_z(p.angle.to_radians()),
                scale: glam::Vec3::ONE,
            },
            Sprite {
                color: p.color,
                size: p.size,
                image: p.image.clone(),
                layer: skeleton.layer.clone(),
                order: skeleton.order + p.order,
                ..Sprite::default()
            },
            Transient,
        ));
        let _ = world.set_parent(piece, bone);
    }
    bones
}

/// `Skeleton2d`를 펼친다 (파일이 바뀌면 다시 읽고 다시 펼침).
pub(crate) fn expand_skeletons(world: &mut World) {
    if world.query::<&Skeleton2d>().next().is_none() {
        return;
    }
    let (Some(mut server), Some(mut models), Some(mut cache)) = (
        world.remove_resource::<AssetServer>(),
        world.remove_resource::<Assets<GltfModel>>(),
        world.remove_resource::<Skeletons>(),
    ) else {
        return;
    };
    for id in server.take_changed("skeleton") {
        cache.load(&mut server, &mut models, id);
    }
    let roots: Vec<(Entity, Skeleton2d)> = world
        .query::<(Entity, &Skeleton2d)>()
        .map(|(e, s)| (e, s.clone()))
        .collect();
    for (root, skeleton) in roots {
        let Some(id) = server.resolve(&skeleton.skeleton) else {
            continue;
        };
        if !cache.files.contains_key(&id) {
            cache.load(&mut server, &mut models, id);
        }
        let Some(Ok((file, version))) = cache.files.get(&id) else {
            continue;
        };
        if world
            .get::<Expanded2d>(root)
            .is_some_and(|e| e.asset == id && e.version == *version)
        {
            continue;
        }
        despawn_parts(world, root);
        let entities = spawn_parts(world, root, (&skeleton, file));
        world.insert(
            root,
            GltfNodes {
                asset: id,
                entities,
            },
        );
        world.insert(
            root,
            Expanded2d {
                asset: id,
                version: *version,
            },
        );
    }
    world.insert_resource(server);
    world.insert_resource(models);
    world.insert_resource(cache);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"(
        bones: [(name: "hip", position: (x: 0.0, y: 10.0)), (name: "leg", parent: "hip", position: (x: 0.0, y: -4.0), angle: 90.0)],
        parts: [(bone: "leg", size: (x: 2.0, y: 6.0))],
        clips: [(name: "Kick", tracks: [(bone: "leg", angle: [(time: 0.0, value: 0.0), (time: 0.5, value: 45.0)])])],
    )"#;

    #[test]
    fn skeleton_file_becomes_a_node_tree_with_z_rotation_clips() {
        let file = Skeleton2dFile::parse(FILE).expect("읽힘");
        let model = file.to_model(1);
        assert_eq!(model.roots, vec![0]);
        assert_eq!(model.nodes[0].children, vec![1]);
        let rest = Quat::from_array(model.nodes[1].rotation);
        assert!((rest.to_euler(glam::EulerRot::XYZ).2 - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let kick = &model.animations[0];
        assert!((kick.duration - 0.5).abs() < 1e-6, "길이 = 마지막 키");
        assert_eq!(kick.channels[0].path, ChannelPath::Rotation);
        let end = Quat::from_array(kick.channels[0].values[1]);
        assert!((end.to_euler(glam::EulerRot::XYZ).2 - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        assert!(
            Skeleton2dFile::parse(r#"(bones: [(name: "a", parent: "b")])"#).is_err(),
            "모르는 부모"
        );
    }
}
