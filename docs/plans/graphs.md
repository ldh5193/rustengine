# 도메인 그래프 마일스톤 계획 (M10)

> 날짜: 2026-11-27 · 상태: **M10 완료 (2026-11-27)** — 결과는 §6
> 근거: `docs/DESIGN.md` §4.10 (도메인 전용 그래프, RON 저장, 사이드카 레이아웃, 리플렉션 카탈로그, `graph check`, 클로저열 컴파일, egui-snarl), §5 (`graph.catalog`·`graph.check`·`graph.diff`)

## 1. 목표와 완료 기준

텍스트(RON)로 저장되는 **도메인 그래프** 공용 인프라를 만들고, 첫 도메인으로 **비헤이비어 트리**를 올린다.

- 그래프 파일은 사람·AI가 텍스트로 읽고 고친다. `rengine graph check`가 엔진 없이 오류(모르는 노드, 끊긴 핀, 타입 불일치, 순환)를 찾고, `rengine graph diff`가 "노드 chase의 speed: 120 → 140"처럼 의미 단위로 비교한다.
- `examples/guard`: 경비병이 순찰하다 플레이어를 보면 쫓고, 놓치면 마지막 위치를 살핀 뒤 순찰로 돌아간다 (UE 비헤이비어 트리 튜토리얼과 같은 구성).
- egui-snarl 노드 뷰(F4)로 그래프를 보고 고치고 저장하며, 실행 중인 노드가 빛난다 (UE BT 디버거).
- AI 스모크: AI가 MCP로 `graph_check`·`graph_diff`를 쓰고, `bt_status`로 실행 경로가 순찰 → 추격으로 바뀌는 것을 확인하고, 그래프 파일을 고쳐 핫 리로드 후 동작이 바뀌는 것을 본다.

**완료 기준 (설계 §8):** RON 그래프 diff와 `graph check`가 동작한다.

**UE와 비교:**

| 이번 마일스톤 | UE |
|---|---|
| 그래프 파일 `guard.bt.ron` | BehaviorTree 에셋 (`.uasset`, 바이너리) |
| 그래프의 `variables` | Blackboard 에셋 |
| Selector, Sequence | BTComposite |
| Blackboard 조건 + `abort` | BTDecorator_Blackboard + Observer Aborts |
| Rust 액션 (`MoveTo`, `Wait`) | BTTask |
| 게임의 감지 시스템 | AIPerception |
| `bt_status`, F4 실행 표시 | BT 디버거 |

## 2. 결정

| 항목 | 결정 | 이유 |
|---|---|---|
| 첫 도메인 | **비헤이비어 트리** (상태 머신은 다음) | UE 경험이 바로 옮겨진다. 트리는 "순환 금지·부모 하나" 규칙이 있어 검사 인프라를 시험하기 좋다 |
| 저장 | RON. `nodes`는 ID로 정렬된 맵, `edges`는 `(from: "node.pin", to: "node.pin")` 정렬 목록, `version`, `domain` | 설계 §4.10. 줄 순서가 내용으로 정해져 diff가 작다 |
| 자식 순서 | 복합 노드의 출력 핀 이름이 순서: `sel.0`, `sel.1` .. | UE는 에디터의 x 좌표로 순서를 정해 레이아웃이 의미를 가진다. 여기서는 레이아웃을 지워도 의미가 같다 |
| 레이아웃 | 사이드카 `guard.bt.layout.ron` (노드 위치). 없으면 자동 배치 (깊이별 열) | 설계 §4.10. 위치를 옮겨도 그래프 파일 diff가 생기지 않는다 |
| 카탈로그 | 노드 종류 = 핀 목록 + 매개변수(리플렉션 `TypeInfo`) + 문서 주석. 게임이 `register_bt_action::<T>()`로 더한다. `--export-schema`가 `.engine/graphs.json`으로 내보낸다 | 엔진 없이 검사하려면 카탈로그가 파일로 있어야 한다 (씬 스키마와 같은 방식) |
| 블랙보드 타입 | `Bool`, `Float`, `Vec2`, `Entity`. 액션 매개변수는 타입이 붙은 키(`BbEntity("target")`, `BbVec2(..)`)로 참조 → 검사가 키 타입을 확인 | UE 블랙보드 키 필터와 같은 역할을 컴파일 전에 |
| 실행 | 로드 시 평평한 노드 배열로 컴파일. 액션은 리플렉션으로 **한 번** 구조체를 만들고 엔티티마다 복제, 실행은 트레이트 호출 | 설계 §4.10 "리플렉션 인터프리터 금지" |
| 실행 의미 | UE와 같은 메모리형(실행 중 자식에서 이어 감) + 데코레이터 abort (`Self`, `LowerPriority`, `Both`) | 매 틱 루트부터 다시 도는 반응형은 끝난 액션을 다시 실행한다 |
| 틱 | 고정 틱 (`FixedUpdate`), 엔티티 번호순 | 결정성: 같은 입력이면 같은 경로 |
| 에디터 | `egui-snarl` 0.13 (egui 0.37과 맞음), `engine_devtools` 안 F4 창 | 설계 §4.10. 서버 빌드에는 들어가지 않는다 |

