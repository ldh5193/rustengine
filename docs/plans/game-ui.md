# M16 게임 UI (UE UMG 대응)

> 상태: 완료 (2026-11-30). 설계 §9 미결정 "게임 내 UI 시스템 — 자체 UI vs 외부 크레이트"를 정한다.

## 1. 목표

체력·점수 HUD, 버튼 메뉴 같은 **게임 화면 UI**를 코드 없이 씬 파일로 만들고, 사람(에디터·인스펙터)과 AI(명령)가 똑같이 보고 누른다.

| UE (UMG) | rustengine |
|---|---|
| 위젯 블루프린트 (위젯 트리) | 씬 엔티티 + `UiNode` 컴포넌트 (부모-자식 = 위젯 트리). 프리팹으로 재사용 |
| Canvas Panel 슬롯 (Anchors·Alignment·Position) | `UiNode.anchor`·`pivot`·`offset` (부모가 `Overlay`일 때, 루트는 화면) |
| Vertical/Horizontal Box, Overlay | `UiNode.layout: Column / Row / Overlay`, `gap`, `padding`, `align`, `justify`, `grow`(= Fill) |
| Border / Image | `UiPanel`(색·둥근 모서리·테두리) / `UiImage` |
| Text Block + 속성 바인딩 | `UiText.text: "동전 {Player:Player.coins}"` — 리플렉션으로 매 프레임 채움 |
| Progress Bar (Percent 바인딩) | `UiProgress.bind: "Player:Health.current"`, `max`/`max_bind` |
| Button OnClicked | `UiButton.command: "dodge.reset"` = **엔진 명령 실행** (+ Rust `UiState::clicked`) |
| Widget Reflector | `ui.tree`(사각형·글자·상태), `ui.hit`, `render.screenshot`에 UI가 찍힘 |

## 2. 결정

- **자체 리테인드 UI + 그리기는 epaint(egui의 그리기 층) 재사용.** 위젯·배치·입력·바인딩은 ECS 컴포넌트와 엔진 코드(직접 구현, 결정적), 글자 배치·삼각형 만들기·글꼴 아틀라스는 이미 쓰는 egui. 새 의존성 없음.
  - egui 즉시 모드를 게임 UI로 그대로 쓰지 않는 이유: 화면이 코드에만 있어 씬·프리팹·에디터·`asset diff`로 다룰 수 없다 (AI 친화 목표와 어긋남).
  - taffy(flexbox) 대신 직접 배치: 필요한 것(열·행·겹침 + 앵커)이 작고, 배우기 쉽고, 결과를 명령으로 설명하기 쉽다.
- **게임 UI는 메인 텍스처에 그린다** (렌더 그래프 패스 `ui_game`: `main2d` 뒤, 스크린숏·화면 복사 전). 그래서 일반 `render.screenshot`에 찍힌다. 개발 도구(egui)는 지금처럼 화면에만.
- **버튼 = 명령.** `UiButton.command`(+`args` JSON)는 클릭 때 명령 레지스트리로 바로 실행 — AI가 같은 명령을 직접 부를 수 있다 (규칙 3). 클릭은 실제·합성 마우스 입력에서 오고 입력이 저널에 남으므로, 버튼이 실행한 명령은 저널에 다시 쓰지 않는다 (재생 때 두 번 실행 방지).
- **좌표**: 화면 왼쪽 위 (0, 0), 단위 픽셀(`UiScale` 배) — 마우스(`Mouse.position`)와 같은 좌표.
- **헤드리스**: 창이 없어도 배치·바인딩·클릭이 돈다 (시나리오 테스트·서버 판정 없이 AI 조사). 그리기(삼각형)는 화면이 있을 때만.

## 3. 형식

```ron
"hud": (components: {
    "UiNode": (anchor: (x: 0.0, y: 0.0), pivot: (x: 0.0, y: 0.0), offset: (x: 12.0, y: 12.0),
               layout: Column, gap: 4.0, padding: (left: 10.0, top: 8.0, right: 10.0, bottom: 8.0)),
    "UiPanel": (color: (r: 0.0, g: 0.0, b: 0.0, a: 0.55), radius: 6.0),
}),
"hud/coins": (parent: "hud", components: {"UiNode": (order: 0), "UiText": (text: "동전 {Player:Player.coins}")}),
"hud/reset": (parent: "hud", components: {
    "UiNode": (order: 2, padding: (left: 8.0, top: 4.0, right: 8.0, bottom: 4.0)),
    "UiPanel": (color: (r: 0.2, g: 0.3, b: 0.6, a: 1.0), radius: 4.0),
    "UiButton": (command: "dodge.reset"),
    "UiText": (text: "처음부터"),
}),
```

