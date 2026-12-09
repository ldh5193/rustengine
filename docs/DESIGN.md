# rustengine 아키텍처 설계 — v1.0

> 상태: **확정 (2026-11-23)** — 이후 변경은 버전을 올리고 변경 사유를 기록
> 전제: ① 2D·3D 모두 지원 ② 학습용으로 직접 만든 뒤 실사용으로 전환 ③ ECS 기반
> ④ **디버깅·개발 도구는 초반부터 핵심 기능** ⑤ **사람과 AI 에이전트가 똑같이 조작·디버깅 가능**
>
> v1.0 변경 (2026-11-24): M5 구현 결정 — ① Luau 비헤이비어 층: `Script { source: AssetRef }` + `on_start`/`on_update(self, dt)`, 컴포넌트는 리플렉션 경유 `self.Transform.scale.x`(호출 동안 캐시, 끝나면 되씀, 틀 = 현재 값), 그 밖의 이름은 엔티티별 상태(리로드에도 유지). 바인딩 없음 ② 스크립트도 에셋: `.luau`에 `.meta`(UID `scr_`) ③ 오류 정책: 컴파일 실패 → 이전 버전 유지, 실행 오류 → 그 스크립트만 멈춤(쓰기 버림), 호출당 0.25초 넘으면 중단 ④ 샌드박스 + 스크립트마다 별도 전역 ⑤ `script.eval`(AI·콘솔 REPL), `script.types`(.d.luau, luau-lsp 정의) — **`--!strict` 타입 검사기는 엔진에 없음**(mlua에 Luau Analysis 없음) → 에디터의 luau-lsp에 맡김 ⑥ `wait()` 코루틴·시스템 층 API·`port.*`는 M6 ⑦ 라이브 2단: `live.snapshot` + `--restore` + `rengine live <패키지>` 감독자(빌드는 게임이 도는 동안, 실행 파일은 복사본 실행 — Windows는 실행 중 exe를 못 덮어씀). `live.apply` 대신 감독자가 저장을 감지 ⑧ 1단: 시스템을 `HotFn`으로 호출(`hotpatch` feature), 크기 0 함수 복사는 `engine_platform::hotpatch::zst_copy`(unsafe는 플랫폼에만), 패치 뒤 `TypeInfo`를 `HotFn`으로 다시 얻어 dirty-schema 판정 → `SaveBlock`으로 씬 저장 차단. **tip(실행 파일) 크레이트의 시스템만 패치됨** — lib 크레이트(dodge의 `lib.rs`) 시스템은 패치가 "적용"돼도 동작 불변 (실측) ⑨ dx 전체 재빌드(FullReloadStart) 때 스냅샷·일시정지 → 새 프로세스가 자동 복원
> v0.9 변경 (2026-11-24): M4 구현 결정 — ① 에셋 참조 `(uid, path)`: UID 우선, 없거나 모르면 경로(경고 1회), 옛 경로 문자열도 읽음 ② `.meta`는 엔진이 소스를 처음 볼 때 만든다(유니티 방식), 설정: `srgb`, `filter` ③ 로딩: 헤드리스 동기(결정성), 창 모드 백그라운드 스레드 ④ 핫 리로드는 OS 알림 대신 0.3초 폴링(의존성 0, 모든 플랫폼 동일), 감시 파일이 사라지면 재색인 → 실행 중 이름 바꾸기도 UID로 유지 ⑤ 임포트 캐시 `.cache/imported/<uid>.rgba` (크기·수정 시각·설정으로 무효화) ⑥ `rengine asset mv`·`check --fix`는 씬 파일을 다시 쓰지 않고 참조 문자열만 바꾼다(주석 보존) ⑦ `Handle<T>` 참조 계수·에셋 언로드·씬 파일 자체의 UID·프리팹은 M5 이후 ⑧ `engine_test::TestApp` 시나리오 테스트
> v0.8 변경 (2026-11-24): M3 구현 결정 — ① 시스템 매개변수(`Res`/`ResMut`/`Query`/`&mut Commands`)를 **unsafe 없이**: 시스템 실행마다 월드를 열 단위 대여 상태로 쪼개 쓰기=하나·읽기=여럿을 실행 중 강제, 충돌은 등록 시 에러, 실행당 힙 할당 0 ② 크레이트 분리: `engine_graphics`(Sprite·Camera2d·Color·DebugDraw — wgpu 없음, 서버 빌드도 씬 저장 가능), `engine_ui`(egui 컨텍스트·입력, wgpu 없음), `engine_devtools`(인스펙터·콘솔·통계), `engine_input`, `engine_transform` ③ 렌더는 메인 텍스처에 그린 뒤 창으로 복사 — 헤드리스 `--offscreen`과 같은 코드, 스크린숏에 UI가 안 찍힘 ④ 통계의 CPU 시간에서 vsync 대기를 뺌 ⑤ `devtools.select`: AI가 사람의 인스펙터에서 엔티티를 가리킴 ⑥ 보류: CI 웹·Android·iOS 빌드(대상 툴체인 미설치, 원격 CI 없음), 화면 클릭으로 엔티티 고르기, 변경 감지 기반 트랜스폼 전파
> v0.7.1 변경 (2026-11-24): 경량성보다 목표 기능 우선 (§4.15), 예산 상향 — 실행 파일 서버형 2 → 4MB·창 모드 10 → 20MB, 의존성 서버형 50 → 80·창 모드 130 → 220(M3 egui 대비)·engine_app 45 → 60
> v0.7 변경 (2026-11-24): M2 구현 결정 — ① 원격 제어 전송을 WebSocket → **TCP 위 줄 단위 JSON-RPC 2.0**으로 (표준 라이브러리만, 의존성 0, P14) ② MCP는 `rmcp` SDK 대신 직접 구현(stdio 메시지 3종) ③ 프레임 맨 앞에 `Stage::Commands` 신설: **명령 → 시간 갱신 → First** 순서 (`time.pause`가 그 프레임부터 적용) ④ `time.step`·`profile.capture` 뒤 명령은 장벽으로 대기 ⑤ 크레이트: `engine_command`(레지스트리·저널), `engine_remote`(서버), `tools/engine_mcp`. `engine_devtools`는 M3 인스펙터 전용 ⑥ 시스템 매개변수(`Query<..>` 인자)는 M3으로 — M2 완료 기준과 무관하고, 게임 시스템이 늘어나는 M3에서 실제 사용 패턴을 보고 설계 ⑦ 접속 토큰은 보류 (127.0.0.1 전용 바인딩만)
> v0.6.2 변경 (2026-11-24): M1 구현 결정 — 아키타입 저장소 unsafe 없이(열 = `Vec<T>` + `Any`), RON 읽기·쓰기 직접 구현(`ron` 크레이트는 enum 변형 이름을 잃음), 매크로 크레이트 하나(`engine_macros`)로 통합, 시스템 매개변수(`Query<..>` 인자)는 M2로
> v0.6.1 변경 (2026-11-24): subsecond 스파이크 결과를 §4.8에 반영
> v0.6 변경 (2026-11-24): 경량성 원칙 P14와 예산(§4.15), 프로파일링 설계(§4.16), 창·렌더를 Cargo feature로 분리, 마일스톤에 통계·프로파일러 반영
> v0.5 변경: 전 플랫폼(§4.11), 멀티플레이(§4.12), 혼합 정밀도(§4.13), ECS 관계 기반 계층(§4.14), 엄격한 코딩 표준(`docs/CODING_STANDARD.md`), 마일스톤에 네트워크 추가
> v0.4.3 변경: 미결정 사항 점검 — 시점별 목록 추가 (§9)
> v0.4.2 변경: Luau API 2층화 — 비헤이비어 층(기본) + 시스템 층(고급) (§4.9)
> v0.4.1 변경: 이중 언어 게임 프레임워크(P13, §4.9.1)
> v0.4 변경: 라이브 코딩 2단 구조(§4.8), Luau 스크립팅(§4.9), 도메인 그래프(§4.10), 범용 비주얼 스크립팅 제외, 승격 사다리(P11). 근거: `docs/research/Rust 엔진 라이브코딩과 스크립팅.md` (세부 조사 `docs/research/notes/`)
> v0.3 변경: 텍스트 기반 에셋 포맷(P10, §4.7), `rengine` CLI, 씬 포맷을 M1로
> v0.2 변경: 스레드 전략 확정, 원칙 P7–P9 추가, 리플렉션을 코어로 앞당김, 개발 도구 계층(§5) 신설, 마일스톤 재배치

---

## 1. 설계 원칙

**기조: 언리얼 수준의 최적화와 품질, 유니티 수준의 자유도와 가벼움.** 아래 원칙과 모든 기능은 이 기준으로 판단한다.

| # | 원칙 | 이유 |
|---|---|---|
| P1 | **소유권은 한 곳에** — `World`가 모든 데이터를 소유하고, 나머지는 ID(`Entity`, `Handle<T>`)로 참조 | Rust 빌림 규칙과 싸우지 않는 확장 가능한 방법. 댕글링 참조가 원천적으로 없음 |
| P2 | **데이터와 로직 분리** — 컴포넌트는 순수 데이터, 로직은 시스템 | 시스템이 읽기/쓰기 범위를 타입으로 선언 → 자동 병렬화 가능 |
| P3 | **모든 기능은 플러그인** | 2D 게임은 3D를 빼면 됨. 외부 크레이트로 교체하는 단위도 플러그인 |
| P4 | **교체 경계는 필요한 곳에만** | 과도한 트레이트 추상화는 성능과 사용성을 모두 잃음 |
| P5 | **2D는 3D의 특수한 경우** | 트랜스폼·카메라·렌더 코어 공유 |
| P6 | **게임 월드와 렌더 월드는 처음부터 분리** (Extract), **별도 렌더 스레드는 켜고 끄는 옵션** | §4.4 참조 |
| P7 | **모든 조작은 명령(Command)으로 — UI는 명령 위의 얇은 껍데기** | 사람이 버튼을 누르든 AI가 원격 호출을 하든 *같은 코드 경로*를 탄다. 기능을 하나 만들면 사람과 AI가 동시에 쓸 수 있음 |
| P8 | **관찰 가능성 우선** — 모든 상태(엔티티, 컴포넌트, 로그, 성능, 화면)를 구조화된 데이터로 조회 가능 | 사람은 화면으로 보고, AI는 데이터로 본다. 둘 다 같은 원천을 본다 |
| P9 | **결정성과 헤드리스** — 일시정지·프레임 단위 진행·고정 시드·창 없이 실행 | 버그 재현, 자동 테스트, AI 에이전트의 실험 루프에 필수 |
| P10 | **텍스트 우선 에셋** — 엔진이 만드는 에셋(씬, 프리팹, 머티리얼, 설정)은 사람이 읽을 수 있는 텍스트. 엔진을 켜지 않고도 읽기·비교·수정·검증 가능 | 언리얼 `.uasset`의 문제(에디터 없이는 내용도 diff도 못 봄)를 피한다. git diff·코드 리뷰·AI 편집이 그대로 됨. §4.7 참조 |
| P11 | **승격 사다리** — Luau 스크립트와 Rust 시스템은 같은 ECS API 모양(`Query`, `Res`, `Commands`)을 쓴다. 무거운 코드는 자동 변환이 아니라 AI 보조 이식 + 차등 테스트로 한 칸 올린다 | 블루프린트 → C++ 이식 흐름을 공식화하되, 자동 변환기(Nativization, HipHop PHP)가 실패한 "두 경로 불일치" 문제를 피함 |
| P12 | **데이터 모양이 바뀌면 메모리를 고치지 않고 저장 → 재시작 → 복원** | UE Reinstancing / Hot Reload의 BP 손상 사고를 구조적으로 피함. 라이브 코딩, 차등 테스트, 크래시 리포트가 같은 스냅샷 기능을 재사용 |
| P13 | **이중 언어 게임 프레임워크** — 게임 프레임워크는 Rust로 한 번 작성하고, 리플렉션으로 Luau에 자동 노출한다. 게임 코드는 Rust와 Luau를 한 게임 안에서 섞어 쓴다. "Luau에서만 되는 기능"은 없고, "Rust에서만 되는 기능"은 엔진 내부 확장(렌더 패스, 병렬 시스템 등)으로 한정 | UE의 C++ + `BlueprintCallable` 구조와 같지만, 노출을 손으로 표시하지 않고 리플렉션이 자동으로 함. §4.9.1 참조 |
| P14 | **가벼움은 숫자로 지킨다** — 크기·의존성·프레임 비용·메모리·빌드 시간을 측정하고 예산으로 강제. 기능은 Cargo feature로 빼고 빌드할 수 있어야 하며, 쓰지 않는 기능과 꺼진 계측은 비용 0 | "가볍게 만들자"는 다짐은 기능이 늘면 무너진다. 예산을 넘는 순간 CI가 알려 줌. §4.15 참조 |

