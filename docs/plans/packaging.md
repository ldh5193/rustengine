# M24 패키징·배포 + 시작하기 문서

| UE / Unity | rustengine |
|---|---|
| Package Project / Build Settings → Build | `rengine package <게임>` |
| 패키지 후 테스트 실행 | 묶음을 헤드리스로 N프레임 돌려 종료 코드·오류 로그 검사 (묶기의 일부) |
| 배포 스크립트 | `cargo xtask dist` (데모 게임 zip, 공개는 사용자 승인 후 `gh release create`) |
| 시작하기 튜토리얼 | `docs/guide/README.md` |

## 1. `rengine package`

```sh
rengine package <게임> [--out target/dist] [--debug] [--no-zip] [--frames 120] [--assets assets]
```

1. `cargo build --release -p <게임>` (`--debug`면 개발 빌드 — 스모크용, 빠름).
2. `<out>/<게임>/`에 실행 파일 + `assets/`(`.meta` 포함, 숨김 폴더·캐시 제외) + `README.txt`.
3. 검사: 묶음 폴더에서 `--headless --frames N`으로 실행 → 종료 코드 0, 로그에 `ERROR` 없음. 실패하면 오류 줄을 보여 주고 zip을 만들지 않는다.
4. zip: `<게임>-<os>.zip` (Windows는 기본 `tar`, 그 밖은 `zip`).

실행 파일을 탐색기에서 더블클릭하면 작업 폴더가 실행 파일 폴더가 아닐 수 있다 → 엔진은 `assets`가 작업 폴더에 없으면 실행 파일 옆 `assets`를 쓴다 (`AppArgs::from_env`).

## 2. 결과 (2026-12-03)

- `smoke-m24` 통과 (2.9초): `rengine package dodge --debug` → 검사 통과 → zip을 깨끗한 폴더에 풀기 → **다른 작업 폴더에서** `--title`로 실행 → 에셋을 실행 파일 옆에서 찾음, 타이틀 씬으로 바꿈, 오류 0줄.
- `cargo xtask dist` (릴리스): dodge·swarm·tiles 모두 검사 통과(종료 0, 오류 0줄), zip 8.3·9.2·7.7 MB (폴더 20~23 MB, 88초).
- 시작하기 문서: 설치 → 새 게임(Cargo.toml·main.rs·씬, 예제 코드는 clippy 통과 확인) → 에디터 → Luau → 콘텐츠 빠른 참고 → AI와 함께 → 배포.

하지 않은 것: GitHub Releases 공개(사용자 승인 대기), 출시용 기능 묶음(원격 제어·개발 도구 빼기)의 게임별 `ship` 기능, 임포트 캐시 미리 굽기(처음 실행 때 만든다), 에셋 묶음 파일(지금은 텍스트 폴더 그대로), 아이콘·버전 정보 리소스, macOS·Linux 묶음 검증.

## M43 출시 구성: ship 빌드·에셋 묶음·창 아이콘·터치 입력 (2026-12-04)

M24 묶음은 개발용 그대로였다. 원격 제어 포트와 개발 도구가 들어 있었고, 에셋은 폴더째였고, 아이콘이 없었고, 터치 화면에서 조작할 수 없었다.

언리얼의 Shipping 구성·`.pak`·프로젝트 아이콘·터치 입력, 유니티의 Development Build 끄기·AssetBundle·Player Settings 아이콘·Input.touches에 대응한다.

### 설계
- **ship 빌드**:
  - 엔진 기능 `ship`이 켜지면 기능이 컴파일돼 있어도 원격 제어(`RemotePlugin`)와 개발 도구를 등록하지 않는다. `--remote`를 주면 경고만 남긴다.
  - 게임은 `[features] ship = ["engine/ship"]`을 둔다(dodge).
  - `rengine package <게임> --ship`은 `--features ship`으로 `target/ship`에 빌드한다. 개발 빌드(`target/debug`)를 덮어쓰지 않아 원격 제어로 붙는 개발 실행 파일이 그대로 남는다.
- **에셋 묶음** `assets.pak`(`engine_platform::pack`):
  - 형식: `RPAK1` 머리, 줄 단위 색인(경로·시작·길이), 그 뒤 내용을 이어 붙인 것.
  - 시작할 때 에셋 폴더가 없고 `<에셋 폴더>.pak` 또는 실행 파일 옆 `assets.pak`이 있으면, 에셋 폴더 경로에 마운트한다.
  - `engine_platform::fs`의 읽기·존재·목록이 디스크에 없는 파일을 묶음에서 찾는다. 그래서 에셋 서버·씬·스크립트·소리가 고치지 않고 그대로 읽는다.
  - `rengine package --pak`은 폴더 대신 묶음을 쓴다. 묶기 전에 에셋 색인을 한 번 돌려 빠진 `.meta`를 만든다.
  - 묶음은 읽기 전용이다. 묶음에서 읽을 때는 `.meta`를 새로 쓰지 않는다(실행 파일 옆에 `assets` 폴더가 생기지 않게).
  - 묶음이 깨졌으면 시작할 때 인자 오류로 멈춘다. 마운트하면 로그에 `에셋 묶음에서 읽습니다`.
