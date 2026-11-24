# M8 멀티플레이 사전 조사 — Rust 게임 네트워킹 라이브러리 (2026-11 기준)

대상 게임: 2인 + 전용 서버, 2D 탑다운 슈터 (이동·사격·추적 적). 우리 엔진 전제: 자체 ECS, 고정 60Hz 틱, 결정적 f64 2D 물리(`PhysicsWorld::save_state/restore_state`), 월드 되감기(`engine_scene::rollback::capture_state/restore_state` — 등록 컴포넌트만, 같은 엔티티 ID에 값 복원), Reflect + TypeRegistry + RON, 헤드리스 서버, 명령 저널·재생.

표기: **[확인]** = 이번에 해당 페이지에서 직접 확인, **[일반 지식]** = 페이지에서 직접 확인하지 못했으나 널리 알려진 내용(구현 전 재확인 권장).

---

## 0. 한눈에 보기

| 라이브러리 | 최신 (2026-11) | 계층 | Bevy 의존 | 예측/되감기 | 비고 |
|---|---|---|---|---|---|
| lightyear | 0.31 (Bevy 0.20) | 전송~예측 전부 | 필수 | 있음 (핵심 기능) | 복제는 이제 **bevy_replicon 위에** 구현 |
| bevy_replicon | 0.45.x (Bevy 0.20) | 복제만 (I/O 없음) | 필수 | 없음 (부품만: 틱 확인, Signature) | 백엔드: renet/renet2/quinnet/aeronet/matchbox |
| renet | 2.0.1 (2026-10-30) | 채널·신뢰성·조각화 | **없음** (`bevy_renet` 별도) | 없음 | 코어 의존성 `bytes`,`log`,`octets`만 |
| renetcode / renet_netcode | 2.0.0 / 2.0.1 | netcode 1.02 핸드셰이크·암호화 + UDP | 없음 | — | 의존성 `chacha20poly1305`,`log` |
| renet2 / renet2_netcode | 1.0.1 (2026-11-15) | renet 포크 + 메모리/WT/WS 전송 | 선택 | 없음 | WT/WS는 tokio 필요(선택 기능) |
| naia | 0.24 | 전송~복제 (+ tick-buffered 입력) | 선택 | 직접 구현(가이드만) | 필드 단위 diff, rooms |
| GGRS (+matchbox) | 0.13.0 | P2P 입력 동기 롤백 | 없음 | 전체 게임 상태 롤백 | 전용 서버 구조와 맞지 않음 |
| aeronet | 0.22 | I/O 추상 + 전송 계층 | 필수 | 비목표 | 메모리 채널·WS·WT·Steam·iroh |
| quinn | 0.11.12 | QUIC | 없음 | — | tokio 필수, datagram은 조각화 없음 |

---

## 1. lightyear

출처
- README: https://github.com/cBournhonesque/lightyear
- 책(전체 인쇄판): https://cbournhonesque.github.io/lightyear/book/print.html
- docs.rs (0.31 빌드 실패 → 0.30.1 참고): https://docs.rs/crate/lightyear/0.31.0 , https://docs.rs/lightyear_prediction/0.30.1/lightyear_prediction/ , https://docs.rs/lightyear_sync/0.30.1/lightyear_sync/ , https://docs.rs/lightyear_link/0.30.1/lightyear_link/prelude/struct.LinkConditionerConfig.html

### 구조
- 크레이트 분할 [확인]: `lightyear_link`(I/O 링크·조건기), `lightyear_udp`/`_crossbeam`/`_websocket`/`_webtransport`/`_aeronet`, `lightyear_connection`/`_netcode`/`_raw_connection`/`_steam`/`_p2p`, `lightyear_transport`(채널), `lightyear_messages`, `lightyear_serde`, `lightyear_sync`, `lightyear_inputs(_native/_bei/_leafwing)`, `lightyear_replication`, `lightyear_prediction`, `lightyear_interpolation`, `lightyear_frame_interpolation`, `lightyear_deterministic_replication`, `lightyear_avian2d/3d`.
- **중요한 변화** [확인]: 0.31 README는 "uses bevy_replicon to enable world replication features (replication, interest management, pre-spawning)". 즉 lightyear는 복제를 replicon에 맡기고 예측·보간·입력·시간 동기에 집중하는 방향으로 바뀌었다. → 두 라이브러리의 역할 분담 자체가 우리 설계에 주는 교훈: **복제 계층과 예측 계층은 분리 가능**.

### 전송·패킷 [확인: 책]
- `Link` = 원시 페이로드의 송수신 큐. I/O 컴포넌트(`UdpIo`, `CrossbeamIo`, `WebTransportClientIo` …)가 바이트 이동 방식을 정한다.
- 메시지는 일찍 postcard로 `Bytes`에 직렬화 → 크기를 미리 알고, 신뢰 채널 재전송 시 재직렬화 없이 복제.
- 약 1200바이트를 넘는 메시지는 조각화. 채널을 우선순위 순으로 돌며 패킷에 채워 넣음.
- 패킷 헤더: 패킷 종류(단일/조각), 순환 u16 패킷 ID, 마지막 ack ID + 32비트 ack 비트필드(총 33개 ack), **현재 틱**.
- 채널 모드: `UnorderedUnreliable`, `UnorderedUnreliableWithAcks`, `SequencedUnreliable`, 그리고 신뢰(`Ordered`/`Unordered`/`Sequenced`). 재전송 시간은 RTT 기반(`rtt_resend_factor`, `rtt_resend_min_delay`). 대역폭 상한 시 우선순위 누적(priority accumulation)으로 보낼 것을 고름.
- 핸드셰이크: netcode.io 기반, connect token(백엔드가 HTTPS로 발급, 게임 서버와 `protocol_id`/`private_key` 공유). 테스트용 `Authentication::Manual`. `Linked` → netcode 인증 → `Connected`.