---

## 2. 계층 구조

```
┌──────────────────────────────────────────────────────────────────┐
│  게임 코드                                                        │
├──────────────────────────────────────────────────────────────────┤
│  engine  ─ 파사드: 플러그인 재노출 + prelude                        │
├────────────┬────────────┬──────────┬────────┬────────────────────┤
│ render_2d  │ render_3d  │ physics  │ audio  │  devtools ──────┐  │  ← 기능 플러그인
│            │            │          │        │  inspector(egui)│  │
│            │            │          │        │  remote(JSON-RPC)│ │
├────────────┴────────────┼──────────┴────────┴──────────────────┤ │
│ render (렌더 코어)       │ scene · asset · input · window · time │ │  ← 공유 기반
│                         │ debug_draw                            │ │
├─────────────────────────┴───────────────────────────────────────┤ │
│ app      ─ App, Plugin, Schedule, 게임 루프                       │ │  ← 코어 프레임워크
│ command  ─ 명령 레지스트리, 스키마, 명령 기록(저널)  ◀──────────────┼─┘
│ diag     ─ 구조화 로그, 프레임 통계, 크래시 리포트                  │
│ ecs      ─ World, Entity, Component, Query, System, Resource     │
│ reflect  ─ 타입 레지스트리, 필드 경로 접근, 직렬화                  │
│ core / math                                                      │
├──────────────────────────────────────────────────────────────────┤
│ 외부: winit · wgpu · glam · tracing · serde                       │
└──────────────────────────────────────────────────────────────────┘

별도 바이너리:  engine_mcp  ─ MCP(stdio) ↔ 엔진 JSON-RPC 브리지 (AI 에이전트용)
```

의존 방향은 위에서 아래로만. 실제 크레이트의 계층표는 `xtask/src/layers.rs`에 있고 `cargo xtask policy`가 검사한다 (같은 계층끼리의 의존도 금지).
렌더러는 크레이트 하나(`engine_render`, wgpu를 한 곳에 가두기 위해)이고, 그림의 render 코어 / render_2d / render_3d는 그 안의 공용 모듈 / `two` / `three` 모듈이다 — 경계는 같은 검사가 지킨다.

---

## 3. 언리얼 ↔ rustengine 대응표

| 언리얼 | rustengine | 차이점 |
|---|---|---|
| `UWorld` | `World` | 모든 데이터의 유일한 소유자 |
| `AActor` | `Entity` | 객체가 아니라 ID (인덱스 + 세대) |
| `UActorComponent` | `Component` | 메서드 없는 순수 데이터 |
| `Tick()` | `System` | 함수 하나가 해당 엔티티 전체를 순회 |
| Tick Group | `Schedule` 단계 | |
| `USubsystem` | `Resource` | |
| Delegate | `Event<T>` | 이중 버퍼 큐 |
| `TSoftObjectPtr` | `Handle<T>` | |
| RHI | wgpu | |
| RDG | 렌더 그래프 | |
| `FPrimitiveSceneProxy` | Extract | |
| **UHT + `UPROPERTY`** | **`#[derive(Reflect)]`** | Rust엔 런타임 리플렉션이 없어 derive 매크로가 메타데이터 생성 (UHT와 같은 역할) |
| **콘솔 명령 / CVar / `UFUNCTION(Exec)`** | **`Command`** | 인자 스키마가 있어 AI가 스스로 발견·호출 가능 |
| **Remote Control API** (HTTP/WebSocket) | **remote (JSON-RPC)** + **engine_mcp** | 같은 발상. 처음부터 엔진 코어에 내장 |
| **Unreal Insights / `stat` 명령** | **diag** + Tracy | 사람용(Tracy)과 AI용(구조화 통계) 동시 제공 |
| **Visual Logger / Gameplay Debugger** | **debug_draw** + 명령 기록 | |
| **Output Log** | 구조화 로그 (콘솔 + JSON Lines + 메모리 링버퍼) | |

---

## 4. 코어 프레임워크

### 4.1 ECS

```rust
#[derive(Component, Reflect)]
struct Velocity(Vec3);

fn movement(time: Res<Time>, mut q: Query<(&mut Transform, &Velocity)>) {
    for (mut tf, vel) in &mut q {
        tf.translation += vel.0 * time.delta_secs();
    }
}
```

| 결정 | 선택 | 근거 |
|---|---|---|
| 저장 방식 | Archetype(테이블) | 순회가 캐시 친화적. bevy_ecs와 같은 방식 |
| 엔티티 ID | 32비트 인덱스 + 32비트 세대 | 죽은 참조 감지 |
| 구조 변경 | `Commands`로 지연 적용 | 순회 중 저장소 변경 방지 |
| API 모양 | bevy_ecs의 부분집합 | 실사용 전환 시 교체 용이 |
| 이름 | `Name` 컴포넌트 + 경로 조회(`"Player/Weapon"`) | Entity ID는 실행마다 달라짐. 사람·AI 모두 **안정적인 이름**으로 지목할 수 있어야 함 |

### 4.2 리플렉션 (코어로 앞당김)

개발 도구의 전제 조건이다. 인스펙터에서 필드를 보여주거나, AI가 `Transform.translation.y`를 바꾸거나, 월드를 JSON으로 덤프하려면 **런타임에 타입 정보**가 필요하다.

```rust
#[derive(Component, Reflect)]
struct Health { current: f32, max: f32 }

// 런타임에:
registry.get("Health")              // → 필드 목록, 타입, 문서 주석
reflect.set_path("current", 50.0)   // → 경로로 값 변경
serde_json::to_value(&reflect)      // → JSON
```

- `#[derive(Reflect)]`가 필드 이름·타입·문서 주석을 생성 (언리얼 UHT와 같은 역할)
- 타입 레지스트리: 이름 → 타입 정보 → 생성/직렬화/역직렬화 함수
- API는 bevy_reflect의 부분집합에 맞춤

### 4.3 App과 Plugin, 게임 루프

```rust
App::new()
    .add_plugins(DefaultPlugins)       // window, input, time, asset, render, diag, command
    .add_plugins(DevToolsPlugin)       // 인스펙터 + 원격 제어 (개발 빌드 기본 포함)
    .add_plugins(Render2dPlugin)
    .add_systems(Update, (movement, shoot))
    .run();
```

```
매 프레임 (frame N):
  ┌ OS 이벤트 처리 (창, 입력)
  ├ 명령 처리     — 대기 중인 명령 실행 (사람/AI 구분 없이 같은 큐, 같은 시점)
  ├ First         — 시간, 입력 갱신
  ├ FixedUpdate   — 0~N회 (기본 60Hz)
  ├ Update
  ├ PostUpdate    — 트랜스폼 전파
  ├ Extract       — Main World → Render World
  ├ Render
  └ Diagnostics   — 프레임 통계 기록, 로그 링버퍼 정리
```

- 명령을 프레임의 **정해진 지점**에서만 실행 → 결과가 결정적이고, 명령 기록을 재생하면 같은 결과
- `Time`은 일시정지·배속·프레임 단위 진행(`step`)을 지원

### 4.4 스레드 전략 (확정)

| 단계 | 구조 | 시점 |
|---|---|---|
| 1 | **단일 스레드**: 모든 시스템을 순서대로 실행. 렌더 월드는 분리돼 있지만 같은 스레드 | M0~ |
| 2 | **잡 시스템**: 접근 범위가 겹치지 않는 시스템을 워커 풀에서 병렬 실행, 렌더 커맨드 녹화 병렬화 | **M12 완료** (배치 병렬 + `par_for_each_mut`, 렌더 녹화 병렬은 M13과 함께) |
| 3 | **파이프라인 렌더 스레드**: 게임이 N+1 프레임을 계산하는 동안 렌더가 N 프레임을 그림. `PipelinedRenderingPlugin`으로 켜고 끔 | **M13 완료** (`RenderPipeline` 리소스·`--render-thread`·`render.pipeline`, 기본 끔) |

- **렌더 월드 분리(Extract)는 처음부터 한다.** 비용이 작고, 3단계로 갈 때 렌더러 코드를 바꾸지 않게 해준다.
- **렌더 스레드는 만들되 옵션으로.** 개발·디버깅 중에는 끄는 것을 기본으로 한다 — 켜면 "게임 프레임 N"과 "화면에 보이는 프레임 N-1"이 어긋나 디버깅이 어려워지기 때문. 출시 빌드에서 측정 후 켠다.
- 메인 스레드는 OS 이벤트·창을 담당 (winit/macOS 제약).
- 모든 디버그 데이터(스크린샷, 통계, 로그)에는 **프레임 번호**를 붙여, 파이프라이닝을 켜도 어느 프레임의 정보인지 명확하게 한다.

### 4.5 2D + 3D 통합

| 요소 | 설계 |
|---|---|
| 좌표계 | **오른손 좌표계, Y-up** (glTF·USD·glam·학습 자료 관례). 언리얼(왼손 Z-up) 에셋은 임포트 시 변환 |
| 트랜스폼 | 항상 3D. 2D는 z를 레이어로 사용. 위치는 f64, 회전·스케일은 f32 (§4.13) |
| 카메라 | `Projection::Orthographic` / `Perspective` |
| 렌더 단계 | `Transparent2d` · `Opaque3d` · `Transparent3d` · `Ui` · `DebugOverlay` |
| 물리 | 2D / 3D 별도 플러그인 |

### 4.6 에셋 시스템

- `Handle<T>` (강한/약한), `Assets<T>`, 확장자별 `AssetLoader`
- 비동기 로딩, 파일 감시 → 핫 리로드 (`asset.reload` 명령으로도 가능)
- 에셋 식별: **UID + 경로** (§4.7.3)

### 4.7 텍스트 기반 에셋 포맷

#### 4.7.1 에셋의 두 종류

| 종류 | 예 | 저장 형태 | 메타데이터 |
|---|---|---|---|
| **소스 에셋** — 외부 툴이 만든 것 | `.png`, `.gltf`, `.wav`, `.wgsl` | 표준 포맷 그대로 (바이너리일 수 있지만 *공개 표준*이라 어떤 툴로도 열림) | 옆에 **`.meta` 사이드카** (UID + 임포트 설정) |
| **엔진 에셋** — 엔진이 만드는 것 | 씬, 프리팹, 머티리얼, 입력 매핑, 프로젝트 설정 | **텍스트 (RON)** | 파일 헤더에 UID 내장 (사이드카 불필요) |
| 임포트 캐시 — 엔진이 변환한 것 | GPU용 텍스처, 최적화된 메시 | `.cache/imported/` (git 제외, 언제든 재생성) | — |

언리얼은 이 셋이 `.uasset` 하나에 섞여 있다. 유니티(`.meta` + YAML 씬 + `Library/`)와 고도(`.import` + `.tscn` + `.godot/imported/`)는 분리돼 있으며, 이 설계는 그 방식을 따른다.

#### 4.7.2 포맷: RON (Rust Object Notation) — **확정 (2026-11-23)**

| 후보 | 장점 | 단점 |
|---|---|---|
| **RON** ✅ | Rust 타입(구조체, enum, 튜플)을 그대로 표현, 주석·끝 쉼표 허용, Bevy 씬 포맷과 같음 | JSON만큼 범용 툴이 많지 않음 |
| JSON | 모든 툴·AI가 익숙, JSON Schema 검증 | 주석 불가, enum 표현이 장황, 사람이 손으로 고치기 불편 |
| YAML (유니티) | 사람이 읽기 좋음 | 들여쓰기·암묵적 타입 변환 함정(`no` → false), 파서 차이 |
| TOML | 설정 파일엔 최적 | 깊은 중첩(씬 계층)에 부적합 |

RON의 약점(범용 검증 툴 부족)은 아래 CLI와 스키마 내보내기로 보완한다. 프로젝트 설정 파일만은 TOML도 허용.

#### 4.7.3 에셋 참조: UID + 경로

```ron
Asset(uid: "img_91be04d2", path: "textures/player.png")
```

