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

## M32 확장: 포커스 내비게이션·글자 입력·스크롤 (2026-12-03)

| UE / Unity | rustengine |
|---|---|
| UMG 내비게이션 (방향·Tab), Focus / EventSystem + Selectable Navigation | `UiButton.focusable: true`, `UiState.focused`, `ui.focus` |
| EditableText / InputField | `UiTextInput { text, placeholder, max_len, command, args("{text}") }`, `ui.type` |
| ScrollBox / ScrollRect | `UiScroll { offset, speed }` (자식을 잘라 그림, 휠) |

- 포커스: 포커스를 받는 노드(`focusable` 버튼·글자 칸)가 그려져 있으면 켜진다 (없는 게임은 그대로). 처음에는 첫 버튼. 방향키·십자·왼쪽 스틱(한 번 기울일 때 한 칸) = 그 방향에서 가장 가까운 노드 (옆으로 벗어난 거리는 두 배), Tab·Shift+Tab = 순서대로, Enter·Space·패드 South = 누름. 마우스로 누르면 그 노드로. 포커스 노드는 노란 테두리.
- 글자 입력: 창의 글자 이벤트(키보드 배열·IME 확정 글자)가 새 입력 이벤트 `Text(char)` → `Res<TextInput>`, 저널에 녹화. 포커스된 칸이 받고 Backspace로 지우고 Enter로 확정 → `UiState.submitted`, `command`가 있으면 `args`의 `{text}`를 바꿔 실행. 포커스 중에는 커서 `|`, 비면 흐린 안내. 값은 바인딩으로 읽는다 (`{title/name_input:UiTextInput.text}`).
- 스크롤: 배치 뒤 자식들을 `offset`만큼 올리고 노드 안쪽으로 잘라 그린다. 히트 테스트도 잘린 영역 밖은 무시. 휠은 커서 아래에서 가장 가까운 스크롤 조상을 움직이고, 배치가 넘친 만큼 안으로 맞춘다.
- 명령: `ui.focus {"node"?}`, `ui.type {"node", "text", "submit"?}`(합성 글자 + Enter), `input.text {"text"}`, `ui.tree`의 `focused`·`submitted`·노드별 `focused`·`clip`.
- dodge 타이틀: 이름 입력 칸 + 인사 바인딩 + 포커스 가능한 시작 버튼 + 스크롤 도움말, 게임 오버 버튼도 포커스 가능.
- 테스트: 타이틀에서 첫 버튼 포커스 → `ui.type` 이름 → 바인딩 글자 → 휠로 도움말이 올라가고 잘림 → ↓로 시작 → Enter = play. 글자 이벤트 저널 왕복.
- `smoke-m32` 통과: 포커스 title/start → 패드 위 name_input → '에이아이' + Enter → "어서 와요, 에이아이" → 휠 도움말 y 355 → 317 → 패드 아래 start → South → 상태 play. 스크린숏으로 테두리·커서·잘림 확인.

하지 않은 것: 글자 칸 안 커서 이동·선택·복사, IME 조합 중 글자 표시(확정된 것만), 여러 줄 입력, 스크롤 막대·끌어서 스크롤·패드로 스크롤, 포커스 그룹·명시적 이웃 지정, 슬라이더·체크박스·드롭다운.

## M34 완성: UI 입력 차단·줄바꿈·값 위젯·UI 9-슬라이스·스크롤 막대 (2026-12-04)

설정 메뉴와 대화창을 엔진 위젯만으로 만들 수 있게 한다. 언리얼 UMG의 Slider·CheckBox·ComboBox·TextBlock Auto Wrap·ScrollBox 스크롤 막대·Handled 입력에 대응한다.

### 설계
- **입력 차단**: 리소스 `engine_input::InputCapture { pointer, keyboard }`는 게임 UI가 배치 끝에서 정한다.
  - `pointer`: 커서가 막는 노드 위에 있다(패널·이미지·버튼·입력 위젯·스크롤). 또는 슬라이더·막대를 끄는 중이거나 드롭다운이 펼쳐져 있다.
  - `keyboard`: 글자 칸에 포커스가 있다.
  - 막힌 입력은 액션(`Actions`)에 들어가지 않는다. 원래 키·버튼 상태(`Keys`·`MouseButtons`)는 그대로 둔다. UI가 이 값을 읽고, 직접 읽는 게임은 `Res<InputCapture>`를 본다.
  - 패드는 막지 않는다. 메뉴 조작과 게임이 같은 버튼을 쓰는 것은 게임 상태로 나눈다.
