# 3D 렌더러 마일스톤 계획 (M9)

> 날짜: 2026-11-26 · 상태: **M9 완료 (2026-11-26)** — 결과는 §6
> 근거: `docs/DESIGN.md` §4.5 (2D + 3D 통합: 오른손 Y-up, 트랜스폼 공유, `Projection`), §4.13 (카메라 기준 상대 좌표), §5 (`render.graph`), §9 "M9 이후" 미결정 (렌더링 방식, 색 공간·HDR·톤매핑, 셰이더 언어)

## 1. 목표와 완료 기준

텍스트 씬(RON) 또는 glTF로 만든 3D 장면을 **PBR 조명과 그림자**로 그린다. 2D 스프라이트·디버그 선·UI는 그 위에 그대로 얹힌다.

- `examples/viewer3d`: glTF 모델 + 기본 도형(상자·구·바닥) + 해·점광원 + 그림자, 마우스로 궤도 카메라.
- AI 스모크: 오프스크린 스크린숏의 픽셀로 "빛을 받는 면이 반대 면보다 밝다", "그림자 자리가 어둡다"를 확인하고, `render_graph`로 이번 프레임의 패스 순서·그리기 수를 읽는다.
- 예산: 상자 1000개 장면의 CPU 프레임 비용을 `cargo xtask budget`에 추가.

UE 비교: StaticMeshComponent + Material Instance(기본 PBR 머티리얼), Directional/Point Light, 포워드 셰이딩 경로, 노출·톤매퍼(ACES), `r.Shadow`, `ProfileGPU`/RDG 패스 목록.

## 2. 결정 (§9 "M9 이후" 미결정 해소)

| 항목 | 결정 | 이유 |
|---|---|---|
| 렌더링 방식 | **포워드** (클러스터 없이 광원 수 제한: 해 1~4, 점광원 16) | 구조가 단순하고 투명·MSAA가 쉽다. 광원이 많아지면 포워드+(타일·클러스터)로 확장 |
| 색 공간 | 선형 HDR(`Rgba16Float`)에서 조명 → 노출 → **ACES 근사 톤매핑** → sRGB | 물리 단위 광원(lux, lumen)을 쓰려면 HDR이 필요 |
| 셰이더 언어 | **WGSL 고정** | wgpu 기본, 도구 추가 없음. Slang은 필요가 생기면 |
| 메시 표현 | 컴포넌트 `Mesh3d { source }`: `Cube`/`Sphere`/`Plane` 기본 도형 또는 glTF 안의 메시 | 텍스트 씬에서 바로 쓸 수 있게 (에셋 없이 상자 하나) |
| 머티리얼 | 컴포넌트 `Material3d` (glTF metallic-roughness와 같은 값) | glTF를 그대로 옮기고, 텍스트로 고칠 수 있게 |
| 렌더 그래프 | 프레임마다 패스(읽기·쓰기 자원)를 선언 → 의존 순서 정렬 + 쓰이지 않는 패스 제거 → `render.graph`로 덤프 | UE RDG의 핵심(선언 → 정렬·컬링 → 실행)만. 자원 별칭·비동기 컴퓨트는 나중 |
| 정밀도 | 모델 행렬의 이동은 **f64로 카메라 위치를 뺀 뒤** f32 (2D와 같은 규칙) | §4.13 |

## 3. 단계

### G0. 3D 기반
| 항목 | 내용 | UE 대응 |
|---|---|---|
| `Camera3d` | 원근(fov, near, far) / 직교, `order`. 위치는 `Transform`(f64) | CameraComponent |
| `Mesh3d` | `source: Cube(size) / Sphere(radius, segments) / Plane(size) / Gltf(asset, mesh, primitive)` | StaticMeshComponent |
| 메시 데이터 | `engine_graphics::MeshData` (위치·법선·UV·인덱스, wgpu 없음) — 도형 생성 함수 + 검증 | FStaticMeshLODResources |
| 패스 | 깊이 버퍼, 불투명 3D 패스 → 기존 2D 패스가 위에 | 기본 패스 |
| 렌더 그래프 | `RenderGraph` 선언·정렬·컬링, `render.graph` 명령 | RDG, `r.RDG.Debug` |

- 완료: 텍스트 씬의 상자·구가 원근 카메라로 깊이 순서대로 그려지고, 카메라를 원점에서 1e7 떨어뜨려도 떨리지 않는다(스크린숏 비교). `render_graph`가 패스 목록을 돌려준다.