- **UID**: 파일 이름을 바꿔도 참조가 깨지지 않음 (유니티 GUID 방식)
- **경로**: 사람·AI가 바로 알아볼 수 있음 (유니티 GUID만으로는 무슨 파일인지 모름 — 고도 4의 `uid://` + 경로 방식)
- 로드 시 UID로 찾고, 실패하면 경로로 찾은 뒤 경고. 이름 변경 시 도구가 경로를 일괄 갱신

#### 4.7.4 씬 파일 예시 (ECS 직렬화)

```ron
// assets/scenes/level1.scene.ron
(
    format: 1,
    uid: "scn_7f3a9c2e",
    entities: {
        "player": (
            components: {
                "Name": ("Player"),
                "Transform": (translation: (0.0, 1.0, 0.0)),
                "Sprite": (image: Asset(uid: "img_91be04d2", path: "textures/player.png")),
                "Health": (current: 100.0, max: 100.0),
            },
        ),
        "player/weapon": (
            parent: "player",
            components: {
                "Name": ("Weapon"),
                "Transform": (translation: (0.5, 0.0, 0.0)),
            },
        ),
    },
)
```

```ron
// assets/textures/player.png.meta
(
    format: 1,
    uid: "img_91be04d2",
    importer: "image",
    settings: (srgb: true, filter: Nearest, mipmaps: false),
)
```

#### 4.7.5 diff·병합 친화 규칙

| 규칙 | 이유 |
|---|---|
| 파일 속 엔티티 키는 **사람이 읽는 안정적 ID** (`"player/weapon"`). 런타임 `Entity` ID는 절대 저장하지 않음 | 실행마다 바뀌는 숫자가 diff를 오염시키지 않게 |
| 엔티티 간 참조도 이 파일 내 ID로 (`parent: "player"`) | |
| **기본값과 같은 필드는 생략** (고도 방식) | 파일이 작고, 실제로 바꾼 값만 diff에 보임 |
| 출력 순서 고정: 엔티티는 작성 순서, 컴포넌트는 이름순, 필드는 선언순 | 저장할 때마다 순서가 바뀌는 무의미한 diff 방지 |
| 실수는 왕복 가능한 최단 표현 (`0.1`이지 `0.100000001`이 아님) | |
| 런타임 전용 컴포넌트(`GlobalTransform`, 렌더 캐시)는 `#[reflect(skip_serializing)]`로 저장 제외 | 계산 결과가 파일에 들어가지 않게 |
| 파일마다 `format` 버전, 컴포넌트 타입 변경 시 마이그레이션 함수 등록 | 필드 이름을 바꿔도 옛 파일이 계속 읽힘 |

#### 4.7.6 엔진 없이 쓰는 도구

게임의 컴포넌트 타입은 Rust 코드에 있으므로, 범용 도구가 이를 알려면 스키마가 필요하다. 엔진은 개발 실행·빌드 시 **타입 레지스트리를 `.engine/schema.json`(JSON Schema)으로 내보낸다** — 이 파일만 있으면 엔진을 켜지 않고 검증 가능.

| 도구 | 기능 |
|---|---|
| `rengine asset check [경로]` | 모든 에셋 파싱 + 스키마 검증 + 깨진 참조(UID/경로) 탐지 |
| `rengine asset show <파일>` | 기본값까지 채운 전체 내용 출력 |
| `rengine asset diff <a> <b>` | **의미 단위 비교**: "엔티티 player의 Health.max: 100 → 120" |
| `rengine asset mv <from> <to>` | 이름 변경 + 모든 참조 경로 갱신 |
| `rengine asset migrate` | 구버전 포맷 일괄 변환 |
| `rengine schema <타입>` | 컴포넌트 스키마 조회 |

- 창도 GPU도 쓰지 않는 가벼운 CLI (`tools/engine_cli`). `--json` 출력 옵션으로 AI가 결과를 바로 파싱
- `.gitattributes`에 diff 드라이버로 등록 → `git diff`가 의미 단위 비교를 보여줌
- 같은 기능을 엔진 명령으로도 제공 (`asset.check`, `scene.save`, `scene.load`) — 인스펙터에서 수정한 내용은 텍스트 파일로 저장되고, 텍스트 파일을 고치면 실행 중인 엔진에 핫 리로드

#### 4.7.7 출시 빌드

개발 중에는 텍스트를 직접 읽는다. 출시 빌드는 **쿠킹** 단계에서 텍스트 → 바이너리(빠른 로딩)로 변환한다. 원본은 항상 텍스트이고, 바이너리는 빌드 산출물일 뿐이다.

### 4.8 라이브 코딩 — 2단 구조

| 단계 | 조건 | 방식 | UE 대응 |
|---|---|---|---|
| **2단: 스냅샷 재시작** (먼저 구현) | 컴포넌트·리소스 스키마, 시스템 시그니처, 게임 외 크레이트 중 하나라도 변경 | 리플렉션으로 월드를 RON 저장 → 재빌드·재시작 → **필드 이름 매칭으로 복원** (새 필드는 `Default`, 사라진 필드는 로그 후 버림, 이름 변경은 마이그레이션 속성) | Object Reinstancing을 메모리 수술 대신 데이터 변환으로 |
| **1단: 핫패치** | 게임(tip) 크레이트의 함수 본문만 변경 | `subsecond` 점프 테이블로 시스템 함수 교체 (프로세스 유지) | Live Coding (Live++) |

- `live.apply` 명령 하나가 **스키마 해시(리플렉션) · 시스템 시그니처 · 변경 크레이트 목록**을 비교해 단계를 자동 선택하고, 결과와 이유를 보고한다 (예: "재시작: `Health`에 `max` 필드 추가, 엔티티 120개 이전")
- subsecond는 tip 크레이트 외의 변경을 **조용히 무시**하므로 변경 크레이트 검사는 필수
- 1단 패치가 리플렉션 타입을 건드린 세션은 **dirty-schema** — 2단으로 검증될 때까지 에셋 저장 차단 (UE Hot Reload BP 손상 방지)
- 금지 규칙(린트·문서로 강제): 게임플레이 상태를 `static`/`thread_local!`/시스템 캡처 클로저에 두지 않기, 컴포넌트에 함수 포인터·원시 포인터 금지, 디스크에는 TypeId 대신 타입 경로 문자열
- 핫패치 백엔드는 트레이트 뒤에 둔다 (subsecond는 실험 단계 — 교체 가능해야 함)
- Live++는 Rust 미지원, dylib 교체(hot-lib-reloader)는 UE Hot Reload와 같은 위험이라 채택하지 않음
- **스파이크 결과 (2026-11-24, `docs/spikes/subsecond.md`)**: Win11 + MSVC에서 동작 확인. 저장 → 반영 0.8~1.3초, 패치 적용 5~19ms. 이에 따른 규칙:
  - 엔진은 시스템을 `HotFn::current(fn 아이템)`으로 호출한다. **참조 하나를 캡처한 클로저는 크기가 8바이트라 subsecond가 함수 포인터로 오인해 패치를 조용히 무시**하므로, 캡처 클로저 시스템은 핫패치 대상에서 제외하고 `live.doctor`가 경고
  - 패치는 수신 스레드가 큐에 넣고 **프레임 경계(First 이전)에서 적용** (`connect_subsecond()`의 즉시 적용은 쓰지 않음)
  - tip 크레이트 리소스의 레이아웃이 바뀌면 패치된 코드에서 `TypeId`가 달라져 옛 데이터를 못 찾는 현상 관찰 → 보장된 동작이 아니므로 스키마 해시로 감지해 2단으로
  - 연결 코드(`dioxus-devtools`, 의존성 +46)는 `live` feature 뒤, 출시 빌드 제외
- 측정 필요: 스냅샷 → 재시작 → 복원 시간 (`live.doctor`로 툴체인 점검)

### 4.9 스크립팅 — Luau

| 결정 | 내용 |
|---|---|
| 언어 | **Luau** (`mlua` 크레이트). 성숙도, 내장 샌드박스, 점진적 타입, LLM 친숙도(Lua 계열) |
| 타입 | **`--!strict` 기본** — 타입 안전성 확보 + 향후 자동 변환 여지 보존 |
| 바인딩 | **수작업 바인딩 없음**. 리플렉션 레지스트리가 곧 스크립팅 ABI (bevy_mod_scripting 방식, UE의 UPROPERTY → 블루프린트 노출과 같은 구조) |
| 타입 정의 | 레지스트리에서 `.d.luau` 자동 생성 → 타입 검사, 에디터·AI 자동완성 근거 |
| API 모양 | **2층** (v0.4.2). ① 기본 = 비헤이비어 층: 엔티티에 스크립트를 붙이고 `on_update(self, dt)`, 이벤트 콜백, `wait()` 코루틴, `self.Health.current` 속성 접근 (Roblox·Godot·Unity MonoBehaviour 방식) ② 고급 = 시스템 층: Rust ECS API를 1:1로 본뜸 `Query(Transform, Velocity)` ↔ `Query<(&mut Transform, &Velocity)>`. 비헤이비어 층은 Rust 프레임워크가 ECS 위에 구현한 설탕이라 데이터는 항상 ECS |
| 컴포넌트 정의 | Rust(또는 RON 스키마)가 원칙. 스크립트 정의 컴포넌트는 프로토타입 전용, "출시 전 승격 필요" 표시 |
| 리로드 | 스크립트는 에셋 — 파일 변경 시 핫 리로드 |
| 출시 | 기본은 **Luau 바이트코드로 출시**. JIT 금지 플랫폼(iOS·콘솔)은 인터프리터 |

**Rust로의 승격 (P11)**

```
port.skeleton  : Luau 시스템 → Rust 시스템 시그니처 골격 생성
(AI 에이전트)   : 본문 이식
port.difftest  : 같은 RON 월드 스냅샷에서 Luau 버전과 Rust 버전을 각각 N틱 실행 → 컴포넌트 상태 비교
```

**자동 Luau → Rust 변환기: 보류 (2026-11-23 결정)**

| 관점 | 판단 |
|---|---|
| 메모리 안전성 | 이득 없음 — Luau VM은 이미 메모리 안전 + 샌드박스 |
| 타입 안전성 | 이득 작음 — `--!strict` + `.d.luau`로 대부분 확보 |
| 성능 | 무거운 시스템은 소수 → AI 보조 이식으로 충분 |
| 비용·위험 | 컴파일러급 투자 + 두 경로 불일치 위험 (HipHop PHP, Nativization 실패 원인) |

재검토 조건: 출시 대상 플랫폼 프로파일링에서 스크립트 시스템이 프레임 시간의 큰 비중을 차지하고, 이식할 시스템이 많아 AI 보조 이식으로 감당이 안 될 때. 그때도 대상은 `--!strict` 부분집합으로 한정.

#### 4.9.1 이중 언어 게임 프레임워크 (P13, 2026-11-23)

```
엔진 코어      (Rust 전용)  ECS, 렌더러, 에셋, 리플렉션, 스케줄러
게임 프레임워크 (Rust 작성 → Luau 자동 노출)  Transform, 입력, 카메라, 물리 쿼리, 이벤트, 타이머, 오디오, UI
게임 코드      (Rust 또는 Luau, 섞어 씀)  플레이어, 적 AI, 무기, 퀘스트...
```

| 규칙 | 내용 |
|---|---|
| 노출 | 프레임워크의 컴포넌트·리소스·이벤트는 `#[derive(Reflect)]`, 함수는 `#[script_fn]`만 붙이면 Luau와 `.d.luau`에 자동 노출 |
| 같은 스케줄 | Rust 시스템과 Luau 시스템이 같은 스테이지(`Update` 등)에 등록되고, 이름으로 순서를 지정(`after = "physics"`) |
| 같은 월드 | 엔티티·컴포넌트·이벤트·`Commands`를 양쪽이 공유. Luau가 spawn한 엔티티를 Rust 쿼리가 그대로 봄 |
| Luau 정의 컴포넌트 | Rust 쪽에서는 동적 리플렉션(`DynamicComponent`)으로만 접근 가능 → 양쪽에서 쓰려면 Rust로 승격. 필드 이름이 같으면 RON 데이터는 그대로 호환 |
| 스레드 | Luau VM은 단일 스레드 → Luau 시스템은 메인 스레드에서 순차 실행. 병렬 실행이 필요한 시스템은 Rust |
| Rust 전용 영역 | 렌더 패스·셰이더 파이프라인, 새 저장 방식, 병렬 시스템, `unsafe`, 엔진 플러그인 |
| 동등성 검사 | `script.api_coverage` 명령 + CI 테스트: 프레임워크 공개 API 중 Luau에 노출 안 된 항목을 목록으로 보고 (0이 목표) |
| 경계 비용 | Luau ↔ Rust 호출마다 비용이 있음. 엔티티 수천 개를 매 프레임 도는 루프는 Rust 권장. 수치 기준은 M5에서 측정 |
| 비헤이비어 층 구현 | `ScriptBehavior { script }` 컴포넌트 + 이를 도는 Rust 시스템 하나가 엔티티마다 `on_update` 호출. `wait()`는 Luau 코루틴을 타이머 리소스에 걸어둠. 즉시 반영이 필요한 spawn은 엔티티 ID를 바로 돌려주고 컴포넌트는 스테이지 끝에 적용 (지연 명령의 혼란 최소화) |
| 비헤이비어 층 승격 | `port.skeleton`이 `on_update`를 `Query<(Entity, &mut ...), With<EnemyBehavior>>` 시스템으로 변환한 골격 생성 |
| 반면교사 | Unity DOTS: ECS를 사용자에게 그대로 노출해 진입 장벽이 높았고 GameObject 방식이 계속 주류로 남음 → 스크립터에게는 객체형 API를 기본으로 |

