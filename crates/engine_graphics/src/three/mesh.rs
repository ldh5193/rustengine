//! 메시: 원본(도형·glTF·코드 생성)과 정점 데이터.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;

/// 메시 출처.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum MeshSource {
    /// 정육면체 (한 변 `size` m, 가운데가 원점)
    Cube {
        /// 한 변 길이
        size: f32,
    },
    /// 구 (위도·경도 분할)
    Sphere {
        /// 반지름
        radius: f32,
        /// 경도 분할 수 (위도는 절반)
        segments: u32,
    },
    /// 바닥 (XZ 평면, 위가 +Y)
    Plane {
        /// 한 변 길이
        size: f32,
    },
    /// 코드로 만든 메시 (`GeneratedMeshes`의 열쇠, 지형 청크 등)
    Generated {
        /// 열쇠
        key: u64,
    },
    /// glTF 파일 안의 메시 하나
    Gltf {
        /// 파일
        asset: AssetRef,
        /// 메시 번호
        mesh: u32,
        /// 프리미티브 번호
        primitive: u32,
    },
}

impl Default for MeshSource {
    fn default() -> Self {
        Self::Cube { size: 1.0 }
    }
}

impl MeshSource {
    /// 기본 도형이면 메시 데이터를 만든다 (glTF는 에셋에서 온다 → `None`).
    #[must_use]
    pub fn primitive(&self) -> Option<MeshData> {
        match self {
            Self::Cube { size } => Some(MeshData::cube(*size)),
            Self::Sphere { radius, segments } => Some(MeshData::sphere(*radius, *segments)),
            Self::Plane { size } => Some(MeshData::plane(*size)),
            Self::Gltf { .. } | Self::Generated { .. } => None,
        }
    }
}

/// 3D 메시를 그린다 (`Transform` 위치에). 머티리얼이 없으면 흰색 무광.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Mesh3d {
    /// 메시 출처
    pub source: MeshSource,
}

impl Mesh3d {
    /// 정육면체.
    #[must_use]
    pub fn cube(size: f32) -> Self {
        Self {
            source: MeshSource::Cube { size },
        }
    }

    /// 구.
    #[must_use]
    pub fn sphere(radius: f32) -> Self {
        Self {
            source: MeshSource::Sphere {
                radius,
                segments: 32,
            },
        }
    }

    /// 바닥.
    #[must_use]
    pub fn plane(size: f32) -> Self {
        Self {
            source: MeshSource::Plane { size },
        }
    }
}

/// 코드로 만든 메시 하나와 (있으면) 구운 기본색 이미지.
#[derive(Debug, Clone)]
pub struct GeneratedMesh {
    /// 정점·인덱스
    pub data: std::sync::Arc<MeshData>,
    /// 바뀔 때마다 늘린다 (GPU 버퍼를 다시 올림)
    pub version: u32,
    /// `Assets<Image>` 안 기본색 이미지 번호 (머티리얼에 텍스처가 없을 때 씀)
    pub albedo: Option<u64>,
}

/// 코드로 만든 메시 (`MeshSource::Generated { key }`가 가리킨다).
#[derive(Debug, Clone, Default)]
pub struct GeneratedMeshes {
    /// 열쇠 → 메시
    pub meshes: std::collections::HashMap<u64, GeneratedMesh>,
}

impl GeneratedMeshes {
    /// 메시를 넣거나 바꾼다 (버전이 오른다).
    pub fn set(&mut self, key: u64, data: MeshData, albedo: Option<u64>) {
        let version = self.meshes.get(&key).map_or(1, |m| m.version + 1);
        self.meshes.insert(
            key,
            GeneratedMesh {
                data: std::sync::Arc::new(data),
                version,
                albedo,
            },
        );
    }
}