### 복제 [확인: 책]
- `Replicate` + `NetworkTarget`으로 수신 대상 지정, `app.component::<C>().replicate()`로 컴포넌트 등록(옵트인). `replicate_once`, `replicate_filtered`, `replicate_with_priority`.
- **Actions vs Updates**: 스폰·디스폰·삽입·제거(아키타입 변경)는 신뢰·순서 보장, 값 변경(Updates)은 "90% 이상"이며 마지막 ack 이후 변경분을 모아 보냄. 수신 측은 해당 엔티티의 action 뒤에만 update를 적용, 오래된 update는 버림.
- "보낼 action이 있으면 같은 엔티티의 대기 update를 같은 메시지에" — 스폰을 못 본 엔티티의 update가 도착하는 상황 방지.
- 일관성 규칙: 클라이언트의 엔티티는 "과거 어느 시점 서버 엔티티의 한 버전"이어야 하며, 컴포넌트끼리 틱이 섞이면 안 됨. 같이 움직여야 하는 엔티티(예측, 계층)는 같은 틱으로 묶음(replication group).
- 엔티티 매핑: 컴포넌트·입력 안의 `Entity`는 `MapEntities`로 로컬 ID로 변환.
- 델타 압축은 예제(`delta_compression`)로 존재(책에 메커니즘 설명 없음).

### 예측·되감기 [확인: 책]
- (최신 판) 예측 엔티티 하나에 현재 값 + `ConfirmedHistory<C>`(서버 값) + `PredictionHistory<C>`(클라이언트 시뮬레이션 기록)를 함께 둔다. (예전 판은 Confirmed/Predicted 엔티티 2개 구조였다 — [일반 지식])
- 예측 타임라인은 서버보다 "최소 1 RTT" 앞서 달린다 → 틱 N 입력이 서버가 N을 처리하기 전에 도착.
- **오예측 판정**: 틱 T의 서버 값이 오면 그 틱의 예측 기록과 비교(컴포넌트 `PartialEq` 또는 사용자 함수) → 다르면 확정 값으로 되돌리고 T부터 현재 틱까지 재시뮬레이션.
- 원격 플레이어 입력은 마지막 입력 반복으로 추측 → 실제 입력이 다르면 그 틱부터 재시뮬레이션.
- `RollbackPolicy { state, input, max_rollback_ticks(기본 20) }`, 각각 `Check`(기본)/`Always`/`Disabled`.
- 무엇을 예측할지: "현재 틱의 예측 상태로부터 재계산할 수 없고, 생성 후 바뀌는" 컴포넌트만.
- 디스폰 선택지: (A) 즉시 지우되 되감기 때 되살릴 수 있게 보관, (B) 서버 디스폰을 기다림(+1 RTT), (C) 그냥 지움.
- 사전 스폰(prespawn): 클라이언트가 먼저 만든 엔티티(총알)를 서버 엔티티가 오면 짝지음. 짝 못 찾은 prespawn 정리는 "아직 처리 안 함".
- 시각 보정 `add_correction()`: 되감기로 순간이동한 값을 `PreviousVisual<C>`에서 몇 프레임에 걸쳐 부드럽게.
- 프레임 보간: 고정 틱과 렌더 프레임 사이를 `overstep_fraction`으로 보간(1틱 시각 지연), 변환 전파 전에 실행.

### 보간 [확인: 책]
- `InterpolationTarget`(보통 소유자 제외 전원) → `Interpolated` 표시. 과거 시점을 샘플해 항상 확정 상태 2개 사이를 혼합. 클라이언트별 `InterpolationDelay`(서버의 지연 보상에도 사용).
- 선형 보간 기본, `add_interpolation_with`로 사용자 함수.

### 입력 [확인: 책·README]
- `FixedPreUpdate`에서 `ActionState<I>`에 기록, 틱별 버퍼에 저장. 되감기 때 버퍼에서 과거 입력을 다시 읽어 재시뮬레이션.
- **중복 전송**: 패킷마다 최근 몇 틱의 입력을 함께 보냄(손실 대비).
- 서버는 틱 T 입력을 자기 틱 T에 처리(클라이언트별 버퍼).
- 입력 지연(input delay)은 동기 목표를 이동시키는 방식(별도 시계 없음). 반응성 vs 오예측 절충.

### 틱·시계 동기 [확인: 책]
- `LocalTimeline`(FixedMain 1회 = 1틱), `RemoteTimeline`(패킷 헤더 틱 + 핑으로 추정한 서버 틱). 핑은 이상치 제거한 평활 RTT.
- `LocalTimelineSync`가 차이를 보고 **정수 틱 이동(resync)** 또는 **시뮬레이션 가감속(time dilation)**. 정수 이동 시 `LocalTimelineShift` 이벤트로 입력·예측·prespawn 기록도 함께 이동.
- 함정: 시작 직후 엔티티가 멈춰 보이면 대개 "타임라인 아직 동기 안 됨"(`SyncedLocalTimeline`로 시스템 게이트).

### 관심 관리
- rooms 예제(`network_visibility`), 현재는 replicon 가시성 사용.