## 3. 단계

### G0. 그래프 공용 인프라 (`engine_graph`)
| 항목 | 내용 |
|---|---|
| 문서 | `GraphDoc { version, domain, variables, nodes, edges }` 읽기·쓰기. 쓰기는 정렬된 정규형 (읽고 쓰면 같은 텍스트) |
| 카탈로그 | `Catalog { domains: [Domain { name, rules, node kinds, variable types }] }` (serde → `.engine/graphs.json`) |
| 검사 | 모르는 노드 종류·핀·매개변수, 매개변수 값 타입, 핀 타입 불일치, 입력 하나짜리 핀에 연결 여럿, 필수 핀 끊김, 순환(도메인이 금지하면), 루트 없음·여럿, 루트에서 닿지 않는 노드(경고), 블랙보드 키 없음·타입 다름 |
| diff | 노드 추가·삭제·종류 변경·매개변수 변경, 엣지 추가·삭제, 변수 변경 (`--json`) |
| CLI | `rengine graph check [경로..]`, `rengine graph diff a b`, `rengine graph show 파일` |
| 명령 | `graph.catalog`, `graph.check {path}`, `graph.diff {a, b}` |
- 완료: 일부러 망가뜨린 그래프 파일들이 각각 정확한 오류를 낸다 (테스트). 정규형 왕복이 같은 텍스트.

### G1. 비헤이비어 트리 (`engine_ai`)
| 항목 | 내용 | UE |
|---|---|---|
| 노드 | `Root`, `Selector`, `Sequence`, `Blackboard`(조건 데코레이터, 자식 하나, `abort`), `Cooldown`, `Wait`, `SetKey`·`ClearKey`, 게임 액션 | BTComposite·BTDecorator·BTTask |
| 블랙보드 | 엔티티마다 `Blackboard` 컴포넌트 (키 = 그래프 `variables`) | BlackboardComponent |
| 컴포넌트 | `BehaviorTree { asset }` | BehaviorTreeComponent + RunBehaviorTree |
| 액션 | `trait BtAction { fn tick(&mut self, ctx) -> Status; fn abort(..) }`, `app.register_bt_action::<MoveTo>()` | UBTTaskNode::ExecuteTask/AbortTask |
| 리로드 | 그래프 파일 저장 → 다시 컴파일 → 그 트리를 쓰는 엔티티를 처음부터 (블랙보드 유지). 컴파일 실패 시 이전 트리 유지 + 오류 로그 |
| 조사 | `bt.status {entity}`: 실행 경로, 블랙보드, 최근 전이 | BT 디버거 |
- 완료: 단위 테스트로 Selector/Sequence/abort 의미를 UE 문서의 예와 맞춘다. 같은 시드면 같은 경로.

### G2. 경비병 예제 (`examples/guard`)
- 순찰 지점 사이를 오가다(`NextWaypoint` → `MoveTo` → `Wait`), 시야 반경 안에 플레이어가 들어오면 추격, 시야에서 벗어나면 마지막 위치로 가서 잠시 두리번 → 순찰 복귀.
- 감지는 게임 Rust 시스템이 블랙보드 `target`·`last_seen`을 쓴다 (AIPerception 역할).
- 시나리오 테스트(`engine_test`): 플레이어를 경비병 앞에 두면 N틱 안에 추격 경로, 멀리 옮기면 조사 → 순찰.

