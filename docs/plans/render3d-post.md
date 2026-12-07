# M48 3D 성능·후처리 (2026-12-08)

넓은 3D 장면을 싸게 그리고(보이는 것만, 같은 것은 한 번에, 멀면 거칠게), 화면을 다듬는 후처리와 3D 파티클을 넣는다.
언리얼의 Frustum Culling·Instanced Static Mesh·LOD·Post Process Volume(Bloom·Auto Exposure·Color Grading·Vignette)·Niagara 스프라이트, 유니티의 Culling·GPU Instancing·LOD Group·Volume·Particle System에 대응한다.

## 설계

- **인스턴싱**: 물체 데이터(행렬·재질 값)를 storage 버퍼 배열 하나에 모두 올린다.
  - 패스마다 그릴 물체 번호 목록(`instances`)을 만들고, (파이프라인, 메시, 머티리얼)이 같은 연속 구간을 `draw_indexed` 한 번으로 그린다. 셰이더는 `instances[instance_index]`로 물체를 찾는다.
  - 예전에는 물체마다 동적 유니폼 오프셋으로 그리기 한 번씩이었다.
- **절두체 컬링**: 메시별 로컬 경계 구(축 상자 가운데, 가장 먼 정점)를 캐시하고, 물체 행렬로 옮겨 카메라 절두체 여섯 평면과 비교한다.
  - 그림자 층마다 그 층의 투영 절두체로 따로 거른다. 반투명은 그림자를 드리우지 않는다.
  - 스킨 메시는 휜 정점으로 경계를 다시 잰다.
- **LOD** `Lod3d { levels: [(distance, source)], cull }`: 카메라 거리마다 가장 먼 단계의 메시. `cull` 너머는 그리지 않는다 (Unity LOD Group의 Culled).
- **통계**: `render.graph` 자원 `stats3d`에 물체·컬링·LOD로 바꿈·거리로 뺌·그리기 호출·삼각형·그림자 그리기 호출·그림자 인스턴스가 나온다.
- **`PostProcess3d`** (전역 = `extent` 0, 아니면 엔티티 둘레 상자 + `blend_distance` 가장자리 섞기, `priority` 순서로 덮음):
  - `bloom_intensity`·`bloom_threshold`: M40의 블룸 단계를 HDR에 더한다 (패스 `bloom3d`).
  - `exposure_compensation`(EV).
  - `auto_exposure`·`adapt_speed`·`auto_range`(EV): HDR 로그 휘도를 64 → 16 → 4 → 1로 줄이고, 1×1 적응 텍스처에 블렌드 상수 `1 − e^(−dt × 빠르기)`로 섞는다. 톤매핑이 18% 회색에 맞춘다 (패스 `exposure3d`, 톤매핑이 `exposure`를 읽을 때만 남는다).
  - `contrast`·`saturation`·`temperature`·`vignette`: 톤매핑 셰이더에서.
  - 볼륨이 없으면 예전 그림과 같다 (GPU 테스트 수치 그대로).
- **3D 파티클** `ParticleEmitter3d { effect, scale(픽셀 → m, 기본 0.02), brightness(cd/m²) }`:
  - 같은 `*.particle.ron`을 3D로 돌린다. 이미터 로컬 +Y 원뿔(`spread`)로 뿜고, 효과 중력 (x, y)는 (x, y, 0)이다.
  - 엔진 시드로 결정적이다.
  - 입자는 `Billboards3d` 자원 → 카메라를 보는 사각형(`MeshKey::Quad`), 조명 없는 반투명 발광으로 그린다. 같은 이미지는 한 번에 그린다.
  - `particle.stats`의 입자 수에 3D도 들어간다.
- 예제:
  - viewer3d: 전역 후처리(블룸 0.35·비네트 0.25), 등불 위 모닥불(`effects/fire.particle.ron`).
  - `--forest N`: 3 m 격자 구 N개, 20 m 너머 8분할, 80 m 너머 안 그림.

## 결과

| 항목 | 확인 |
|---|---|
| GPU 테스트 (`engine_render` 10개) | 후처리 없을 때 PBR 수치 그대로, 그림자 층 배정 |
| `smoke-m48` (AI, MCP, viewer3d `--forest 10000`) | 물체 2303 중 절두체 컬링 1663, LOD로 바꿈 2094, 거리로 뺌 7775 → 그리기 호출 16 (삼각형 85070), 그림자 그리기 호출 80. 후처리 끄고 켠 바뀐 픽셀: 블룸 16606, 비네트 104465, 채도 309722. 노출 보정 +1: 평균 밝기 169 → 202. 카메라를 2 EV 어둡게 하면 87이지만 자동 노출을 켜면 131 / 129. 3D 파티클 입자 53 |
| 같은 숲 (디버그 빌드) | GPU 2.2 ms/프레임 |
| 기존 | `smoke-m9`(패스 순서에 `bloom3d`, viewer3d에 후처리 볼륨이 생겨서), `smoke-m21`(2D 파티클)·M45·M46·M47 통과 |

예산: `exe.server` 4.8 MB로 예산 4.5를 넘어 5.5로 올렸다 (glTF 스킨·애니메이션 읽기, 3D 애니메이터·파티클·후처리 데이터는 렌더 없는 서버에도 들어가는 엔진 공통 데이터).

하지 않은 것:
- GPU 컬링(계산 셰이더)·가림 컬링(occlusion).
- GPU 스키닝 (M45 CPU 그대로).
- LOD 사이 디더 전환.
- 파티클 정렬(같은 이미터 안 뒤에서 앞으로)·충돌·3D 파티클의 그림자 받기.
- 색 보정 LUT.