### 링크 조건기 [확인]
- `LinkConditionerConfig { incoming_latency, incoming_jitter, good_loss, bad_loss, good_to_bad, bad_to_good }` — **Gilbert–Elliott 2상태 손실 모델**(버스트 손실 재현). 프리셋 `good_condition()`/`average_condition()`/`poor_condition()`. **수신 측**에 적용(`RecvLinkConditioner`), 서버 엔드포인트에 걸면 자식 링크가 상속.
- 단일 프로세스 테스트: `lightyear_crossbeam`(crossbeam 채널 I/O) + `lightyear_tests` 크레이트.

### 의존성·라이선스·성숙도
- MIT/Apache-2.0. Bevy 전체 필수, 기본 직렬화 postcard, 전송 기능에 따라 tokio(WT/WS). Bevy 버전마다 메이저 변경, API 변동 큼(0.26→0.31 동안 구조 대개편). Rust 1.97.1 요구.

### 작성자가 밝힌 교훈·함정
- 이동 로직을 공유 함수로: 클라이언트 예측과 서버 시뮬레이션이 같은 코드를 돌아야 함.
- 시뮬레이션은 FixedUpdate에, 입력 기록은 FixedPreUpdate에.
- **`RollbackMode::Always`로 스트레스 테스트** → 되감기에 안전하지 않은 게임 로직(소리, 스폰 등 부수효과)이 드러남.
- 렌더용 Transform 쓰기가 다음 고정 틱에 섞이면 안 됨(Avian 연동: 물리 위치 ≠ 렌더 Transform).
- 디스폰 (A)는 서버 update가 안 오면(정지 엔티티, 손실) 정리 안 될 수 있음.

---

## 2. bevy_replicon (+ 백엔드)

출처
- README: https://github.com/simgine/bevy_replicon
- docs.rs: https://docs.rs/bevy_replicon/latest/bevy_replicon/
- 채널: https://docs.rs/bevy_replicon/latest/bevy_replicon/shared/backend/channels/enum.ServerChannel.html
- 테스트: https://docs.rs/bevy_replicon/latest/bevy_replicon/test_app/trait.ServerTestAppExt.html
- renet 백엔드: https://docs.rs/crate/bevy_replicon_renet/latest (0.21.0, 2026-10-31, bevy_renet 6 + replicon 0.45)

### 복제 구조 [확인]
- 서버 → 클라이언트 단방향. 클라이언트 → 서버는 메시지/이벤트만.
- `Replicated` 표시가 붙은 엔티티만, 규칙(`replicate::<C>()`, `replicate_as`, `replicate_with`, 번들·필터 변형)에 등록된 컴포넌트만. 기본 직렬화 postcard, 엔티티 필드는 `#[entities]`로 매핑.
- 복제는 `ServerTick`이 바뀔 때(기본: FixedMain 1회마다, 64Hz) 실행.
- 클라이언트는 `ServerEntityMap`으로 서버 엔티티 → 로컬 엔티티 매핑, 복제된 엔티티에 `Remote` 자동 부착.
- **변경 감지**: Bevy change tick 사용, "수정과 재삽입을 구분하지 않음".
- **채널 2개** (백엔드가 제공해야 함):
  - `ServerChannel::Updates` — 신뢰·순서. 엔티티 매핑, 삽입, 제거, 디스폰.
  - `ServerChannel::Mutations` — **비신뢰**. 컴포넌트 값 변경. 이유(문서 인용 요지): 신뢰 채널은 낡은 값까지 재전송한다 — "틱 3에선 틱 2의 위치가 필요 없는데도 재전송된다". 대신 서버는 **마지막 ack 이후 최신 값**을 매 틱 보낸다(기본: "ack 안 된 모든 mutation을 매 틱 전송"). 클라이언트는 `ClientChannel::MutationAcks`로 ack.
  - Mutation 메시지에는 "필요한 최소 Updates 틱"이 있어, 그 틱의 Updates가 도착할 때까지 버퍼링 → 구조 변경보다 먼저 값이 적용되지 않음.
  - 한 엔티티의 mutation은 같은 메시지에(패킷 크기를 넘더라도).
- Mutation 메시지에는 엔티티별 change tick이 아닌 **보낸 서버 틱**이 붙고, 클라이언트는 엔티티별 마지막 적용 틱보다 새 것만 적용.
- 최종 일관성 규칙 [확인]: 이벤트·메시지·삽입·제거·디스폰은 서버 순서대로; mutation은 스폰보다 늦게 올 수는 있어도 먼저 오지 않음; 다른 엔티티에 의존하는 mutation은 그 엔티티가 생길 때까지 대기; 디스폰된 엔티티의 mutation은 버림. "클라이언트는 어떤 틱에서든 자기 월드가 서버와 값까지 같다고 가정하면 안 된다."
- `replicate_once`: 첫 값만 보내고 이후는 결정적 시뮬레이션에 맡김(예: 움직이는 발판).
- 우선순위: `PriorityMap`(클라이언트별) > `ReplicatePriority` > 1.0.

### 메시지·이벤트 [확인]
- `add_client_message`/`add_server_message`(+ `_event`, `_trigger`, `add_mapped_*`는 엔티티 매핑, `add_shared_*`). 채널 지정(`Channel::Ordered` 등).
- **독립성**: 클라이언트는 아직 받지 못한 엔티티를 가리키는 메시지를 받지 않도록 복제 틱에 맞춰 보류(`make_message_independent`로 해제).
- 인증: `ProtocolHash`가 일치해야 `AuthorizedClient` → 등록 순서가 서버·클라이언트에서 같아야 함(공유 크레이트에 등록).