### 4.10 노드 그래프 — 도메인 전용만

- **범용 게임플레이 비주얼 스크립팅(블루프린트 이벤트 그래프류)은 만들지 않는다 (확정).** 근거: Godot VisualScript 제거(주력 사용 0.5%), Unity VS 정체, UE5 Nativization 제거, 게임플레이 코드는 텍스트가 diff·리뷰·AI 편집에 유리
- 그래프는 **도메인 전용**으로만: 셰이더/머티리얼, VFX, 애니메이션 블렌드·상태 머신, AI 비헤이비어 트리·상태 트리, 대화·퀘스트 흐름
- 공용 그래프 인프라:
  - 저장: RON. 노드는 안정 문자열 ID를 키로 하는 맵, 엣지는 `(from: "node.pin", to: "node.pin")` 정렬 목록, `version` 필드
  - 레이아웃(위치·색·코멘트 박스)은 사이드카 `*.layout.ron` — 의미 없음, 지워도 자동 배치
  - 노드 카탈로그는 리플렉션에서 자동 생성 (`graph.catalog`)
  - 검증은 헤드리스 `graph check` (타입 오류, 끊긴 핀, 순환) — 사람·AI·CI 공용
  - 실행: 로드 시 타입 지정 클로저열로 컴파일 (셰이더 그래프는 WGSL 생성). 리플렉션 인터프리터 금지. 노드는 굵은 도메인 연산 단위
  - 그래프 → Rust 트랜스파일러 없음. 대신 "서브그래프를 Rust 노드로 승격"을 공식 작업 흐름으로
  - 에디터 UI: `egui-snarl`
- 노드 ↔ 텍스트 양방향 변환은 범용 로직 그래프가 없으므로 **범위에서 제외**

### 4.11 대상 플랫폼 — 전체 (2026-11-23 확정)

| 등급 | 플랫폼 | 그래픽 백엔드 | 지원 수준 |
|---|---|---|---|
| 1 개발 | Windows | DX12 / Vulkan | 모든 기능 (에디터, 라이브 코딩, devtools). CI 전체 테스트 |
| 2 데스크톱 | Linux, macOS | Vulkan / Metal | CI 빌드 + 헤드리스 테스트. 라이브 코딩은 가능한 범위 |
| 3 웹 | 브라우저 (wasm32) | WebGPU (WebGL2 폴백) | CI 빌드 (M3부터) |
| 3 모바일 | Android, iOS | Vulkan·GLES / Metal | CI 빌드 (M3부터) |
| 4 콘솔 | PlayStation, Xbox, Switch | 각 SDK (NDA) | 플랫폼 경계만 지켜 두고, 개발 키트 확보 시 착수 |

**지금부터 설계에 반영해야 하는 플랫폼 제약**

| 제약 | 해당 플랫폼 | 설계 대응 |
|---|---|---|
| JIT 금지 | iOS, 콘솔 | Luau 바이트코드 + 인터프리터 (이미 결정) |
| 스레드 제한 | 웹 (SharedArrayBuffer에 COOP/COEP 헤더 필요) | 잡 시스템은 단일 스레드 폴백 필수 |
| 동기 파일 I/O 없음 | 웹, Android(APK 내부) | 에셋 I/O는 처음부터 비동기 `AssetReader` 트레이트 뒤 |
| 앱 수명주기 (백그라운드, GPU 서피스 소실) | 모바일 | `AppLifecycle` 이벤트 + 서피스 재생성 경로 |
| 입력 장치 차이 | 터치, 게임패드 | 액션 기반 입력 매핑 (M3) |
| 텍스처 포맷 | BCn(PC·콘솔) / ASTC·ETC2(모바일) | 쿠킹 단계에서 플랫폼별 변환 |
| UDP 불가 | 웹 | 네트워크 전송 계층을 트레이트 뒤에 (§4.12) |
| wgpu 콘솔 미지원, Rust 콘솔 타깃 비공식 | 콘솔 | 규칙: wgpu 타입은 `engine_render` 밖으로 노출 금지, OS 의존 코드는 `engine_platform`에만 (UE의 RHI·HAL 경계에 해당). 콘솔 백엔드 방식은 키트 확보 시 결정 |
| Luau의 wasm 빌드 | 웹 | **확인 (2026-11-24)**: wasm32-unknown-unknown에서 동작. 조건: wasm 예외(exnref), WASI 가져오기 8개 JS 제공, Rust·libc 할당자 공유 (`docs/spikes/luau.md`) |
| 개발 전용 기능 | subsecond, 원격 제어 | 데스크톱 개발 빌드 전용. 모바일 기기는 포트 포워딩으로 원격 제어 |

### 4.12 멀티플레이 — 지원 (2026-11-23 확정)

모델: **서버 권한(server-authoritative) 클라이언트-서버** — UE와 같은 모델. 데디케이티드 서버 = 헤드리스 빌드(P9), 리슨 서버도 지원.

| 요소 | 설계 | UE 대응 |
|---|---|---|
| 권한 | 서버가 진짜 상태를 소유. 클라이언트는 입력을 보내고 결과를 받음 | Authority / Role |
| 복제 | 컴포넌트에 `#[replicate]` → 리플렉션으로 직렬화, 변경 감지 기반 델타 전송 | `UPROPERTY(Replicated)` |
| 엔티티 식별 | 로컬 `Entity`는 기기마다 다름 → 서버가 발급하는 `NetId` + 매핑 표 | NetGUID |
| 관련성 | 클라이언트별 관심 영역 필터 | Relevancy, Replication Graph |
| 메시지 | 리플렉트된 이벤트 `#[net_event(to_server)]` / `(to_client)` / `(broadcast)` | Server / Client / Multicast RPC |
| 입력 | 틱 번호가 붙은 액션 데이터 (명령 저널과 같은 형태) | — |
| 예측 | 로컬 플레이어는 클라이언트 예측 → 서버 결과와 다르면 되감아 재시뮬레이션. 다른 엔티티는 보간 | CharacterMovement 예측·보정 |
| 틱 | 네트워크 로직은 `FixedUpdate`에서만. 시간 기준은 정수 틱 번호 | — |
| 전송 | 트레이트 뒤: UDP + 신뢰성 계층(`renet` 또는 `quinn`/QUIC), 웹은 WebTransport / WebSocket | NetDriver |
| 스크립트 | Luau에 `is_server()`, `self:has_authority()`, net_event 노출 | `HasAuthority` |
| 디버깅 | `net.*` 명령(연결 목록, 복제 상태, 지연·손실 시뮬레이션), 한 프로세스에서 서버 + 클라이언트 N개를 헤드리스로 띄우는 테스트 | PIE 다중 클라이언트, `Net PktLag` |

- P2P 롤백(격투 게임 방식)은 나중 옵션. 결정적 시뮬레이션(P9)을 유지해 길을 열어 둔다. 단, 플랫폼 간 비트 단위로 동일한 부동소수점 결과는 보장하지 않는다 (서버 권한 모델에는 불필요).
- 상세 설계 전 조사: `lightyear`, `bevy_replicon`, `renet` 구조 (M8 직전).

**M1부터 지켜야 하는 규칙** (나중에 멀티플레이를 붙일 수 있게)
1. `Entity` 값을 저장 데이터·네트워크 데이터에 직접 쓰지 않는다 (씬은 씬 로컬 ID, 네트워크는 `NetId`)
2. 게임플레이 시뮬레이션은 `FixedUpdate`, 화면 보간은 `Update`
3. 난수는 시드가 있는 `Rng` 리소스로만
4. 게임플레이 코드는 원시 키 대신 액션 입력만 읽는다
5. 컴포넌트·이벤트는 리플렉트 가능해야 한다

### 4.13 수치 정밀도 — 혼합 (2026-11-23 확정)

원칙: **멀리 가거나 오래 쌓이는 값만 f64(또는 정수), 나머지는 f32.**

| 데이터 | 타입 | 이유 |
|---|---|---|
| `Transform.translation` (로컬·월드 모두) | **f64** (`DVec3`) | 원점에서 수십 km 떨어져도 떨림 없음. UE5 LWC와 같은 결론 |
| `GlobalTransform` 위치, 카메라 위치 | **f64** | 위와 같음 |
| 회전(`Quat`), 스케일, 속도, 방향 벡터 | f32 | 크기가 작아 f32로 충분, 수량이 많음 |
| GPU로 보내는 위치 | f32, **카메라 기준 상대 좌표** | Extract에서 `(world - camera)`를 f64로 뺀 뒤 f32로 변환. 카메라 근처가 가장 정밀 |
| 셰이더 | f32 | GPU의 f64는 느리거나 미지원 |
| 경과 시간 | **f64 초 + u64 프레임/틱 카운터** | f32는 몇 시간 뒤 ms 정밀도를 잃음 |
| 프레임 delta | f32 | |
| 고정 틱 누적기 | 정수 나노초 | 오차 누적 없음 |
| 네트워크 시간 | 정수 틱 번호 | |
| 물리 | **2D는 f64** (위치와 같아 변환 없음, M7). **3D는 `rapier3d` f32** + `enhanced-determinism` (M11), 경계에서 f64 ↔ f32. 큰 월드는 물리 원점 이동(남은 일) | 결정 (M11) |
| RON 저장 | f64를 왕복 손실 없이 기록 | |

### 4.14 씬 계층 — ECS 관계 방식 (2026-11-23 확정)

```
자식 엔티티:  ChildOf(parent)      <- 진짜 데이터 (자식이 부모를 가리킴, 저장됨)
부모 엔티티:  Children([a, b, c])  <- 엔진이 훅으로 자동 유지하는 파생 데이터 (직접 수정 금지, 저장 안 함)
```

| 항목 | 설계 |
|---|---|
| 진실의 원천 | `ChildOf` 하나 (P1). 부모 변경 = 컴포넌트 하나 교체. 양쪽을 따로 고치다 어긋나는 일이 없음 |
| 전파 | `PostUpdate`의 `propagate_transforms`가 루트부터 내려가며 `GlobalTransform` 계산. 변경 감지로 바뀐 서브트리만. 잡 시스템 도입 후 서브트리 단위 병렬 |
| 삭제 | 기본은 자손까지 삭제, `detach` 옵션으로 자식 분리 |
| 순환 | `entity.set_parent` 명령이 검사해 거부 |
| 계층 없는 엔티티 | `ChildOf` 없으면 전파 비용 0 (탄환 등) |
| 저장 | 씬 RON에 `ChildOf(3)` (씬 로컬 ID) |
| 일반화 | 같은 "관계" 기능으로 다른 관계도 표현 (`OwnedBy`, `Targeting` 등) — bevy 0.16 relationships 방식 |
| 도구 | `entity.set_parent`, `scene.tree` 명령 → 인스펙터 트리 뷰와 MCP가 같은 데이터 사용 |
| UE와 차이 | UE는 액터 안의 `USceneComponent` 트리 + 액터 간 Attach. 여기는 엔티티 간 관계 하나로 통일 |

---

### 4.15 경량성 — 측정으로 지킨다 (P14, 2026-11-24)

"가볍다"를 6가지 숫자로 정의하고, 그중 결정적인 것은 `cargo xtask budget`이 예산으로 강제한다 (`xtask/budget.txt`, CI Windows 잡).

