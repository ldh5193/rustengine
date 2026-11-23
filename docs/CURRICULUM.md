# Rust 게임 엔진 학습 커리큘럼

> 목표: "엔진을 왜 그렇게 만드는가"를 설명할 수 있는 상태에서 직접 엔진을 설계한다.
> 원칙: **읽기 → 직접 만들기 → 언리얼과 비교하기**. 모든 모듈은 작은 실습 산출물로 끝난다.

---

## 전체 지도

```
            [Track A: Rust]                     [Track B: 그래픽스]
   A1 언어 기초 ─ A2 소유권 심화 ─ A3 고급        B1 수학 ─ B2 소프트웨어 렌더러 ─ B3 GPU/wgpu ─ B4 셰이더 심화 ─ B5 실시간 렌더링
                       │                                                  │
                       └──────────────┬───────────────────────────────────┘
                                      ▼
                          [Track C: 엔진 아키텍처]
              C1 큰 그림 ─ C2 게임 루프 ─ C3 메모리/리소스 ─ C4 ECS ─ C5 동시성 ─ C6 툴링
                                      ▼
                          [Track D: Rust로 엔진 설계]
                    D1 Rust식 엔진 설계 ─ D2 기존 엔진 분석 ─ D3 부가 시스템
                                      ▼
                            [Capstone: 엔진 설계 문서 & v0.1]
```

- Track A와 B는 **병행**한다 (예: 평일 Rust, 주말 그래픽스). B2부터 Rust로 실습하므로 A1이 먼저 시작돼야 한다.
- 기간은 퇴근 후 주 8~10시간 기준의 대략적인 추정치다.

| 단계 | 내용 | 예상 기간 |
|---|---|---|
| 0 | 환경 준비 | 1일 |
| A1–A3 | Rust | 8–10주 (B와 병행) |
| B1–B5 | 그래픽스 | 14–18주 |
| C1–C6 | 엔진 아키텍처 | 8–10주 |
| D1–D3 | Rust 엔진 설계 | 6–8주 |
| Capstone | 설계 문서 + 최소 엔진 | 이후 계속 |

---

## 0. 환경 준비

- [ ] `rustup` 설치 (Windows: MSVC 툴체인, Visual Studio Build Tools 필요)
- [ ] VS Code + `rust-analyzer`, 또는 RustRover
- [ ] `cargo new`, `cargo run`, `cargo test`, `cargo clippy`, `cargo fmt` 사용해보기
- [ ] GPU 디버거: **RenderDoc** 설치 (B3부터 필수), 프로파일러: **Tracy** 또는 `puffin`
- [ ] 이 저장소에 `learning/` 폴더를 만들고 모듈별 실습을 `learning/<모듈명>/`에 쌓기

---

## Track A — Rust 언어와 철학

### A1. 언어 기초 (3–4주)

**목표**: Rust 코드를 읽고 쓰는 데 막힘이 없는 상태.

- 핵심 개념
  - 변수와 불변성 기본값, 섀도잉
  - `struct`, `enum`, `match`, 패턴 매칭 — *enum이 데이터를 담는 대수적 타입*이라는 점 (C++ enum과 다름)
  - `Option<T>` / `Result<T, E>` 와 `?` 연산자 — null과 예외가 없는 이유
  - 모듈, 크레이트, `cargo`, 가시성(`pub`)
  - 트레이트와 제네릭, `impl Trait`
  - 컬렉션: `Vec`, `HashMap`, `String` vs `&str`
  - 이터레이터와 클로저
- 자료
  - *The Rust Programming Language* (공식 "The Book") 1–13장
  - *Rustlings* (작은 문제 풀이)
  - *Rust by Example* (참고용)
- 실습
  - [ ] Rustlings 완주
  - [ ] 텍스트 기반 미니 게임 (예: 턴제 전투) — enum으로 상태/명령 표현
- 언리얼 비교 포인트
  - `TOptional` ↔ `Option`, `UENUM` ↔ 데이터 없는 enum, `TVariant` ↔ 데이터를 가진 enum

