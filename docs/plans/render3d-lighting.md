# M47 3D 재질·조명 (2026-12-08)

glTF 재질을 끝까지 그리고, Unity URP·UE 기본 장면에 있는 빛(스폿·점광원 그림자·해 캐스케이드)과 하늘·안개를 넣는다.
언리얼의 머티리얼(노멀·AO·발광·Blend Mode·Two Sided)·Spot Light·Cascaded Shadow·Sky Light·Exponential Height Fog, 유니티의 URP Lit·Spot Light·Shadow Cascades·Skybox·Fog에 대응한다.

## 설계

- **정점 탄젠트**: 정점이 위치·법선·UV·탄젠트(float 12개)가 됐다. glTF `TANGENT`가 없으면 삼각형 UV 방향으로 계산한다 (`MeshData::tangents_or_computed`). 스킨 메시도 탄젠트를 같이 휜다.
- **`Material3d` 추가 필드**:
  - `normal_texture`·`normal_scale`, `occlusion_texture`·`occlusion_strength`, `emissive_texture`
  - `alpha_mode: Opaque/Mask/Blend` + `alpha_cutoff`, `double_sided`
  - glTF 머티리얼의 같은 값을 그대로 읽는다.
- **머티리얼 바인드 그룹**: 텍스처 다섯 장(기본색·금속성 거칠기·노멀·차폐·발광)과 반복 선형 샘플러 하나. 텍스처 번호 다섯으로 캐시하고, 텍스처를 다시 올리면 비운다. 없는 노멀 맵은 평평한 1×1을 쓴다.
- **파이프라인 셋**:
  - 불투명: 뒷면 버림.
  - 양면: 뒷면이면 법선을 뒤집는다.
  - 반투명: 알파 섞기, 깊이 쓰지 않음, 카메라에서 먼 것부터 그린다.
  - 컷아웃은 불투명 파이프라인에서 `discard`한다.
- **빛**:
  - `SpotLight { color, intensity(lm), range, inner_angle, outer_angle, shadows }`(-Z 방향 원뿔, 안쪽~바깥 사이 부드럽게).
  - `PointLight.shadows`.
  - 점·스폿은 로컬 빛 16개 배열 하나로 셰이더에 간다.
- **그림자**: 깊이 텍스처 배열 하나(1024² × 12층).
  - 해 캐스케이드 3층: 카메라 앞 0~8·8~25·25~70 m 조각을 감싸는 구에 맞춘 직교 투영, 텍셀 단위로 맞춰 흔들림을 줄인다.
  - 그다음 그림자 켠 빛 순서로 스폿 1층·점광원 6층(큐브 면, 셰이더가 방향으로 면을 고름). 층이 모자라면 그 빛은 그림자 없이 비춘다.
  - 3×3 PCF, 법선 방향 바이어스.
- **`Sky3d`**: 세 색 그라데이션 또는 equirect 이미지(`image`), `brightness`(cd/m²), `lighting`(하늘이 물체를 비추는 정도).
  - 배경은 깊이가 비어 있는 곳에만 그린다 (불투명 뒤, 반투명 앞).
  - 하늘빛(IBL 근사): 확산은 법선 방향 하늘(가장 흐린 밉), 반사는 반사 방향을 거칠기만큼 흐린 밉 × 환경 BRDF(Karis 근사).
  - 이미지는 올릴 때 상자 필터 밉 체인을 만든다.
- **`Fog3d`**: `density`·`start`·`height_falloff`(높이 옅어짐)·색 × `brightness`. 물체 색에 섞는다 (하늘 배경은 그대로).
- 렌더 그래프·`render.graph`의 자원 설명에 그림자 층 수, 머티리얼 바인드 그룹 수, 하늘 상태가 나온다.
- 시험 에셋:
  - `assets/models/make_materials.py` → `materials.gltf`(벽돌 노멀·차폐, 잎 컷아웃 양면, 유리 반투명, 발광 글자판)와 `images/sky.png`.
  - viewer3d에 하늘 이미지·안개·스폿 라이트·점광원 그림자를 켰다. third_person에는 그라데이션 하늘·높이 안개.

## 결과

| 항목 | 확인 |
|---|---|
| GPU 테스트 (`engine_render` 10개) | 기존 PBR 밝기·금속성·거칠기 수치 그대로 + 그림자 층 배정(해 3 → 스폿 1 → 점광원 6, 넘치면 그림자 없음, 끈 빛) |
| `engine_graphics` 테스트 | 탄젠트가 UV의 u 방향, 법선에 수직 |
| `smoke-m47` (AI, MCP, viewer3d) | 값 하나를 끄고 켠 두 스크린숏의 바뀐 픽셀 (960×540) — 하늘 236694 / 안개 15616 / 스폿 라이트 6554 / 스폿 그림자 491 / 점광원 그림자 1008 / 노멀 맵 803 / 컷아웃 595 / 반투명 2326 / 발광 텍스처 2434 |
| 기존 | `smoke-m9`(해 그림자 켬·끔 어두운 픽셀 12002, 예전 13562 — 단일 2048 맵에서 1024 캐스케이드로), `smoke-m45`·`smoke-m46` 그대로 통과 |

하지 않은 것:
- HDR(.hdr·.exr) 하늘 이미지. 지금은 PNG(8비트) × 밝기다.
- 실제 하늘빛 사전 적분(구면 조화·GGX 사전 필터). 밉 흐림 근사다.
- 컷아웃 물체의 그림자 구멍(잎 그림자는 사각형).
- 반투명 물체의 그림자.
- 그림자 거리·해상도 설정 노출.
- 스크린 공간 차폐(SSAO)·반사(SSR).
- 빛 쿠키.