> **우선순위 (2026-11-24 사용자 결정): 목표 기능이 경량성보다 먼저다.** 예산은 기능을 막는 문이 아니라 **늘어난 이유를 알게 하는 경보**다. 기능 때문에 예산을 넘으면 원인을 측정해 기록하고 예산을 올린다. 줄이는 작업은 쓰지 않는 기능을 feature로 빼는 것처럼 기능을 해치지 않을 때만 한다.

| 지표 | M0 측정값 (Windows x64 릴리스) | 지키는 방법 |
|---|---|---|
| 실행 파일 크기 | 서버형 **1.2MB** / 창+렌더 7.3MB | 예산 강제 (2MB / 10MB) |
| 의존 크레이트 수 | 서버형 **39** / 창+렌더 110 / `engine_app` 36 | 예산 강제 (50 / 130 / 45) + `cargo-deny` |
| 프레임당 엔진 비용 | 헤드리스 **50~155ns** (시스템 0~4개) | `budget`이 보고 (기기마다 흔들려 판정 안 함) |
| 메모리 | 헤드리스 **8.9MB** / 창 모드 119~167MB (대부분 GPU 드라이버) | M2 `stats.memory`, 엔진 할당만 따로 집계 |
| 시작 시간 | 창 생성 18ms, GPU 초기화 ~500ms (드라이버) | 시작 구간 프로파일 |
| 증분 빌드 | 게임 코드 수정 1.2초, 엔진 코어 수정 2.1초 | 크레이트 분리 유지, 의존성 최적화 빌드 |

**무게를 만드는 원인과 대응**

| 원인 | 대응 |
|---|---|
| 기능이 전부 한 덩어리로 링크됨 | **기능 = Cargo feature.** `engine`은 `window`·`render`를 끄면 wgpu·winit이 빌드에서 통째로 빠짐 (M0 적용). 이후 `audio`, `net`, `script`, `devtools`, `physics`도 같은 방식 |
| 개발 도구가 출시 빌드에 남음 | `devtools`(egui, 원격 서버, MCP)는 출시 빌드 기본 제외 |
| 계측 비용 | `profile_scope!`는 `profiling` 기능이 없으면 코드가 생성되지 않음 (§4.16) |
| 로그 비용 | 로그 한 줄 ≈ 8µs (측정). 매 프레임 INFO 로그 금지, JSON 파일은 버퍼링 후 WARN 이상만 즉시 flush |
| 쓰지 않는 기능의 런타임 비용 | 비어 있는 스테이지·플러그인은 비용 0에 가깝게 (M0: 빈 프레임 ~50ns) |
| 의존성 비대 | 새 크레이트는 `default-features = false`로 시작, 예산 초과 시 이유를 커밋에 기록 |

### 4.16 프로파일링 — Unreal Insights 대응 (2026-11-24)

원칙: **계측 지점과 데이터 형식은 처음부터 엔진에 넣고, 타임라인 뷰어는 직접 만들지 않는다** (Tracy, Perfetto 사용). 모든 캡처 데이터에는 프레임 번호가 붙는다.

| 층 | UE | rustengine | 시점 |
|---|---|---|---|
| 계측 지점 | `TRACE_CPUPROFILER_EVENT_SCOPE` | `profile_scope!("이름")` — 기본 빌드에서 비용 0. 프레임·스테이지·시스템은 엔진이 자동 계측 | **M0 완료** |
| 상시 통계 | `stat unit`, `stat fps`, `stat game` | `FrameStats`(프레임·스테이지 CPU 시간, 고정 틱 횟수, 최근 120프레임 평균·최대, FPS) + `SystemStats`(시스템별 최근·평균·최대) → `stats.frame`·`stats.systems` 명령 | **M2 완료** |
| CPU 타임라인 | Insights Timing | `--features tracy` + `tracing-tracy` — 실행 중 Tracy 뷰어에 실시간 연결, `profile_scope!` 구간까지 보임 | **M2 완료** |
| 파일 캡처 | `.utrace` | `profile.capture {frames}` → Chrome Trace JSON (프레임·스테이지·시스템 구간, 기본 빌드에서도 동작). Perfetto에서 열기. 시스템 안쪽 `profile_scope!` 구간은 Tracy로 | **M2 완료** |
| GPU 타이밍 | `stat gpu`, ProfileGPU | wgpu 타임스탬프 쿼리를 패스마다 → 같은 타임라인에 GPU 트랙 | M3 |
| 화면 오버레이 | `stat` 오버레이 | egui 통계 패널 + 프레임 그래프 | M3 |
| 메모리 | Memory Insights, LLM 태그 | `profiling` 빌드에서 할당 추적 전역 할당자 (`engine_platform::alloc`: 살아 있는 바이트·최대·횟수, 프레임당 할당 횟수), `stats.memory` | **M2 완료** (집계) / M12 (태그) |
| 회귀 감시 | — | `cargo xtask budget` (크기·의존성·헤드리스 프레임 비용) | **M0 완료**, 시나리오 벤치는 M6 (실제 게임이 생긴 뒤) |
| 멀티스레드 | Insights 스레드 트랙 | 잡 시스템 워커마다 트랙 (tracing 스팬이 스레드별로 기록됨, `profile.capture`의 `tid` = `worker-N`) | **M12 완료** |

계측 규칙: 시스템은 자동 계측되므로 따로 표시하지 않는다. 시스템 내부의 비싼 구간(경로 탐색, 대량 생성 등)만 `profile_scope!`로 감싼다.

---

## 5. 개발 도구 계층 — 사람과 AI 모두를 위한

### 5.1 구조

```
          사람                                  AI 에이전트
  ┌──────────────────────┐            ┌──────────────────────────────┐
  │ egui 인스펙터 · 콘솔   │            │ MCP 클라이언트 (Claude Code 등) │
  │ 단축키 · 디버그 오버레이 │            │ 스크립트 · CI 테스트            │
  └──────────┬───────────┘            └───────────────┬──────────────┘
             │ 프로세스 내부 호출                         │ MCP (stdio)
             │                                  ┌─────┴──────┐
             │                                  │ engine_mcp │ 별도 바이너리
             │                                  └─────┬──────┘
             │                                        │ JSON-RPC 2.0, TCP 한 줄 = 메시지 하나
             │                                        │ (127.0.0.1 전용)
             ▼                                        ▼
  ┌───────────────────────────────────────────────────────────────┐
  │ Command Registry                                               │
  │   이름 · 설명 · 인자 JSON Schema · 결과 JSON Schema · 실행 함수   │
  └──────────────────────────────┬────────────────────────────────┘
                                 ▼
          reflect · World · diag · render · asset · time · input
```

핵심: **사람용 UI와 AI용 인터페이스가 같은 명령 레지스트리를 호출한다.** 인스펙터의 "위치 변경" 칸과 AI의 `component.set` 호출은 같은 함수다.

### 5.2 명령 정의

```rust
/// 게임을 지정한 프레임 수만큼 진행한 뒤 다시 멈춘다.
#[derive(Command, Reflect, Deserialize)]
#[command(name = "time.step")]
struct Step {
    /// 진행할 프레임 수
    frames: u32,
}

impl Command for Step {
    type Output = FrameInfo;
    fn run(self, world: &mut World) -> Result<FrameInfo, CommandError> { /* ... */ }
}
```

- 문서 주석(`///`)이 그대로 명령 설명과 인자 설명이 됨 → `cmd.list`로 AI가 스스로 발견
- 인자·결과 스키마는 리플렉션에서 자동 생성
- 에러는 **안정적인 에러 코드 + 원인 + 해결 힌트** (예: `ENTITY_NOT_FOUND: "Player"라는 이름의 엔티티가 없음. world.query로 목록 확인`)

### 5.3 기본 명령 목록 (초기)

| 분류 | 명령 | 용도 |
|---|---|---|
| 메타 ✅ | `engine.info`, `engine.exit`, `cmd.list`, `cmd.describe` | 엔진 상태, 사용 가능한 명령과 스키마 |
| 시간 ✅ | `time.pause`, `time.resume`, `time.step`, `time.scale` | 결정적 실험·디버깅 |
| 월드 ✅ | `world.query`, `world.snapshot`, `world.diff` | 컴포넌트 조건으로 엔티티 검색, 전체 상태 RON 덤프, 두 시점 비교 |
| 엔티티 ✅ | `entity.get`, `entity.spawn`, `entity.despawn`, `component.set`, `component.remove` | 경로 기반 값 변경 (`Transform.translation.y`) |
| 입력 | `input.key`, `input.mouse`, `input.gamepad` | 실제 입력과 같은 파이프라인으로 합성 입력 주입 |
| 렌더 | `render.screenshot`, `render.graph`, `render.capture` | PNG 캡처, 렌더 그래프 구조 덤프, RenderDoc 캡처 트리거 |
| 디버그 | `debug.draw.*`, `debug.overlay` | 선·박스·텍스트 그리기, 오버레이(충돌체, 바운딩 박스, FPS) 토글 |
| 진단 ✅ | `log.tail`, `stats.frame`, `stats.systems`, `stats.memory`, `profile.capture` | 조건별 로그 조회, 프레임 시간, 시스템별 실행 시간, 힙 통계, Chrome Trace 캡처 |
| 에셋 | `asset.list`, `asset.reload` | |
| 기록 ✅ | (자동) `saved/journal/*.jsonl`, `--replay <파일>` | 상태를 바꾼 명령을 프레임 번호와 기록, 같은 프레임에 재생 (입력 기록은 M3) |
| 라이브 코딩 | `live.apply`, `live.status`, `live.doctor`, `world.restore` | 단계 자동 선택 적용, 상태, Windows 툴체인 점검 |
| 스크립트 | `script.check`, `script.reload` | Luau 타입 검사, 리로드 |
| 그래프 | `graph.catalog`, `graph.check`, `graph.diff` | 노드 목록, 검증, 의미 단위 diff |
| 승격 | `port.skeleton`, `port.difftest` | Luau → Rust 골격 생성, 동치 검증 |

### 5.4 관찰 가능성 (diag)

| 항목 | 사람에게 | AI에게 |
|---|---|---|
| 로그 | 콘솔(색상), 인게임 로그 창 | JSON Lines 파일, `log.tail` (레벨·대상·프레임 범위 필터) |
| 성능 | Tracy 타임라인, 오버레이 그래프 | `stats.frame`, `stats.systems` 구조화 데이터 |
| 상태 | egui 인스펙터 | `world.snapshot` / `world.diff` JSON |
| 화면 | 창 | `render.screenshot` → PNG 파일 경로 |
| 크래시 | 콘솔 백트레이스 | `crash/<시각>/`에 백트레이스·로그 마지막 N줄·월드 스냅샷·최근 명령 기록 저장 |
| GPU | RenderDoc (모든 wgpu 객체에 이름 라벨), 디버그 빌드에서 검증 레이어 | `render.graph` 텍스트 덤프 |

모든 로그·통계·스크린샷에 **프레임 번호** 포함.

### 5.5 결정성과 헤드리스

- `--headless`: 창 없이 실행, 렌더는 오프스크린 텍스처로 (스크린샷 가능)
- `--frames N`: N 프레임 후 종료 / `--remote <port>`: 원격 제어 활성화 / `--seed <n>`: 난수 고정
- 고정 타임스텝 + 고정 시드 + 명령 기록 → **같은 입력이면 같은 결과** → 버그 재현을 파일 하나로 공유 가능
- 시나리오 테스트를 Rust 테스트로 작성:

```rust
#[test]
fn player_falls_to_ground() {
    let mut app = TestApp::headless().with_plugins(GamePlugins);
    app.step(120);
    let y = app.get::<Transform>("Player").translation.y;
    assert!((y - 0.0).abs() < 0.01);
}
```

### 5.6 안전장치

- 원격 제어는 `remote` 기능 플래그 — 예제는 켬, 출시 빌드에서는 끄는 것을 권장. 켜져 있어도 `--remote <PORT>`를 줄 때만 서버가 열린다
- `127.0.0.1`에만 바인딩. 접속 토큰은 보류 (같은 PC의 다른 프로세스는 붙을 수 있음 — 공용 PC에서 쓰기 전에 추가)
- 명령마다 등급 표시(조회 / 변경 / 파괴적) → MCP 클라이언트에서 파괴적 명령은 확인 요청 가능

### 5.7 저장소 차원의 AI 친화성

- 저장소 루트의 `AGENTS.md`(+ `CLAUDE.md`)에 빌드·실행·테스트·원격 제어 방법을 기록
- 일관된 명명 규칙(`분류.동사`), 모든 공개 API에 문서 주석
- 예제(`examples/`)는 기능 하나당 하나, 헤드리스로 실행 가능하게

