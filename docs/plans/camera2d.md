# M26 2D 카메라

| UE / Unity | rustengine (`engine_graphics::camera`) |
|---|---|
| Spring Arm 지연 / Cinemachine Follow·Dead Zone·Damping | `CameraFollow { target, offset, deadzone, smoothing }` |
| Cinemachine Confiner 2D / 레벨 경계 | `CameraFollow.bounds_min`·`bounds_max` (축마다) |
| Camera Shake (Perlin) / Cinemachine Impulse | `CameraShake { trauma, decay, amplitude, frequency }`, `add_trauma` |
| Pixel Perfect Camera | `Camera2d.pixel_snap` |
| `ScreenToWorldPoint` / `DeprojectScreenToWorld` | `Res<CameraView2d>`의 `screen_to_world`·`world_to_screen`·`visible` |

## 1. 동작

- 순서 (PostUpdate, 트랜스폼 전파 뒤): 따라가기 → 흔들림 → 화면 카메라(`CameraView2d`) 정하기. 렌더러는 `CameraView2d`만 본다.
- 따라가기: 대상 `GlobalTransform` + `offset` = 목표. 데드존 밖으로 나간 만큼만 당기고, `1 - e^(-dt/smoothing)` 비율로 다가간다 (프레임 속도와 무관). 첫 프레임은 바로 목표로. 경계: 화면 반폭만큼 안쪽으로 자르고, 맵이 화면보다 작은 축은 가운데.
- 카메라 `Transform`과 `GlobalTransform`을 함께 쓴다 → 같은 프레임에 그려짐 (카메라는 부모 없는 루트여야 한다).
- 흔들림: 트라우마²×진폭 × 매끄러운 값 잡음(게임 시간 기준, 엔티티별 씨앗) → 헤드리스에서 결정적. 트라우마는 `decay`/초로 준다. 흔들림은 화면에만 더해지고 카메라 `Transform`은 그대로라 따라가기와 싸우지 않는다.
- 픽셀 스냅: 화면 중심을 월드 `1/zoom` 단위로 반올림 → 확대한 픽셀 아트가 카메라 이동 중에 떨리지 않는다.
- `Viewport` 리소스: 렌더 대상 크기 (창·오프스크린, 렌더러가 매 프레임 갱신).

## 2. 명령

- `camera.status {"x"?, "y"?}` → 화면 카메라 엔티티·중심·배율·화면 크기·보이는 월드 영역·따라가기(대상·찾음)·흔들림(트라우마·오프셋), `x`,`y`를 주면 그 픽셀의 월드 위치 `world_at`.
- `camera.shake {"trauma": 0.5}` → 화면 카메라에 트라우마 (없으면 `CameraShake` 기본값을 붙임).

## 3. 결과 (2026-12-03)

- tiles 카메라: `CameraFollow`(Roller, 데드존 24×16, 맵 경계) + `pixel_snap`. 기본 배율 3에서는 맵이 화면과 같아 가운데 고정 (기존 스크린숏 스모크 그대로 통과), 배율을 올리면 따라간다.
- 렌더러는 카메라 쿼리 대신 `CameraView2d`를 읽고, `Viewport`를 창·오프스크린 크기로 채운다.
- 테스트 (tiles 시나리오): 배율 6에서 4초 동안 맵 밖이 한 번도 보이지 않고 카메라가 데드존 + 지연(속도 × 시간 상수) 안에서 공을 따라감, 흔들림은 화면에만 더해지고 1초 안에 사라짐.
- `smoke-m26` 통과: 배율 6에서 120틱 카메라 30.7 이동·맵 밖 0, 공의 월드 위치를 화면 좌표로 바꾼 자리 5×5 픽셀이 모두 동전 노랑(25/25) → 좌표 변환이 실제 그림과 맞음, `camera_shake` 뒤 오프셋 (-6.5, 4.5), 1초 뒤 트라우마 0.

하지 않은 것: 화면 분할·여러 뷰포트(지금은 우선순위 최고 카메라 하나), 카메라 회전·흔들림 회전, 스프라이트 위치까지 맞추는 완전한 픽셀 퍼펙트(정수 배율 업스케일 렌더 타깃), 여러 대상 묶어 보기(Target Group), 경계를 콜라이더 모양으로, Luau `camera.*`.