/// 한 메시의 정점·인덱스 (CPU). 삼각형은 반시계가 앞면.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// 위치 (m)
    pub positions: Vec<[f32; 3]>,
    /// 법선 (길이 1)
    pub normals: Vec<[f32; 3]>,
    /// 텍스처 좌표
    pub uvs: Vec<[f32; 2]>,
    /// 탄젠트 (xyz, w = 바이탄젠트 부호). 비면 그릴 때 UV로 계산한다
    pub tangents: Vec<[f32; 4]>,
    /// 삼각형 인덱스
    pub indices: Vec<u32>,
    /// 정점마다 관절 번호 넷 (스킨 메시만, 아니면 비어 있음)
    pub joints: Vec<[u16; 4]>,
    /// 정점마다 관절 가중치 넷 (합 1)
    pub weights: Vec<[f32; 4]>,
}

impl MeshData {
    /// 관절 행렬(메시 공간, 관절 순서)로 위치·법선을 옮긴 새 메시 (선형 블렌드 스키닝).
    /// 스킨이 없거나 관절 번호가 범위를 벗어난 정점은 그대로 둔다.
    #[must_use]
    pub fn skinned(&self, matrices: &[glam::Mat4]) -> Self {
        let mut out = Self {
            positions: Vec::with_capacity(self.positions.len()),
            normals: Vec::with_capacity(self.normals.len()),
            uvs: self.uvs.clone(),
            indices: self.indices.clone(),
            ..Self::default()
        };
        let tangents = self.tangents_or_computed();
        for (i, (p, n)) in self.positions.iter().zip(&self.normals).enumerate() {
            let (joints, weights) = (self.joints.get(i), self.weights.get(i));
            let mut m = glam::Mat4::ZERO;
            let mut total = 0.0;
            if let (Some(joints), Some(weights)) = (joints, weights) {
                for (j, w) in joints.iter().zip(weights) {
                    if *w > 0.0
                        && let Some(joint) = matrices.get(usize::from(*j))
                    {
                        m += *joint * *w;
                        total += w;
                    }
                }
            }
            let tangent = tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
            if total <= 1e-6 {
                out.positions.push(*p);
                out.normals.push(*n);
                out.tangents.push(tangent);
                continue;
            }
            let m = m * (1.0 / total);
            let t3 = m
                .transform_vector3(glam::Vec3::new(tangent[0], tangent[1], tangent[2]))
                .normalize_or_zero();
            out.tangents.push([t3.x, t3.y, t3.z, tangent[3]]);
            out.positions
                .push(m.transform_point3(glam::Vec3::from(*p)).to_array());
            out.normals.push(
                m.transform_vector3(glam::Vec3::from(*n))
                    .normalize_or_zero()
                    .to_array(),
            );
        }
        out
    }

