# M33 그리기 순서·렌더 보간·픽셀 퍼펙트

2D 게임에서 바로 부딪히는 세 가지를 채운다.
- 탑다운에서 아래쪽 물체를 앞에 그리는 정렬이 없었다. 그리기 순서는 z 하나뿐이었다.
- 물리가 60Hz 고정 틱으로 돌아서 주사율이 다른 화면에서는 움직임이 끊겨 보였다.
- 픽셀 아트용 정수 배율이 없었다.

언리얼의 Translucency Sort Priority·물리 보간, 유니티의 Sorting Layer·Order in Layer·Transparency Sort Axis·Rigidbody2D Interpolate·Pixel Perfect Camera에 대응한다.

## 설계

### 정렬
- 리소스 `SortingLayers`는 레이어 이름과 y 정렬 여부를 그리는 순서대로 담는다. 기본값은 `background`, `default`, `foreground`이다.
- 그리는 순서는 레이어 → `order` → y 정렬 → z이다.
  - y 정렬 레이어에서는 피벗 y가 작은(아래쪽) 것을 나중에, 즉 앞에 그린다.
  - y 정렬이 아닌 레이어는 예전처럼 z로 정한다.
  - 이름이 비었거나 모르는 레이어는 `default`로 본다.
- 정렬 필드를 가진 것:
  - `Sprite.layer`·`order`
  - 타일 층 `sort_layer`·`order`
  - `ParticleEmitter.layer`·`order`
  - 렌더러는 묶음(`SpriteBatch.layer`·`order`)과 낱개 스프라이트를 같은 열쇠(`SortKey`)로 섞어 그린다.
- 명령 `render.layers {"name"?, "y_sort"?, "before"?}`: 인자를 빼면 목록을 돌려준다. 이름을 주면 레이어를 넣거나 y 정렬을 바꾼다.

### 렌더 보간
- `Interpolate` 컴포넌트는 루트 엔티티에만 붙인다.
- 고정 틱 맨 앞(`FixedUpdate`의 첫 시스템)에서 지난 `Transform`을 기록한다. 보간된 전역 트랜스폼은 이때 실제 값으로 되돌린다. 그래서 물리가 읽는 자식 콜라이더 위치는 시뮬레이션 값 그대로다.
- `PostUpdate`의 전파 뒤에 지난 틱과 이번 틱을 `Time::fixed_overstep()` 비율로 섞는다. 위치는 선형, 회전은 구면 보간이다. 결과는 `GlobalTransform`(자식 포함)에만 쓴다.
  - `Transform`은 시뮬레이션 값 그대로다.
  - 카메라 따라가기처럼 `GlobalTransform`을 읽는 것은 보간된 값을 본다. 그래서 카메라도 부드럽다.
- 화면은 최대 한 틱 늦다. 헤드리스처럼 프레임마다 정확히 한 틱이면 계수는 0이고 지난 틱을 그린다.
- 순간 이동 뒤에는 `teleport()`를 부른다.
- 명령 `render.interpolation {"entity"}`: `previous`·`current`·`drawn`·`alpha`.

### 픽셀 퍼펙트
- `Camera2d.resolution`(0이면 끔)을 정하면 화면에 기준 해상도가 들어가는 가장 큰 정수 배율을 쓴다(`effective_zoom`).
- 카메라 중심과 스프라이트 피벗은 월드 1단위(= 이미지 1픽셀)에 맞춘다.
- 남는 화면은 레터박스로 가리지 않고 월드를 더 보여 준다.

## 결과 (2026-12-04)

| 항목 | 확인 |
|---|---|
| 정렬 | 테스트: 레이어 → order → y 정렬(아래가 앞) → z, 모르는 레이어 = default |
| 보간 | 테스트: 1.5틱 프레임에서 그린 위치가 두 틱 사이(5 → 20)이고 자식도 따라옴. `Transform`은 시뮬레이션 값(30) 그대로 |
| 픽셀 퍼펙트 | 테스트: 320×180 기준이면 1280×720 → 4, 1300×700 → 3, 작은 창 → 1 |
| `smoke-m33` (AI, MCP, tiles) | 겹친 빨강(위, z 6)·초록(아래, z 5) 사각형: z로는 빨강 → `render_layers`로 actors를 y 정렬 레이어로 만들면 초록 → `order: 1`이면 다시 빨강 (스크린숏 가운데 픽셀). 기준 400×200 → `camera_status` 배율 2·`pixel_perfect`. Roller에 `Interpolate` → 지난 틱 x -45.40, 이번 틱 -44.58, 계수 0, 그린 위치 -45.40 |
| 예제 | physics_sandbox Hero에 `Interpolate` |

하지 않은 것:
- 레터박스(남는 화면 가리기)와 저해상도 렌더 타깃 업스케일. 지금은 위치만 맞추므로 회전한 스프라이트는 픽셀이 어긋난다.
- 자식 엔티티 하나만 보간하기.
- 보간의 외삽(extrapolation) 모드.
- 정렬 레이어를 프로젝트 설정 파일로 저장하기. 지금은 게임 코드나 `render.layers`로 정한다.
