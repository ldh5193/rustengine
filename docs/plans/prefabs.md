# M15 프리팹 (씬 중첩 + 필드 단위 덮어쓰기)

> 상태: 완료 (2026-11-30). 설계 §9 미결정 "프리팹(씬 중첩)과 속성 오버라이드 방식"을 정한다.

## 1. 목표

같은 적·아이템을 여러 개 놓고, 원본(프리팹)을 고치면 모든 배치가 따라 바뀌게 한다. 배치마다 다른 값(위치·체력)은 **바꾼 필드만** 남긴다.

| UE | rustengine |
|---|---|
| 블루프린트 클래스 / Level Instance | 프리팹 파일 `*.prefab.ron` (형식은 씬과 같음, 루트 엔티티 하나) |
| 레벨에 배치한 인스턴스 | 씬 엔티티의 `prefab: (uid, path)` |
| Details 패널에서 바꾼 값 (굵게 표시, 화살표로 되돌리기) | 인스턴스의 `components`(루트)·`overrides`(자식) — 바꾼 필드만 |
| 컴포넌트 제거 | `removed: ["Collider"]` |
| Break Link / Convert to Blueprint | 에디터 "프리팹 풀기" / "프리팹으로 만들기" |

## 2. 형식

```ron
// assets/prefabs/slime.prefab.ron — 보통 씬과 같다. 부모 없는 엔티티(루트)가 정확히 하나.
(
    format: 1,
    entities: {
        "slime": (components: {"Name": ("Slime"), "Sprite": (..), "Transform": (..)}),
        "slime/eye": (parent: "slime", components: {..}),
    },
)

// 씬 안의 인스턴스
"slime_a": (
    prefab: (
        source: (uid: "pfb_1a2b3c4d", path: "prefabs/slime.prefab.ron"),
        removed: ["Collider"],                       // 루트에서 뺀 컴포넌트
        overrides: {
            "eye": (components: {"Sprite": (color: (r: 1.0))}, removed: []),
        },
    ),
    components: {"Transform": (translation: (x: 40.0))},   // 루트에 덮어쓸 필드
),
"slime_a/hat": (parent: "slime_a", components: {..}),      // 인스턴스에 붙인 엔티티는 보통 엔티티
```

- **키**: 프리팹 안 키에서 루트 접두사(`slime/`)를 뗀 것이 인스턴스 안의 "로컬 키"(`eye`), 월드 키는 `인스턴스/로컬`(`slime_a/eye`). MCP·`entity_get`이 이 키로 찾는다.
- **덮어쓰기 = 부분 값 병합**: 설계 §9의 원안은 필드 경로 문자열(`"Transform.translation.y": 3.0`)이었지만, 씬이 이미 쓰는 **부분 값**(기본값 생략과 같은 모양)을 그대로 쓴다. 스키마 검사·인스펙터·diff 코드를 다시 쓰고, 경로 문자열 파서가 필요 없다. 구조체는 필드별로 병합하고, 그 밖의 값(enum·리스트·Option)은 통째로 바꾼다.
- **중첩**: 프리팹 안에 다른 프리팹 인스턴스가 있어도 된다 (안쪽부터 펼침, 순환·깊이 16 초과는 오류). 바깥 인스턴스의 `overrides`는 안쪽을 펼친 키(`hat/feather`)로 가리킨다.
- **UID**: `.prefab.ron`은 에셋(임포터 `prefab`, UID `pfb_`)이라 `rengine asset mv`로 옮겨도 참조가 유지된다.

## 3. 실행 시간 동작

```text
씬 텍스트 ─parse→ SceneDoc(인스턴스 그대로) ─expand(로더)→ 펼친 SceneDoc + 링크 ─spawn→ 월드
                                                                      │
   PrefabInstance(루트: 원본 참조) · PrefabPart(인스턴스 키, 로컬 키, 원본 값) ◄┘
월드 ─snapshot→ 프리팹 부품은 원본 값과 비교해 바뀐 필드만 덮어쓰기로 → 인스턴스 그대로 저장
```

- 로더는 `PrefabLoader` 리소스(`AssetPlugin`이 넣음: UID → 경로 → 파일). 엔진 없는 CLI·에디터는 자기 색인으로 같은 `expand`를 부른다.
- 원본 값은 타입을 한 번 거친 값(`T::from_value → to_value`)으로 저장해, 파일 값(`F64`, `Some` 생략형)과 실행 값(`F32`)이 달라도 같은 값이면 덮어쓰기로 남지 않는다.
- 라이브 재시작(`--restore`)·에디터 Play도 스냅샷이 인스턴스를 유지하므로, 프리팹 파일을 고치고 재시작하면 모든 인스턴스에 반영된다.
- 실행 중 프리팹 파일 핫 리로드는 이번 범위 밖.