    /// 탄젠트 (없으면 삼각형 UV 방향으로 계산, UV도 없으면 법선에 수직인 아무 방향).
    #[must_use]
    pub fn tangents_or_computed(&self) -> Vec<[f32; 4]> {
        let count = self.positions.len();
        if self.tangents.len() == count {
            return self.tangents.clone();
        }
        let mut tan = vec![glam::Vec3::ZERO; count];
        let mut bit = vec![glam::Vec3::ZERO; count];
        for tri in self.indices.as_chunks::<3>().0 {
            let corners = tri.map(|i| i as usize);
            if corners.iter().any(|i| *i >= count) {
                continue;
            }
            let pos = |i: usize| glam::Vec3::from(self.positions[corners[i]]);
            let uv =
                |i: usize| glam::Vec2::from(self.uvs.get(corners[i]).copied().unwrap_or([0.0; 2]));
            let (e1, e2) = (pos(1) - pos(0), pos(2) - pos(0));
            let (d1, d2) = (uv(1) - uv(0), uv(2) - uv(0));
            let det = d1.x * d2.y - d2.x * d1.y;
            if det.abs() < 1e-12 {
                continue;
            }
            let along_u = (e1 * d2.y - e2 * d1.y) / det;
            let along_v = (e2 * d1.x - e1 * d2.x) / det;
            for i in corners {
                tan[i] += along_u;
                bit[i] += along_v;
            }
        }
        (0..count)
            .map(|i| {
                let n = glam::Vec3::from(self.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]));
                let t = (tan[i] - n * n.dot(tan[i])).normalize_or_zero();
                let t = if t == glam::Vec3::ZERO {
                    n.any_orthonormal_vector()
                } else {
                    t
                };
                let w = if n.cross(t).dot(bit[i]) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                [t.x, t.y, t.z, w]
            })
            .collect()
    }

    /// 정점 수.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// 속성 수·인덱스 범위를 확인한다.
    ///
    /// # Errors
    /// 모양이 맞지 않으면 [`MeshError`].
    pub fn validate(&self) -> Result<(), MeshError> {
        let count = self.positions.len();
        if self.normals.len() != count || self.uvs.len() != count {
            return Err(MeshError::Mismatch {
                positions: count,
                normals: self.normals.len(),
                uvs: self.uvs.len(),
            });
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshError::NotTriangles(self.indices.len()));
        }
        if let Some(&index) = self.indices.iter().find(|i| **i as usize >= count) {
            return Err(MeshError::OutOfRange { index, count });
        }
        Ok(())
    }

    /// 정육면체 (면마다 정점 4개).
    #[must_use]
    pub fn cube(size: f32) -> Self {
        let h = size * 0.5;
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        let mut mesh = Self::default();
        for (n, u, v) in faces {
            let base = u32::try_from(mesh.positions.len()).unwrap_or(0);
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                mesh.positions
                    .push(std::array::from_fn(|i| (n[i] + u[i] * su + v[i] * sv) * h));
                mesh.normals.push(n);
                mesh.uvs
                    .push([f32::midpoint(su, 1.0), f32::midpoint(1.0, -sv)]);
            }
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        mesh
    }

    /// 바닥 (XZ 평면, 위 +Y).
    #[must_use]
    pub fn plane(size: f32) -> Self {
        let h = size * 0.5;
        Self {
            positions: vec![[-h, 0.0, h], [h, 0.0, h], [h, 0.0, -h], [-h, 0.0, -h]],
            normals: vec![[0.0, 1.0, 0.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Self::default()
        }
    }

    /// +Z를 보는 사각형 (XY, 한 변 `size`, 가운데가 원점).
    #[must_use]
    pub fn quad(size: f32) -> Self {
        let h = size * 0.5;
        Self {
            positions: vec![[-h, -h, 0.0], [h, -h, 0.0], [h, h, 0.0], [-h, h, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Self::default()
        }
    }

    /// 구. `segments`는 경도 분할 수 (3 이상), 위도는 그 절반.
    #[must_use]
    pub fn sphere(radius: f32, segments: u32) -> Self {
        let lon = segments.max(3);
        let lat = (lon / 2).max(2);
        let mut mesh = Self::default();
        for y in 0..=lat {
            #[expect(clippy::cast_precision_loss, reason = "분할 수는 작다")]
            let v = y as f32 / lat as f32;
            let theta = v * std::f32::consts::PI;
            for x in 0..=lon {
                #[expect(clippy::cast_precision_loss, reason = "분할 수는 작다")]
                let u = x as f32 / lon as f32;
                let phi = u * std::f32::consts::TAU;
                let n = [
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    -theta.sin() * phi.sin(),
                ];
                mesh.positions.push(n.map(|c| c * radius));
                mesh.normals.push(n);
                mesh.uvs.push([u, v]);
            }
        }
        let row = lon + 1;
        for y in 0..lat {
            for x in 0..lon {
                let a = y * row + x;
                let b = a + row;
                mesh.indices
                    .extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        mesh
    }
}

/// 메시 데이터 오류.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MeshError {
    /// 정점 속성 수가 다르다
    #[error("정점 속성 수가 다름: 위치 {positions}, 법선 {normals}, UV {uvs}")]
    Mismatch {
        /// 위치 수
        positions: usize,
        /// 법선 수
        normals: usize,
        /// UV 수
        uvs: usize,
    },
    /// 인덱스가 3의 배수가 아니다
    #[error("인덱스 {0}개는 삼각형으로 나뉘지 않음")]
    NotTriangles(usize),
    /// 인덱스가 정점 수를 넘는다
    #[error("인덱스 {index}가 정점 수 {count}를 넘음")]
    OutOfRange {
        /// 인덱스
        index: u32,
        /// 정점 수
        count: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera3d;

    fn check(mesh: &MeshData) {
        mesh.validate().unwrap();
        for n in &mesh.normals {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "법선 길이 {len}");
        }
        for tri in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| glam::Vec3::from(mesh.positions[tri[i] as usize]));
            let face = (b - a).cross(c - a);
            if face.length() < 1e-6 {
                continue;
            }
            let n = glam::Vec3::from(mesh.normals[tri[0] as usize]);
            assert!(
                face.dot(n) > 0.0,
                "앞면이 바깥을 향해야 함: {tri:?} {a} {b} {c} n={n}"
            );
        }
    }

    #[test]
    fn primitives_are_valid_and_face_outward() {
        let cube = MeshData::cube(2.0);
        check(&cube);
        assert_eq!((cube.vertex_count(), cube.indices.len()), (24, 36));
        assert!(
            cube.positions
                .iter()
                .all(|p| p.iter().all(|c| (c.abs() - 1.0).abs() < f32::EPSILON))
        );
        check(&MeshData::plane(10.0));
        let sphere = MeshData::sphere(0.5, 16);
        check(&sphere);
        assert!(
            sphere
                .positions
                .iter()
                .all(|p| ((p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 0.5).abs() < 1e-5)
        );
    }

    #[test]
    fn validation_catches_broken_meshes() {
        let mut mesh = MeshData::plane(1.0);
        mesh.indices.push(9);
        assert!(matches!(mesh.validate(), Err(MeshError::NotTriangles(7))));
        mesh.indices.extend_from_slice(&[0, 1]);
        assert!(matches!(
            mesh.validate(),
            Err(MeshError::OutOfRange { index: 9, .. })
        ));
        mesh.uvs.pop();
        assert!(matches!(mesh.validate(), Err(MeshError::Mismatch { .. })));
    }

    #[test]
    fn exposure_matches_physical_formula() {
        let camera = Camera3d::default();
        assert!((camera.exposure() - 0.001_002).abs() < 1e-5);
    }
}

#[cfg(test)]
mod skin_tests {
    use super::MeshData;

    #[test]
    fn skinning_blends_joint_matrices_by_weight() {
        let mesh = MeshData {
            positions: vec![[0.0, 1.0, 0.0], [0.0, 2.0, 0.0], [5.0, 0.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            indices: vec![0, 1, 2],
            tangents: Vec::new(),
            joints: vec![[0, 0, 0, 0], [0, 1, 0, 0], [9, 0, 0, 0]],
            weights: vec![
                [1.0, 0.0, 0.0, 0.0],
                [0.5, 0.5, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
            ],
        };
        let lift = glam::Mat4::from_translation(glam::Vec3::Y * 2.0);
        let out = mesh.skinned(&[glam::Mat4::IDENTITY, lift]);
        assert_eq!(out.positions[0], [0.0, 1.0, 0.0], "관절 0 = 제자리");
        assert_eq!(out.positions[1], [0.0, 3.0, 0.0], "반반이면 반만 올라감");
        assert_eq!(out.positions[2], [5.0, 0.0, 0.0], "없는 관절 번호는 그대로");
        assert_eq!(out.indices, mesh.indices);
    }

    #[test]
    fn tangents_follow_the_u_direction_of_the_texture() {
        let plane = MeshData::plane(2.0);
        for t in plane.tangents_or_computed() {
            assert!(
                (t[0] - 1.0).abs() < 1e-5 && t[1].abs() < 1e-5 && t[2].abs() < 1e-5,
                "{t:?}"
            );
            assert!((t[3].abs() - 1.0).abs() < 1e-6);
        }
        let sphere = MeshData::sphere(1.0, 12);
        let normals = &sphere.normals;
        for (t, n) in sphere.tangents_or_computed().iter().zip(normals) {
            let dot = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
            assert!(dot.abs() < 1e-3, "탄젠트는 법선에 수직");
        }
    }
}