- 바인딩 `{엔티티:컴포넌트.필드.필드}` (엔티티 = 이름·씬 키·ID), 실수 자릿수 `{..|1}`. 못 찾으면 `{?..}`로 보이고 `ui.tree`의 `errors`에 이유.
- 자식 순서 = `order` → 씬 키 순.

## 4. 단계

| 단계 | 내용 | 확인 |
|---|---|---|
| U0 코어 | `engine_widgets`: 컴포넌트·배치(측정 → 배치)·바인딩·입력(호버·누름·클릭)·명령 실행, `UiState` | 배치·바인딩 단위 테스트, TestApp 클릭 |
| U1 그리기 | 게임 UI egui 컨텍스트 → `GameUiFrame` → `engine_render` `ui_game` 패스 (동기·렌더 스레드), 이미지 텍스처 | 오프스크린 스크린숏 픽셀 |
| U2 명령 | `ui.tree`, `ui.hit`, `ui.click`(합성 마우스) | 단위 테스트 |
| U3 게임·스모크 | dodge HUD(동전·피격·체력 막대·처음부터 버튼), `dodge.reset`, `smoke-m16` | `cargo xtask smoke` |

## 5. 하지 않는 것 (이번)

- 키보드·게임패드 포커스 이동, 글자 입력 칸, 스크롤, 애니메이션, 9-슬라이스 이미지, 다국어 표.
- UI 위 클릭을 게임 입력에서 빼기 (개발 도구 egui는 이미 빠짐).
- 에디터 뷰포트에 게임 UI 미리 보기.

## 6. 결과 (2026-11-30)

| 단계 | 확인 |
|---|---|
| U0 코어 | `engine_widgets`: `UiNode`(Column·Row·Overlay, Auto·Px·Percent, gap·padding·align·justify·grow, anchor·pivot·offset, order·layer·visible)·`UiPanel`·`UiText`·`UiImage`·`UiButton`·`UiProgress`, `UiState`(사각형·호버·누름·`clicked`·오류·마지막 명령), `UiScale`, `UiSettings`(영역·클릭 끄기·디자인 모드). 배치 테스트 5개, 바인딩 테스트 3개 |
| U1 그리기 | 게임 UI 전용 egui 컨텍스트(도형만, 위젯·창 안 씀) → `GameUiFrame` → `engine_render`의 `ui_game` 패스(`main2d` 뒤, 스크린숏·화면 복사 전). 렌더 스레드는 개발 도구·게임 UI 프레임을 각각 이어 붙임(`UiFrames`). 에디터 뷰포트 = 디자인 모드 미리 보기 |
| U2 명령 | `ui.tree`·`ui.hit`·`ui.click`(합성 마우스 `engine_input::synthesize_click` — `input.mouse`와 같은 경로) |
| U3 게임·스모크 | dodge HUD(동전·피격 글자 바인딩, 피해 막대, "처음부터" 버튼 = 새 명령 `dodge.reset`). 시나리오 테스트(바인딩 → 값 변경 → 클릭 → 리셋), `smoke-m16` 통과 (6.7초) |

`smoke-m16` (AI, MCP): `ui_tree` hud/coins "동전 0"·오류 없음·hud (12, 12) → 스크린숏: 버튼 자리 픽셀 `[108, 137, 203]`(버튼 색), 바깥 `[39, 39, 53]`, `render_graph`의 `ui_game` 그리기 1 → `component_set Player.coins = 7` → "동전 7" → `ui_hit` 버튼 가운데 = hud/reset → `ui_click` → `Player.coins` 0, `last_command` "hud/reset → dodge.reset: ok".

계획과 다른 점:
- `widgets` 기능을 따로 두지 않고 `ui` 기능에 넣었다 (개발 도구가 있는 게임이면 게임 UI도 있음).
- 에디터 미리 보기를 이번에 넣었다 — 에디터는 미리 보기 엔티티를 자기 월드에 만들어서, 그대로 두면 HUD가 창 왼쪽 위(계층 패널 밑)에 그려지고 바인딩이 오류로 보였다. `UiSettings`로 뷰포트 영역·클릭 끄기·바인딩 원문 표시.
- 버튼 명령 오류는 `errors`(매 배치 새로 씀)가 아니라 `last_command`에 남긴다.

남은 것: 키보드·게임패드 포커스, 글자 입력·스크롤·줄바꿈, 애니메이션, 9-슬라이스, 현지화·게임 글꼴 에셋, UI 위 클릭을 게임 입력에서 빼기, 고해상도 화면 자동 배율(`UiScale`은 지금 손으로).