## 4. 단계

| 단계 | 내용 | 확인 |
|---|---|---|
| P0 코어 | `engine_scene::prefab`(형식·`expand`·병합·차이), `spawn_expanded`, 스냅샷 왕복, `PrefabLoader`, `AssetPlugin` 연결, 임포터 `prefab`·`pfb_` | 단위 테스트: 펼치기·중첩·순환·덮어쓰기 왕복·제거 |
| P1 CLI | `asset check`(프리팹 참조·덮어쓰기 키·순환), `asset show --expand`, `diff`가 덮어쓰기를 보여 줌, `mv`가 `.prefab.ron`도 고침 | CLI 테스트 |
| P2 에디터 | 미리 보기 펼치기, 계층 표시, 부품 편집 = 덮어쓰기, 굵게·되돌리기, 놓기(끌어 놓기), 프리팹으로 만들기·풀기, `editor.*` 명령 | 에디터 테스트 |
| P3 보강 | 스키마 갱신 조건(게임 실행 파일이 바뀌었을 때만), 최근 파일·창 설정 저장 | |
| P4 게임·스모크 | dodge에 프리팹 사용, `smoke-m15`(AI: 놓기 → 덮어쓰기 → 저장 → 프리팹 수정 → 모든 인스턴스 반영 → Play) | `cargo xtask smoke` |

## 5. 하지 않는 것 (이번)

- 덮어쓰기를 프리팹에 되먹이기(Unity "Apply") — 다음에.
- 실행 중 프리팹 핫 리로드, 다중 선택.

## 6. 결과 (2026-11-30)

| 단계 | 확인 |
|---|---|
| P0 코어 | `engine_scene::prefab`: `PrefabUse`(source·removed·overrides), `expand`(안쪽부터, 순환·깊이 16·없는 로컬 키·키 충돌은 오류), `merge`/`delta`, 런타임 `PrefabInstance`·`PrefabPart`(원본 값은 `ComponentRegistration::canonical`로 타입을 한 번 거친 값), `spawn_expanded`, 스냅샷 되접기, `PrefabLoader`(DefaultPlugins: UID → 경로), 임포터 `prefab`·`pfb_`, `live.restore`도 펼침. 테스트 7개 — 안 바꾼 월드를 저장하면 원문과 **바이트 단위로 같다**(f32 `0.1`, `Some` 생략형 포함) |
| P1 CLI | `asset check`: `.prefab.ron`도 훑고 루트 하나 검사, 펼친 뒤 스키마 검사, `prefab.source` 참조 UID 검사(`--fix`가 UID를 채움). `asset show`: 펼친 모양 + `--json`의 `prefab` 링크. `asset diff`: `prefab.source`·`prefab.removed.X`·`prefab.overrides.eye.Look.tint` |
| P2 에디터 | 문서 = 파일 그대로, `view` = 펼친 모양(읽어 둔 프리팹 텍스트로, 편집마다 다시). 프리팹 안 엔티티 편집 → `EditOp::SetPrefabOverride`(프리팹 값과 다른 필드만, 같아지면 덮어쓰기가 사라짐), 안쪽 엔티티 옮기기·지우기·복제 거부, 인스턴스 지우기·복제는 안쪽에 붙인 엔티티까지. 프리팹으로 만들기(파일 + `.meta`, 그 자리를 인스턴스로)·풀기(덮어쓰기 반영)·되돌리기. 계층 파란 이름·`[프리팹 ..]`, 인스펙터 노란 `*`. `editor.prefab_create`·`prefab_unpack`·`revert`, `editor.place`가 프리팹을 인스턴스로. 테스트 5개 |
| P3 보강 | 스키마 갱신: 게임 패키지·`crates/`의 `.rs`·`.toml`·`Cargo.lock`이 받아 둔 스키마보다 새로울 때만 (`--schema-refresh` 강제, `--no-schema-refresh`). 최근 파일 10개(`.engine/editor/settings.json`), `--scene`이 없으면 마지막 파일. Play가 에디터의 `--assets`를 게임에 넘긴다 |
| P4 게임·스모크 | dodge: 슬라임 2·동전 3이 `prefabs/slime`·`coin` 인스턴스 (유령은 그대로 — 일부러 심은 버그). `smoke-m14` 그대로 통과, `smoke-m15` 통과 (11.3초) |