---

## 6. 직접 만들 것 vs 외부 크레이트

| 영역 | 처음(학습) | 실사용 전환 시 |
|---|---|---|
| 창·입력 / GPU / 수학 | winit / wgpu / 직접 구현 → glam | 동일 |
| **ECS, Reflect, App/스케줄, Command** | **직접** | 직접 유지 또는 bevy_ecs·bevy_reflect (API 모양 일치) |
| **렌더 코어·렌더 그래프·2D/3D 렌더러** | **직접** | 직접 |
| **에셋, diag, 원격 제어 서버** | **직접** | 직접 |
| 로깅 | `tracing` + `tracing-subscriber` | 동일 |
| 직렬화 / JSON | `serde`, `serde_json` | 동일 |
| 원격 제어 전송 | **직접** (`std::net` TCP + 줄 단위 JSON-RPC, v0.7) | 웹 인스펙터가 필요해지면 WebSocket 추가 검토 |
| MCP | **직접** (`tools/engine_mcp`, stdio JSON-RPC, v0.7). SDK(`rmcp`)는 tokio 등 의존성이 커서 제외 | 동일 |
| 프로파일링 | `profile_scope!`(직접) + `tracing-tracy` → Tracy 뷰어, 캡처는 Perfetto 형식 | 동일 |
| 물리 | 2D 직접 간단히 → `rapier` | `rapier2d`/`rapier3d` |
| 오디오 / 디버그 UI | `kira` / `egui` | 동일 |
| 스크립팅 | `mlua` (Luau) | 동일 |
| 핫패치 | `subsecond` (트레이트 뒤) | 동일 또는 후속 기술로 교체 |
| 노드 에디터 UI | `egui-snarl` | 동일 |
| f64 수학 | `glam` (`DVec3`) | 동일 |
| 네트워크 | 전송은 `renet` 또는 `quinn` (트레이트 뒤), 복제는 **직접** (리플렉션 기반) | 동일 |
| 코딩 표준 강제 | rustfmt, clippy, `cargo-deny` | 동일 |

---

## 7. 크레이트 구성

```
rustengine/
├─ Cargo.toml                 # [workspace]
├─ AGENTS.md  CLAUDE.md
├─ crates/
│  ├─ engine/                 # 파사드 + prelude
│  ├─ engine_core/  engine_math/
│  ├─ engine_reflect/         # Reflect, Value 트리, RON 읽기·쓰기
│  ├─ engine_macros/          # #[derive(Component, Reflect)] (proc-macro 하나로 통합)
│  ├─ engine_ecs/
│  ├─ engine_diag/            # 로그, 통계, 크래시 리포트
│  ├─ engine_command/         # 명령 레지스트리, 기본 명령, 저널·재생 (M2)
│  ├─ engine_remote/          # 원격 제어 서버: TCP 줄 단위 JSON-RPC (M2)
│  ├─ engine_app/             # App, Plugin, Schedule, 루프, 헤드리스
│  ├─ engine_window/  engine_input/  engine_time/
│  ├─ engine_asset/  engine_scene/
│  ├─ engine_render/  engine_render_2d/  engine_render_3d/
│  ├─ engine_debug_draw/
│  ├─ engine_devtools/        # 인스펙터·콘솔·통계 오버레이 (egui, M3)
│  ├─ engine_live/            # 라이브 코딩 (단계 판정, 스냅샷 재시작, 핫패치 백엔드)
│  ├─ engine_script/          # Luau 브리지, .d.luau 생성, port 도구
│  ├─ engine_graph/           # 도메인 그래프 공용 인프라 (IR, 검증, 컴파일, 에디터 뷰)
│  ├─ engine_platform/        # OS·플랫폼 의존 코드는 여기에만 (UE HAL)
│  ├─ engine_hierarchy/       # ChildOf/Children, 트랜스폼 전파
│  ├─ engine_net/             # 복제, NetId, 예측, 전송 트레이트
│  ├─ engine_physics_2d/  engine_audio/
│  └─ engine_test/            # TestApp, 시나리오 테스트 도구
├─ xtask/                     # `cargo xtask check` — 사람·AI·CI 공용 검사 명령
├─ tools/
│  ├─ engine_mcp/             # MCP ↔ JSON-RPC 브리지 바이너리
│  └─ engine_cli/             # `rengine` — 엔진 없이 에셋 검증·조회·비교·이동
├─ examples/
├─ assets/
└─ learning/
```

---

## 8. 마일스톤

