# M49 지형 (2026-12-08)

야외 3D 게임의 땅: 높이 맵으로 언덕·골짜기를 만들고, 레이어 넷을 칠하고, 캐릭터가 걷고, 붓으로 고친다.
언리얼의 Landscape(높이 맵·페인트 레이어·Sculpt 도구), 유니티의 Terrain(Heightmap·Terrain Layer·Paint Texture·TerrainCollider)에 대응한다.

## 설계

- **`Terrain`** (`engine_terrain`, 엔진 기능 `terrain`; `physics3d`와 함께면 콜라이더도):
  - `size`(x·z m), `height`(높이 1.0 = m), `resolution`(높이 맵이 없을 때 한 변 정점 수), `chunk`(청크 한 변 칸 수)
  - `heightmap`(회색 PNG, 16비트면 그대로 65536단계), `splatmap`(RGBA = 레이어 넷 비율)
  - `layers`(색·반복 텍스처·`tiling` m), `albedo_size`, `roughness`
  - 엔티티 위치 = 최소 x·z 모서리, 높이 0.
- **그리기**: 지형을 청크(기본 32칸)로 나눠 메시를 만든다.
  - 새 범용 경로 `MeshSource::Generated { key }` + `GeneratedMeshes` 자원을 쓴다. 코드로 만든 메시와 구운 기본색 이미지를 등록하고, 버전이 오르면 GPU 버퍼를 다시 올린다 (Unity `Mesh` API에 해당).
  - 청크는 지형의 `Transient` 자식이라 저장되지 않는다.
  - 레이어는 CPU에서 기본색 이미지 하나로 굽는다 (스플랫 비율 × 반복 텍스처 × 색, 선형 공간에서 섞음).
  - 일반 PBR 파이프라인으로 그리므로 그림자·하늘빛·안개·컬링·인스턴싱이 그대로 적용된다.
- **충돌**: `Shape3d::HeightField { rows, cols, heights, size }`(rapier 높이장)를 지형 엔티티에 붙인다. 캐릭터 컨트롤러·광선·강체가 그대로 쓴다.
- **편집**: `Terrain::brush`(부드러운 반지름 감쇠)·`paint`, `height_at(x, z)`(쌍선형).
  - 높이를 고치면 메시·콜라이더를, 칠하면 기본색만 다시 만든다.
  - 명령 (월드 좌표):
    - `terrain.raise {"entity", "x", "z", "radius", "amount"(m, 음수 = 낮춤)}`
    - `terrain.flatten {.., "height"?}`
    - `terrain.paint {.., "layer", "strength"?}`
    - `terrain.height {"entity", "x", "z"}`
    - `terrain.save` → 높이 맵을 16비트 PNG, 스플랫 맵을 RGBA PNG로 원래 경로에 쓴다.
- 시험 에셋: `assets/terrain/make_terrain.py`(골짜기 높이 맵·스플랫·풀·흙·바위·모래), 씬 `scenes/terrain.scene.ron`(`cargo run -p third_person -- --scene scenes/terrain.scene.ron`).

## 결과

| 항목 | 확인 |
|---|---|
| `engine_terrain` 테스트 | 붓 가운데 = 정확히 0.5 × 높이, 가장자리는 덜, 붓 밖 그대로, 칸 사이 선형, 칠하면 그 레이어로 비율이 옮고 합 1 유지, 16비트 PNG 왕복 오차 < 1e-4 |
| `smoke-m49` (AI, MCP, third_person 골짜기) | 캐릭터가 지형 위 2.41 m (지형 높이 2.40) → `terrain_raise` 반지름 8 +3 m: 2.40 → 5.40, 광선도 5.40 → W 3초로 언덕을 올라 5.18 m → `terrain_paint` 바위: 바뀐 픽셀 140451 → `terrain_flatten` 2.40 → `terrain_save` 2파일 (에셋 복사본에) |

하지 않은 것:
- 에디터 붓 화면 (M50).
- 지형 LOD·구멍.
- GPU 스플랫(지금은 CPU로 구운 한 장이라 가까이서 흐리다).
- 나무·풀 심기.
- 높이장 위 내비메시 (M51).