### 예측 관련 [확인]
- replicon 자체는 예측 없음. 저수준 부품만: `ConfirmHistory`(엔티티별 확정 틱), `ServerMutateTicks`(틱의 모든 mutation이 도착했는지), `ShouldApplyReplication`(적용 지연), 수신 마커(receive markers: 컴포넌트를 바로 쓰지 않고 기록 버퍼로 보내는 등), `ReplicationUserdata`.
- 문서가 제시하는 두 방식: (1) 엔티티 단위 예측(오예측 시 보정), (2) **월드 전체 예측** — 예측 엔티티 전부를 가장 오래된 확정 틱으로 되감기, "물리에 적합". → **우리 엔진(전체 월드 결정적 물리 + capture/restore)에 맞는 쪽은 (2)**.
- 스폰 예측: `Signature` — 클라이언트가 만든 엔티티와 복제된 엔티티를 서명(해시)으로 짝지음. 총알·미리 로드된 씬에 적합.
- 생태계: `bevy_rewind`(서버 권한 롤백). `bevy_replicon_snap`, `bevy_timewarp` 등은 관리 중단.

### 관심 관리 [확인]
- 가시성 필터 컴포넌트(충돌 레이어처럼): 클라이언트와 게임 엔티티 양쪽에 삽입. 서버는 항상 전체 월드를 봄.
- `Disabled` 클라이언트: 복제 일시 중지 → 재개 시 최신 값으로 따라잡음(중간 값 재생 없음).

### 테스트 [확인]
- `ServerTestAppExt::connect_client` / `exchange_with_client` / `disconnect_client`: **백엔드 플러그인 없이** 두 `App`을 한 프로세스에서 메시지 큐 복사로 연결. "Simulate connection between two apps … No messaging library plugin required." → 우리도 같은 방식(메모리 전송)으로 서버+클라이언트 2를 한 테스트에.

### 의존성·라이선스
- MIT/Apache-2.0, Bevy 필수, `no_std` 지원, I/O 없음. 테스트 커버리지 높음을 강조.

### 함정 [확인]
- 리슨 서버(같은 월드에 서버+클라이언트)는 복제 루프 → 상태 분리 필요.
- Mutable 컴포넌트 재삽입이 클라이언트에선 mutation으로 처리 → 트리거 의미가 달라짐.
- 클라이언트에서 온 `Box<dyn PartialReflect>`는 "무엇이든 될 수 있다" → 반드시 검증.
- 클라이언트 역직렬화 오류는 error, 서버는 debug(로그 폭주 방지).

---

## 3. renet / renet2

출처
- renet: https://github.com/lucaspoffo/renet , https://docs.rs/crate/renet/latest , https://docs.rs/renet/2.0.1/renet/struct.RenetClient.html , https://docs.rs/renet/2.0.1/renet/enum.SendType.html
- renetcode: https://docs.rs/crate/renetcode/latest , renet_netcode: https://docs.rs/crate/renet_netcode/latest
- renet2: https://github.com/UkoeHB/renet2 , https://docs.rs/crate/renet2_netcode/latest

### renet 2.0.1 (2026-10-30) [확인]
- 코어 `renet`은 **소켓이 없다**: `RenetClient::process_packet(&[u8])`, `get_packets_to_send() -> Vec<Vec<u8>>`, `update(dt)`(매 틱), `send_message(ch, bytes)`, `receive_message(ch)`. 서버도 동일(클라이언트 ID별). → **우리가 원하는 어떤 전송(메모리 큐, UDP, 조건기)에도 그대로 끼울 수 있다.**
- 의존성: `bytes`, `log`, `octets` 3개뿐. tokio·async 없음.
- 채널: 단방향, 메시지 기반. `SendType::Unreliable`, `ReliableOrdered { resend_time }`, `ReliableUnordered { resend_time }`. 채널별 `max_memory_usage_bytes`. `DefaultChannel` = 비신뢰·신뢰순서·신뢰비순서 3개.
- 조각화·재조립, `NetworkInfo`(RTT, 손실률, 송수신 B/s), `can_send_message`(채널 메모리 여유 확인).
- [일반 지식] 패킷 크기 상한 약 1200B(슬라이스 단위로 큰 메시지 분할), `ConnectionConfig::available_bytes_per_tick`로 틱당 송신 예산. 
- 보안·연결: `renetcode`(netcode 1.02: connect token, 암호화·서명 패킷(`chacha20poly1305`), 재전송·증폭 공격 방어) + `renet_netcode`(UDP 전송 + 통합). 예제는 `ServerAuthentication::Unsecure`.
- 도구: `renet_visualizer`(egui 그래프). 링크 조건기·메모리 전송은 **없음**.
- 성숙도: ★963, Bevy 생태계 표준 백엔드 중 하나, 2.0 출시로 안정 API.

### renet2 1.0.1 (2026-11-15) [확인]
- renet 포크. 차이: 내장 전송(UDP, **인메모리**, WebTransport, WebSocket), 여러 전송 동시 서버, 전송이 이미 암호화/신뢰면 netcode 암호화/신뢰 생략 가능, ack 프로토콜 개편(대역폭 절감), netcode 보안 권고 2건 수정, `renet2_setup`.
- `renet2_netcode` 의존성: 필수 `renet2`,`renetcode2`,`bytes`,`hmac-sha256`,`log`,`octets`,`url`; 선택 tokio·wtransport·quinn·rustls·tungstenite 등(WT/WS 기능).
- 규모가 작은 1인 유지(★64)지만 활발. 브라우저(WASM) 지원이 필요하면 유리.

---

## 4. naia (간략)

