//! 3D 그리기 데이터: 카메라, 메시, 머티리얼, 광원. 오른손 Y-up, 1 = 1m, 카메라·해는 -Z를 본다.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;

use crate::Color;

/// 3D 카메라 (원근 투영). 여럿이면 `order`가 큰 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera3d {
    /// 세로 시야각 (도)
    pub fov_degrees: f32,
    /// 가까운 평면 (m)
    pub near: f32,
    /// 노출 EV100. 클수록 어둡게 찍힌다
    pub exposure_ev100: f32,
    /// 우선순위
    pub order: i32,
}

impl Default for Camera3d {
    fn default() -> Self {
        Self {
            fov_degrees: 60.0,
            near: 0.05,
            exposure_ev100: 9.7,
            order: 0,
        }
    }
}

impl Camera3d {
    /// 노출 EV100 → 곱할 배율 (물리 기반: 1 / (1.2 · 2^EV100)).
    #[must_use]
    pub fn exposure(&self) -> f32 {
        1.0 / (1.2 * self.exposure_ev100.exp2())
    }
}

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

/// PBR 머티리얼 (glTF metallic-roughness).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Material3d {
    /// 기본색 (선형). 텍스처가 있으면 곱한다
    pub base_color: Color,
    /// 기본색 텍스처 (sRGB)
    pub base_color_texture: Option<AssetRef>,
    /// 금속성 0(비금속)..1(금속)
    pub metallic: f32,
    /// 거칠기 0(거울)..1(무광)
    pub roughness: f32,
    /// 금속성(B)·거칠기(G) 텍스처 (선형). 값에 곱한다
    pub metallic_roughness_texture: Option<AssetRef>,
    /// 스스로 내는 빛 (선형 색, cd/m²)
    pub emissive: Color,
    /// 스스로 내는 빛의 세기
    pub emissive_strength: f32,
    /// 조명 없이 기본색 그대로
    pub unlit: bool,
}

impl Default for Material3d {
    fn default() -> Self {
        Self {
            base_color: Color::WHITE,
            base_color_texture: None,
            metallic: 0.0,
            roughness: 0.5,
            metallic_roughness_texture: None,
            emissive: Color::rgba(0.0, 0.0, 0.0, 1.0),
            emissive_strength: 0.0,
            unlit: false,
        }
    }
}

impl Material3d {
    /// 색만 정한 무광 머티리얼.
    #[must_use]
    pub fn color(base_color: Color) -> Self {
        Self {
            base_color,
            ..Self::default()
        }
    }
}

/// 해 (평행광). 방향 = `Transform`의 -Z, 세기는 lux.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 조도 (lux)
    pub illuminance: f32,
    /// 그림자를 드리운다 (해 하나만)
    pub shadows: bool,
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            illuminance: 10_000.0,
            shadows: true,
        }
    }
}

/// 점광원. 세기는 lumen, `range` 밖은 0.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 광속 (lumen)
    pub intensity: f32,
    /// 영향 반경 (m)
    pub range: f32,
}

impl Default for PointLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 100_000.0,
            range: 20.0,
        }
    }
}

/// 사방에서 오는 고른 빛. 여럿이면 처음 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AmbientLight {
    /// 색 (선형)
    pub color: Color,
    /// 밝기 (cd/m²)
    pub brightness: f32,
}

impl Default for AmbientLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            brightness: 300.0,
        }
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
    /// 삼각형 인덱스
    pub indices: Vec<u32>,
    /// 정점마다 관절 번호 넷 (스킨 메시만, 아니면 비어 있음)
    pub joints: Vec<[u16; 4]>,
    /// 정점마다 관절 가중치 넷 (합 1)
    pub weights: Vec<[f32; 4]>,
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
            if total <= 1e-6 {
                out.positions.push(*p);
                out.normals.push(*n);
                continue;
            }
            let m = m * (1.0 / total);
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

impl MeshSource {
    /// 기본 도형이면 메시 데이터를 만든다 (glTF는 에셋에서 온다 → `None`).
    #[must_use]
    pub fn primitive(&self) -> Option<MeshData> {
        match self {
            Self::Cube { size } => Some(MeshData::cube(*size)),
            Self::Sphere { radius, segments } => Some(MeshData::sphere(*radius, *segments)),
            Self::Plane { size } => Some(MeshData::plane(*size)),
            Self::Gltf { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