| 단계 | 내용 | 완료 기준 |
|---|---|---|
| **M0** 기반 + 관찰성 ✅ | **코딩 표준 강제 장치(lints, rustfmt, cargo-deny, `cargo xtask check`, CI: Windows·Linux·macOS)**, 워크스페이스, App, 게임 루프, winit 창, wgpu 화면 지우기, **구조화 로그(콘솔/JSON/링버퍼), 프레임 번호, 크래시 리포트, `--headless`/`--frames`**, AGENTS.md | 창 모드·헤드리스 모드 모두 실행되고, 로그가 JSON으로 남음 |
| **M1** ECS + 리플렉션 + 씬 포맷 ✅ | ECS, `derive(Component, Reflect)`, 타입 레지스트리, `Name`, `world.snapshot`, **RON 씬 저장/로드, 스키마 내보내기, `rengine asset check/show/diff`** | 씬을 저장 → 텍스트로 수정 → 다시 로드한 결과가 일치. 엔진 없이 CLI로 검증·diff |
| **M2** 명령 + 원격 제어 ✅ | Command 레지스트리, 기본 명령(meta/time/world/entity/log/stats), **`FrameStats`·Tracy 연결·`profile.capture`·할당 집계**, JSON-RPC 서버, **engine_mcp**, 명령 저널 | **AI 에이전트가 MCP로 게임을 멈추고, 엔티티를 찾아 값을 바꾸고, 1프레임 진행시키고, 로그를 확인** |
| **M3** 2D 렌더 + 사람용 도구 ✅ | **시스템 매개변수(`Query`/`Res` 인자, v0.7에서 이동)**, Transform 계층(§4.14), 카메라 상대 렌더링, 액션 입력 매핑, **CI에 웹·Android·iOS 빌드 추가**, 스프라이트 렌더러, 입력(+합성 입력), debug_draw, `render.screenshot`, **egui 인스펙터·콘솔·통계 오버레이, GPU 타임스탬프** | **같은 디버깅 시나리오를 사람(인스펙터)과 AI(MCP)가 각각 수행** |
| M4 ✅ | 에셋 시스템: UID, `.meta` 사이드카, 임포트 캐시, 핫 리로드, `rengine asset mv`, `TestApp` 시나리오 테스트 | 텍스처 이름을 바꿔도 씬 참조가 유지됨 |
| M5 ✅ | (사전: Luau wasm 스파이크 — **완료**, wasm32-unknown-unknown + wasm-bindgen에서 동작, `docs/spikes/luau.md`) **반복 속도**: 라이브 코딩 2단(`live.apply` 스냅샷 재시작) + 1단(subsecond 핫패치, dirty-schema), Luau 스크립팅(`--!strict`, `.d.luau`, 리로드) | 실행 중 시스템 본문 수정이 즉시 반영, 컴포넌트 필드 추가 시 월드 유지한 채 재시작 |
| M6 ✅ | **첫 2D 게임**(`examples/swarm`) + 명령 기록 재생으로 버그 재현(창 모드 실제 입력·프레임 시간도 저널에 녹화) + Luau `wait()` + `port.skeleton`/`port_difftest`로 스크립트 1개 Rust 승격 | 엔진의 부족한 점 목록 → `docs/notes/M6-gaps.md` |
| M7 ✅ 2D 물리 | (계획·결과 `docs/plans/physics.md`, 2026-11-24 순서 변경: 멀티플레이 전) A0 쿼리 필터 배타 검사 → A1 콜라이더·겹침 이벤트·레이캐스트·Luau 충돌 콜백 → A2 강체(순차 충격량) → A3 결정성·되감기(스냅샷·복원) | swarm이 충돌 이벤트를 씀, 상자 쌓기 안정, 저장→진행→복원→재진행이 비트 단위 동일 |
| M8 ✅ 멀티플레이 | (조사 `docs/notes/net-research.md`, 계획 `docs/plans/multiplayer.md`) `engine_net`: 복제, NetId, net_event, 클라이언트 예측(M7 되감기 사용), 데디케이티드 서버, `net.*` 명령, 지연·손실 시뮬레이션 | M6 게임을 2인 플레이로. 서버 + 클라이언트 2개를 헤드리스로 띄운 자동 테스트 통과 |
| M9 ✅ 3D 렌더러 | (계획 `docs/plans/renderer3d.md`) G0 3D 기반·렌더 그래프 → G1 PBR·HDR → G2 glTF → G3 그림자·viewer3d | glTF + 도형 장면을 PBR·그림자로, AI가 스크린숏·`render_graph`로 확인 |
| M10 ✅ 도메인 그래프 | (계획 `docs/plans/graphs.md`) G0 `engine_graph`(RON·카탈로그·check·diff·레이아웃) → G1 비헤이비어 트리 `engine_ai` → G2 `examples/guard` → G3 egui-snarl 뷰(F4)·AI 스모크 | RON 그래프 diff·`graph check` 동작 (`rengine graph`, `graph.*`), AI가 `bt_status`·UI 스크린숏으로 확인 |
| M11 ✅ 3D 물리 + 오디오 | (계획 `docs/plans/physics3d-audio.md`) P0 `engine_physics_3d`(rapier3d, M7과 같은 모양 `Collider3d`..) → P1 3D 디버그 선·`examples/sandbox3d` → A0 `engine_audio`(kira, 장치/게임 시간 구동, 녹음 탭) → A1 충돌음·swarm 소리·AI 스모크 | 10단 탑 안정·되감기 비트 동일, AI가 `audio_capture`로 소리 방향·충돌음을 숫자로 확인 |
| M12 ✅ 잡 시스템 | (계획 `docs/plans/jobs.md`) J0 `engine_platform::jobs`(rayon) → J1 배치 병렬 스케줄·`stats.schedule` → J2 `par_for_each_mut`·워커 트랙 → J3 `examples/crowd`·AI 스모크. `--threads 1` = 웹·디버깅 폴백 | 병렬 = 순차 비트 동일, AI가 `profile_capture`로 Update 3.6배(24코어) 확인 |
| M13 ✅ 파이프라인 렌더 스레드 | (계획 `docs/plans/render-thread.md`) R0 렌더 스레드(한 프레임 앞서 가기, 프레임 두 벌, 바뀐 에셋만 전달, 실행 중 켜고 끄기) → R1 `render_thread_ms`·`rendered_frame`·캡처 `render` 트랙·AI 스모크 | AI가 crowd 오프스크린에서 켜고 끈 프레임 시간 비교 (8.33 → 5.31 ms), 스크린숏 픽셀 동일 |
| M14 ✅ 독립 에디터 | (계획 `docs/plans/editor.md`) E0 뼈대(문서·스키마·미리 보기·카메라) → E1 편집 + Undo → E2 뷰포트 선택·기즈모 → E3 에셋 브라우저 → E4 Play/Stop·AI 스모크 | AI가 MCP로 열기·편집·Undo·놓기·저장(안 바꾼 줄 그대로)·Play/Stop (`smoke-m14`) |
| M15 ✅ 프리팹 | (계획 `docs/plans/prefabs.md`) P0 `engine_scene::prefab`(형식·펼치기·스냅샷 왕복) → P1 `rengine asset check/show/diff` → P2 에디터(덮어쓰기 편집·되돌리기·만들기·풀기) → P3 스키마 갱신 조건·최근 파일 → P4 dodge 프리팹·AI 스모크 | AI가 MCP로 프리팹 놓기·덮어쓰기·되돌리기·만들기, 프리팹 수정이 덮어쓰지 않은 인스턴스에만 반영, Play까지 (`smoke-m15`) |
| M18 ✅ 에디터 다듬기 | (`docs/plans/editor.md` §7) 다중 선택(Ctrl·Shift, 함께 이동, 다중 편집 = 바꾼 필드만, 한 번에 지우기·복제), 패널 배치 저장 | AI가 MCP로 여러 개 선택·편집·복제·지우기, 배치가 다시 띄워도 유지 (`smoke-m18`) |
| M17 ✅ 프리팹 마무리 | (`docs/plans/prefabs.md` §7) 덮어쓰기를 프리팹에 적용(UE Apply Instance Changes), 실행 중 프리팹 핫 리로드(엔티티 유지, 덮어쓴 값·실행 중 값 유지) | AI가 에디터에서 적용 → 실행 중 게임에 바로 반영 (`smoke-m17`) |
| M16 ✅ 게임 UI | (계획 `docs/plans/game-ui.md`) U0 `engine_widgets`(씬 위젯·배치·바인딩·입력·버튼 = 명령) → U1 그리기(epaint → 렌더 그래프 `ui_game`, 스크린숏에 찍힘) → U2 `ui.tree/hit/click` → U3 dodge HUD·AI 스모크 | AI가 MCP로 HUD를 읽고(`ui_tree`) 스크린숏 픽셀로 보고 버튼을 누름(`ui_click` → `dodge.reset`), 에디터 뷰포트 미리 보기 (`smoke-m16`) |
| M19 ✅ 스프라이트 애니메이션 | (`docs/plans/sprite-animation.md`) `Sprite.rect`, `*.sheet.ron`(격자·클립·이벤트), `SpriteAnimator`(`engine_anim`), `anim.*`, 에디터 놓기·`rengine` 검사 | AI가 MCP로 클립·프레임을 읽고 스크린숏 픽셀로 프레임 변화 확인, 시트 핫 리로드 (`smoke-m19`), 1만 개 0.23 ms |
| M20 ✅ 타일맵 | (`docs/plans/tilemap.md`) 글자 격자 `Tilemap`(`engine_tilemap`), 청크 스프라이트 묶음(렌더러 `batches`), 충돌 층 → 합친 고정 콜라이더, `tilemap.*`·Luau, 에디터 타일 붓, `examples/tiles` | AI가 칸을 칠하면 스크린숏·공 위치가 따라옴 (`smoke-m20`), 1000×1000 프레임 0.24 ms |
| M21 ✅ 파티클 | (`docs/plans/particles.md`) `*.particle.ron`, `ParticleEmitter`(`engine_particles`), 결정적 CPU 시뮬레이션, 스프라이트 묶음 그리기(버퍼 재사용), `particle.*`·Luau, swarm 처치 효과 | AI가 놓은 효과를 스크린숏·집계로 확인, 효과 파일 핫 리로드 (`smoke-m21`), 입자 1만 개 0.31 ms |
| M22 ✅ 게임 흐름 | (`docs/plans/game-flow.md`) `SceneFlow`(바꾸기·덧붙이기, `Persistent`), `GameState`(문자열 상태), 저장 슬롯(`Saved`), `scene`·`state`·`save.*`·Luau, dodge `--title` 흐름 | AI가 버튼으로 타이틀 → 게임 → 게임 오버 → 다시, 슬롯 왕복 (`smoke-m22`) |
| M23 ✅ 길찾기 | (`docs/plans/navigation.md`) 타일맵 충돌 층 → 격자 A*(가중·작업 배열 재사용·이분 다듬기), `NavAgent`, `nav.*`·Luau, BT `MoveToPath` | AI가 길·디버그 선·도착을 확인 (`smoke-m23`), 1000×1000 빈 곳 0.076 ms |
| M24 ✅ 패키징·배포 | (`docs/plans/packaging.md`) `rengine package`(빌드·에셋·안내문·헤드리스 검사·zip), 실행 파일 옆 에셋 찾기, `cargo xtask dist`, 시작하기 문서 `docs/guide` | zip을 깨끗한 폴더에 풀어 다른 작업 폴더에서 실행, 오류 0 (`smoke-m24`) |
| M25 ✅ 게임패드 | (`docs/plans/gamepad.md`) gilrs 장치 읽기(창 모드), `Gamepads`, 패드 버튼·축 바인딩, 액션 세기·데드존·`vector`, `input.gamepad`, 저널 녹화 | AI가 합성 스틱으로 세기만큼 이동을 확인 (`smoke-m25`) |
| M26 ✅ 2D 카메라 | (`docs/plans/camera2d.md`) `CameraFollow`(데드존·지수 감쇠·경계), `CameraShake`(트라우마·결정적 잡음), `Camera2d.pixel_snap`, `CameraView2d`(화면↔월드), `Viewport`, `camera.*` | AI가 따라가기·경계·좌표 변환(스크린숏 픽셀)·흔들림 확인 (`smoke-m26`) |
| M27 ✅ 2D 캐릭터 물리 | (`docs/plans/character2d.md`) 캡슐 콜라이더, 한쪽 방향 발판(콜라이더·타일 층), `CharacterController2d`(미끄러지기·경사 한계·바닥 붙기·발판 태우기), `physics.character` | AI가 합성 입력으로 발판을 뚫고 올라서 경사를 오름 (`smoke-m27`) |
| M28 ✅ 트윈 | (`docs/plans/tween.md`) `engine_tween`: `Tween`·`TweenTrack`(필드 경로·이징 11종·반복·왕복·지연·상대값), 끝 이벤트, `tween.*`·Luau `tween.to`, dodge 피격 깜박임 | AI가 프레임별 값으로 곡선 확인 (`smoke-m28`) |
| M29 ✅ 9-슬라이스·2D 조명 | (`docs/plans/sprite-render.md`) `Sprite.slice`(조각 인스턴스로 펼침), `Lighting2d`+`Light2d`(조명 텍스처 → 곱하기 패스, 렌더 그래프 `lights2d`·`light2d_apply`), tiles 밤 모드 | 스크린숏 픽셀로 테두리 두께·밝기 확인 (`smoke-m29`) |
| M30 ✅ 애니메이션 상태 머신 | (`docs/plans/anim-state.md`) 시트 `machine`(매개변수·트리거·상태·전이·`on_end`·`*`), `animator.set`·`trigger`, `anim.set`·Luau, dodge 우주선 | AI가 입력·명령·Luau로 전이 확인 (`smoke-m30`) |
| M31 ✅ 자동·애니메이션 타일 | (`docs/plans/tilemap.md` M31 절) 범례 `auto`(이웃 4방향 16칸)·`frames`/`fps`, 이웃 청크 갱신, 애니메이션 청크만 다시 그림, `tilemap.pick` 프레임, tiles 섬 | AI가 칠하기 전후 이웃 프레임·물 프레임 순환 확인 (`smoke-m31`) |
| M32 ✅ 게임 UI 확장 | (`docs/plans/game-ui.md` M32 절) 포커스 내비게이션(방향·Tab·패드), `UiTextInput`(글자 이벤트·IME·확정 명령), `UiScroll`(잘라 그리기·휠), `ui.focus`·`ui.type`·`input.text`, dodge 타이틀 | AI가 패드·글자 입력·휠만으로 메뉴 조작 (`smoke-m32`) |
| M25~M32 ✅ 2D 기본기 보충 | (`docs/plans/roadmap.md`) 게임패드 → 2D 카메라 → 캐릭터 물리 → 트윈 → 9-슬라이스·2D 조명 → 애니메이션 상태 머신 → 자동 타일 → UI 내비게이션 | 키보드 게임이 패드로, 플랫포머 이동·연출을 엔진 기능만으로 |
| M33 ✅ 그리기 순서·렌더 보간 | (`docs/plans/render-order.md`) `SortingLayers`(레이어별 y 정렬)·`Sprite.layer`/`order`(타일 층·파티클 포함), `Interpolate`(고정 틱 사이 보간, `GlobalTransform`만), `Camera2d.resolution` 픽셀 퍼펙트, `render.layers`·`render.interpolation` | AI가 겹친 스프라이트 앞뒤를 픽셀로, 보간 계수·그린 위치 확인 (`smoke-m33`) |
| M34 ✅ 게임 UI 완성 | (`docs/plans/game-ui.md` M34 절) `InputCapture`(UI 위 마우스·글자 칸 키를 액션에서 뺌), `UiText.wrap`, `UiSlider`·`UiToggle`·`UiDropdown`(바인딩 양방향·명령), `UiImage.slice`, 스크롤 막대·스틱·포커스 따라 내리기, `ui.set` | AI가 dodge 설정 메뉴를 명령·마우스·키로 조작, 게임 값·소리 크기 확인 (`smoke-m34`) |
| M35 ✅ 오디오 믹서 | (`docs/plans/audio-mixer.md`) `AudioBuses`(music·sfx·ui + 사용자, 버스 = kira 하위 트랙), `AudioSource.bus`·`PlayRequest.bus`, 페이드, 덕킹(`Ducking`), `audio.bus`·Luau `audio.bus`, swarm 배경 음악 | AI가 버스 크기·덕킹을 `audio_capture` RMS·`audio_status`로 확인 (`smoke-m35`) |
| M36 ✅ 스프라이트 머티리얼 | (`docs/plans/sprite-material.md`) `SpriteEffects`(번쩍임·외곽선·디졸브·발광·마스크 겹침), `SpriteMaterial`(WGSL `fn material`, 핫 리로드, 실패 시 내장), `SpriteMask`(스텐실), 렌더 그래프 `mask2d`·`emissive2d`, `render.materials` | AI가 효과·마스크 픽셀, 셰이더 오류·리로드, 밤에도 밝은 발광을 확인 (`smoke-m36`) |
| M37 ✅ 캐릭터 조작감 | (`docs/plans/character2d.md` M37 절) `step_height`(올라가기 → 앞으로 → 내려앉기), `drop_through`, `follow_slopes`, `request_jump`(코요테 타임·점프 버퍼), `cut_jump` | AI가 합성 입력으로 낮은 점프·발판 내려가기·계단 오르기를 숫자로 확인 (`smoke-m37`) |
| M38 ✅ 씬 전환·로딩·저장 버전 | (`docs/plans/game-flow.md` M38 절) `SceneFlow::change(SceneChange)`(페이드·백그라운드 읽기·이미지 미리 읽기·로딩 화면·`SceneProgress`), `ScreenFade`(렌더 `fade` 패스), `SaveVersion`·`SaveInfo`·마이그레이션(`SceneDoc::rename_*`) | AI가 전환 단계·페이드·로딩 화면·옛 저장 고치기를 확인 (`smoke-m38`) |
| M39 ✅ 다국어·글꼴 | (`docs/plans/localization.md`) 문자열 표 `*.strings.ron`, `Localization`(로캘·`tr`·빠진 키), UI `{@키}`(글자·안내·드롭다운), 글꼴 에셋 `UiText.font`(`*.ttf`), `locale.set`·`locale.status` | AI가 언어 드롭다운으로 타이틀 글자가 바뀌는 것을 확인 (`smoke-m39`) |
| M40 ✅ 2D 그림자·노멀맵·블룸 | (`docs/plans/sprite-render.md` M40 절) `Light2d.shadows`+`LightOccluder2d`(스텐실 그림자 부피), `SpriteNormalMap`(노멀 텍스처 패스 `normals2d`, `Light2d.height`), `Bloom2d`(문턱·1/2~1/32 흐림·합치기) | AI가 스크린숏 픽셀로 그림자·노멀맵·블룸 확인 (`smoke-m40`) |
| M41 ✅ 2D 물리 보강 | (`docs/plans/physics.md` M41 절) 볼록 다각형 `Collider::polygon`, `Joint2d`(막대·밧줄·핀·용수철, 위치 투영), 빠른 물체 `RigidBody.bullet`, `physics.joints` | AI가 쐐기·총알·관절 오차를 숫자로 확인 (`smoke-m41`) |
| M42 ✅ 2D 제작 도구 | (`docs/plans/editor2d.md`) 타일 모양(경사·반 칸·충돌 없음), 사각형·채우기 붓 `editor.tile_fill`, Aseprite 가져오기 `rengine asset import-aseprite`, 시트 클립 `editor.sheet_clip`, 에셋 미리 보기 `editor.preview` | AI가 CLI·에디터 명령으로 확인 (`smoke-m42`) |
| M43 ✅ 출시 구성 | (`docs/plans/packaging.md` M43 절) `ship` 기능(원격 제어·개발 도구 제외), 에셋 묶음 `assets.pak`(`engine_platform::pack`, 읽기 전용 마운트), 창 아이콘 `icon.png`, 터치 `Touches`·`input.touch` | AI가 ship·묶음 패키지를 돌리고 터치로 버튼을 누름 (`smoke-m43`) |
| M44 ✅ 2D 검증 게임 | (`docs/notes/M44-gaps.md`) `examples/lantern` 플랫포머(타이틀·설정·HUD·일시정지·저장·밤 조명), 타일 그림자 `TileLayer.occluders`, 광선 거르기 `RayFilter` | AI 봇이 패키지 게임을 타이틀부터 깃발까지 플레이 (`smoke-m44`) |
| M45 ✅ 스켈레탈 애니메이션 | (`docs/plans/anim3d.md`) glTF 스킨·클립, `Animator3d`(크로스페이드·`AnimMachine` 상태 머신), CPU 스키닝(그림자 포함), `BoneAttachment`, `anim3d.*` | AI가 매개변수·트리거로 상태를 바꾸고 뼈 위치·픽셀로 확인 (`smoke-m45`) |
| M46 ✅ 3D 캐릭터·카메라·물리 | (`docs/plans/character3d.md`) `CharacterController3d`(계단·경사·발판·점프), `MeshCollider3d`(삼각형 메시·볼록 껍질), `Joint3d`, `CameraFollow3d`(벽 당김), `physics3d.character`·`physics3d.joints`·`camera3d.status` | AI가 합성 입력으로 계단·경사로·점프·발판을 지나며 숫자로 확인 (`smoke-m46`) |
| M47 ✅ 3D 재질·조명 | (`docs/plans/render3d-lighting.md`) 노멀·차폐·발광 텍스처, 컷아웃·반투명·양면, `SpotLight`, 해 캐스케이드·스폿·점광원 그림자(깊이 배열), `Sky3d`(그라데이션·equirect, IBL 근사), `Fog3d` | AI가 기능마다 켜고 끈 스크린숏 픽셀 차이로 확인 (`smoke-m47`) |
| M48 ✅ 3D 성능·후처리 | (`docs/plans/render3d-post.md`) storage 버퍼 인스턴싱, 절두체 컬링(카메라·그림자 층), `Lod3d`, `PostProcess3d`(블룸·노출 보정·자동 노출·대비·채도·색온도·비네트, 볼륨 섞기), `ParticleEmitter3d` 빌보드 | AI가 숲 1만 그루 통계와 후처리 픽셀·밝기로 확인 (`smoke-m48`) |
| M49 ✅ 지형 | (`docs/plans/terrain.md`) `Terrain`(높이 맵 16비트·스플랫·레이어 넷, 청크 생성 메시·구운 기본색, 높이장 콜라이더), 생성 메시 `MeshSource::Generated`, `terrain.*` 붓 명령 | AI가 붓으로 언덕을 만들고 높이·광선·걸어 오르기·칠하기로 확인 (`smoke-m49`) |
| M50 ✅ 3D 에디터 | (`docs/plans/editor3d.md`) 삼각형 정밀 피킹, 표면 스냅 끌어 놓기, 지형 붓(B, 높이기·낮추기·평평하게·칠하기, 저장 때 PNG), `editor.pick`·`editor.terrain`·`editor.place` 화면 좌표 | AI가 에디터에서 지형을 고르고 높이고 모델을 비탈에 놓고 저장 (`smoke-m50`) |
| M51 ✅ 3D 내비메시 | (`docs/plans/navmesh3d.md`) `NavMesh3d` 다층 높이 격자 굽기(정적 콜라이더 광선, 경사·머리 위·반지름 침식), A*·시야 다듬기, `NavAgent3d`(캐릭터 컨트롤러 구동·간단 회피), `nav3d.*` | AI가 아레나를 굽고 NPC를 계단·경사로 위로 보냄, 가파른 곳은 길 없음 (`smoke-m51`) |
| M52 ✅ 3D 검증 게임 | (`docs/notes/M52-gaps.md`) `examples/shrine`: 지형·캐릭터·스켈레탈·내비메시 골렘·파티클·UI·저장, 고정 콜라이더가 바뀌면 내비메시 다시 굽기 | AI 봇이 패키지·타이틀부터 사당까지 플레이 (`smoke-m52`) |
| M53 ✅ 최종 점검 | (`docs/plans/parity.md`) Unity·UE 대조표, 검증 게임 부족한 점 처리(`AnimState.speed`, `NavAgent3d::stun`, `Persistent` 중복 방지), 3D FXAA(`Camera3d.antialias`) | AI가 FXAA 가장자리 감소·상태 배율 확인 (`smoke-m53`) |
| M54 ✅ 3D 화질 | (`docs/plans/quality.md`) 깊이 프리패스 + SSAO(`PostProcess3d.ambient_occlusion`·`ao_radius`·`ao_direct`), MSAA 4×(`Camera3d.msaa`) | AI가 접점만 어두워짐·빈 바닥 그대로·MSAA 가장자리 감소 확인 (`smoke-m54`) |
| M55 ✅ 3D 애니메이션 | (`docs/plans/quality.md`) 1D 블렌드 트리(상태 `blend`·`blend_param`, 위상 동기), `TwoBoneIk3d`, 발 IK `FootIk3d`, `anim3d.ik` | AI가 걷기·달리기 가중치와 계단 위 발 IK(골반·오차) 확인 (`smoke-m55`) |
| M56 ✅ 효과 | (`docs/plans/quality.md`) 메시 파티클(`ParticleEmitter3d.mesh`·`spin`·`floor`), 데칼 `Decal3d`(깊이 프리패스 투영 + PBR 조명, 불투명 → 데칼 → 반투명 패스) | AI가 데칼 픽셀과 파편이 땅 높이에 멈추는지 확인 (`smoke-m56`) |
| M57 ✅ 2D 보강 | (`docs/plans/quality.md`) 2D 뼈 애니메이션(`*.skel2d.ron` + `Skeleton2d`, `Animator3d` 공용), 다각형 가림막·경사 타일 그림자 | AI가 등불지기 손 흔들기(뼈 위치)·삼각형 가림막 그림자 확인 (`smoke-m57`) |
| M58 ✅ 야외 3D | (`docs/plans/quality.md`) 지형 초목 `TerrainFoliage`(스플랫·경사·시드, `terrain.foliage`), 지형 LOD(`Terrain.lod_distance`, 성긴 청크 + 치마), `Mesh3d` glTF 직접 읽기 | AI가 초목 개수·결정성·컬링과 LOD 삼각형 감소 확인 (`smoke-m58`) |
| M59 ✅ TAA | (`docs/plans/quality.md`) 투영 흔들기·깊이 재투영·이웃 색 자르기 `Camera3d.taa`, `taa3d` 패스 | AI가 가장자리 감소와 카메라 회전 중 잔상 확인 (`smoke-m59`) |
| M60 ✅ 반사 프로브 | (`docs/plans/quality.md`) `ReflectionProbe3d` 큐브맵 굽기(4칸·밉 8)·상자 투영 정반사, `render.probe_bake` | AI가 거울 구에 비치는 상자와 다시 굽기 확인 (`smoke-m60`) |
| M61 ✅ GPU 파티클·리본 | (`docs/plans/quality.md`) `GpuParticles3d`(컴퓨트 고리 버퍼, `particles3d` 패스), `Trail3d` 궤적 리본 | AI가 뿜은 수·사라지는 픽셀·칼 궤적 생기고 사라짐 확인 (`smoke-m61`) |
| M62 ✅ 2D 블렌드·루트 모션 | (`docs/plans/quality.md`) 상태 `blend2d`(gradient band), `Animator3d.root_motion`·`root_bone`(캐릭터 컨트롤러면 속도로) | AI가 가중치와 루트 모션 이동·골반 제자리 확인 (`smoke-m62`) |
| M63 ✅ 웹 빌드 | (`docs/plans/packaging.md` M63 절) wasm32 + WebGPU, `engine_platform` time·task·console·`pack::mount_bytes`, `rengine package --web`, `examples/lantern_web` | AI가 웹 묶음(wasm·start·index.html·에셋 묶음) 확인 (`smoke-m63`), 브라우저 실행은 미확인 |
| 다음 후보 | (`docs/plans/parity.md` §4) 스프라이트 머티리얼 → 조작감 → 전환·로딩·저장 버전 → 다국어 → 그림자·블룸 → 물리 보강 → 2D 제작 도구 → 출시 구성 | 2D 게임을 엔진 기능만으로 끝까지 |
| M44 계획 2D 검증 게임 | (`docs/plans/roadmap.md`) | 엔진 수정 없이 새 2D 게임을 만들어 패키지로 실행 |
| M45~M50 계획 3D 마무리 | (`docs/plans/roadmap.md`) 스켈레탈 애니메이션·상태 머신 → 캐릭터 컨트롤러·메시 콜라이더 → 3D 렌더 확장 → 3D 에디터 → 3D 내비메시 → 3D 검증 게임 | 작은 3인칭 액션 게임을 패키지로 실행 |
| 이후 | 콘솔 포팅 (개발 키트 확보 시) | |

