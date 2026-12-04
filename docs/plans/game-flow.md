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

## M38 씬 전환 연출·비동기 로딩·저장 버전 (2026-12-04)

씬이 한 프레임에 툭 바뀌었다. 큰 씬을 읽는 동안 화면이 멈췄고, 저장 파일 모양이 바뀌면 옛 저장이 깨졌다. 이것을 채운다.

언리얼의 카메라 페이드·로딩 스크린(MoviePlayer)·SaveGame 버전, 유니티의 `LoadSceneAsync`·진행률·저장 마이그레이션에 대응한다.

### 설계
- **`SceneFlow::change(SceneChange)`**:
  - 사용법: `SceneChange::to(path).fade(0.5).color(..).background(Some("scenes/loading.scene.ron"))`
  - 페이드도 백그라운드도 없으면 예전 `load`와 같다(프레임 끝에 바로 바뀜).
  - 그 밖에는 `Loading`이 `Last`에서 한 프레임씩 진행한다.
    - `fade_out`: 페이드 시간의 절반 동안 덮는다.
    - `reading`: 덮이면 옛 씬(`Persistent` 아닌 것)을 지우고 로딩 화면을 덧붙인다. 파일은 백그라운드 스레드에서 읽는다.
    - `preloading`: 씬 값에서 `.png` 참조를 모아 이미지를 미리 요청하고, 다 읽힐 때까지 기다린다.
    - 다 읽히면 로딩 화면을 빼고 새 씬을 넣는다.
    - `fade_in`: 나머지 절반 동안 연다.
  - `min_screen(초)`: 로딩 화면을 적어도 그만큼 보인다. 빨리 읽혀도 한 프레임 깜박이지 않는다.
  - 진행률은 0.1(읽음) + 0.9 × (읽힌 이미지 비율)이다. `SceneProgress` 컴포넌트가 붙은 엔티티에 매 프레임 써 준다. 로딩 화면 UI는 `{loading:SceneProgress.progress}`로 묶는다.
- **결정성**: 파일 감시 없는 헤드리스(`--remote` 없음)에서는 백그라운드 읽기도 그 자리에서 한다. 그래서 테스트·재생의 프레임 순서가 같다.
- **`ScreenFade { color, alpha }`** 리소스(`engine_graphics`): 렌더 그래프 `fade` 패스가 월드 위·게임 UI 아래에 그린다. 언리얼 카메라 페이드처럼 UI는 덮지 않아서 로딩 화면이 보인다.
- **저장 버전**:
  - 저장할 때 `__save` 엔티티에 `SaveInfo { version }`(=`SaveVersion.current`)를 함께 쓴다.
  - 읽을 때:
    - 머리가 없는 옛 파일은 버전 1로 본다.
    - `SaveVersion::new(2).migrate(1, |doc| ..)`의 함수를 차례로 적용한다.
    - 더 새 버전이면 거부한다.
  - 고치기 도우미 `SceneDoc::rename_component`·`rename_field`·`remove_component`.
- **명령**:
  - `scene.load {"fade", "background", "loading_screen"}`
  - `scene.status`의 `loading`(path·phase·progress)·`fade`
  - `save.read`의 `version`·`migrated`

### 결과
| 항목 | 확인 |
|---|---|
| 테스트 (`engine_flow`) | 페이드 0.2초 + 로딩 화면: 6틱에 다 덮이고 그때까지 옛 씬이 있다. 덮인 뒤 옛 씬이 지워지고 로딩 화면이 진행률을 받는다. 이어서 새 씬이 생기고 다시 열린다. 끝나면 로딩 화면이 없고 `loading`도 비어 있다. 저장: 머리 없는 옛 파일(버전 1, `Hp`)을 `rename_component`로 `Health`로 고쳐 읽고, `Health: ()`(모든 필드 기본값)도 읽는다. 지금 저장에는 `SaveInfo (version: 2)`가 들어가고, 버전 3 파일은 거부한다 |
| 고친 버그 | 슬롯 읽기가 `컴포넌트: ()`(기본값과 같아 생략된 값)를 기본값과 합치지 못해 실패했다. 설정 엔티티에 `Saved`를 붙이면서 드러났다 |
| dodge | 타이틀 → 게임은 `fade(0.5)` + `background(Some(로딩 화면))` + `min_screen(0.4)`이다. 설정은 `Saved`가 되어 저장 슬롯에 들어간다. 저장 버전은 2이고, 1 → 2에서 `DodgeSettings.volume`을 `volume_db`로 바꾼다. 시나리오 테스트는 전환 시간만큼 기다리도록 고쳤다 |
| `smoke-m38` (AI, MCP) | 시작 클릭 → `scene_status` 단계 fade_out → reading → preloading → fade_in(57프레임, 최대 페이드 1.00, 로딩 화면 글자 "불러오는 중 1.00") → dodge.scene.ron, 페이드 0. 버전 1 슬롯(`volume: -18`) → `save_read` version 1·migrated 1 → `volume_db` -18 |

하지 않은 것:
- 씬 엔티티를 여러 프레임에 나눠 만들기. 지금은 마지막 한 프레임에 만든다. 느린 부분(파일·이미지 디코드)은 백그라운드다.
- 이미지 말고 다른 에셋(소리·시트) 미리 읽기.
- 페이드 말고 다른 전환 효과(와이프·디졸브).
- 저장 파일 암호화와 무결성 검사. 키 관리 없이 하는 암호화는 효과가 없어서 뺐다.
