//! 3D 장면 기하: GPU 메시, 물체·인스턴스 버퍼, 패스별 그리기 묶음.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use engine_asset::{AssetId, Assets};
use engine_graphics::{GltfModel, MeshData};
use glam::{Mat4, Vec3};

use super::frame::FrameUniform;
use super::occlusion::Tiles;
use crate::gpu;
use crate::three::extract::{Frame3d, MeshKey};

/// 물체 하나의 버퍼 크기 (바이트).
const OBJECT_STRIDE: u64 = std::mem::size_of::<ObjectUniform>() as u64;
/// 처음 만드는 버퍼에 들어가는 물체·인스턴스 수.
const INITIAL_OBJECTS: u64 = 64;
const INITIAL_INSTANCES: u64 = 256;
/// 인스턴스 하나(물체 번호 u32)의 크기 (바이트).
const INSTANCE_BYTES: u64 = 4;
/// 스토리지 버퍼 최소 크기 (바이트).
const MIN_STORAGE_BYTES: u64 = 256;
pub(crate) const VERTEX_FLOATS: usize = 12;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ObjectUniform {
    pub model: [[f32; 4]; 4],
    pub normal: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub emissive: [f32; 4],
    pub params: [f32; 4],
    pub extra: [f32; 4],
    /// 사용자 셰이더 매개변수 여덟, 시간
    pub custom: [[f32; 4]; 4],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

/// 머티리얼 텍스처 다섯 장 (기본색, 금속성·거칠기, 노멀, 차폐, 발광). 0 = 기본 (흰색·평평한 노멀).
pub(crate) type MaterialKey = [u64; 5];

pub(crate) struct Draw {
    pub mesh: MeshKey,
    pub material: MaterialKey,
    pub blend: bool,
    pub double_sided: bool,
    /// 사용자 표면 셰이더 (0 = 내장)
    pub shader: u64,
}

/// 한 번에 그리는 묶음: 같은 메시·머티리얼·파이프라인의 인스턴스 범위 (인스턴스 목록 안).
#[derive(Debug, Clone)]
pub(crate) struct Batch {
    pub mesh: MeshKey,
    pub material: MaterialKey,
    pub kind: PbrKind,
    /// 사용자 표면 셰이더 (0 = 내장)
    pub shader: u64,
    pub first: u32,
    pub count: u32,
}

/// 3D 그리기 통계 (마지막 프레임).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Stats3d {
    pub objects: u32,
    pub culled: u32,
    /// 가림 컬링으로 뺀 물체
    pub occluded: u32,
    pub batches: u32,
    pub triangles: u64,
    pub shadow_batches: u32,
    pub shadow_instances: u32,
    /// LOD로 바꾼 물체, 거리로 뺀 물체
    pub lod: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PbrKind {
    Opaque,
    DoubleSided,
    Blend,
}

impl Stats3d {
    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> String {
        format!(
            "물체 {} (컬링 {}, LOD 바꿈 {}, 거리로 뺌 {}, 가림 {}), 그리기 호출 {}, 삼각형 {}, 그림자 그리기 호출 {} (인스턴스 {})",
            self.objects,
            self.culled,
            self.lod.0,
            self.lod.1,
            self.occluded,
            self.batches,
            self.triangles,
            self.shadow_batches,
            self.shadow_instances
        )
    }
}

/// 이번 프레임에 만들 묶음 목록의 조건.
pub(crate) struct Lists<'a> {
    /// 가림 컬링에 쓸 타일 깊이 (꺼져 있으면 `None`)
    pub tiles: Option<&'a Tiles>,
    /// 프로브 굽기용 목록도 만든다
    pub capture: bool,
    /// 그림자 층 수
    pub shadow_layers: usize,
}