### G1. PBR과 HDR
| 항목 | 내용 |
|---|---|
| `Material3d` | base_color(+텍스처), metallic, roughness(+텍스처), emissive, unlit, alpha 모드(불투명·마스크) |
| 광원 | `DirectionalLight`(lux), `PointLight`(lumen, range), `AmbientLight` 리소스 |
| BRDF | Cook-Torrance: GGX 분포 + Smith 가시성 + Schlick 프레넬, 램버트 확산 (learnopengl / Filament 문서 식) |
| HDR | `Rgba16Float` 3D 대상 → 노출(EV100) → ACES 근사 → sRGB 메인 텍스처 |

- 완료: 금속도·거칠기를 바꾼 구 격자가 기대대로 보인다 (거칠수록 하이라이트가 넓고 어둡다 — 스크린숏 픽셀로 확인). CPU에 같은 BRDF를 구현해 몇 점의 값을 셰이더 결과와 비교.

### G2. glTF
| 항목 | 내용 |
|---|---|
| 임포트 | `gltf` 크레이트 (.gltf + .bin / .glb, 임베디드 이미지) → `MeshData`들 + 머티리얼 + 노드 계층 |
| 에셋 | `.meta` 사이드카(`importer: gltf`), UID, 핫 리로드 (M4 경로 그대로) |
| 씬에 놓기 | `GltfScene { asset }` 컴포넌트 → 로드되면 자식 엔티티(`Mesh3d`+`Material3d`+`Transform`)로 펼침 | UE: 레벨에 StaticMesh 액터를 놓기 |
| 좌표 | glTF는 오른손 Y-up = 엔진과 같다 (변환 없음) |

- 완료: 저장소에 넣은 작은 glTF(직접 생성, 라이선스 문제 없음)가 씬에서 그려지고, `rengine asset check`가 참조를 확인한다.

### G3. 그림자, 예제, 측정
| 항목 | 내용 |
|---|---|
| 그림자 | 해(DirectionalLight) 1개의 그림자 맵(직교 투영, 카메라 주변 영역), 3×3 PCF, 깊이 바이어스 | `r.Shadow.*` |
| 예제 | `examples/viewer3d` — 궤도 카메라(마우스 드래그·휠), F3 디버그 |
| AI 스모크 | 위 §1 |
| 예산 | 상자 1000개 CPU 프레임 비용 |

## 4. 하지 않는 것 (M9)
스켈레탈 애니메이션, 노멀맵(탄젠트 생성 포함), IBL·환경맵, 캐스케이드 그림자, 점광원 그림자, 투명 정렬(반투명), 포스트 프로세스(블룸 등), GPU 컬링·인스턴싱 최적화, LOD. 필요해지는 순서대로.

## 5. 위험
- **CI에 GPU가 없다**: 렌더 결과는 로컬 스모크(오프스크린 스크린숏)로만 확인된다. CPU 쪽(메시 생성, glTF 파싱, 그래프 정렬, BRDF 기준값)은 단위 테스트로.
- `gltf` 크레이트 의존성 크기 → 예산 확인 (`hello`·`server` 예산은 3D 기능을 켜지 않으면 영향 없게 기능으로 분리).

## 6. 결과

| 단계 | 결과 |
|---|---|
| G0 + G1 (+ 해 그림자 핵심) | 통과. `Camera3d`·`Mesh3d`(상자·구·바닥)·`Material3d`·`DirectionalLight`·`PointLight`·`AmbientLight` (모두 씬 컴포넌트), reverse-Z 깊이, HDR(`Rgba16Float`) → 노출 → ACES → sRGB, 2D는 그 위에. 렌더 그래프: 선언 → 선택 패스·입력 없는 패스·출력에 닿지 않는 패스 제거 → 처음 쓰는 패스가 지움 (단위 테스트 3개), `render_graph` 명령. **GPU 테스트**: 정면 판을 오프스크린으로 그려 가운데 픽셀이 CPU로 계산한 PBR → 노출 → ACES → sRGB 값과 4가지 재질에서 ±2/255 안 (GPU가 없으면 건너뜀). 정밀도: 카메라·물체가 원점에서 1e7 m 떨어져도 GPU로 가는 상대 위치가 원점 근처와 비트 단위로 같음. `examples/viewer3d` + `assets/scenes/viewer3d.scene.ron` |