### A2. 소유권·빌림·수명 심화 (3주)

**목표**: 컴파일러가 왜 거부하는지 설명할 수 있고, 그 설계 의도를 이해한다.

- 핵심 개념
  - 소유권 이동(move), `Copy` vs `Clone`, `Drop` (= RAII)
  - 빌림 규칙: *공유 참조 여러 개 XOR 가변 참조 하나* — 이것이 데이터 레이스를 컴파일 타임에 막는 원리
  - 수명(lifetime) 표기와 수명 생략 규칙
  - 스마트 포인터: `Box`, `Rc`, `Arc`, `Weak`
  - 내부 가변성: `Cell`, `RefCell`, `Mutex`, `RwLock` — 빌림 검사를 런타임으로 미루는 대가
  - 트레이트 객체(`dyn Trait`)와 vtable, 정적 디스패치 vs 동적 디스패치
- 자료
  - The Book 4, 10, 15, 16, 17장 재독
  - *Programming Rust* (O'Reilly) 4–5장 — 메모리 그림이 탁월함
  - 블로그: "Common Rust Lifetime Misconceptions" (pretzelhammer)
- 실습
  - [ ] 연결 리스트 / 트리를 직접 구현하며 소유권 벽에 부딪혀 보기 (*Learning Rust With Entirely Too Many Linked Lists*)
  - [ ] 부모-자식 관계가 있는 씬 트리를 `Rc<RefCell<>>`로 만들고, 왜 불편한지 기록 → C4/D1에서 다시 다룸
- 언리얼 비교 포인트
  - UObject GC + `UPROPERTY` 참조 추적 vs 컴파일 타임 소유권
  - `TSharedPtr`/`TWeakPtr` ↔ `Rc`/`Weak`, `TUniquePtr` ↔ `Box`
  - 언리얼에서 dangling 포인터가 생기는 상황을 떠올리고, Rust가 그걸 어떻게 막는지 비교

### A3. 고급 Rust (2–3주)

- 핵심 개념
  - `Send` / `Sync` 와 스레드 안전성의 타입화
  - 제네릭 심화: 연관 타입, 트레이트 바운드, `where` 절, PhantomData
  - 매크로: `macro_rules!`, derive 매크로 (언리얼 리플렉션/UHT와 비교)
  - `unsafe`의 의미 — "안전하지 않은 코드"가 아니라 "컴파일러 대신 내가 불변식을 보장하는 코드"
  - FFI 기초 (C 라이브러리 연동)
  - 메모리 레이아웃: `#[repr(C)]`, 정렬, 패딩 — GPU 버퍼 전송에 필수
  - 성능: 제로 코스트 추상화, 인라이닝, `cargo bench`, 할당 줄이기
- 자료
  - *Rust for Rustaceans* (Jon Gjengset)
  - *The Rustonomicon* (unsafe 파트, 필요할 때 발췌)
  - Jon Gjengset의 "Crust of Rust" 영상 시리즈
- 실습
  - [ ] `rayon`으로 병렬 처리 예제 + 직접 스레드 풀 구현
  - [ ] 간단한 derive 매크로로 struct 필드 목록을 출력하는 "미니 리플렉션"

---

## Track B — 그래픽스

### B1. 그래픽스를 위한 수학 (3주)

**목표**: 변환 행렬 하나를 손으로 만들고, 그것이 정점을 어디로 보내는지 설명할 수 있다.

- 핵심 개념
  - 벡터: 덧셈, 스칼라 곱, **내적**(투영·각도·조명), **외적**(법선·좌우 판정)
  - 행렬: 선형 변환으로서의 행렬, 곱셈 순서, 전치, 역행렬
  - 동차 좌표(w)와 이동 변환이 4×4가 되는 이유
  - 좌표계 사슬: Local → World → View → Clip → NDC → Screen
  - 투영: 원근 투영 행렬 유도, 원근 나눗셈, 깊이의 비선형성
  - 회전: 오일러각, 짐벌락, **쿼터니언**
  - 왼손/오른손 좌표계, 행 우선/열 우선 (언리얼은 왼손·Z-up, wgpu/glam 관례와 비교)
- 자료
  - 3Blue1Brown *Essence of Linear Algebra* (영상, 직관용 — 먼저 볼 것)
  - *3D Math Primer for Graphics and Game Development* (gamemath.com 무료 공개)
  - `glam` 크레이트 문서와 소스
- 실습
  - [ ] 직접 `Vec3`, `Mat4`, `Quat` 구현 + 테스트 → 이후에는 `glam`으로 교체
  - [ ] 원근 투영 행렬을 종이로 유도하고 코드와 비교

### B2. 소프트웨어 렌더러 — GPU 없이 그리기 (3–4주)

**목표**: GPU가 하는 일을 CPU에서 직접 해보며 "삼각형이 픽셀이 되는 과정"을 체득한다. **이 커리큘럼에서 가장 중요한 모듈.**

- 핵심 개념
  - 프레임버퍼, 선 그리기(Bresenham)
  - 삼각형 래스터화: 엣지 함수, **무게중심 좌표(barycentric)**
  - Z-버퍼와 깊이 테스트
  - 버텍스 속성 보간, **원근 보정 보간**이 왜 필요한가
  - 백페이스 컬링, 클리핑
  - 텍스처 매핑, 최근접/쌍선형 필터링
  - 간단한 조명(Lambert)
  - "버텍스 셰이더 / 프래그먼트 셰이더"를 함수로 분리해보기
- 자료
  - **tinyrenderer** (ssloy, GitHub) — Rust로 따라 구현
  - *Ray Tracing in One Weekend* (선택, 레이트레이싱 관점 비교)
  - Scratchapixel의 rasterization 문서
- 실습
  - [ ] `minifb` 또는 `pixels` 크레이트로 창 띄우고 픽셀 쓰기
  - [ ] OBJ 모델을 로드해 텍스처 + 조명 + Z-버퍼로 렌더링
  - [ ] 원근 보정 없이/있게 렌더링해서 차이를 스크린샷으로 기록

### B3. GPU와 그래픽스 API — wgpu (4주)

**목표**: CPU→GPU로 데이터가 넘어가 화면에 그려지기까지 각 API 호출이 무엇을 하는지 안다.

- 핵심 개념
  - GPU 아키텍처 기초: SIMT, 워프/웨이브프론트, 왜 분기가 비싼가, 메모리 대역폭
  - 렌더링 파이프라인 단계: Input Assembly → Vertex → Rasterizer → Fragment → Output Merger(블렌딩, 깊이/스텐실)
  - 현대 API의 객체 모델 (wgpu ≈ WebGPU ≈ Vulkan/D3D12/Metal의 공통분모)
    - `Instance`, `Adapter`, `Device`, `Queue`, `Surface`
    - `Buffer`(정점/인덱스/유니폼/스토리지), `Texture`, `TextureView`, `Sampler`
    - `BindGroupLayout` / `BindGroup` — 셰이더 리소스 바인딩
    - `RenderPipeline` — 왜 상태를 미리 굳혀(PSO) 두는가
    - `CommandEncoder` → `RenderPass` → `submit` — 명령 기록과 제출의 분리
  - 드로우 콜이 실제로 하는 일, CPU 오버헤드의 원인
  - 스왑체인, vsync, 프레임 동기화
  - 정점 레이아웃과 `#[repr(C)]` + `bytemuck` (A3과 연결)
- 자료
  - **Learn Wgpu** (sotrh.github.io/learn-wgpu) — 메인 교재
  - LearnOpenGL.com — 개념 설명이 가장 친절함 (코드는 wgpu로 옮겨서)
  - "A trip through the Graphics Pipeline" (Fabian Giesen 블로그 시리즈) — 하드웨어 수준 이해
  - 참고: *Vulkan Tutorial* (vulkan-tutorial.com) — wgpu 아래에서 무슨 일이 일어나는지 궁금할 때
- 실습
  - [ ] Learn Wgpu 초급 전체 (삼각형 → 버퍼 → 텍스처 → 카메라 → 인스턴싱 → 깊이 → 모델 로딩)
  - [ ] RenderDoc으로 프레임 캡처하고 각 드로우 콜의 입력/출력 확인
  - [ ] B2 소프트웨어 렌더러와 같은 장면을 wgpu로 그리고, 각 단계를 1:1로 대응시킨 표 작성
- 언리얼 비교 포인트
  - 언리얼 RHI = 이 API들을 감싸는 추상화 계층. `FRHICommandList` ↔ `CommandEncoder`
  - 머티리얼 에디터의 노드가 결국 셰이더 코드로 컴파일된다는 점

### B4. 셰이더 심화 — 함수 하나가 일으키는 동작 (3주)

**목표**: 셰이더 내장 함수가 수학적으로 무엇이고, 하드웨어에서 어떻게 실행되는지 설명할 수 있다.

- 셰이더 언어: WGSL (wgpu 기본), HLSL과 대응 관계도 함께 정리 (언리얼 `.usf`는 HLSL)
- 함수별 원리 노트를 직접 작성한다. 각 함수마다 **(1) 수학적 정의 (2) 시각적 결과 (3) 하드웨어 동작 (4) 주의점**

| 함수 / 기능 | 꼭 이해할 점 |
|---|---|
| `dot`, `cross`, `normalize`, `length` | 조명·법선 계산의 기초, normalize 내부의 rsqrt |
| `mix`(lerp), `clamp`, `saturate` | 선형 보간, saturate가 GPU에서 사실상 공짜인 이유 |
| `step`, `smoothstep` | 분기 없는 조건 처리, 에르미트 보간 |
| `fract`, `floor`, `mod` | 반복 패턴, 절차적 텍스처 |
| `textureSample` | UV → 텍셀, 필터링(최근접/쌍선형/삼선형/이방성), **밉맵 레벨 선택** |
| `dpdx` / `dpdy` / `fwidth` | **2×2 쿼드 단위 실행**과 편미분, 밉 LOD 계산과의 관계 |
| `textureSampleLevel`, `textureLoad` | 미분 없이 샘플링해야 하는 경우 |
| `discard` | 알파 테스트, Early-Z가 꺼지는 이유 |
| `@builtin(position)`, `@interpolate` | 클립 좌표, 래스터라이저 보간 방식 |
| `if` / 루프 | 다이버전스: 워프 내 스레드가 양쪽 분기를 모두 실행하는 비용 |
| 컴퓨트 셰이더, 워크그룹, 공유 메모리, 배리어 | 그래픽스 외 GPU 연산, 포스트프로세싱/컬링에 활용 |

- 기타 개념: 감마와 sRGB, 선형 공간 조명, 프리멀티플라이드 알파, 정밀도(f16/f32)
- 자료
  - *The Book of Shaders* (thebookofshaders.com) — 프래그먼트 셰이더 감각 기르기
  - Shadertoy — 다른 사람 셰이더 읽기
  - WGSL 명세 (w3.org/TR/WGSL) — 함수 정의 확인용
  - Inigo Quilez 블로그 (iquilezles.org)
- 실습
  - [ ] `docs/shader-notes/` 에 함수별 원리 노트 작성
  - [ ] 밉맵 ON/OFF, 필터링 모드별 비교 장면
  - [ ] `fwidth`를 이용한 안티앨리어싱된 그리드 셰이더
  - [ ] 컴퓨트 셰이더로 파티클 시뮬레이션

### B5. 실시간 렌더링 기법 (4주)

- 핵심 개념
  - 조명 모델: Lambert → Phong/Blinn-Phong → **PBR** (Cook-Torrance, metallic/roughness)
  - 노멀 매핑과 탄젠트 공간
  - 그림자: 섀도우 맵, PCF, Cascaded Shadow Maps
  - Forward vs **Deferred** 렌더링 (G-Buffer), Forward+
  - HDR, 톤 매핑, 블룸, 포스트프로세싱 체인
  - IBL (환경맵 기반 조명)
  - 성능: 프러스텀 컬링, 인스턴싱, 배칭, LOD, 오버드로우
  - **렌더 그래프**: 패스 간 의존성과 리소스 수명 관리 (언리얼 RDG와 비교)
- 자료
  - *Real-Time Rendering* 4th ed. (레퍼런스, 필요한 장 발췌)
  - LearnOpenGL의 Advanced Lighting / PBR 섹션
  - *Physically Based Rendering* (pbr-book.org) — 이론 깊이가 필요할 때
  - Filament 렌더러 문서 (google.github.io/filament) — PBR 구현 가이드로 최고
- 실습
  - [ ] glTF 모델을 PBR + 섀도우 + 톤매핑으로 렌더링
  - [ ] Forward와 Deferred를 둘 다 구현해 트레이드오프 기록

---

## Track C — 게임 엔진 아키텍처

### C1. 엔진의 큰 그림 (2주)

**목표**: 엔진을 계층 다이어그램으로 그리고 각 계층의 책임을 설명한다.

- 핵심 개념
  - 런타임 계층 구조: 플랫폼 계층 → 코어(메모리, 수학, 컨테이너, 로깅) → 리소스 → 저수준 렌더러 / 물리 / 오디오 / 입력 → 씬·게임플레이 기반 → 게임 코드
  - 런타임과 툴(에디터, 에셋 파이프라인)의 분리
  - 서브시스템 초기화/종료 순서
  - 엔진 vs 프레임워크 vs 라이브러리
- 자료
  - **_Game Engine Architecture_ (Jason Gregory)** 1, 2, 5장 — 이 트랙의 주교재
  - Handmade Hero (Casey Muratori) 초반 에피소드 — 플랫폼 계층부터 쌓는 과정
- 실습
  - [ ] 언리얼 엔진의 모듈 구조(Core, CoreUObject, Engine, RenderCore, RHI, Renderer…)를 조사해 계층도로 그리기
  - [ ] 내가 만들 엔진의 1차 계층도 초안 (Capstone에서 갱신)

### C2. 게임 루프와 시간 (1주)

- 핵심 개념
  - 고정 타임스텝 vs 가변 타임스텝, 누산기 패턴, 렌더 보간
  - 업데이트 순서와 단계(언리얼 Tick Group과 비교)
  - 입력 처리 타이밍과 지연
- 자료
  - "Fix Your Timestep!" (Glenn Fiedler)
  - *Game Programming Patterns* (Robert Nystrom, 무료 웹) — Game Loop, Update Method
- 실습
  - [ ] `winit` 이벤트 루프 위에 고정 타임스텝 물리 + 보간 렌더링 구현

### C3. 메모리와 리소스 관리 (2주)

- 핵심 개념
  - 캐시 계층, 캐시 미스 비용, 데이터 지역성
  - 커스텀 할당자: 스택/선형(arena), 풀, 프레임 할당자
  - 리소스 매니저: 핸들 기반 참조, **세대 인덱스(generational index)**, 참조 카운팅
  - 에셋 파이프라인: 원본 포맷 → 쿠킹 → 런타임 포맷, 비동기 로딩, 핫 리로드
  - 직렬화 (`serde`) — 언리얼 `FArchive`/`UPROPERTY` 직렬화와 비교
- 자료
  - *Game Engine Architecture* 6, 7장
  - Mike Acton, "Data-Oriented Design and C++" (CppCon 2014)
  - *Data-Oriented Design* (Richard Fabian, 무료 웹)
- 실습
  - [ ] 세대 인덱스 기반 `Handle<T>` + `Assets<T>` 저장소 구현
  - [ ] 텍스처 파일 변경 시 핫 리로드

### C4. 게임 오브젝트 모델과 ECS (2–3주)

**목표**: 상속 기반 Actor 모델과 ECS의 차이를 데이터 레이아웃 수준에서 설명한다.

- 핵심 개념
  - 상속 계층(언리얼 AActor) → 컴포넌트 조합(UActorComponent) → **ECS**
  - ECS 저장 방식: **Archetype**(Bevy, Unity DOTS) vs **Sparse Set**(EnTT) — 순회와 추가/삭제 비용 트레이드오프
  - 시스템 스케줄링, 쿼리, 리소스(전역 상태), 이벤트
  - 씬 그래프와 트랜스폼 계층을 ECS에서 표현하는 법
  - 왜 ECS가 Rust의 빌림 규칙과 잘 맞는가 (A2 실습과 연결)
- 자료
  - *Game Programming Patterns* — Component, Event Queue
  - Sander Mertens, "Building an ECS" 블로그 시리즈 (flecs 저자)
  - Bevy ECS 소스, `hecs` 소스 (작고 읽기 좋음)
- 실습
  - [ ] 아주 작은 ECS를 직접 구현 (sparse set 또는 archetype 중 택1)
  - [ ] 같은 미니 게임을 OOP 방식과 ECS 방식으로 작성해 비교

### C5. 동시성과 멀티스레딩 (2주)

- 핵심 개념
  - 게임 스레드 / 렌더 스레드 분리 (언리얼 구조와 비교), 프레임 파이프라이닝
  - 잡 시스템, 워크 스틸링, fork-join
  - ECS 시스템 병렬 실행: 읽기/쓰기 접근 집합으로 충돌 판정
  - 락 없는 자료구조 기초, 원자적 연산
- 자료
  - *Game Engine Architecture* 4장 (병렬성)
  - Christian Gyrling, "Parallelizing the Naughty Dog Engine Using Fibers" (GDC 2015)
  - `rayon`, `crossbeam` 문서
- 실습
  - [ ] 렌더 스레드를 분리한 루프 구현 (게임 상태 → 렌더 스냅샷 전달)

### C6. 툴링과 디버깅 (1주)

- 핵심 개념: 로깅/트레이싱(`tracing`), 프로파일링(Tracy/puffin), 디버그 드로우, 인게임 콘솔, 즉시 모드 UI로 에디터 만들기(`egui`), 리플렉션
- 실습
  - [ ] `egui`로 엔티티/컴포넌트 인스펙터 패널

---

## Track D — Rust로 엔진을 설계하기

### D1. Rust식 엔진 설계 (2주)

**목표**: C++ 엔진 설계를 그대로 옮기면 왜 고통스러운지 알고, Rust다운 대안을 고를 수 있다.

- 핵심 주제
  - 순환 참조 객체 그래프 대신 **핸들 + 중앙 저장소**
  - `Rc<RefCell<>>` 남용의 문제와 대안
  - 트레이트 객체 vs 제네릭 vs enum 디스패치 — 엔진 API에서 각각 언제 쓰나
  - 플러그인 아키텍처 (Bevy `Plugin` 패턴)
  - 에러 처리 전략: 엔진 내부 `Result`, 복구 불가 시 `panic`
  - 크레이트 분할로 컴파일 시간 관리 (워크스페이스)
  - 스크립팅/핫 리로드 선택지 (Lua 연동, WASM, 동적 라이브러리)
- 자료
  - **Catherine West, "Using Rust for Game Development"** (RustConf 2018 기조연설 + 블로그 글) — 필수
  - arewegameyet.rs — 생태계 지도
  - Bevy 공식 문서의 아키텍처 설명

### D2. 기존 Rust 엔진 소스 분석 (2–3주)

- 대상과 관점
  - **Bevy**: ECS, 스케줄러, 렌더 그래프, 에셋 시스템, 플러그인
  - **Fyrox**: 전통적인 씬 그래프 + 에디터를 가진 엔진 — Bevy와 철학 비교
  - **macroquad**: 최소한의 즉시 모드 API — 단순함의 기준점
  - **wgpu** 예제와 `winit` 구조
- 실습
  - [ ] 각 엔진에서 "한 프레임이 처리되는 경로"를 추적해 문서화
  - [ ] "가져올 것 / 버릴 것" 표 작성

### D3. 부가 시스템 개관 (2–3주, 필요한 만큼)

| 시스템 | 학습 포인트 | 참고 크레이트 |
|---|---|---|
| 윈도우·입력 | 이벤트 루프, 입력 매핑, 게임패드 | `winit`, `gilrs` |
| 물리 | 충돌 감지(broad/narrow phase), 강체 적분 | `rapier`, `parry` |
| 오디오 | 믹싱, 스트리밍, 3D 사운드 | `kira`, `cpal` |
| 애니메이션 | 키프레임 보간, 스켈레탈 애니메이션, 스키닝 | `gltf` |
| UI | 즉시 모드 vs 유지 모드 UI | `egui` |
| 에셋 포맷 | glTF 구조, 이미지 포맷 | `gltf`, `image` |

---

## Capstone — 내 엔진의 설계와 v0.1

- [ ] **설계 문서** `docs/DESIGN.md`
  - 엔진의 목표와 비목표 (어떤 게임을 위한 엔진인가?)
  - 계층도, 크레이트 구성
  - 오브젝트 모델 (ECS 직접 구현 vs 외부 크레이트 채택)
  - 렌더러 구조 (Forward/Deferred, 렌더 그래프 여부)
  - 스레딩 모델
  - 에셋 파이프라인
  - 각 결정의 **근거와 버린 대안**
- [ ] **v0.1 범위**: 창 + 게임 루프 + ECS + wgpu 렌더러(PBR 기본) + glTF 로딩 + 입력 + 디버그 UI
- [ ] 이 엔진으로 작은 게임 하나 완성하기 — 엔진은 게임을 만들어봐야 부족한 점이 보인다

---

## 학습 방법 가이드

1. **모듈마다 노트를 남긴다** — `docs/notes/<모듈>.md`. "무엇을 배웠나"보다 "**왜** 그렇게 되어 있나"를 쓴다.
2. **언리얼과 비교한다** — 이미 아는 것에 연결하면 기억에 남는다. 모듈마다 "언리얼에서는?" 절을 쓴다.
3. **이해 확인 질문** — 다음 질문에 자료 없이 답할 수 있으면 해당 트랙을 통과한 것으로 본다.
   - 왜 Rust는 가변 참조를 하나만 허용하는가? 그것이 멀티스레드 엔진 설계에 어떤 이점을 주는가?
   - 4×4 행렬의 마지막 행/열은 왜 필요한가? 원근 나눗셈은 어디서 일어나는가?
   - 원근 보정 보간을 하지 않으면 텍스처가 어떻게 깨지는가? 그 이유는?
   - `textureSample`은 밉맵 레벨을 어떻게 결정하는가? 그래서 비균일 분기 안에서 쓰면 왜 문제가 되는가?
   - `discard`를 쓰면 왜 성능이 떨어질 수 있는가?
   - 렌더 파이프라인 상태를 왜 미리 생성(PSO)하는가?
   - Archetype ECS에서 컴포넌트를 추가/제거하면 메모리에서 무슨 일이 일어나는가?
   - 고정 타임스텝에서 렌더 보간이 필요한 이유는?
   - 게임 스레드와 렌더 스레드를 분리하면 무엇을 얻고, 어떤 데이터를 어떻게 넘겨야 하는가?
4. **완벽주의 경계** — 각 모듈은 "다음 모듈을 따라갈 수 있을 정도"면 넘어간다. 깊이는 Capstone에서 필요할 때 다시 판다.

---

## 진행 기록

| 모듈 | 시작 | 완료 | 메모 |
|---|---|---|---|
| 0 환경 준비 | 2026-11-21 | 2026-11-21 | Rust 1.100.0, rust-analyzer, Rustlings. RenderDoc/Tracy는 B3 직전에 설치 |
| A1 | 2026-11-21 | | 계획: docs/notes/A1.md |
| B1 | | | |
