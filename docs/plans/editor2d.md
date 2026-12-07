# M42 2D 제작 도구

2D 아티스트·레벨 디자이너의 작업 중 에디터·도구에서 빠진 것을 채운다.
- 경사 타일 충돌
- 넓은 영역 칠하기
- Aseprite 결과물 가져오기
- 시트 클립 편집
- 효과·애니메이션 미리 보기

언리얼 Paper2D의 Tile Set 충돌 모양·Tile Map 채우기 도구·Flipbook 편집기·Niagara 미리 보기, 유니티의 Tile Palette(Box·Fill 붓)·Sprite Editor·Aseprite Importer에 대응한다.

## 설계
- **타일 모양** `TileLegend.shape: Full / SlopeUp(/) / SlopeDown(\) / HalfBottom / None`:
  - 충돌 층에서 `Full` 칸끼리는 예전처럼 큰 사각형으로 합친다.
  - `SlopeUp`·`SlopeDown`·`HalfBottom` 칸은 M41 볼록 다각형 콜라이더 하나씩이다.
  - `None` 칸은 그려지지만 충돌하지 않는다.
  - 캐릭터 컨트롤러와 강체가 경사 타일 위를 걷고 구른다.
- **타일 붓**: 에디터 팔레트에 점·사각형(끌기)·채우기 붓이 있다. 채우기는 이어진 같은 글자 칸을 칠하고, 4096칸까지 맵 안에서만 칠한다.
  - 엔진 API: `Tilemap::flood_cells(layer, x, y)`
  - 명령: `editor.tile_fill {"key", "x", "y", "mode": "rect"|"fill", "w", "h", "tile"}`. 붓질 하나가 Undo 한 칸이다.
  - 자동 타일은 엔진이 그리므로 에디터 붓에도 그대로 보인다.
- **Aseprite 가져오기** `rengine asset import-aseprite <json> [--assets 폴더] [--out 파일]`:
  - Aseprite의 Export Sprite Sheet JSON(배열·해시)을 읽는다. 프레임은 `rects`, 태그는 클립이 된다.
  - 태그 방향: forward·reverse·pingpong.
  - 프레임 시간이 같으면 `fps`로, 다르면 `durations`로 둔다.
  - 이미지 경로는 에셋 폴더 기준으로 바꾸고, 만든 시트를 다시 검사한다.
- **시트 클립 편집** `editor.sheet_clip {"path", "name", "frames", "fps", "mode", "remove"}`: 시트 파일을 읽어 클립을 만들거나 바꾸거나 지우고 저장한다. 실행 중 게임·에디터는 파일 감시로 다시 읽는다.
- **에셋 미리 보기**:
  - 에셋 목록에서 파티클 효과·시트·이미지를 더블클릭한다. 또는 `editor.preview {"path", "clip"?}`.
  - 뷰포트 가운데에 문서와 따로 띄워 효과를 계속 뿜거나 클립을 재생한다. 빈 경로면 끈다.

## 결과 (2026-12-04)
| 항목 | 확인 |
|---|---|
| tiles | 바닥 양쪽 끝에 경사 타일(`/` 오르막·`\` 내리막, 타일셋 프레임 4·5 추가) |
| `tiles` 시나리오 테스트 | 양쪽 경사에 떨어뜨린 공이 아래쪽으로 굴러 내려감 (왼쪽 x > -125, 오른쪽 x < 125). 공이 오른쪽 벽 앞에서 경사 위에 멈추도록 기존 기대값을 바꿈 |
| `engine_tilemap` 테스트 | 사각형·채우기 칸 계산, 맵 밖·4096칸 제한 |
| `smoke-m42` (AI, MCP, CLI + 에디터) | Aseprite JSON(태그 idle·boost pingpong, 프레임 시간 다름) → `rengine asset import-aseprite` → 시트에 `PingPong`·`durations`. 에디터: `editor_tile_fill` 사각형 3×2 = 6칸, 채우기 6칸, `editor_undo`, `editor_sheet_clip` spin 저장, `editor_preview kill.particle.ron` → 입자 24개 |

하지 않은 것:
- 시트 편집 화면(격자 위에서 프레임을 골라 클립 만들기). 지금은 명령·파일이다.
- 상태 머신 그래프 보기.
- 8방향 자동 타일 규칙 편집 화면.
- Aseprite 레이어·슬라이스(9-슬라이스·피벗) 가져오기.
- 파티클 효과 값 편집 화면. 파일을 고치면 바로 다시 읽는다.
