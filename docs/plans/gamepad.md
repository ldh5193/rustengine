# M25 게임패드 + 아날로그 액션

| UE / Unity | rustengine |
|---|---|
| Enhanced Input 게임패드 키·축 / Input System Gamepad | `GamepadButton`·`GamepadAxis`, `Gamepads` 리소스 |
| Input Action (Axis1D·Axis2D), Dead Zone 모디파이어 | `ActionMap.bind("right", GamepadAxis::LeftStickX.positive())`, `deadzone(0.2)`, `Actions::value`·`axis`·`vector` |
| 자동화 입력 주입 | `input.gamepad` (실제 입력과 같은 큐, 저널 녹화·재생) |

## 1. 동작

- 장치: 창 모드에서 `gilrs`를 매 프레임 비워 입력 큐에 넣는다 (엔진 기능 `gamepad`, `engine_window/gamepad`). 헤드리스는 장치를 열지 않고 합성 입력만.
- 이벤트 `PadButton`·`PadAxis`·`PadConnected` → `Gamepads` (패드 번호 → 버튼·축). 트리거는 버튼(눌림)과 축(0~1) 둘 다.
- 액션 세기: 키·버튼 = 0/1, 축 = `((값 - 데드존) / (1 - 데드존))`을 0~1로 자름. 여러 입력이면 가장 큰 값. 눌림 = 세기 ≥ 0.5.
- `axis(neg, pos)` = 세기 차이 → 키는 예전처럼 -1·0·1, 스틱은 아날로그. `vector(l, r, d, u)`는 길이를 1로 자른 2D 방향 (키 대각선도 1).
- 저널: 실제 패드 이벤트는 `{"pad":0,"pad_button":"South","down":true}`·`{"pad":0,"axis":"LeftStickX","value":0.5}`로 남고 `--replay`에서 같은 프레임에 다시 들어간다.

## 2. 명령

- `input.gamepad {"pad"?, "button"?, "mode"?, "axis"?, "value"?, "connected"?}` — 없는 패드 번호면 연결된 것으로 만든다. 축 값은 바꿀 때까지 유지.
- `input.state` → `gamepads`(패드별 눌린 버튼·0이 아닌 축), `action_values`(0보다 큰 액션 세기), 바인딩 이름 `PadSouth`·`PadLeftStickX+`.

## 3. 결과 (2026-12-03)

- dodge(왼쪽 스틱·십자)·swarm(왼쪽 스틱 이동·오른쪽 스틱 조준·Start 재시작)에 패드 바인딩. 이동 코드는 `actions.vector(..)` 한 줄로 아날로그가 됐다.
- 테스트: 스틱 0.6 → 세기 0.5·0.1 → 0·패드 버튼 탭 한 프레임, 패드 이벤트 저널 왕복.
- `smoke-m25` 통과: 스틱 0.6 → 세기 0.50 → 60틱에 45.0px (속도 90의 절반), 십자 왼쪽 30틱 45.0px.
- 창 모드 dodge에서 gilrs 열림 확인 (패드 없이 오류 없음). 실제 패드 연결 동작은 장치가 없어 확인하지 못했다.

하지 않은 것: 진동(force feedback), 패드별 플레이어 배정(지금은 아무 패드나), 버튼 이름 표시(Xbox·PS 아이콘), 터치 입력, 실행 중 키 다시 묶기 UI.