| G2 | 통과. `gltf` 크레이트(이미지·base64 기능 끔) + 직접: data URI base64, 외부 `.bin`, GLB, PNG 이미지(`decode_png`), 법선이 없으면 면 법선 평균. `.gltf`/`.glb` → `.meta`(`importer: gltf`, UID `mdl_`). 이미지는 **하위 에셋** `mdl_…#image0` (`AssetServer::resolve`가 `uid#이름`·`경로#이름`을 앎). `GltfScene { asset }` → 노드 계층을 자식(`Transform` + 프리미티브마다 `Mesh3d` + `Material3d`)으로 펼침, 자식은 새 `Transient` 표시라 씬 저장·재시작 정리에서 빠짐 (씬 파일에는 `GltfScene` 한 줄). 파일이 바뀌면 다시 읽고 버전을 올려 다시 펼침 (렌더러 메시 캐시 키에 버전). 테스트 모델 `assets/models/lantern.gltf`는 `make_lantern.py`로 직접 만듦 (체커 텍스처 상자 + 발광 팔면체 자식). 테스트: `.gltf`·GLB 같은 결과, 깨진 파일 거부, 펼치기·하위 에셋 이미지·씬 저장 제외. viewer3d 장면을 `rengine asset check --schema`로 검사하도록 `xtask` 추가 |

| G3 | 통과. 그림자: 범위 ±25 → ±12 m (텍셀 2.4 → 1.2 cm), 3×3 → 4×4 PCF(반 텍셀 어긋나게 + 비교 샘플러) → 상자 그림자 가장자리 계단이 사라짐 (스크린숏으로 확인). AI 스모크(`cargo xtask smoke`의 M9 단계): `render_graph` 순서 shadow → opaque3d → tonemap → main2d (물체 17), glTF 프리미티브 `Glow#0`, 해 그림자 켬/끔 화면 비교 — 켠 쪽만 어두운 픽셀 9531개·밝아진 픽셀 0개, 끄면 shadow 패스가 "그릴 것 없음"으로 빠짐, 해를 끄면 평균 밝기 133 → 56. 예산(`cargo xtask budget`, 보고만): 상자 1000개가 프레임당 약 1.07 ms 추가 (오프스크린 1280×720, 그림자 포함 그리기 2000번, GPU 포함), 기본 장면 174 µs |

### G3 메모
- 3D가 없는 서버 빌드의 빈 프레임 비용이 969 → 1147 ns로 늘었던 원인: glTF 펼치기 시스템이 할 일이 없어도 리소스 셋을 꺼냈다 넣었다 → 할 일이 없으면 바로 돌아가게 고쳐 1015 ns (측정 오차 수준).
- 카메라가 움직이면 그림자 가장자리가 반짝일 수 있다 (그림자 맵 원점을 텍셀 격자에 맞추지 않음 — 카메라 기준 좌표라 월드 고정 격자가 필요). 캐스케이드와 함께 할 일.
- 물체마다 그리기 호출 1번 (인스턴싱 없음) — 1000개에서 1 ms. 같은 메시·머티리얼을 묶는 인스턴싱은 필요할 때.

### G2 메모
- **glTF 발광이 거의 안 보인다:** glTF의 발광은 "1 = 화면 최대 밝기" 같은 상대값인데, 엔진은 물리 단위(cd/m²) × 노출이라 EV100 10.7에서 0.0005배가 된다. 변환 배율(예: 노출 보정)은 G3 이후 결정.
- 핫 리로드 경로(`take_changed("gltf")` → 다시 읽기·펼치기)는 있지만 자동 테스트는 없다 (파일 감시가 필요).
- JPEG·KTX2 이미지, 스키닝·애니메이션, 정점 색, 두 번째 UV, `KHR_texture_transform`은 아직 없다.
- 의존성: `gltf`가 GPU 없는 `engine_graphics`에 들어가 서버 빌드도 커짐 (실행 파일 2.9 → 3.6MB / 예산 4.0, 의존성 60 → 65 / 80). 예산에 가까워지면 `gltf`를 기능으로 분리.

### G0·G1에서 바꾼 것
- 그림자 맵(해 1개, 2048², 3×3 PCF, 법선 방향 밀기 + 깊이 바이어스, 앞면 버리기)을 G3에서 하지 않고 셰이더를 만들 때 함께 넣었다 — 같은 셰이더를 두 번 고치지 않으려고. G3에는 그림자 품질(가장자리 계단)과 예제·스모크·예산이 남는다.
- 첫 스크린숏에서 해 10000 lux + EV100 9.7이 ACES와 만나 바닥이 거의 흰색이었다 → 뷰어 장면은 EV100 10.7. 해를 카메라 반대편으로 옮겨 그림자가 보이게 했다 (AI가 MCP `component_set`으로 노출을 바꿔 가며 맞춤).
- 직교 투영 카메라는 아직 없다 (`Camera3d`는 원근만).