- **줄바꿈** `UiText.wrap`: 먼저 한 줄로 배치한 뒤 노드(와 부모) 내용 너비보다 넓은 글자만 그 너비로 다시 재고 한 번 더 배치한다. 노드나 조상의 너비가 정해져 있어야(Px·Percent·늘림) 줄이 바뀐다.
- **값 위젯**: `UiSlider`(min·max·step), `UiToggle`, `UiDropdown`(options·selected).
  - 공통 필드:
    - `bind`: `엔티티:컴포넌트.필드`. 매 프레임 게임 값을 읽어 오고, 사람이 바꾸면 리플렉션으로 원래 타입에 맞춰 쓴다. f32·f64·정수·bool, 드롭다운은 번호·글자·값 없는 enum 변형 이름.
    - `command`·`args`: 값이 바뀌면 실행할 명령. 인자에서 `{value}`는 값, 드롭다운의 `{index}`는 번호로 바뀐다.
  - 조작:
    - 마우스: 슬라이더는 누르고 끌기, 토글은 클릭, 드롭다운은 클릭으로 펼쳐 줄을 클릭.
    - 포커스: 모두 포커스를 받는다. 슬라이더는 왼쪽·오른쪽으로 눈금 하나씩, 토글은 확정, 드롭다운은 확정으로 펼친 뒤 위·아래·확정으로 고르고 Esc·East로 닫는다.
  - 결과: `UiState.changed`, `last_command`.
- **`UiImage.slice`**: 스프라이트와 같은 9-슬라이스.
- **스크롤**:
  - `UiScroll.bar`(기본 켬): 넘칠 때 오른쪽에 막대를 그리고, 막대를 끌어 내린다.
  - 오른쪽 스틱은 포커스나 커서 아래의 스크롤 영역을 내린다.
  - 포커스를 옮길 때 스크롤 영역 밖이면 보이도록 내린다.
- **명령** `ui.set {"node", "number"|"on"|"option"}`: 사람이 조작한 것과 같은 경로라 묶인 값과 명령까지 바뀐다. `ui.tree`에는 `value`·`overflow`·`open`, `input.state`에는 `capture`.
- 명령 안에서 다른 명령을 부를 때는 레지스트리가 월드 밖에 있다. 그래서 `ui.set`은 명령 문맥의 레지스트리를 넘긴다.

### 결과
| 항목 | 확인 |
|---|---|
| 입력 차단 | 테스트: 글자 칸 포커스(`keyboard`) 중 Space는 `Keys`에 남지만 액션 "jump"에는 들어가지 않고, 패드 South는 들어간다 |
| dodge 설정 메뉴 | 타이틀에 `Persistent` 엔티티 "Settings"(`DodgeSettings`: 음량 dB·흔들림·난이도)와 음량 슬라이더(`audio.volume`), 흔들림 토글(맞으면 `CameraShake`), 난이도 드롭다운(추격 속도 ×0.7·1·1.4), 줄바꿈 도움말을 넣었다. dodge에 `audio` 기능을 켰다 |
| 시나리오 테스트 | 슬라이더 25% 클릭 → -30 dB. 드롭다운 Enter로 펼침 → ↑ → Enter → 쉬움. 토글 클릭 → 꺼짐. 시작 → 게임 씬에서도 설정이 남음 |
| `smoke-m34` (AI, MCP) | `ui_set` -12.4 → 눈금 -12 dB(설정·`audio_status` master_db 같음). 마우스로 75% 끌기 → -10 dB, 끄는 동안 `input_state.capture.pointer` true. 토글 클릭 → false. 드롭다운 클릭 펼침(`ui_tree.open`) → ↓·Enter → 2 "어려움". 줄바꿈 도움말 높이 48px(한 줄 16px). 스크린숏: 펼친 목록이 도움말 위에 그려짐 |

하지 않은 것:
- 슬라이더 세로 방향과 값 글자 표시. 값 글자는 바인딩 `UiText`로 보인다.
- 드롭다운 목록의 스크롤. 줄이 많으면 화면 밖으로 나간다.
- 여러 줄 글자 입력, 가로 스크롤.
- 입력 차단 범위: 패드는 막지 않는다. 키보드는 글자 칸 포커스일 때만 막는다(메뉴 포커스만으로는 막지 않는다).
