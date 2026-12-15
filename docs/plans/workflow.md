# M68~M70: 저장소 밖 프로젝트, 에디터 사람용 기능, 코드 편집 (2026-12-15)

엔진 저장소 안의 예제로만 게임을 만들 수 있던 것을, 아무 폴더에서 프로젝트를 만들어 에디터·라이브 코딩·배포까지 하도록 넓혔다.
에디터는 AI가 명령으로 쓰기에는 충분했지만 사람이 손으로 쓰기에 빠진 것이 많아 그것을 채웠다. 모든 기능은 `editor.*` 명령으로도 된다.

| 마일스톤 | 내용 | Unity / UE 대응 | 검증 |
|---|---|---|---|
| M68 ✅ | `rengine new`, `cargo xtask install`, 게임 이름 자동 찾기, VS Code 설정 | Unity Hub 새 프로젝트 / UE 프로젝트 브라우저 | `smoke-m68` |
| M69 ✅ | 에디터 사람용 기능 (아래 표) | 에디터 기본 조작 | `smoke-m69`, 단위 테스트 |
| M70 ✅ | 코드 편집기, 외부 편집기 열기, Play 중 코드 반영 | Unity 스크립트 더블클릭 → IDE, 도메인 리로드 / UE Live Coding | `smoke-m69` |

## M68: 저장소 밖 프로젝트

- `tools/engine_project`: `cargo metadata`로 프로젝트를 읽어 엔진을 쓰는 실행 패키지, 실행 파일 위치, 감시할 소스 폴더를 찾는다. `rengine live`·`rengine package`·에디터가 함께 쓴다 (저장소 구조에 묶인 `examples/<이름>` 가정 제거).
- `rengine new <이름> [--3d] [--engine-path | --engine-git] [--engine-rev]`: Cargo 프로젝트, 시작 씬, Luau 스크립트, 시나리오 테스트, `AGENTS.md`, `.mcp.json`, `.vscode/`를 만든다. 엔진의 `Cargo.lock`을 함께 넣어 엔진과 같은 의존성 버전으로 빌드된다.
- 엔진 의존성은 git(기본, 만든 시점 커밋으로 고정) 또는 경로. crates.io 배포는 하지 않는다 (엔진이 아직 자주 바뀐다).
- MCP 서버 실행 파일 이름을 `rengine-mcp`로 바꿨다 (`cargo xtask install`이 `rengine`·`rengine-editor`·`rengine-mcp`를 깐다).

## M69: 에디터에서 사람이 쓸 때 빠져 있던 것

| 영역 | 넣은 것 | 명령 |
|---|---|---|
| 파일 | 다른 이름으로 저장, 저장하지 않은 변경 확인(새 씬·열기·끝내기·창 닫기), 환경 설정, 단축키 목록(F1) | `editor_save {"path"}`, `editor_settings` |
| 계층 | 검색, 접기·펴기, 키 바꾸기(F2·더블클릭), 복사·잘라내기·붙여넣기, 여러 개 끌어 부모 바꾸기 | `editor_rename`, `editor_copy`, `editor_paste` |
| 뷰포트 | 사각형 선택, 스냅 메뉴(늘 스냅·간격·격자), 3D 날아다니기(오른쪽 끌기 + WASD·QE), 지형 붓 반지름·세기 칸 | `editor_select_rect`, `editor_snap` |
| 인스펙터 | 에셋 참조 칸(검색해 고르기, 끌어 놓기), 컴포넌트 복사·붙여넣기·기본값으로 | `editor_component` |
| 에셋 | 검색, 새 씬·스크립트, 옮기기·이름 바꾸기(참조 고침), 지우기(참조 수 경고), 탐색기에서 보기, 바깥 파일 끌어 놓아 들여오기 | `editor_asset_create`·`_move`·`_delete`·`_import` |
| 로그 | 게임 출력·빌드 오류 받기, 검색·지우기, 명령 입력줄(Play 중에는 게임에서 실행), 빌드 오류 줄 클릭 → 코드 | `editor_log`, `editor_console` |

넣지 않은 것 (틀 밖이거나 값에 비해 무겁다): 도킹 가능한 창 배치, 테마 편집, 플러그인 마켓, 버전 관리 UI, 비주얼 셰이더 편집기, 프로파일러 창 (이미 `stats_*`·`render_graph` 명령과 게임 안 오버레이가 있다).

## M70: 코드 편집

- 코드 편집기 창: Luau·Rust·RON·WGSL·TOML 구문 강조, 줄 번호, 탭, Ctrl+S. Luau는 저장할 때 문법을 검사해 오류 줄로 가는 링크를 띄우고, 실행 중인 게임은 파일 감시로 바로 다시 읽는다.
- Rust도 같은 편집기로 연다. Play 중 `.rs`를 저장하거나 툴바의 "코드 반영"을 누르면 게임을 둔 채 다시 빌드하고, 끝나면 월드를 스냅샷에 담아 새 실행 파일로 이어서 띄운다. Play는 실행 파일의 사본을 띄우므로 Windows에서도 도는 중에 다시 빌드된다.
- 자동 완성·타입 오류 표시(rust-analyzer, luau-lsp)는 넣지 않았다. 그것은 외부 편집기의 일이라, 에셋·코드 편집기·파일 메뉴에서 한 번에 외부 편집기(기본 `code -g {file}:{line}`)로 여는 길을 뒀고 프로젝트 템플릿에 VS Code 설정이 들어 있다.
- 명령: `editor_code {"op": "open"|"set"|"save"|"close"|"get", "path", "text", "line"}`, `editor_reload`, `editor_open_external`.

## 확인한 것

- `cargo xtask smoke-m68`: 새 프로젝트의 `cargo test`, `rengine asset check`, `rengine package`, 에디터가 게임을 찾아 Play → Stop.
- `cargo xtask smoke-m69`: 키 바꾸기·복사·붙여넣기·사각형 선택·스냅 저장, 스크립트 만들기 → 문법 오류 줄 → 고침, 에셋 옮기기 뒤 씬 참조와 `asset check`, 들여오기·지우기, Play 중 `src/lib.rs`에 필드를 더해 저장 → 새 필드가 게임에 보이고 바꿔 둔 값은 남음.

## 확인하지 못한 것

- 창에서 마우스·키보드로 하는 조작(대화 상자, 끌어 놓기, 날아다니기, 코드 편집기 입력)은 사람이 직접 눌러 보지 않았다. 같은 동작의 명령 경로만 확인했다.
- 외부 편집기 실행과 탐색기 열기는 실제로 띄워 보지 않았다 (명령 인자 만들기만 테스트).
- `cargo xtask install`, git 의존성 프로젝트의 빌드, 저장소 밖 프로젝트의 `rengine live`.
