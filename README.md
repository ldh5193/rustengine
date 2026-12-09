# rustengine

**Rust로 만든, AI 에이전트 친화적인 2D/3D 게임 엔진.**

![shrine — 3D 액션 검증 게임](docs/images/shrine.png)

![lantern — 2D 플랫포머 검증 게임](docs/images/lantern.png)

## 어떤 엔진인가

사람이 에디터와 개발 도구로 하는 일을 모두 엔진 명령으로도 할 수 있다. AI 에이전트는 [MCP](https://modelcontextprotocol.io)로 그 명령을 불러, 실행 중인 게임을 멈추고 들여다보고 고친 뒤 스크린숏 픽셀이나 소리 크기 같은 숫자로 결과를 확인한다.

- **모든 조작이 명령이다.** 시간 멈춤, 엔티티 조회·수정, 스크린숏, 에디터 편집까지 사람과 AI가 같은 길을 쓴다.
- **같은 입력이면 같은 결과가 나온다.** 고정 틱, 고정 난수, 명령 기록 재생으로 버그를 그대로 재현한다.
- **에셋은 텍스트다.** 씬, 프리팹, 게임 UI를 엔진 없이 검사하고 의미 단위로 비교한다.

## 들어 있는 것

| 분야 | 내용 |
|---|---|
| 2D | 스프라이트, 타일맵, 조명·그림자, 사용자 셰이더, 파티클, 물리, 캐릭터 |
| 3D | PBR, 그림자, 하늘·반사 프로브, 후처리, 지형, 물·안개, glTF, 물리, 캐릭터, 내비메시 |
| 공통 | ECS, 애니메이션, 소리, 입력, 게임 UI, 비헤이비어 트리, 멀티플레이, Luau 스크립트 |
| 도구 | 에디터, 게임 안 개발 도구, CLI `rengine`, MCP 서버, Windows·웹 빌드 |

![rengine-editor — 계층, 뷰포트, 인스펙터](docs/images/editor.png)

## 해 보기

[Rust](https://rustup.rs)를 설치한 뒤 저장소를 받는다. Windows에서 개발하고 확인한다.

```
git clone https://github.com/ldh5193/rustengine
cd rustengine
cargo run -p shrine -- --title    # 3D 액션
cargo run -p lantern -- --title   # 2D 플랫포머
cargo run -p engine_editor -- --game dodge --scene scenes/dodge.scene.ron   # 에디터
```

AI 에이전트를 붙이려면 저장소 폴더에서 Claude Code를 연 뒤 게임을 `--remote 0`으로 띄운다 (`.mcp.json`이 들어 있다).

## 상태

개인 프로젝트이고 아직 실험 단계다. API와 파일 형식은 바뀔 수 있다.

## 더 알아보기

- [시작 안내](docs/guide/README.md)
- [기능별 사용법](docs/REFERENCE.md)
- [설계 문서](docs/DESIGN.md)
- [작업 규칙](AGENTS.md)

## 라이선스

MIT 또는 Apache-2.0 중 선택 (`LICENSE-MIT`, `LICENSE-APACHE`).
