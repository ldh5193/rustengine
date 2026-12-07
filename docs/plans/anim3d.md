# M45 스켈레탈 애니메이션 + 3D 상태 머신 (2026-12-08)

3D 캐릭터를 움직이는 기본: glTF의 뼈(스킨)·클립을 읽고, 뼈를 클립대로 움직이고, 메시를 뼈에 맞춰 휜다.
언리얼의 Skeletal Mesh·Anim Sequence·Anim Blueprint 상태 머신·소켓, 유니티의 SkinnedMeshRenderer·Animator·Animator Controller에 대응한다.

## 설계

- **glTF 읽기** (`engine_graphics::gltf`):
  - 스킨 `GltfSkin { joints, inverse_bind }`, 노드의 `skin`.
  - 정점 `JOINTS_0`·`WEIGHTS_0` → `MeshData.joints`·`weights` (스킨이 없으면 비어 있음).
  - 애니메이션 `GltfAnimation { name, duration, channels }`. 채널은 노드·값(위치·회전·크기)·키 시간·키 값·계단 여부. 3차 스플라인은 키 값만 써서 선형으로.
- **펼치기**: `GltfScene` 엔티티에 `GltfNodes`(노드 번호 → 엔티티, `find(world, "ArmR")`), 스킨 노드의 프리미티브에 `SkinnedMesh { joints, inverse_bind }`.
- **`Animator3d`** (`engine_anim::three`, `GltfScene`과 같은 엔티티):
  - `clip`(glTF 애니메이션 이름)·`speed`·`playing`·`looping`·`fade`(섞는 초).
  - 클립을 바꾸면 이전 클립을 `fade`초 동안 섞는다 (위치·크기 선형, 회전 구면 선형).
  - `machine`은 M30 스프라이트 상태 머신(`AnimMachine`)과 같은 형식이다. 상태의 `clip`은 glTF 애니메이션 이름이고, `speed_param`·트리거·`on_end`(한 바퀴)도 같다.
  - Rust: `animator.set("speed", v)`, `animator.trigger("wave")`, `animator.play("Run")`, `animator.weight()`.
  - `Stage::Update`에서 뼈 `Transform`을 쓴다. 변환 전파(PostUpdate)가 같은 프레임에 반영한다.
- **스키닝**: 렌더 추출에서 CPU로 한다 (선형 블렌드). 관절 행렬 = 메시 역변환 × 뼈 월드 × 역바인드, 메시 원점 기준 상대 좌표라 f64 월드에서도 정밀도가 유지된다.
  - 휜 정점은 엔티티별 GPU 버퍼(`MeshKey::Skinned`)에 매 프레임 덮어쓴다. 크기가 같으면 버퍼를 다시 만들지 않는다.
  - 그림자 패스도 같은 버퍼를 쓰므로 그림자가 자세를 따른다.
  - 사라진 스킨 메시의 버퍼는 그 프레임에 지운다.
- **뼈에 붙이기** `BoneAttachment { model, bone }`: 모델(이름, 비면 부모)의 뼈 엔티티 자식이 된다. 다시 펼쳐 뼈가 바뀌면 다시 붙는다 (UE 소켓).
- **명령**:
  - `anim3d.status {"entity", "bone"?}`: 상태·클립·시간·가중치·섞여 나가는 클립·매개변수·트리거·마지막 전이·클립 목록, 뼈 월드 위치.
  - `anim3d.set {"entity", "param", "value"?}`: 값을 빼면 트리거.
  - `anim3d.play {"entity", "clip", "fade"?, "speed"?}`.
- **테스트 캐릭터** `assets/models/hero.gltf`: `make_hero.py`가 만든다. 상자 인형이고 뼈 9개, 클립 Idle·Walk·Run·Wave.
- viewer3d에 대기·걷기·달리기·손 흔들기 상태 머신과 오른팔 칼을 넣었다.

## 결과

| 항목 | 확인 |
|---|---|
| `engine_graphics` 테스트 | hero.gltf: 스킨 1개(뼈 9, 역바인드 9), 모든 프리미티브에 관절·가중치, 클립 이름·길이·위치 채널. 스키닝: 가중치 반반이면 반만 이동, 없는 관절 번호는 그대로 |
| `engine_anim` 테스트 | 샘플링(회전 반 지점 = 반 각도, 계단 키, 채널 없는 노드 = 쉬는 자세), 크로스페이드(0.5초 섞기 중간 가중치 0.5, 끝나면 이전 클립 없음, 한 바퀴 뒤 처음으로), 상태 머신(매개변수 → walk, 트리거 → wave + 트리거 꺼짐, 한 바퀴 뒤 idle) |
| `smoke-m45` (AI, MCP, viewer3d) | `anim3d_set speed 3` → idle→walk→run (클립 Run), 왼쪽 정강이 높이 0.686 → 0.778 m, idle·run 스크린숏 바뀐 픽셀 5633 → `wave` 트리거 → wave → 한 바퀴 뒤 idle, 칼 `entity_get`의 부모 = ArmR |
| 기존 | `smoke-m9`(viewer3d 렌더 그래프·그림자)는 그대로 통과. 시작할 때 이전 `remote.json`을 지우지 않아 남은 파일의 옛 포트에 붙던 문제를 이번에 고쳤다 (M3·4·5·7·8·9·11·12·13·14·16 스모크) |

하지 않은 것:
- GPU 스키닝. 지금은 CPU다. 캐릭터 수십 명까지는 충분하고, 많아지면 M48에서 측정한 뒤 옮긴다. UE는 GPU 스키닝이 기본이다.
- 블렌드 스페이스(속도에 따른 여러 클립 가중치)와 레이어(상체만 다른 클립).
- 루트 모션.
- 애니메이션 이벤트(노티파이).
- 상태 머신 그래프 보기. 지금은 씬 RON이다.