출처: https://github.com/naia-lib/naia
- [확인] `Protocol`(컴포넌트·메시지·채널의 공유 레지스트리, 핸드셰이크 때 해시 불일치면 거부), `#[derive(Replicate)]`, 변경된 **필드 단위** diff 전송, rooms(굵은 범위) + `user_scope_mut`(세밀한 범위), `TickBuffered` 채널(클라이언트 입력을 서버의 해당 틱에 전달), 엔티티 권한 위임(`Delegated`).
- 예측·보간은 개발자 몫(PREDICTION.md 가이드). 전송: 네이티브 UDP, WebRTC(브라우저). MIT/Apache.
- [일반 지식] `Property<T>` 래퍼로 필드 변경을 비트마스크에 기록 → 필드 단위 델타. 자체 링크 조건기 설정(`LinkConditionerConfig`) 보유. `CommandHistory`로 예측 입력 기록.
- 교훈: **TickBuffered 입력 채널** 개념과 **프로토콜 해시 핸드셰이크**는 그대로 가져올 만하다. 필드 단위 diff는 우리 Reflect `Value` 트리로 쉽게 흉내 가능하나 1차 마일스톤엔 과함.

---

## 5. GGRS + matchbox (롤백 넷코드, 간략)

출처: https://github.com/gschup/ggrs , https://docs.rs/ggrs/latest/ggrs/ , https://github.com/johanhelsing/matchbox
- [확인] GGPO 재구현(0.13.0). 콜백 대신 요청 목록 반환: `SaveGameState`, `LoadGameState`, `AdvanceFrame` — 순서대로 처리 필수. `GameStateCell`에 저장. `SessionBuilder::with_input_delay(2)`, `add_player(Local/Remote)`. **`SyncTestSession`: 네트워크 없이 매 프레임 되감기·재시뮬레이션해 결정성 검증**. `DesyncDetection`(피어 간 체크섬 비교). `NonBlockingSocket` 트레이트(기본 UDP, matchbox WebRTC).
- [일반 지식] 입력만 주고받음(고정 크기 POD 입력), 최대 예측 창(기본 8프레임) 넘으면 멈춤, 상대보다 앞서면 프레임을 쉬어 시간 맞춤(`frames_ahead`).
- matchbox [확인]: WebRTC P2P 소켓 + 시그널링 서버, 신뢰/비신뢰 채널, 네이티브·WASM. 풀메시 P2P → **전용 서버 구조와 맞지 않음**.
- 우리에게: 아키텍처로는 채택하지 않음(전용 서버 권한 모델). 하지만 **SyncTest 아이디어(매 틱 N틱 되감기 후 재시뮬레이션해 해시 비교)와 체크섬 비교로 desync 탐지**는 그대로 가져온다 — 이미 M7에 골든 해시 테스트가 있으므로 확장이 쉬움.

---

## 6. 전송 선택지

| 선택 | 신뢰/비신뢰 | 조각화 | 보안 | 의존성 | 브라우저 | 메모 |
|---|---|---|---|---|---|---|
| 원시 UDP (`std::net::UdpSocket`, 논블로킹) | 직접 구현(또는 renet) | 직접 | 없음 (netcode로 보완) | 0 | 불가 | 고정 틱 루프에서 `recv_from` 폴링으로 충분 |
| renet + renet_netcode | 3종 채널 | 있음 | netcode 1.02 | 매우 가벼움(bytes/log/octets/chacha20poly1305) | 불가(renet2는 가능) | 동기 API, 엔진 루프와 궁합 좋음 |
| quinn 0.11 (QUIC) | 스트림=신뢰, datagram=비신뢰 | 스트림만, datagram은 "단일 QUIC 패킷에 맞아야" | TLS1.3 내장 | **tokio 필수** + rustls | 불가 | 큰 의존성, async 런타임을 엔진에 들여야 함 |
| WebTransport (wtransport / aeronet_webtransport) | QUIC 위 | 위와 같음 | TLS | tokio | **가능** | 브라우저 클라이언트가 목표일 때만 |
| aeronet | 전송 계층(조각화·신뢰·순서) + 여러 I/O | 있음 | I/O별 | Bevy 필수 | 가능 | 조건기 없음 — OS 도구(clumsy/netem) 권장 [확인] |

출처: https://docs.rs/quinn/latest/quinn/struct.Connection.html (quinn 0.11.12, tokio 필수 의존성, datagram 조각화 없음), https://github.com/aecsocket/aeronet

---

## 7. 우리 엔진을 위한 권고

### (a) 전송: 무엇에 의존하고 무엇을 직접 쓸 것인가

**권고: `renet`(코어) + `renetcode`에 의존, 전송·조건기·복제·예측은 직접 쓴다.**

