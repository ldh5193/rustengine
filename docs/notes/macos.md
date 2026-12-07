# macOS에서 실행하기

Apple Silicon(M2, Metal) macOS에서 확인한 내용과 고친 문제.

## 준비

- Rust: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh` — `rust-toolchain.toml`의 버전은 첫 `cargo` 실행 때 받는다.
- `cargo xtask check`의 `deny` 단계: `cargo install --locked cargo-deny`.
- Xcode Command Line Tools(링커), 압축은 시스템 `zip`.
- MCP(`.mcp.json`)는 `cargo`를 PATH에서 찾는다. rustup이 `~/.zshenv`에 PATH를 넣으므로 설치 뒤 Claude Code 등 에이전트 도구를 다시 시작한다.
- 한글 UI 글꼴: `/System/Library/Fonts/AppleSDGothicNeo.ttc`.

## 고친 문제

### egui-winit 상태가 `Send`가 아님 (빌드 실패)

egui-winit 0.37은 macOS에서 `State` 안에 스크롤 관성 감시용 Objective-C 블록(`block2::RcBlock`)을 둔다.
이 값은 `Send`·`Sync`가 아니라 리소스(`Send + Sync`)에 넣을 수 없어 `engine_ui`가 컴파일되지 않았다.
`engine_platform::thread::ThreadBound<T>`(만든 스레드에서만 꺼낼 수 있고, 다른 스레드의 drop은 값을 버림)로 감쌌다.
창 이벤트 훅과 `ui_begin`/`ui_end`는 메인 스레드에서 돌므로 동작은 같다.

### Retina(HiDPI) 창에서 월드·게임 UI가 절반 크기

`Viewport`·게임 UI가 물리 픽셀만 알아서, 화면 배율 2인 창(2560×1440 물리 = 1280×720 논리)에서
2D 카메라가 두 배 넓은 월드를 보여 주고 HUD도 절반 크기였다. Windows의 125%·150% 배율에서도 같은 원인.

- `engine_window::WindowScaleFactor` — 창의 화면 배율 (`ScaleFactorChanged`로 갱신).
- `Viewport.scale` — 렌더러가 채움 (창 = 화면 배율, 오프스크린 = 1).
- `Camera2d::effective_zoom` = `zoom × scale`. 픽셀 퍼펙트(`resolution`)는 원래 장치 픽셀 기준이라 그대로.
- 게임 UI 실제 배율 = `UiScale × Viewport.scale` (`ui.tree`의 `scale`·`screen`이 논리 크기).
- 에디터 2D `zoom`도 같은 의미(포인트당 월드 단위)로 맞춤 — 오버레이·기즈모와 미리 보기가 어긋나지 않게.

헤드리스·`--offscreen`은 배율 1이라 테스트·스모크 결과는 바뀌지 않는다.

### M6 스모크가 기계 속도에 따라 실패

`--remote`로 띄운 게임은 `time_pause`가 닿기 전까지 실시간으로 돌아, 멈춘 프레임이 실행마다 달랐다
(빠른 기계·부하에 따라 이중 처치가 안 일어남). 멈춘 뒤 고정 프레임(120)까지 진행하고 플레이를 시작한다.
`cargo xtask smoke-m6`만 따로 돌릴 때 이전 결과(`remote.json`·로그)를 읽던 것도 시작 시 폴더를 지우게 고쳤다.

## 남은 것

- 라이브 코딩 1단 안내의 `dx serve ... --platform windows` — macOS는 `--platform macos` (확인하지 않음).