- **창 아이콘**: 에셋 폴더(또는 묶음)의 `icon.png`가 있으면 창과 작업 표시줄 아이콘으로 쓴다.
- **터치**:
  - 이벤트 `InputEvent::Touch { id, phase, position }`(창의 winit 터치)와 리소스 `Touches`(닿은 손가락·이번 프레임에 닿고 뗀 손가락).
  - 첫 손가락은 마우스 왼쪽 버튼처럼도 움직인다. 그래서 게임 UI 버튼과 슬라이더를 터치로 쓸 수 있다.
  - 저널에 남고 재생된다.
  - 명령 `input.touch {"x", "y", "id"?, "phase": "Tap"|"Start"|"Move"|"End"}`, `input.state`의 `touches`.

### 결과
| 항목 | 확인 |
|---|---|
| `engine_platform` 테스트 | 묶음 만들기 → 마운트 → 읽기·존재·목록, 디스크 파일이 먼저 |
| `engine_input` 테스트 | 터치 시작·이동·끝 → `Touches`, 첫 손가락 = 마우스 왼쪽 |
| `smoke-m43` (AI, CLI + MCP) | `rengine package dodge --ship --pak` → `assets.pak` 443 KB, `assets` 폴더 없음 → 묶음만으로 30프레임 종료 코드 0, `--remote`를 줘도 원격 정보 파일 없음(경고 로그) → 개발 빌드 타이틀에서 `input_touch` 닿기(손가락 1개) → 떼기 → 상태 `play` |
| 기존 | `smoke-m24`(폴더 묶음) 그대로 통과 |

고친 것:
- 묶음 실행 때 색인이 원본 파일 존재를 디스크로만 봐서 모든 `.meta`를 "원본 없음"으로 경고하던 것 → `engine_platform::fs::exists`.
- 마운트 로그가 로그 초기화 전이라 남지 않던 것 → 엔진 시작 뒤에 남긴다.

확인하지 못한 것: 실제 창 아이콘(헤드리스 스모크라 창이 없음), 실제 터치 화면.

하지 않은 것:
- 실행 파일 자체의 아이콘과 버전 리소스(Windows 리소스 컴파일러가 필요). 지금은 창 아이콘만이다.
- 묶음 압축과 암호화.
- 웹(wasm)·모바일 빌드. 터치 입력만 먼저 넣었다. 파일·스레드·창 계층을 wasm에 맞추는 일은 별도 마일스톤이다.
- macOS·Linux 묶음 확인.
- 여러 손가락 제스처(집기·회전) 해석.

## M63 웹 빌드 (2026-12-08)

- `rengine package <게임> --web`: `<게임>_web` 크레이트를 `wasm32-unknown-unknown`으로 빌드 → `wasm-bindgen --target web` → `assets.pak` + `index.html` (WebGPU 확인, 묶음 내려받아 `start(pak)`).
- 엔진 쪽 (플랫폼 분기는 `engine_platform`에):
  - `time::Instant`·`SystemTime` (웹은 `web-time`, std 시계는 wasm에서 패닉), 다른 크레이트의 `std::time::Instant`를 이것으로.
  - `task::run`: 비동기 작업 — 데스크톱은 그 자리에서 기다리고(pollster) 웹은 브라우저 이벤트 루프에 (`spawn_local`). 렌더러 장치 요청이 이것을 거쳐, 웹에서는 결과가 올 때까지 프레임마다 다시 본다.
  - `pack::mount_bytes`: 내려받은 묶음 바이트를 붙인다. 파일 읽기는 디스크가 없을 때(`Unsupported`)도 묶음에서.
  - `console`: 로그 콘솔 출력 (데스크톱 stderr, 웹 브라우저 콘솔). JSONL 로그 파일을 만들 수 없으면 콘솔만.
  - `thread::spawn_named`는 웹에서 오류 → 에셋 로더·씬 로딩은 그 자리에서 읽는다. 잡 시스템은 코어 1개 = 순차.
  - wgpu·egui-wgpu는 wasm에서 `fragile-send-sync-non-atomic-wasm`(스레드 없는 wasm에서 리소스로 담기), wgpu `webgpu` 백엔드. 클립보드(arboard)는 데스크톱만.
  - 창: 웹은 캔버스를 문서 body에 붙이고 이벤트 루프를 `spawn_app`으로 브라우저에 맡긴다.
- 결과 (`smoke-m63`): lantern 웹 묶음 — wasm 14.8 MB(릴리스, 압축 전), `start` 내보냄, 에셋 125개 726 KB. 도구(타깃·wasm-bindgen)가 없으면 스모크는 건너뛴다고 알린다.
- 확인하지 못한 것: 실제 브라우저 실행 (이 환경에서 헤드리스 Chrome 실행이 막혔다). 오디오(kira/cpal 웹 출력)·게임패드(웹 Gamepad API)·저장 파일은 웹에서 시험하지 않았다. wasm 크기 줄이기(wasm-opt, 기능 빼기)도 남았다.
