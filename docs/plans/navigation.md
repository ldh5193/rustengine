# M23 길찾기 (2D 격자)

| UE / Unity | rustengine (`engine_nav`, 기능 `nav`) |
|---|---|
| NavMesh Bounds + Recast 굽기 | 타일맵 충돌 층 → 격자 (`NavGrids`, 타일이 바뀌면 다시) |
| `FindPathToLocationSynchronously` | `NavGrids::find_path`, `nav.path`, Luau `nav.path` |
| AIController `MoveTo` / NavMeshAgent | `NavAgent { target, speed, arrive }` |
| BT 태스크 Move To | `MoveToPath` (블랙보드 위치, 기능 `ai`) |

## 1. 동작

- 격자: 각 `Tilemap`의 충돌 층 채워진 칸 = 막힘. 타일맵 개정 번호(`Tilemap::revision`)가 바뀔 때만 다시 만든다.
- A*: 8방향, 벽 모서리를 대각으로 가로지르지 않음, 옥타일 추정치 ×1.001 (8방향 격자의 같은 길이 길들로 넓게 퍼지는 것을 막음, 길이 손해 ≤ 0.1%), 같은 f면 h가 작은 쪽·먼저 넣은 쪽 (결정적).
- 작업 배열(비용·출처·닫힘·힙)은 스레드마다 하나를 다시 쓰고, 칸마다 세대 번호로 유효성을 본다 → 질의마다 할당·초기화 없음.
- 다듬기: 칸 경로에서 시야가 닿는 가장 먼 칸을 이분 탐색으로 골라 꺾이는 점만 남긴다. 마지막 점은 정확한 목표.
- `NavAgent`: 목표나 격자가 바뀌면 다시 찾고, `Transform`을 길 따라 옮긴다. 상태 `idle`·`moving`·`arrived`·`blocked`.

## 2. 명령·도구

- `nav.path {"x0", "y0", "x1", "y1"}` → `found`·점·길이·열어 본 칸 수.
- `nav.status {"entity"?}` → 목표·상태·남은 점.
- `nav.debug {"on": true}` → 막힌 칸(빨간 테두리)·에이전트 길(초록) 디버그 선 → `render.screenshot`.
- Luau `nav.path(x0, y0, x1, y1) -> { {x, y} }?`, 비헤이비어 트리 `MoveToPath { target, speed, accept_radius }`.

## 3. 결과 (2026-12-03)

- `examples/tiles`에 Seeker: 돌 발판 같은 줄 양쪽에서 출발·목표 → 발판 아래로 돌아감 (점 3개, 길이 128 > 직선 120).
- 테스트: `engine_nav` 4개 (빈 곳 = 직선 하나, 벽을 돌되 모서리를 가로지르지 않음, 막힌 목표·격자 밖 = 없음, 대각 틈 거부), tiles 시나리오 2개 (Seeker가 한 번도 벽 칸에 들어가지 않고 도착, 벽으로 막으면 `blocked` → 다시 열면 `moving`).
- `smoke-m23` 통과 (3.8초): `nav_path` 점 3개·길이 128 → `nav_debug` 스크린숏 초록 픽셀 776 → 90틱 안에 도착 → 카탈로그에 `MoveToPath`.
- 비용 (릴리스, 1000×1000): 빈 곳 400×300 칸 거리 0.076 ms (처음 구현 9 ms — 넓게 퍼지는 탐색 29,300칸 → 400칸, 질의마다 1M 배열 세 개 할당, 다듬기의 시야 검사가 길이²). 긴 벽을 도는 최악의 경우 70 ms (49만 칸).

하지 않은 것: 큰 맵의 긴 우회용 JPS·HPA*(계층), 에이전트끼리 피하기·흐름장(crowd 예제의 것을 엔진으로), 에이전트 반지름만큼 벽에서 띄우기, 움직이는 장애물, 3D 내비메시(M38).