### G3. egui-snarl 뷰와 AI 스모크
- F4 그래프 창: 그래프 파일 목록, 노드·핀·와이어, 오른쪽 클릭으로 카탈로그에서 노드 추가, 연결·끊기, 매개변수 편집, 저장(그래프 + 레이아웃). 저장하면 핫 리로드.
- 실행 표시: 선택한 엔티티의 실행 중 노드 강조, 노드마다 마지막 결과 색.
- `render.screenshot {ui: true}`: 오프스크린에서도 UI까지 찍어 AI가 에디터 화면을 본다 (가능하면).
- `cargo xtask smoke-m10`: ① 망가진 그래프에 `graph_check`가 오류 ② 두 그래프 `graph_diff` ③ 순찰 → (플레이어 이동) → 추격 전이를 `bt_status`로 ④ 그래프 파일의 속도를 고쳐 저장 → 리로드 후 이동 속도가 바뀜.

## 4. 범위 밖 (다음으로)
상태 머신(애니메이션·게임 흐름), 서비스 노드(주기 실행), 병렬(Simple Parallel), 서브트리, 셰이더 그래프, Luau 액션, 네트워크 복제.

## 5. 위험
| 위험 | 대응 |
|---|---|
| egui-snarl의 상태 모델(자체 노드 ID)과 우리 문서(문자열 ID)가 어긋남 | 뷰 쪽 변환 계층 하나만 두고, 왕복 테스트 |
| abort 의미가 UE와 미묘하게 다름 | UE 문서의 예를 테스트로 옮기고 차이는 문서에 적는다 |
| 헤드리스에서 UI 스크린숏 | 어려우면 노드 뷰 상태를 `graph.view` 명령으로 덤프해 대신 확인 |

## 6. 결과 (2026-11-27)

| 단계 | 커밋 | 확인 |
|---|---|---|
| G0 `engine_graph` + `rengine graph` | e13f149 | 단위 테스트 14개 (정규형 왕복, 오류 종류별, 핀 타입, diff, 레이아웃). `cargo xtask smoke`: 저장소 그래프 오류 0 → 망가진 사본 오류 3개 (종류 오타·값 타입·변수 타입) → diff 3줄 |
| G1 `engine_ai` | e13f149 | 실행 의미 테스트 9개 (메모리형 Sequence/Selector, abort `Itself`·`LowerPriority`·`Never`, Cooldown, Wait·MoveTo, 컴파일 오류) |
| G2 `examples/guard` | e13f149 | 시나리오 5개: 순찰, 시야 안 → 다음 틱 추격·잡기, 놓침 → 조사(2초 두리번) → 순찰 복귀, 등 뒤는 못 봄, 그래프 검사 |
| G3 그래프 뷰 + AI 스모크 | (이 커밋) | 뷰 왕복 테스트 2개. `smoke-m10`: graph_check → graph_diff `walk.speed 70 → 140` → 파일 저장 후 0.5초 이동 35 → 70 (핫 리로드) → walk(aborted) → follow → UI 스크린숏 강조 픽셀 772개 |

예산: 서버 실행 파일 3.6 → 3.9MB (예산 4.0, 그래프 인프라·비헤이비어 트리가 기본 포함), 의존성 서버 66/80, 창 135/220 (egui-snarl은 개발 도구에만).

계획과 다른 점:
- `Abort::None` → `Never`: RON에서 `None`은 Option 값으로 읽혀 enum 변형과 겹친다.
- 데코레이터를 `IfSet`·`IfCompare`·`IfBool`로 나눴다 (UE는 Blackboard 데코레이터 하나). 키 타입이 매개변수 타입에 들어가 엔진 없이 타입 검사가 된다.
- 오프스크린 UI: 헤드리스 `--offscreen`에서도 UI·개발 도구가 입력 없이 돌고, `render.screenshot {ui: true}`가 메인 텍스처에 UI를 그린 뒤 찍는다. 처음 스크린숏은 창이 반투명했다 — 게임이 멈추면 egui 시계도 멈춰 열림 애니메이션이 끝나지 않았다. 오프스크린은 프레임 번호 시계 + 애니메이션 끔.
- 핫 리로드 뒤 트리가 처음부터 돌며 다음 순찰 지점을 새로 잡는다 (블랙보드는 유지). UE도 트리를 다시 시작한다.

남은 것: 상태 머신 도메인, 서비스 노드, Simple Parallel, 서브트리, 데코레이터 조건 변경 알림(지금은 매 틱 검사), 그래프 뷰의 되돌리기(Undo)·노드 ID 바꾸기·변수 편집, 맞춤 배율이 큰 트리에서 작음(휠로 확대).
