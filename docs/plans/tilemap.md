# M20 타일맵 + 타일 충돌

| UE (Paper2D) / Unity | rustengine |
|---|---|
| Tile Map / Tilemap + Tilemap Renderer | `Tilemap` 컴포넌트 (`engine_tilemap`, 기능 `tilemap`) |
| Tile Set / Tile Palette | 타일셋 = `*.sheet.ron`(M19)의 프레임, `legend`(글자 → 프레임) |
| Tilemap Collider 2D + Composite Collider | 충돌 층(`collision: true`)의 칸을 청크마다 사각형으로 합친 정적 콜라이더 |
| 타일 브러시·지우개 | 에디터 타일 붓 (T), `editor.tile_paint` |

## 1. 형식

```ron
"Tilemap": (
    tileset: (path: "images/tiles.sheet.ron"),
    tile_size: (x: 16.0, y: 16.0),
    legend: [(symbol: "g", frame: 0), (symbol: "#", frame: 3)],
    layers: [
        (name: "back", z: -1.0, color: (r: 0.45, g: 0.45, b: 0.5, a: 1.0), rows: ["..dd..", "dddddd"]),
        (name: "ground", collision: true, rows: ["#....#", "gggggg"]),
    ],
)
```

- 엔티티 위치 = 맵 왼쪽 위. 칸 (x, y)는 오른쪽·아래로 센다. `.`·공백 = 빈 칸.
- 줄 글자라 사람·AI가 그대로 읽고 고치고, git diff가 칸 단위로 보인다.
- 구조체 속성 `#[reflect(default)]`(이번에 추가): 목록 안 구조체(`TileLayer`, 시트의 클립)도 빠진 필드를 기본값으로 채운다.

## 2. 실행

- 처음 볼 때 글자 → 격자로 풀고 32×32 청크로 나눈다. 고친 칸이 속한 청크만 다시 만든다 (`set_tile`/`fill`, 명령, Luau).
- 그리기: 청크마다 미리 만든 스프라이트 묶음(`engine_graphics::SpriteBatch`, 렌더러 `batches.rs`). GPU 버퍼는 청크가 바뀔 때만 다시 올리고 매 프레임 원점 유니폼만 쓴다. 화면 밖 청크는 그리지 않는다. 스프라이트와 z 순서로 섞어 그린다. 이 묶음은 M21 파티클도 쓴다.
- 충돌(`physics` 기능): 청크 안 채워진 칸을 가로로 늘린 뒤 같은 폭 줄을 아래로 합쳐 사각형으로 → `Collider` + `RigidBody::fixed()` + `Transient` 자식. 위치(`GlobalTransform`)를 바로 계산해 첫 틱부터 맞는 자리.
- 물리 넓은 단계: 둘 다 고정 강체인 쌍은 만들지 않고, 큰 물체는 실제로 겹치는 상대만 짝짓는다 (고정 큰 물체는 움직일 수 있는 것과만).

## 3. 명령·도구

- `tilemap.set {"entity", "x", "y", "tile", "layer"?}`, `tilemap.fill {.., "w", "h"}` — `tile`을 빼면 지움, 맵 밖이면 늘림. 범례에 없는 글자는 `INVALID_VALUE` + 범례 힌트.
- `tilemap.get {"entity", "layer"?, "x"?, "y"?, "w"?, "h"?}` — 층·크기·범례·줄 글자(일부)·풀기 오류.
- `tilemap.pick {"entity", "x", "y"}` — 월드 좌표 → 칸·층별 글자.
- Luau: `tilemap.get(map, x, y, layer?)`, `tilemap.set(map, x, y, tile, layer?)`.
- 에디터: 타일맵을 고르면 인스펙터에 타일 붓(T) — 층·글자·지우개, 뷰포트 왼쪽 끌기로 칠함(칸 테두리 표시), 붓질 하나 = Undo 한 칸. `editor.tile_paint {"key", "cells": [[x, y]], "tile"?, "layer"?}`.