- `renet` 코어는 소켓이 없는 순수 상태 기계(바이트 in/out)이고 의존성 3개, async 없음, MIT/Apache, 2.0 안정판. 신뢰 채널·ack·재전송·조각화·RTT/손실 통계라는 "검증된 지루한 부분"을 사 온다. 직접 쓰면 1~2주 + 미묘한 버그(순환 시퀀스, ack 비트필드, 조각 재조립) 위험.
- `renetcode`(netcode 1.02)는 connect token·암호화를 제공 → 로컬 2인 테스트 단계에선 Unsecure로 시작, 나중에 켬. UDP 소켓은 `engine_platform`에 얇게 직접 작성(정책: `std::net`도 플랫폼 크레이트에 두는 게 일관적). `renet_netcode`를 써도 되지만 `std::net` 직접 사용 위치가 그 크레이트 안이라 정책상 문제 없음 — 둘 다 가능, **직접 래퍼 쪽이 메모리 전송·조건기와 같은 인터페이스로 묶기 쉬워 권장**.
- **quinn/WebTransport는 지금 쓰지 않는다**: tokio 런타임을 엔진에 들여야 하고, 우리 목표(데스크톱 2인 + 전용 서버)에 이득이 없다. 브라우저가 목표가 되면 renet2(WT/WS) 또는 aeronet로 전송만 교체 — 전송을 트레이트 뒤에 두면 비용이 작다.
- lightyear/replicon은 **Bevy 필수**라 의존 불가. 설계를 베낀다.
- 대안(의존성 0): renet을 안 쓰고 직접 작성. 기능 우선 원칙상 비추천. 다만 학습 단계라면 "ack 비트필드 + 비신뢰 스냅샷"만 직접 써 보고 신뢰 채널은 renet을 쓰는 혼합도 가능.

### (b) 최소 설계 스케치 (새 크레이트 `engine_net`, 필요하면 `engine_net_transport` 분리)

#### 1. 전송 추상 + 링크 조건기
```rust
/// 바이트 데이터그램 송수신 (UDP·메모리 공통)
pub trait Transport {
    fn send(&mut self, to: PeerAddr, bytes: &[u8]);
    fn recv(&mut self, now: Instant) -> Option<(PeerAddr, Vec<u8>)>;
}
pub struct MemoryTransport { /* Rc<RefCell<VecDeque>> 또는 공유 허브: 테스트용, 결정적 */ }
pub struct UdpTransport { /* engine_platform: 논블로킹 UdpSocket */ }
pub struct Conditioned<T> { inner: T, cfg: LinkConditionerConfig, rng: 엔진시드Rng, queue: BinaryHeap<(도착시각, 패킷)> }
pub struct LinkConditionerConfig { latency: Duration, jitter: Duration, good_loss: f32, bad_loss: f32, good_to_bad: f32, bad_to_good: f32, duplicate: f32 }
```
- lightyear처럼 **수신 측 지연 큐 + Gilbert–Elliott 손실**. 시간은 실제 시계가 아니라 **시뮬레이션 시간(틱)** 을 써야 헤드리스 테스트가 결정적(시드 고정 RNG).
- renet은 그 위에: 매 틱 `transport.recv` → `client.process_packet` → `client.update(dt)` → 게임 → `get_packets_to_send` → `transport.send`.
- 원격 제어 명령: `net.conditioner {"latency_ms":100,"loss":0.05}`, `net.stats`(RTT·손실·B/s·되감기 횟수) — MCP로 바로 조작 가능하게.

#### 2. 연결·프로토콜 핸드셰이크
- 접속 시 **프로토콜 해시**(등록된 복제 컴포넌트·메시지 이름+순서+스키마 해시) 교환 → 불일치면 거부 (naia·replicon). 우리 `.engine/schema.json`의 해시를 그대로 쓰면 됨.
- 서버는 클라이언트를 엔티티로 표현(`ConnectedClient { id, rtt, last_acked_tick, input_buffer }`) — replicon 방식, 인스펙터·MCP에서 바로 보임.

#### 3. NetId 매핑
- 서버: `NetId(u32)` — 복제 대상 엔티티에 `Replicated` 표시 시 단조 증가 발급(재사용 안 함 → 오래된 패킷 혼동 방지). 엔티티 ID를 직접 보내지 않는다(세대·재사용 문제).
- 클라이언트: `NetEntityMap: HashMap<NetId, Entity>` + 역방향. 복제된 엔티티엔 `Remote { net_id }`.
- 컴포넌트 안 `Entity` 필드: Reflect 직렬화 시 `Entity` 값을 NetId로 변환/역변환하는 훅(replicon `#[entities]`, lightyear `MapEntities` 대응). 우리 Reflect의 `Value`에 엔티티 타입 표지가 있으면 자동 처리 가능.
- 대상 엔티티가 아직 없으면 그 업데이트를 보류(replicon 규칙).

#### 4. 서버 권한 복제 (replicon 모델 축소판)
- 등록: `app.replicate::<Transform>()`(이미 `register_component`된 Reflect 타입만). 직렬화는 Reflect `Value` → **컴팩트 바이너리**(새로 필요: RON은 너무 큼. 간단한 varint 기반 `Value` 인코더 직접 작성 — postcard 형식 흉내, 의존성 0). 등록 순서 = 와이어 ID.
- 채널 2개 (replicon 그대로):
  - **Updates (신뢰·순서)**: 스폰(NetId + 전체 컴포넌트), 디스폰, 컴포넌트 삽입/제거, 그리고 **신뢰 이벤트**.
  - **Mutations (비신뢰)**: 매 틱(또는 N틱마다) `{server_tick, min_update_tick, [(NetId, [(comp_id, bytes)])]}`. 클라이언트별 "마지막 ack된 틱 이후 바뀐 값" 전송, ack는 클라이언트가 틱 번호로 회신.
- 변경 감지: 우리 ECS에 change tick이 없다면 1차는 **클라이언트별 마지막 ack된 값과 바이트 비교**(Reflect 직렬화 결과 해시/바이트 비교 — 2인·소수 엔티티라 비용 무시 가능). 나중에 ECS change tick 도입.
- 수신 측: 엔티티별 마지막 적용 틱보다 오래된 mutation은 버림, `min_update_tick`의 Updates가 오기 전엔 버퍼링.
- 델타 압축(이전 값 대비 XOR/필드 diff), 우선순위·대역폭 예산, 관심 관리는 **1차 제외**(2인·작은 맵). 단 API 자리만: `NetVisibility` 컴포넌트(기본 전원).