`smoke-m15` (AI, MCP, 에셋 사본에서): dodge 열기 → `slime_a` = 인스턴스(덮어쓰기 Chaser·Name·Transform, Sprite는 프리팹) → 프리팹 놓기 (60, -30): x·y만 덮어씀(프리팹 z 1.0 유지) → `slime_b` 속도 99 → 되돌리기 → 16 → `player`를 `ship.prefab.ron`으로(`player/flame` 지우기 거부) → 저장: 안 바꾼 인스턴스 줄 그대로, `rengine asset check` 통과 → 프리팹 파일 속도 40 → 다시 열기: `slime_a` 18(덮어씀)·`slime_b` 40·새 인스턴스 40 → Play: 게임의 `slime_b` 속도 40, `player/flame` 있음.

계획과 다른 점:
- 덮어쓰기는 필드 경로 문자열이 아니라 부분 값(§2).
- 같은 값 비교: 엔진은 타입을 거친 값(`canonical`), 엔진 없는 에디터·CLI는 RON 텍스트를 한 번 거친 값(`normalize`)과 스키마 기본값 채우기로 비교한다.
- Play가 `--assets`를 넘기지 않던 문제를 함께 고쳤다 (다른 에셋 폴더를 편집하면 게임이 원래 폴더를 읽었다).

남은 것: ~~덮어쓰기를 프리팹에 되먹이기~~·~~실행 중 프리팹 핫 리로드~~ (M17, §7), 인스턴스 안 엔티티의 부모 바꾸기(실행 중 바꾸면 저장 때 사라짐), 다중 선택, 창 배치 저장.

## 7. M17 후속: 프리팹에 적용 + 실행 중 핫 리로드 (2026-11-30)

| UE | rustengine |
|---|---|
| 디테일 패널 → Apply Instance Changes to Blueprint | 에디터 오른쪽 클릭 "프리팹에 적용"(컴포넌트 하나 / 엔티티 전부), `editor.prefab_apply {"key", "component"?}` |
| 블루프린트 컴파일 → 레벨 인스턴스 재구성 (덮어쓴 속성 유지) | `*.prefab.ron` 저장 → 실행 중 게임이 모든 인스턴스를 다시 맞춤, `prefab.reload` |

- **적용**: 프리팹 파일의 그 엔티티 컴포넌트를 지금 보이는 값(프리팹 값 + 덮어쓰기)으로 바꿔 쓰고 인스턴스의 덮어쓰기를 지운다. 파일은 바꾼 엔티티 블록만 다시 쓴다 (주석·손으로 맞춘 줄 유지). 같은 프리팹의 다른 인스턴스는 덮어쓰지 않은 값이면 새 값을 따른다. 안쪽(중첩) 프리팹의 엔티티는 거부 (그 프리팹을 열어 고친다). Undo는 문서의 덮어쓰기만 되살리고 파일은 되돌리지 않는다.
- **핫 리로드** (`engine_scene::refresh_prefab_instances`): 인스턴스마다 지금 값과 옛 원본 값의 차이(= 덮어쓰기, 실행 중에 바꾼 값 포함)를 새 프리팹 위에 다시 얹는다. **엔티티를 다시 만들지 않고** 값이 달라진 컴포넌트만 다시 넣는다 — ID·스크립트 상태·같은 값인 컴포넌트 그대로. 프리팹에 생긴 부품은 만들고(부모 연결), 빠진 부품은 지운다. 중첩 때문에 모든 인스턴스를 보고, 안 바뀐 것은 비교만 한다.
- **감시**: 엔진(`PrefabReloadPlugin`)이 처음에 모든 `.prefab.ron`을 `AssetServer::watch`로 등록하고 `take_changed("prefab")`로 받는다 (창 모드·`--remote`일 때만 — 헤드리스 테스트는 결정적이어야 하므로). 에디터는 `engine::PrefabChanges` 번호를 보고 열린 문서가 쓰는 프리팹이면 다시 읽는다.

확인: `engine_scene` 핫 리로드 테스트(덮어쓴 값·실행 중 값·ID 유지, 부품 생김·빠짐, 두 번째는 변화 없음), 에디터 적용 테스트(파일은 바꾼 블록만, 다른 인스턴스 따라옴), `smoke-m17` 통과 (4.1초).

`smoke-m17` (AI, MCP 둘: 실행 중 dodge + 에디터, 같은 에셋 사본): 게임 멈춤, 슬라임 크기 16, 실행 중 Slime B `Sprite.flip_x = true` → 에디터 slime_b `Sprite` 크기 24 덮어쓰기 → `editor_prefab_apply` (덮어쓰기 사라짐, 파일 24·머리 주석 유지, 새로 놓은 인스턴스도 24) → 게임 0.2초 안에 두 슬라임 크기 24, Slime B는 ID 그대로·`flip_x` 유지(같은 컴포넌트 안 필드 단위), 씬에서 덮어쓴 속도 18·14 유지 → `prefab_reload` 변경 없음, `rengine asset check` 통과.