/// GPU 메시와 물체·인스턴스 버퍼, 패스별 묶음.
pub(crate) struct Geometry {
    meshes: HashMap<MeshKey, GpuMesh>,
    layout: wgpu::BindGroupLayout,
    objects: wgpu::Buffer,
    instances: wgpu::Buffer,
    group: wgpu::BindGroup,
    object_data: Vec<ObjectUniform>,
    instance_data: Vec<u32>,
    /// 카메라에 보이는 묶음
    pub batches: Vec<Batch>,
    /// 프로브 굽기용 묶음 (불투명 전부)
    pub capture_batches: Vec<Batch>,
    /// 그림자 층마다의 묶음
    pub shadow_batches: Vec<Vec<Batch>>,
    pub draws: Vec<Draw>,
    /// `draws`마다 프레임 물체 번호
    drawn: Vec<usize>,
    /// 프레임 물체를 그릴 순서 (프레임마다 다시 채움)
    order: Vec<usize>,
    /// 마지막 프레임 그리기 통계
    pub stats: Stats3d,
}

impl Geometry {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let all = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout = gpu::layout(
            device,
            "3d object layout",
            &[
                gpu::storage_entry(0, all, true),
                gpu::storage_entry(1, all, true),
            ],
        );
        let objects = storage_buffer(device, "3d objects", OBJECT_STRIDE * INITIAL_OBJECTS);
        let instances = storage_buffer(device, "3d instances", INSTANCE_BYTES * INITIAL_INSTANCES);
        Self {
            meshes: HashMap::new(),
            group: object_group(device, &layout, &objects, &instances),
            layout,
            objects,
            instances,
            object_data: Vec::new(),
            instance_data: Vec::new(),
            batches: Vec::new(),
            capture_batches: Vec::new(),
            shadow_batches: Vec::new(),
            draws: Vec::new(),
            drawn: Vec::new(),
            order: Vec::new(),
            stats: Stats3d::default(),
        }
    }

    /// 물체·인스턴스 버퍼의 레이아웃.
    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// 물체·인스턴스 버퍼 묶음.
    pub(crate) fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// 프레임을 시작한다: 지난 프레임의 그리기 목록을 비운다.
    pub(crate) fn begin(&mut self) {
        self.draws.clear();
        self.drawn.clear();
        self.object_data.clear();
    }

    /// 그릴 물체 수.
    pub(crate) fn count(&self) -> u32 {
        u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
    }

    /// GPU에 올라간 메시 수.
    pub(crate) fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    /// 메시가 GPU에 올라가 있는지.
    pub(crate) fn has_mesh(&self, key: &MeshKey) -> bool {
        self.meshes.contains_key(key)
    }

    /// 묶음 하나를 그린다 (메시가 아직 없으면 건너뛴다).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, batch: &Batch) {
        let Some(mesh) = self.meshes.get(&batch.mesh) else {
            return;
        };
        pass.set_vertex_buffer(0, mesh.vertices.slice(..));
        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.count, 0, batch.first..batch.first + batch.count);
    }

    fn ensure_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: Option<&MeshData>,
    ) -> bool {
        if self.meshes.contains_key(key) {
            return true;
        }
        let built;
        let data = match data {
            Some(d) => d,
            None => match key.primitive() {
                Some(d) => {
                    built = d;
                    &built
                }
                None => return false,
            },
        };
        if let Err(error) = data.validate() {
            tracing::warn!(?key, %error, "메시를 그릴 수 없습니다");
            return false;
        }
        let vertices = interleave(data);
        let make = |label, bytes: &[u8], usage| {
            let buffer = gpu::buffer(device, label, (bytes.len() as u64).max(4), usage);
            queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let mesh = GpuMesh {
            vertices: make(
                "mesh vertices",
                bytemuck::cast_slice(&vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: make(
                "mesh indices",
                bytemuck::cast_slice(&data.indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: u32::try_from(data.indices.len()).unwrap_or(0),
        };
        evict_older_gltf(&mut self.meshes, key);
        self.meshes.insert(key.clone(), mesh);
        true
    }

    /// 휜 스킨 메시의 정점을 다시 올린다 (크기가 같으면 버퍼를 그대로 쓴다).
    fn update_skinned(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: &MeshData,
    ) {
        let vertices = interleave(data);
        let bytes: &[u8] = bytemuck::cast_slice(&vertices);
        match self.meshes.get(key) {
            Some(mesh) if mesh.vertices.size() == (bytes.len() as u64).max(4) => {
                queue.write_buffer(&mesh.vertices, 0, bytes);
            }
            _ => {
                self.meshes.remove(key);
                self.ensure_mesh(device, queue, key, Some(data));
            }
        }
    }

    /// 프레임 물체를 그릴 순서(불투명 먼저, 반투명은 먼 것부터)로 `draws`에 넣고 메시를 올린다.
    pub(crate) fn collect(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        models: &Assets<GltfModel>,
    ) {
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.extend(0..frame.objects.len());
        order.sort_by(|a, b| {
            let (a, b) = (&frame.objects[*a], &frame.objects[*b]);
            a.blend.cmp(&b.blend).then_with(|| {
                if a.blend {
                    b.depth.total_cmp(&a.depth)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
        for &index in &order {
            let object = &frame.objects[index];
            let gltf = match &object.mesh {
                MeshKey::Gltf(asset, _, mesh, primitive) => models
                    .get(AssetId(*asset))
                    .and_then(|m| m.meshes.get(*mesh as usize))
                    .and_then(|p| p.get(*primitive as usize))
                    .map(|(data, _)| data),
                _ => None,
            };
            if let Some(data) = &object.skinned {
                self.update_skinned(device, queue, &object.mesh, data);
            }
            let gltf = gltf.or(object.generated.as_deref());
            if !self.ensure_mesh(device, queue, &object.mesh, gltf) {
                continue;
            }
            self.object_data.push(object.uniform);
            self.drawn.push(index);
            self.draws.push(Draw {
                mesh: object.mesh.clone(),
                material: object.textures,
                blend: object.blend,
                double_sided: object.double_sided,
                shader: object.shader,
            });
        }
        self.order = order;
        let skinned: HashSet<&MeshKey> = frame
            .objects
            .iter()
            .filter(|o| o.skinned.is_some())
            .map(|o| &o.mesh)
            .collect();
        self.meshes
            .retain(|k, _| !matches!(k, MeshKey::Skinned(_)) || skinned.contains(k));
    }

    /// 물체·인스턴스 버퍼를 (모자라면 키워서) 올린다.
    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let needed = OBJECT_STRIDE * self.object_data.len().max(1) as u64;
        let needed_instances = INSTANCE_BYTES * self.instance_data.len().max(1) as u64;
        if self.objects.size() < needed || self.instances.size() < needed_instances {
            if self.objects.size() < needed {
                self.objects = storage_buffer(device, "3d objects", needed.next_power_of_two());
            }
            if self.instances.size() < needed_instances {
                self.instances =
                    storage_buffer(device, "3d instances", needed_instances.next_power_of_two());
            }
            self.group = object_group(device, &self.layout, &self.objects, &self.instances);
        }
        queue.write_buffer(&self.objects, 0, bytemuck::cast_slice(&self.object_data));
        queue.write_buffer(
            &self.instances,
            0,
            bytemuck::cast_slice(&self.instance_data),
        );
    }

    /// 절두체 안이고 가려지지 않은 그리기 번호와, 절두체 안 물체 수.
    fn visible(
        &self,
        frame: &Frame3d,
        camera: &[glam::Vec4; 6],
        tiles: Option<&Tiles>,
    ) -> (Vec<usize>, usize) {
        let sphere = |i: usize| frame.objects[self.drawn[i]].bounds;
        let mut in_view = 0;
        let visible = (0..self.draws.len())
            .filter(|&i| inside(camera, sphere(i)))
            .inspect(|_| in_view += 1)
            .filter(|&i| !tiles.is_some_and(|t| t.hides(sphere(i), frame.eye)))
            .collect();
        (visible, in_view)
    }

    /// 보이는 물체만 패스별 인스턴스 목록에 넣고 (메시·머티리얼·파이프라인) 묶음을 만든다.
    pub(crate) fn build_batches(
        &mut self,
        frame: &Frame3d,
        uniform: &FrameUniform,
        lists: &Lists<'_>,
    ) {
        self.instance_data.clear();
        self.batches.clear();
        let camera = frustum(Mat4::from_cols_array_2d(&uniform.view_proj));
        let sphere = |i: usize| frame.objects[self.drawn[i]].bounds;
        let (mut visible, in_view) = self.visible(frame, &camera, lists.tiles);
        let occluded = in_view - visible.len();
        let kind = |d: &Draw| {
            if d.blend {
                PbrKind::Blend
            } else if d.double_sided {
                PbrKind::DoubleSided
            } else {
                PbrKind::Opaque
            }
        };
        let keys: Vec<(bool, u8, u64, MaterialKey, u64, usize)> = self
            .draws
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let order = if d.blend { i } else { 0 };
                (
                    d.blend,
                    kind(d) as u8,
                    mesh_hash(&d.mesh),
                    d.material,
                    d.shader,
                    order,
                )
            })
            .collect();
        visible.sort_by_key(|&i| keys[i]);
        let mut triangles = 0u64;
        let mut batches = Vec::new();
        for &i in &visible {
            let d = &self.draws[i];
            triangles += self
                .meshes
                .get(&d.mesh)
                .map_or(0, |m| u64::from(m.count / 3));
            push_instance(
                &mut batches,
                &mut self.instance_data,
                (d.mesh.clone(), d.material, kind(d), d.shader),
                i,
            );
        }
        self.batches = batches;
        self.capture_batches.clear();
        if lists.capture {
            let mut all: Vec<usize> = (0..self.draws.len())
                .filter(|&i| !self.draws[i].blend)
                .collect();
            all.sort_by_key(|&i| keys[i]);
            let mut batches = Vec::new();
            for i in all {
                let d = &self.draws[i];
                push_instance(
                    &mut batches,
                    &mut self.instance_data,
                    (d.mesh.clone(), d.material, PbrKind::DoubleSided, 0),
                    i,
                );
            }
            self.capture_batches = batches;
        }
        self.shadow_batches.clear();
        let mut shadow_instances = 0;
        for layer in uniform.shadow_mats.iter().take(lists.shadow_layers) {
            let planes = frustum(Mat4::from_cols_array_2d(layer));
            let mut casters: Vec<usize> = (0..self.draws.len())
                .filter(|&i| !self.draws[i].blend && inside(&planes, sphere(i)))
                .collect();
            casters.sort_by_key(|&i| keys[i].2);
            let mut batches = Vec::new();
            for i in casters {
                shadow_instances += 1;
                push_instance(
                    &mut batches,
                    &mut self.instance_data,
                    (self.draws[i].mesh.clone(), [0; 5], PbrKind::Opaque, 0),
                    i,
                );
            }
            self.shadow_batches.push(batches);
        }
        self.stats = Stats3d {
            objects: u32::try_from(self.draws.len()).unwrap_or(u32::MAX),
            culled: u32::try_from(self.draws.len() - in_view).unwrap_or(u32::MAX),
            occluded: u32::try_from(occluded).unwrap_or(u32::MAX),
            batches: u32::try_from(self.batches.len()).unwrap_or(u32::MAX),
            triangles,
            shadow_batches: u32::try_from(self.shadow_batches.iter().map(Vec::len).sum::<usize>())
                .unwrap_or(u32::MAX),
            shadow_instances,
            lod: frame.lod,
        };
    }
}

fn object_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    objects: &wgpu::Buffer,
    instances: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let resources = [objects.as_entire_binding(), instances.as_entire_binding()];
    gpu::bind_group(device, "3d objects", layout, &resources)
}

fn storage_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::STORAGE;
    gpu::buffer(device, label, size.max(MIN_STORAGE_BYTES), usage)
}

fn mesh_hash(mesh: &MeshKey) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    mesh.hash(&mut h);
    h.finish()
}

/// 인스턴스 하나를 목록에 넣는다 (바로 앞 묶음과 열쇠가 같으면 이어 붙인다).
fn push_instance(
    batches: &mut Vec<Batch>,
    instances: &mut Vec<u32>,
    (mesh, material, kind, shader): (MeshKey, MaterialKey, PbrKind, u64),
    object: usize,
) {
    let at = u32::try_from(instances.len()).unwrap_or(u32::MAX);
    instances.push(u32::try_from(object).unwrap_or(u32::MAX));
    match batches.last_mut() {
        Some(b)
            if b.mesh == mesh
                && b.material == material
                && b.kind == kind
                && b.shader == shader
                && b.first + b.count == at =>
        {
            b.count += 1;
        }
        _ => batches.push(Batch {
            mesh,
            material,
            kind,
            shader,
            first: at,
            count: 1,
        }),
    }
}

/// 투영 행렬의 절두체 평면 여섯 (xyz = 안쪽 법선, w = 거리). 깊이 0..1 (reverse-Z도 같은 식).
fn frustum(m: Mat4) -> [glam::Vec4; 6] {
    let row = |i: usize| m.row(i);
    [
        row(3) + row(0),
        row(3) - row(0),
        row(3) + row(1),
        row(3) - row(1),
        row(2),
        row(3) - row(2),
    ]
}

/// 구(xyz 가운데, w 반지름)가 절두체에 걸치는가. 반지름이 음수면 늘 그린다.
fn inside(planes: &[glam::Vec4; 6], sphere: [f32; 4]) -> bool {
    if sphere[3] < 0.0 {
        return true;
    }
    let c = Vec3::new(sphere[0], sphere[1], sphere[2]);
    planes.iter().all(|p| {
        let n = p.truncate();
        let len = n.length();
        len <= 1e-9 || n.dot(c) + p.w >= -sphere[3] * len
    })
}

fn evict_older_gltf<V>(meshes: &mut HashMap<MeshKey, V>, key: &MeshKey) {
    match *key {
        MeshKey::Gltf(asset, version, ..) => {
            meshes.retain(
                |k, _| !matches!(*k, MeshKey::Gltf(a, v, ..) if a == asset && v != version),
            );
        }
        MeshKey::Generated(id, version) => {
            meshes
                .retain(|k, _| !matches!(*k, MeshKey::Generated(i, v) if i == id && v != version));
        }
        _ => {}
    }
}

/// 위치·법선·텍스처 좌표·탄젠트를 정점 하나씩 이어 붙인다.
fn interleave(data: &MeshData) -> Vec<f32> {
    let tangents = data.tangents_or_computed();
    let mut vertices: Vec<f32> = Vec::with_capacity(data.vertex_count() * VERTEX_FLOATS);
    for i in 0..data.vertex_count() {
        vertices.extend_from_slice(&data.positions[i]);
        vertices.extend_from_slice(&data.normals[i]);
        vertices.extend_from_slice(&data.uvs[i]);
        vertices.extend_from_slice(&tangents[i]);
    }
    vertices
}

pub(crate) fn vertex_layout() -> [wgpu::VertexAttribute; 4] {
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4]
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::evict_older_gltf;
    use crate::three::extract::MeshKey;

    #[test]
    fn reloaded_gltf_evicts_older_versions_of_the_same_model() {
        let mut meshes: HashMap<MeshKey, u8> = HashMap::new();
        for key in [
            MeshKey::Gltf(7, 1, 0, 0),
            MeshKey::Gltf(7, 1, 1, 0),
            MeshKey::Gltf(8, 1, 0, 0),
            MeshKey::Cube(1),
        ] {
            meshes.insert(key, 0);
        }
        let new = MeshKey::Gltf(7, 2, 0, 0);
        evict_older_gltf(&mut meshes, &new);
        meshes.insert(new, 0);
        let mut keys: Vec<String> = meshes.keys().map(|k| format!("{k:?}")).collect();
        keys.sort();
        assert_eq!(keys, ["Cube(1)", "Gltf(7, 2, 0, 0)", "Gltf(8, 1, 0, 0)"]);
        evict_older_gltf(&mut meshes, &MeshKey::Gltf(7, 2, 1, 0));
        assert_eq!(meshes.len(), 3);
    }
}