#### 5. 신뢰 이벤트 (게임 메시지)
- `app.add_server_event::<Hit>()`, `add_client_event::<Chat>()` — Reflect 타입, Updates 채널 사용. 엔티티 필드는 NetId 매핑.
- 서버 이벤트는 **틱 태그**를 달고, 참조하는 엔티티의 스폰이 적용된 뒤에 배달(replicon "독립성" 규칙).
- 클라이언트 → 서버 데이터는 **모두 검증**(replicon 경고).

#### 6. 입력 전송 (TickBuffered)
- 클라이언트는 틱 T에 `PlayerInput { move: (i8,i8), aim: (i8,i8), fire: bool }`(고정 크기)를 만들고 **최근 K=8틱 입력을 매 패킷에 중복 전송**(비신뢰 채널). 서버는 클라이언트별 `BTreeMap<Tick, Input>` 버퍼, 틱 T 처리 시 T 입력 사용; 없으면 마지막 입력 반복 + 통계에 "입력 누락" 기록.
- 서버는 각 클라이언트에 "입력 버퍼 여유(틱)"를 회신 → 클라이언트 시계 조정에 사용(Overwatch 방식).
- 입력은 기존 **저널 형식에 그대로 기록** → 서버 저널만으로 전체 경기 재생 가능(우리 엔진의 강점).

#### 7. 틱·시계 동기
- 서버 틱 = 권위. 핑 메시지(클라 시각, 서버 틱) → 평활 RTT(이상치 제거).
- 클라이언트 목표: `client_tick ≈ server_tick_estimate + ceil((RTT/2 + jitter_margin)/dt) + input_delay`. 차이가 작으면 고정 틱 길이를 ±(예: 2~5%) 늘이고 줄여 수렴(time dilation), 크면(예: >4틱) 즉시 점프(resync) 후 입력·예측 기록 재색인(lightyear `LocalTimelineShift`).
- `engine_time`에 "고정 틱 배속" 훅이 이미 있으므로(배속 기능) 재활용.
- 입력 지연 기본 0~1틱, 설정 가능.

#### 8. 클라이언트 예측 (월드 전체 롤백 + 재시뮬레이션)
- replicon 문서의 "월드 전체 예측, 물리에 적합" 방식 + 우리 기존 부품:
  - 매 예측 틱마다 `capture_state`(예측 대상 엔티티만 필터) + `PhysicsWorld::save_state` + 입력을 링버퍼(최대 ~32틱)에 저장.
  - 서버 Mutations(틱 S)가 오면, 예측 대상(로컬 플레이어, 로컬이 쏜 총알)의 서버 값과 `history[S]` 값을 비교(`Value` 동치 또는 위치 허용 오차 ε — f64 결정적이라도 서버는 다른 플레이어 입력을 알기 때문에 다를 수 있음).
  - 다르면: `restore_state(history[S])` → 서버 값 덮어쓰기 → S+1..현재까지 저장된 입력으로 `FixedUpdate` 재실행(물리 포함) → 기록 갱신. 같으면 아무것도 안 함.
  - **되감기 중 부수효과 억제**: 재시뮬레이션 플래그(`Res<Resimulating>`)로 소리·파티클·로그(INFO 이상) 건너뜀. 테스트에서 lightyear식 "항상 되감기" 모드로 안전성 검증.
  - 시각 보정: 되감기 후 렌더 위치 오차를 100~200ms에 걸쳐 감쇠(`VisualOffset` 컴포넌트, 시뮬레이션 상태와 분리).
- **무엇을 예측하나**: 로컬 플레이어 Transform/Velocity, 로컬이 쏜 총알. 적·다른 플레이어는 예측하지 않고 보간(1차). 적이 예측된 플레이어와 부딪히는 판정은 **서버 권한**(클라이언트는 결과 이벤트만 받음).
- **총알 스폰 예측**: 클라이언트가 틱 T에 발사 → 로컬 총알 생성, `PredictedSpawn { owner, tick, seq }`. 서버가 같은 입력으로 총알 생성 시 같은 키를 복제 컴포넌트로 실어 보냄 → 클라이언트가 짝지어 로컬 엔티티를 NetId에 매핑(replicon `Signature`, lightyear prespawn 해시). 일정 틱(예: RTT+10틱) 안에 짝이 없으면 삭제(lightyear가 "아직 처리 안 함"이라 밝힌 구멍을 처음부터 막기).
- 서버 디스폰된 예측 엔티티: 1차는 "서버 디스폰 대기"(B안) + 시각적으로 숨김.

#### 9. 원격 엔티티 보간
- 스냅샷 버퍼(`InterpBuffer<Transform>`: (server_tick, 값) 최근 몇 개). 렌더 시점 = `server_tick_estimate - interp_delay`(기본 2~3 스냅샷 간격 ≈ 50~100ms), 두 샘플 사이 선형 보간. 샘플이 모자라면 마지막 값 유지(외삽 1차 제외).
- 보간은 시뮬레이션 상태를 건드리지 않고 렌더 전용 값에(`GlobalTransform` 계산 전 단계) — lightyear의 "렌더 Transform이 다음 고정 틱에 섞이면 안 된다" 함정 회피.
- 서버는 클라이언트의 `interp_delay`를 알고 있으므로 나중에 지연 보상(lag compensation) 확장 가능 — 1차 제외.

