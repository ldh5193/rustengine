# M22 씬 전환 + 게임 흐름 + 저장 슬롯

| UE / Unity | rustengine (`engine_flow`, 기능 `flow`) |
|---|---|
| `OpenLevel` / `SceneManager.LoadScene` | `SceneFlow::load(path)`, `scene.load` |
| 레벨 스트리밍 / `LoadSceneMode.Additive` | `SceneFlow::add`·`unload`, `scene.load {"additive": true}`·`scene.unload` |
| `DontDestroyOnLoad` | `Persistent` 컴포넌트 (자식 포함 남음) |
| GameMode 상태 / 직접 만든 상태 머신 | `GameState` 리소스: 문자열 상태, `is`·`just_entered`·`previous`, `set`은 다음 프레임 시작에 |
| SaveGame 객체 / PlayerPrefs | `Saved` 컴포넌트 + 슬롯 `saved/saves/<slot>.save.ron` |

## 1. 동작

- 씬 요청은 프레임 끝(`Last`)에 처리한다 → 그 프레임의 시스템은 일관된 월드를 본다.
- 바꾸기: 씬 엔티티(`SceneKey`·등록 컴포넌트, `Transient` 제외) 중 `Persistent`가 아닌 것(조상 포함)을 지우고 새 씬을 펼친다 (프리팹 포함). 덧붙이기: 만든 엔티티를 경로별로 기억해 `unload`가 그것만 지운다.
- 상태: `First`에서 `set`을 적용하고 그 프레임만 `just_entered`가 참. 같은 상태로 `set`하면 다시 들어가지 않는다. 실행 조건 스케줄러 대신 시스템이 `state.is("play")`를 본다 (가볍고, 병렬 배치를 깨지 않는다).
- 저장: `Saved`가 붙은 엔티티의 등록 컴포넌트 전부를 씬 문서 형식(텍스트, diff 가능)으로 쓴다 (`engine_scene::snapshot_where`). 읽기는 같은 씬 키의 엔티티에 값을 넣는다 — 자식(우주선 불꽃)은 그대로, 없는 엔티티는 만든다. 슬롯 폴더는 `--log-dir`의 옆 `saves`.

## 2. 명령·스크립트

- `scene.load {"path", "additive"?}`, `scene.unload {"path"}`, `scene.status`(지금 씬·덧붙인 씬·오류·상태).
- `state.set {"name"}`, `state.get`(지금·바로 전).
- `save.write {"slot"}`, `save.read {"slot"}`, `save.list`.
- Luau: `scene.load/add/unload(path)`, `state.get()`, `state.set(name)`, `save.write(slot)`, `save.read(slot)`.
- UI 버튼(M16)이 명령을 부르므로 메뉴는 씬 파일만으로 만든다: `"UiButton": (command: "state.set", args: "{\"name\": \"play\"}")`.

## 3. dodge

- `cargo run -p dodge -- --title`: 타이틀(`dodge_title.scene.ron`, 시작 버튼) → 게임(`dodge.scene.ron`) → 피격 10 = 게임 오버(`dodge_over.scene.ron` 덧붙임, 동전 바인딩·다시 버튼) → 다시 = 결과 창 빼고 처음부터.
- 인자 없이 실행하면 예전처럼 바로 게임 (기존 스모크 그대로). 게임 오버 동안 이동·추적·피격이 멈춘다.
- 플레이어에 `Saved` → 저장 슬롯에 동전·피격·위치.

## 4. 결과 (2026-12-02)

- 테스트: `engine_flow` 1개 (상태는 다음 프레임에·들어온 프레임에만·같은 상태 재진입 없음), dodge 시나리오 2개 (버튼으로 타이틀 → 게임 → 게임 오버 → 다시, 슬롯 쓰기 → 값 바꿈 → 읽기 = 동전 3, 불꽃 자식 유지).
- `smoke-m22` 통과 (10초): 상태 title → `ui_click` 시작 → play·`scene_status` 게임 씬 → 동전 4 저장(엔티티 1) → 피격 10 → over·결과 창 → `ui_click` 다시 → play·피격 0·동전 0·결과 창 없음 → `save_read` → 동전 4.

하지 않은 것: 비동기 씬 로딩·로딩 화면(지금은 한 프레임에 읽음 — 큰 씬에서 필요해지면 백그라운드 로딩 위에), 전환 효과(페이드), 씬별 상태 자동 연결, 저장 파일 버전 관리·암호화.