> 위험 완화: subsecond의 Win11 + MSVC 동작 여부는 M0 직후 1일 스파이크로 확인 — **완료 (2026-11-24, 동작 확인)**, `docs/spikes/subsecond.md`.

---

## 9. 미결정 사항

- [x] ~~스크립팅 지원 여부~~ → Luau 확정 (§4.9)
- [ ] 자동 Luau → Rust 변환기 — **보류**, 재검토 조건은 §4.9
- [x] ~~에디터 범위~~ → **독립 에디터 실행 파일** (2026-11-28, M14). 게임 코드를 링크하지 않고 스키마(`--export-schema`)와 텍스트 씬으로 편집, Play는 게임 실행 파일을 `--restore`로
- [ ] 명령 저널의 입력 기록 정밀도 (OS 이벤트 단위 vs 프레임 단위 입력 상태)
- [x] ~~프리팹(씬 중첩)과 속성 오버라이드 방식~~ → `*.prefab.ron`(씬과 같은 형식, 루트 하나) + 인스턴스의 **부분 값 병합** 덮어쓰기 (필드 경로 문자열 대신, 씬의 기본값 생략과 같은 모양 — 스키마 검사·diff 재사용). M15, `docs/plans/prefabs.md`
- [ ] git 병합 드라이버 (의미 단위 병합) 필요 여부

**v0.4.3 점검에서 추가된 항목** (괄호 안은 권장안, 결정 시점)

M0·M1 전 결정 (2026-11-23 확정)
- [x] 대상 플랫폼 → **전체** (§4.11, 등급제)
- [x] 라이선스 → MIT/Apache-2.0 이중 라이선스, 공개 시점은 나중에
- [x] 코딩 정책 → **UE 수준의 엄격한 표준, 도구로 강제** (`docs/CODING_STANDARD.md`)
- [x] git → `main` 브랜치 기준, **계획 확정 후 계획안으로 첫 커밋**
- [x] 멀티플레이 → **지원** (§4.12)
- [x] 정밀도 → 위치·시간은 f64/정수, 나머지 f32 (§4.13)
- [x] 씬 계층 → ECS 관계 방식 `ChildOf` (§4.14)

M3–M6 사이에 정할 것
- [ ] 입력 매핑: 액션 기반 (UE Enhanced Input 같은 액션·컨텍스트 방식)
- [x] ~~게임 내 UI 시스템 (UE UMG 대응)~~ → **자체 리테인드 UI**(씬 엔티티 + `UiNode`·`UiText`·`UiButton`.., 열·행·겹침 + 앵커 배치 직접 구현, `{엔티티:컴포넌트.필드}` 바인딩, 버튼 = 엔진 명령) + 그리기만 epaint 재사용 (새 의존성 없음). M16, `docs/plans/game-ui.md`
- [ ] 텍스트·폰트 렌더링, 현지화 — 글자는 M16에서 epaint(시스템 한글 글꼴)로 해결, 현지화·게임 글꼴 에셋은 남음
- [ ] 세이브 게임 (월드 스냅샷 재사용 범위)
- [ ] 비헤이비어 층 상세: 엔티티당 스크립트 수, 스크립트 간 호출, 상속 여부
- [ ] 모딩 허용 여부 (허용 시 Luau 샌드박스 권한 등급 필요)
- [ ] 네트워크 상세: 전송 크레이트 선택, 관련성 방식, 예측 범위 (M8 직전 조사)
- [ ] 콘솔 렌더 백엔드 방식 (개발 키트 확보 시)

M9 이후
- [x] 렌더링 방식 → **포워드** (광원 수 제한, 많아지면 포워드+), HDR `Rgba16Float` → 노출 EV100 → ACES 근사 → sRGB (M9, `docs/plans/renderer3d.md` §2)
- [x] 셰이더 언어 → **WGSL 고정** (M9)
- [ ] 스켈레탈 애니메이션 범위
- [ ] 성능 목표: 최소 사양, 목표 프레임
- [ ] 패키징·배포 (쿠킹 포맷, 에셋 압축, 설치 파일)