## 4. 결과 (2026-12-02)

- 예제 `examples/tiles` (`cargo run -p tiles`): 벽돌 벽·돌 발판·풀 바닥(충돌 층) + 어두운 흙 배경 층, 공 둘.
- 테스트: `engine_tilemap` 5개 (L자 = 사각형 2개, 사각형은 청크 안에서만, 밖을 칠하면 줄·격자가 늘어남, 고친 청크만 다시, 모르는 글자·잘못된 범례 보고), 물리 1개 추가 (고정 강체끼리 짝짓지 않음), tiles 시나리오 2개 (발판 위 y -32.2 → 지우면 바닥 -63.9, 칠한 벽이 구르는 공을 막음 + `tilemap.pick`), 에디터 1개 (붓질 두 번 = Undo 한 칸, 모르는 글자 거부).
- `smoke-m20` 통과: `tilemap_get` 줄 → 스크린숏 벽돌 [172, 76, 70]·풀 [89, 161, 68] → 하늘 칸에 `tilemap_fill` → 스크린숏에 벽돌 → 공 발판 위 y -32.2 → 발판 지움 → 바닥 y -64.2 → `main2d` 그리기 3번(청크 묶음 2 + 스프라이트).
- 비용 (릴리스, 1000×1000 칸 전부 벽, 충돌 켬, 콜라이더 1027개): 처음 만들기 28 ms(한 번), 이후 프레임 전체 **0.24 ms**, 한 칸 고친 프레임 0.32 ms. 처음 구현은 17.7 ms였다 — 물리 넓은 단계가 큰 고정 콜라이더를 모든 물체와 짝지어 쌍 100만 개를 정렬했다.

하지 않은 것: 채우기(flood fill)·사각형 붓, 타일별 충돌 모양(경사·반칸), 청크 경계의 내부 모서리(공이 이음매에 걸릴 수 있음), 애니메이션 타일, 등각(isometric)·육각 격자, 타일 칸당 GPU 64바이트(1M 칸 = 64MB — 더 줄이려면 칸 번호만 올리는 전용 셰이더).

## M31 확장: 자동 타일·애니메이션 타일 (2026-12-03)

| UE / Unity | rustengine |
|---|---|
| Rule Tile (이웃 규칙) / Terrain 브러시 | 범례 `auto: [프레임 16개]` — 같은 글자 이웃(위 1, 오른쪽 2, 아래 4, 왼쪽 8)의 합이 번호 |
| Animated Tile | 범례 `frames: [..]`, `fps` |

- 프레임은 청크를 만들 때 고른다. 칠하면 칠한 영역보다 한 칸 넓게 청크를 다시 만들어 이웃 자동 타일도 바뀐다. 맵 밖은 "다른 칸".
- 애니메이션: 범례마다 `floor(경과 시간 × fps)`가 바뀌면 애니메이션 칸이 있는 청크만 그림을 다시 만든다 (충돌은 그대로).
- `tilemap.pick`이 층마다 지금 프레임(`frame`)을 준다. `auto`가 16개가 아니면 오류.
- 예제: tiles 오른쪽 위 섬 (`images/terrain.png` 지형 16칸 + 물 3칸, `terrain.sheet.ron`).
- 테스트: 이웃 마스크(오른쪽+아래 = 6, 다른 글자·맵 밖 제외), 0.3초 × 4fps = 두 번째 물 프레임.
- `smoke-m31` 통과: 섬 칸 프레임 [6, 2, 11] → (0,0)에 `#` 칠하기 → 이웃까지 [14, 3, 6] → 물 17 → 18 → 16 (15틱마다).

하지 않은 것: 8방향·47칸 자동 타일(모서리 안쪽), 서로 다른 글자끼리 이어 보기(지형 묶음), 등각·육각 격자, 타일별 사용자 데이터, 에디터 붓의 자동 타일 미리 보기, 애니메이션 타일의 칸별 시작 어긋남.
