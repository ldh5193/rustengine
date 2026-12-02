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