#### 10. 단일 프로세스 헤드리스 테스트 (서버 + 클라이언트 2)
```rust
#[test]
fn two_clients_see_each_other_with_loss() {
    let mut net = TestNet::new(seed);                     // MemoryTransport 허브 + 조건기
    let mut server = TestApp::server(&mut net);           // 헤드리스 App (engine_test 확장)
    let mut a = TestApp::client(&mut net, LinkConditionerConfig::poor());
    let mut b = TestApp::client(&mut net, LinkConditionerConfig::good());
    net.connect_all();                                    // 핸드셰이크 완료까지 스텝
    a.hold(KeyCode::D);
    net.step_all(120);                                    // 고정 순서: server → a → b, 한 틱씩
    assert_near!(b.get_remote::<Transform>("PlayerA"), server.get::<Transform>("PlayerA"), eps);
    assert!(a.net_stats().rollbacks < 10);
}
```
- replicon `ServerTestAppExt`처럼 **세 App을 한 스레드에서 번갈아 한 틱씩**, 시간은 가짜 시계(틱 기반) → 같은 시드면 비트 단위 재현. 실패 시 각 App 저널 덤프.
- 필수 테스트 묶음: (1) 연결·프로토콜 해시 불일치 거부, (2) 스폰/디스폰/삽입/제거 순서(손실 30%에서도), (3) 엔티티 참조 필드 매핑, (4) 입력 중복으로 손실 20%에서 서버가 모든 틱 입력 수신, (5) 예측: 손실·지연 하에서 로컬 플레이어 최종 위치 = 서버 위치, (6) **SyncTest**(GGRS): 단일 App에서 매 틱 N틱 되감기 후 재시뮬레이션해 해시 일치 — 되감기 안전성, (7) 총알 예측 스폰 짝짓기·타임아웃, (8) 기존 swarm 의도적 버그(같은 프레임 두 발 → 이중 처치)가 네트워크에서도 재현/수정되는지.
- MCP 도구: `net_stats`, `net_conditioner`, `net_entities`(NetId ↔ Entity), `net_history {"entity":"Player"}`(예측 기록 vs 확정 값) — AI 조사용.

### 무엇을 베끼고 무엇을 건너뛸까 (1차 마일스톤)

**베낀다**
- replicon: 채널 2개 분리(구조=신뢰순서, 값=비신뢰 + "마지막 ack 이후 최신 값"), mutation의 `min_update_tick` 버퍼링, 최종 일관성 규칙, 클라이언트 = 엔티티, 프로토콜 해시 인증, 앱 2개를 큐 복사로 잇는 테스트 방식, "월드 전체 예측" 권고, Signature식 스폰 짝짓기.
- lightyear: 입력 틱 버퍼 + 중복 전송, RTT 기반 클라이언트 리드 + 가감속/점프 시계 동기와 이동 시 기록 재색인, 예측 기록 vs 확정 값 비교로 되감기 판정, `RollbackPolicy::Always` 스트레스 모드, `max_rollback_ticks`, 시각 보정 분리, Gilbert–Elliott 조건기(수신 측), 공유 시뮬레이션 코드 원칙.
- GGRS: SyncTest(결정성·되감기 안전성 자동 검증), 체크섬 비교로 desync 탐지(서버가 주기적으로 상태 해시 전송 → 클라이언트 비교, 불일치 로그·저널).
- naia: TickBuffered 입력 개념.

**건너뛴다 (나중에)**
- 관심 관리·rooms, 우선순위 누적·대역폭 상한, 델타 압축/필드 단위 diff, 지연 보상(lag compensation), 리슨 서버·P2P·호스트 마이그레이션, 권한 위임, WebTransport/WebSocket/브라우저, Steam, netcode 보안 토큰 발급 백엔드(로컬은 Unsecure), 결정적 lockstep 모드, 원격 엔티티 예측·외삽, 재접속 상태 복구.

### 위험·주의
- **f64 결정성은 같은 바이너리·같은 플랫폼에서만** 보장된다고 가정할 것(서로 다른 CPU/컴파일러 플래그·FMA 차이). 서버 권한 + 상태 비교 + 허용 오차 방식이면 결정성이 깨져도 수렴만 늦어지므로 안전. lockstep을 택하지 않는 이유이기도 함.
- `restore_state`는 "저장 뒤 지워진 엔티티를 같은 ID로 되살릴 수 없음"(`lost`) → 예측 대상 엔티티는 되감기 창 동안 실제로 despawn하지 말고 비활성 표시(lightyear 디스폰 A안의 변형).
- 되감기 비용: 2인 게임에서 최대 ~20틱 재시뮬레이션 × 물리. 예측 대상만 `capture`하도록 필터, 물리는 예측 대상 섬만 — 1차는 전체 재실행으로 시작하고 `profile_scope!`로 측정.
- 매 프레임 경로 INFO 로그 금지 규칙 → 되감기·패킷 손실 로그는 DEBUG/TRACE, 집계는 `net.stats`.
- `std::net` 사용 위치를 `engine_platform`에 두도록 `cargo xtask policy` 갱신 필요.

### 참고 (일반 이론, 설계 근거)
- Glenn Fiedler, Gaffer on Games — Networked Physics / Snapshot Interpolation / Reliability and Flow Control: https://gafferongames.com/
- Overwatch Gameplay Architecture and Netcode (GDC 2017) — 입력 버퍼 기반 시계 조정, 입력 중복: https://www.gdcvault.com/play/1024001/
- Gabriel Gambetta, Fast-Paced Multiplayer: https://www.gabrielgambetta.com/client-server-game-architecture.html
