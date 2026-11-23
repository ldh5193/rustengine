# 리플렉션 하나로 라이브코딩과 스크립팅을 묶어라

네 가지 요구는 원칙 세 가지로 한꺼번에 풀립니다. 첫째, **텍스트가 원본**입니다. 둘째, **리플렉션 타입 레지스트리가 모든 계층 사이의 공용 인터페이스(ABI)** 입니다. 셋째, **데이터의 모양(구조체 레이아웃)이 바뀌면 메모리를 패치하지 않고 저장 → 재시작 → 복원으로 처리**합니다. 이 원칙에 따라 네 가지를 이렇게 권고합니다.

(1) 라이브 코딩은 2단 구조로 만듭니다. Dioxus의 `subsecond`로 시스템 함수 본문만 바꾸는 핫패치는 "가속기"로 쓰고, 리플렉션과 RON으로 월드를 저장했다가 재시작 후 복원하는 경로를 "정확성 보장 장치"로 둡니다. 어느 쪽을 쓸지는 명령 하나가 자동으로 고릅니다.
(2) 블루프린트 이벤트 그래프 같은 범용 비주얼 스크립팅은 만들지 않습니다. 머티리얼 에디터·AnimGraph·StateTree 같은 **도메인 전용 그래프**만 만듭니다.
(3) 스크립트 언어로는 **Luau(mlua 크레이트)** 를 씁니다. 다만 "릴리스용 자동 Rust 변환기"는 만들지 않습니다. 대신 스크립트 API를 Rust ECS API와 1:1로 맞춰 두고, **AI 보조 이식과 차등 테스트**로 무거운 시스템만 Rust로 옮깁니다.
(4) 노드 ↔ 텍스트 "언제든 양방향 변환"을 실제 게임 엔진에서 완전히 해낸 사례는 노트 조사 범위에서 **찾지 못했습니다**. 그래서 이 기능은 **그래프로 표현 가능한, 타입이 붙은 제한된 Luau 부분집합**에서만 무손실로 보장하고, 그 밖의 코드는 손실 없이 보존되는 "코드 노드"로 처리하는 연구 단계 기능으로 둡니다. (3)에서 나중에 자동 변환이 가능해질 유일한 경로도 이 같은 "제한된 정적 타입 부분집합"이라서, (3)과 (4)는 결국 같은 투자로 수렴합니다.

참고로 Epic이 UE6에서 블루프린트를 제거한다는 소식은 **업계 언론 한 곳의 보도(Inven Global)와 포럼 스레드**에 기대고 있습니다. 방향을 가늠하는 신호로만 쓰고, 계획의 근거로 삼지는 마세요.

> **출처 표기 읽는 법.** 본문에서 **[단일 출처]** 는 근거가 하나뿐인 주장, **[커뮤니티 주장]** 은 공식 문서가 아니라 포럼이나 위키에서 온 주장, **[미검증]** 은 조사 노트가 직접 확인하지 못한 항목(검색 요약 수준, 배경지식, 오래된 미러 등), **[우리 추론]** 은 출처를 바탕으로 우리가 내린 설계 판단입니다. 날짜는 모두 2026-11-23 기준입니다.

---

## 함수 본문은 패치하고, 데이터 모양이 바뀌면 재시작한다

### UE Live Coding의 실제 동작: "코드는 싸고, 데이터 모양은 위험하다"

UE의 Live Coding(Ctrl+Alt+F11)은 Molecular Matters의 상용 도구 **Live++** 를 엔진에 통합한 기능입니다. 에디터, PIE, 에디터에 붙은 패키지 데스크톱 빌드에서 동작하고 콘솔과 모바일에서는 지원되지 않습니다 ([UE 문서](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)). 동작 순서는 이렇습니다.

1. 바뀐 `.obj` 파일을 **원래 빌드 때와 같은 컴파일러 명령줄로 다시 컴파일**합니다.
2. 그 결과를 실행 중인 프로세스의 기존 심볼에 링크해 패치를 만듭니다.
3. 옛 함수 앞에 **2바이트 짧은 점프 + 새 함수로 가는 상대 점프**를 써 넣어 호출을 새 코드로 돌립니다 ([Live++ 문서](https://liveplusplus.tech/docs/documentation.html)).

제약도 같은 문서에 나옵니다. 전역·정적 변수는 메모리 표현이 이미 바뀌었을 수 있다고 가정하기 때문에 **패치된 코드도 원래 인스턴스를 계속 씁니다**. 지금 콜스택 위에서 실행 중인 함수는 한 번 빠져나갔다가 다시 들어와야 변경이 보입니다. 클래스 멤버 구성이나 vtable이 바뀌면 사전·사후 훅으로 **기존 객체를 직접 옮기는(migrate) 작업**이 필요합니다. LTCG/LTO 오브젝트는 쓸 수 없고, MSVC 링커에 `/FUNCTIONPADMIN`, `/OPT:NOREF` 같은 플래그를 강제합니다 ([Live++ 문서](https://liveplusplus.tech/docs/documentation.html)).

UE는 레이아웃 변경을 **Object Reinstancing**(기존 UObject를 새 클래스 버전으로 다시 만들어 교체하는 기능)으로 처리합니다. 공식 문서도 다음을 인정합니다 ([UE 문서](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)).

- 생성자에서 바꾼 기본값은 이미 존재하는 인스턴스에 반영되지 않는다.
- Reinstancing을 끈 상태에서 구조를 크게 바꾸면 "예측 불가능하게 동작"하고 보통 크래시가 난다.
- 소멸자는 클래스마다 한 버전만 존재할 수 있어서 종료할 때 크래시가 날 수 있다.

헤더나 생성자를 바꿨을 때 "에디터를 닫고 빌드하라"는 익숙한 조언이 여기서 나옵니다.

옛 **Hot Reload**(DLL을 통째로 교체하던 방식)가 미움받은 이유도 같은 지점에 있습니다. 커뮤니티 위키는 Hot Reload가 "자주 블루프린트를 손상시킨다", 대부분의 사용자가 아예 쓰지 말라고 권한다, CDO(클래스 기본 객체)는 재인스턴스되지 않는다고 정리합니다. 손상된 값이나 핀이 담긴 에셋을 **그대로 저장하면 디스크에 영구히 남는다**는 점이 핵심입니다 ([Unreal Community Wiki](https://unrealcommunity.wiki/live-compiling-in-unreal-projects-tp14jcgs)). **[커뮤니티 주장]** Hot Reload를 "레거시"로 부르는 것도 이 위키의 표현이고, Epic이 UE5.x에서 Hot Reload를 공식적으로 폐기했다는 문서는 찾지 못했습니다. 다만 손상 사례 자체는 Epic 지식베이스와 Jira [UE-21049](https://issues.unrealengine.com/issue/UE-21049)로 확인됩니다 ([UE 포럼 KB](https://forums.unrealengine.com/t/265048)). Live Coding으로 바꾼 뒤에도 **블루프린트가 쓰는 네이티브 컴포넌트를 바꾸면** 크래시나 손상이 난다는 보고가 여전히 있습니다 ([UE 포럼](https://forums.unrealengine.com/t/excessive-crashes-and-blueprint-corruption-when-using-live-coding-how-to-fix-that-jet-brains-rider/558177)).

정리하면 UE의 교훈은 **"코드 교체는 싸고 안전하다. 살아 있는 데이터의 모양을 바꾸는 순간 사고가 난다"** 입니다. UHT가 생성하는 리플렉션 코드도 Live Coding으로는 안전하게 다시 만들 수 없습니다. 우리 엔진에서 같은 위험을 가진 것은 `#[derive(Component, Reflect, Serialize)]` 같은 derive 매크로입니다. 이걸 바꾸면 타입 메타데이터가 바뀌므로 단순 패치로 끝나지 않고 레이아웃 이전이 필요합니다. **[우리 추론]**

### Rust 진영의 현실: subsecond가 유일한 실용 후보이고, 아직 실험 단계다

Live++는 Rust를 지원하지 않습니다. 2022년에 Live++ 작성자가 Rust 지원을 시도했지만 세 가지 장벽에 막혔습니다 ([Rust internals](https://internals.rust-lang.org/t/trying-to-make-live-support-rust/16519)).

- rustc가 `/OPT:REF`를 항상 넘기는데, Live++는 이 플래그를 거부한다.
- rustc에는 `/hotpatch`에 해당하는 오브젝트 플래그가 없다.
- Cargo가 오브젝트 파일을 옮겨서 PDB 참조가 끊어진다.

이 스레드는 결론 없이 닫혔고, 현재 Live++ 문서도 C/C++만 다룹니다.

2026년 말 기준으로 가장 현실적인 선택지는 **Dioxus의 `subsecond`(0.7.10)** 입니다 ([docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)). 원리는 Live++와 다릅니다.

- 코드를 `subsecond::call(...)`로 감싸 두면, 호출이 **점프 테이블**(최신 함수 주소 목록)을 거쳐 갑니다.
- 외부 도구가 바뀐 부분만 컴파일하고 실행 중인 프로그램 주소에 맞춰 링크한 다음, 새 점프 테이블을 보냅니다. 프로세스 메모리를 직접 덮어쓰지는 않습니다.
- 낡은 함수가 호출되면 안전한 panic을 일으키고, 가장 가까운 바깥쪽 `call`이 잡아 다시 실행합니다.
- `debug_assertions`가 켜진 빌드에서만 동작하므로 **릴리스 빌드에는 비용이 없습니다**.
- **Windows x86_64/arm64를 지원**합니다.

제약은 다음과 같습니다 ([docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)).

- **`main.rs`가 있는 "tip" 크레이트(최종 실행 파일 크레이트)만 패치되고, 다른 크레이트의 변경은 "조용히 무시"됩니다.**
- tip 크레이트의 thread-local 값은 패치할 때마다 초기값으로 돌아갑니다.
- 구조체 레이아웃이 바뀐 상태에서 새 코드가 옛 인스턴스를 건드리면 크래시가 납니다.
- 공식 표기가 아직 "experimental"입니다.

작성자는 HN에서 M4 Mac 기준 컴파일부터 패치까지 약 130ms라고 밝혔습니다 ([HN](https://news.ycombinator.com/item?id=44369642)). **[단일 출처, Mac 수치]** Windows/MSVC에서 얼마나 걸리는지는 확인하지 못했습니다.

Bevy는 **0.17(2025년 9월)부터 `hotpatching` 기능 플래그**로 subsecond를 통합했고 "모든 시스템을 실행 중에 수정할 수 있다"고 소개했습니다. 한계도 함께 밝혔습니다. 바이너리 크레이트만 되고, Wasm은 안 되고, **시스템 파라미터(시그니처)가 바뀌면 핫리로드되지 않으며**, Rust나 링커 설정에 민감할 수 있습니다 ([Bevy 0.17](https://bevy.org/news/bevy-0-17/)). 내부 구조는 우리가 그대로 참고할 만합니다.

- `System` 트레이트에 `refresh_hotpatch`가 있어 시스템마다 함수 포인터를 최신 점프 테이블로 갱신합니다 ([bevy_ecs](https://docs.rs/bevy_ecs/0.18.1/src/bevy_ecs/system/system.rs.html)).
- 패치가 끝나면 `HotPatched` 메시지를 보내고, 리플렉션 레지스트리를 다시 등록합니다 ([bevy_app 0.19 hotpatch.rs](https://docs.rs/crate/bevy_app/0.19.0/source/src/hotpatch.rs)).

**[미검증]** Bevy 0.20(2026년 10월) 릴리스 노트는 핫패칭을 언급하지 않아서, 그 사이 무엇이 바뀌었는지 확인할 수 없습니다 ([Bevy 0.20](https://bevy.org/news/bevy-0-20/)).

Windows 쪽 마찰도 예상해야 합니다. 커뮤니티 크레이트 `bevy_hotpatching_experiments`는 Windows에서 동작하지 않으면 크레이트를 드라이브 루트 가까이(예: `C:\my_crate`)로 옮기고, 그래도 안 되면 `codegen-units = 1`로 설정한 뒤 `cargo clean`하라고 안내합니다 ([bevy_hotpatching_experiments](https://docs.rs/crate/bevy_hotpatching_experiments/latest)). VS 개발자 명령 프롬프트 밖에서는 링커 오류가 난다는 이슈 보고도 있습니다 ([Dioxus 이슈](https://www.goodfirstissue.org/DioxusLabs/dioxus/issues/4911)). **[미검증, 검색 요약 수준]** 같은 크레이트 문서에 따르면 핫 시스템은 매 프레임 `Local`, `Added`, `Changed` 같은 상태를 잃습니다. 컴포넌트 구조체를 바꾸면 **World 입장에서는 새 타입이 되어 쿼리가 더 이상 매칭되지 않고**, 필드 타입을 바꾸는 것은 "대체로 미정의 동작(UB)"입니다.

옛날식 DLL 교체 방식(`hot-lib-reloader`)은 더 단순하지만 더 위험합니다 ([hot-lib-reloader-rs](https://github.com/rksm/hot-lib-reloader-rs)).

- 제네릭 함수를 쓸 수 없습니다.
- 타입 레이아웃이 달라지면 UB입니다.
- 다시 로드한 뒤에는 TypeId가 바뀌어 직렬화가 어려워집니다.

UE로 치면 Hot Reload에 해당하므로 채택하지 않습니다.

### ECS + 리플렉션 + RON이 UE보다 유리한 이유

UE에서 Reinstancing이 어려운 이유는 상태가 서로를 포인터로 가리키는 UObject들, CDO, 블루프린트 생성 클래스에 흩어져 있기 때문입니다. ECS에서는 **모든 가변 상태가 이미 World 안의 타입별 컬럼에 모여 있고, 엔티티는 포인터가 아니라 정수 ID(`Entity`)로 참조됩니다**. 리플렉션이 있으면 월드 스냅샷은 "아키타입(같은 컴포넌트 조합을 가진 엔티티 묶음)마다, 리플렉션된 컴포넌트마다 필드를 이름으로 직렬화"하는 반복문이면 끝납니다. 재시작 후에는 **필드 이름으로 매칭해 새 레이아웃에 역직렬화**합니다.

- 새로 생긴 필드는 `Default` 값을 받습니다.
- 사라진 필드는 버리고 로그를 남깁니다.
- 이름이 바뀐 필드는 명시적인 마이그레이션 속성으로 처리합니다.

즉 **UE의 Reinstancing을 메모리 포인터 수술이 아니라 데이터 변환으로 하는 것**입니다. **[우리 추론]** subsecond 문서가 레이아웃 변경의 해법으로 "재인스턴싱", 즉 상태를 버리거나 다시 만드는 것을 제시하고 ([docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)), hot-lib-reloader가 "상태는 호스트에 두고 리로드 전후에 직렬화하라"고 권하는 것 ([hot-lib-reloader-rs](https://github.com/rksm/hot-lib-reloader-rs))도 같은 결론입니다. 우리는 RON 에셋 포맷이 이미 있으므로 씬/프리팹 경로를 그대로 재사용할 수 있습니다.

| UE 개념 | 우리 엔진의 대응 |
|---|---|
| Live Coding (Live++ 함수 패치) | 1단: subsecond 점프 테이블로 시스템 본문 핫패치 |
| Object Reinstancing / CDO 재생성 | 2단: 리플렉션 → RON 월드 스냅샷 → 재시작 → 필드 이름 매칭 복원 |
| "헤더 바꿨으면 에디터 닫고 빌드" | 스키마 해시가 바뀌면 자동으로 2단 선택 |
| Hot Reload 후 저장해서 생긴 BP 손상 | "dirty-schema" 세션에서는 에셋 저장 차단 |
| 게임 모듈만 라이브 코딩, 엔진 모듈은 비권장 | tip(게임) 크레이트만 1단, 엔진 크레이트 수정은 2단 |

### 권고: 명령 하나 뒤에 2단 구조, 1단보다 2단을 먼저 만든다

`live.apply` 명령 하나가 빌드한 뒤 다음 세 가지를 비교해 단계를 고릅니다.

- (a) 리플렉션 레지스트리에서 뽑은 **컴포넌트·리소스별 스키마 해시**(필드 이름·타입·순서)
- (b) **시스템 파라미터 시그니처**
- (c) **바뀐 크레이트 목록**

셋이 모두 그대로이고 tip 크레이트 함수 본문만 바뀌었으면 1단(핫패치), 하나라도 바뀌었으면 2단(스냅샷 재시작)입니다. (c)가 특히 중요합니다. subsecond는 다른 크레이트의 변경을 **조용히 무시하므로**, 이 검사가 없으면 "고쳤는데 반영이 안 되는" 혼란이 생깁니다. **[우리 추론]**

나머지 운영 규칙은 다음과 같습니다.

- 1단 패치가 리플렉션 타입을 건드린 세션은 "dirty-schema"로 표시하고, 2단 재시작으로 검증될 때까지 **에셋 저장을 막습니다**. UE Hot Reload의 블루프린트 손상을 그대로 피하는 장치입니다.
- 게임플레이 상태는 `static`, `thread_local!`, 시스템이 캡처한 클로저에 두지 않습니다. 컴포넌트에 함수 포인터나 원시 포인터를 넣지 않고, 디스크에는 TypeId 대신 안정적인 타입 경로 문자열을 저장합니다. 린트와 문서로 강제합니다.
- 핫패치 백엔드는 트레잇 뒤에 숨깁니다. subsecond가 실험 단계라서 나중에 교체할 수 있어야 하기 때문입니다.

학습 단계라는 점을 감안하면 **2단을 먼저 구현하는 것**이 맞습니다. 2단은 항상 정확하고, 리플렉션과 직렬화를 깊이 배우게 해 주며, 어차피 1단의 안전망으로 필요합니다. **[미검증]** 큰 월드를 직렬화 → 재시작 → 역직렬화하는 데 얼마나 걸리는지는 공개 데이터가 없어서 직접 측정해야 합니다. 비(非)Bevy 호스트에서 dx 핫패칭이 Windows에서 안정적인지도 실제로 확인한 사람이 없으니, **Win11 + MSVC 환경에서 일찍 프로토타입**을 만들어 보세요.

---

## 블루프린트를 다시 만들지 말고 머티리얼 에디터를 만들어라

### 범용 게임플레이 비주얼 스크립트는 2026년에 업계 전체가 물러서는 중이다

**블루프린트**는 가장 크게 성공한 범용 게임플레이 비주얼 스크립트입니다. 그래프는 바이트코드로 컴파일되어 VM에서 실행되고, 노드 하나를 평가할 때마다 감싸진 C++ 함수를 호출합니다. 노드마다 붙는 호출 오버헤드가 비슷하기 때문에, 비용은 노드가 하는 일의 무게가 아니라 **노드 개수**에 비례합니다. 그래서 루프 안에서 수학을 노드로 짜는 경우가 가장 비쌉니다 ([intaxwashere 분석](https://intaxwashere.github.io/blueprint-performance)). **[커뮤니티 분석]**

흔히 듣는 "블루프린트는 C++보다 10배 느리다"는 말은 **Epic 문서가 아니라 커뮤니티 통설**입니다 ([UE 포럼](https://forums.unrealengine.com/t/blueprint-vs-c-performance/3398)). UE 4.12 시절 벤치마크에서는 에디터에서 10~40% 느렸지만, 패키지 빌드에서는 엔진 쪽 비용이 지배해서 차이가 사실상 사라졌습니다(400 액터 기준 156fps 대 157fps) ([UE 포럼](https://forums.unrealengine.com/t/c-and-blueprints-speed-comparison/93065)). 오래된 데이터라는 점은 감안하세요.

블루프린트를 C++로 바꿔 주던 **Nativization은 UE 5.0에서 제거**되었습니다. 엔진 소스에 `UE_DEPRECATED(5.0, ...)` 표시가 있지만 **Epic의 공식 이유 설명은 없습니다**. "유지보수가 어렵고 복잡한 블루프린트에서 깨졌다"는 설명은 **[커뮤니티 주장]** 입니다 ([UE 포럼](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490)).

이제 가장 큰 뉴스입니다. 2026년 6월 State of Unreal에서 Epic은 "UE5 + UEFN = UE6"를 발표했습니다. Verse(텍스트 언어)와 Scene Graph(엔티티/컴포넌트 구조)가 중심이고, 이때만 해도 액터와 블루프린트는 초기 UE6에 남아 있다가 "결국" 폐기된다는 설명이었습니다 ([80.lv](https://80.lv/articles/state-of-unreal-ue6-reactions-hype-skepticism-and-what-it-means-for-game-devs), [GamesBeat](https://gamesbeat.com/unreal-engine-6-will-combine-ue5-and-uefn-into-a-unified-engine-state-of-unreal/)).

2026년 11월 Unreal Fest Tokyo에서는 수위가 올라갔다는 보도가 나왔습니다. 팀 스위니가 **블루프린트, 액터, C++ 게임플레이 프레임워크를 UE6 Early Access에서 "폐기 예정(deprecated)"이 아니라 "제거(Remove)"로 표시**했다는 것입니다. 보도 내용은 다음과 같습니다.

- 게임 로직은 Verse로 옮기고, C++는 렌더링·물리 같은 하위 계층에 남긴다.
- 블루프린트와 C++ 게임플레이 코드를 Verse로 바꿔 주는 **AI 보조 변환 도구**를 제공하되, 형식은 아직 정하지 않았다.
- MCP와 Python을 통한 빌드를 지원한다.

([Inven Global](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6)) **[단일 출처]** 이 11월 발표는 업계 언론 한 곳의 기사에 기대고 있고, 같은 내용을 다루는 [UE 포럼 스레드](https://forums.unrealengine.com/t/they-want-to-remove-blueprint-in-ue6/2729352)가 보조 근거입니다. Epic의 공식 문서나 블로그로는 확인하지 못했고, 6월의 "결국 폐기"와도 표현이 다릅니다. 따라서 **"업계 1위 비주얼 스크립팅 벤더가 게임플레이를 텍스트 + AI 변환 쪽으로 옮기고 있다"는 방향 신호**로만 받아들이고, 구체적인 일정이나 범위를 계획의 근거로 삼지 마세요. UE6 Early Access 목표 시점은 2027년 말로 보도되었습니다 ([80.lv](https://80.lv/articles/state-of-unreal-ue6-reactions-hype-skepticism-and-what-it-means-for-game-devs)).

다른 엔진도 같은 방향입니다.

- **Godot**는 4.0에서 VisualScript를 제거했습니다. 5,000명 넘게 응답한 설문에서 **주력 언어로 쓴다는 사람이 0.5%** 였고, 배우기 쉬운 GDScript보다 나은 점이 없었으며, 고수준 구성 요소가 없고 문서도 없었다는 것이 이유입니다. 공식 블로그는 "우리가 택한 접근이 맞지 않았다"고 인정했습니다 ([Godot 블로그](https://godotengine.org/article/godot-4-will-discontinue-visual-scripting/)).
- **Unity**는 2020년 Bolt를 인수해 무료화했습니다 ([Game Developer](https://gamedeveloper.com/business/unity-has-acquired-visual-scripting-solution-bolt)). 리플렉션과 박싱(값을 힙 객체로 감싸는 것)에 의존하는 런타임이라 C#보다 5~10배 느리다는 보고가 있습니다 ([Unity Discussions](https://discussions.unity.com/t/performance-troubles-unity-visual-scripting-compared-with-unreal-blueprints-and-direct-c/883750)). **[커뮤니티 측정]** C#을 생성하던 Bolt 2는 인수 후 취소되었습니다 ([Unity Discussions](https://discussions.unity.com/t/bolt-perf/936802)). 2026년에는 사용자들이 PM의 말을 빌려 "UVS 기능 개발 계획 없음, 자원은 Graph Toolkit으로" 간다고 전합니다 ([Unity Discussions](https://discussions.unity.com/t/will-unity-visual-scripting-receive-any-major-updates-in-the-future/1710695)). **[커뮤니티 전언, 해당 스레드에 Unity 직원 게시 없음]** 대신 Unity는 6.4부터 **Graph Toolkit**을 내장 모듈로 넣었습니다. "커스텀 그래프 도구를 만드는 프런트엔드 프레임워크"이고, 런타임 실행 백엔드는 포함하지 않습니다 ([Unity 6.4 매뉴얼](https://docs.unity3d.com/Manual/gtk/gtk-index.html)).

### 도메인 그래프가 이기는 다섯 가지 이유

머티리얼 에디터, Niagara, Shader Graph, Houdini가 성공한 이유는 다섯 가지로 정리됩니다. **[우리 추론]**

1. 순수 데이터 흐름이라 실행 순서를 고민할 필요가 없습니다.
2. 셰이더 코드처럼 빠른 대상으로 컴파일되어 런타임 해석 비용이 없습니다.
3. 결과를 즉시 미리 볼 수 있습니다.
4. 사용자가 아티스트라서 "텍스트로 짜면 되지"라는 대안이 애초에 없습니다.
5. 노드 하나가 "블러", "노이즈", "힘 추가"처럼 **도메인 연산 단위**입니다.

반대로 범용 게임플레이 그래프는 가변 상태와 명령형 실행 순서 때문에 스파게티가 되고, 함수화·리팩터링 도구가 빈약하며, 사용자가 대부분 타이핑할 줄 아는 사람들이라 텍스트가 더 낫습니다. Unity가 범용 VS 대신 "도메인 그래프를 만드는 도구"에 투자하는 것 ([Unity GTK](https://docs.unity3d.com/Manual/gtk/gtk-index.html)), Rust/Bevy 생태계의 그래프 프로젝트가 애니메이션 그래프 ([bevy_animation_graph](https://github.com/mbrea-c/bevy_animation_graph))와 셰이더 그래프 ([node_engine](https://docs.rs/crate/node_engine/0.6.0)) 쪽에 몰려 있는 것도 같은 흐름입니다.

**[미검증]** 머티리얼 에디터가 HLSL로 컴파일되고 Niagara가 VM 바이트코드나 컴퓨트 셰이더로 컴파일된다는 내부 구조 설명은 조사 노트의 배경지식이고, 1차 출처로 확인하지 않았습니다.

실행 흐름(exec 핀) 그래프와 데이터 흐름 그래프 사이에는 **구조화된 제어**라는 중간 지대가 있습니다. StateTree, 비헤이비어 트리, 애님 상태 머신처럼 트리나 상태로 흐름을 표현하는 방식이고, 자유로운 exec 와이어보다 잘 작동하는 경향이 있습니다. **[배경지식, 미검증]** ECS에서는 데이터 흐름이 시스템(쿼리로 읽고 쓰기)에 자연스럽게 대응합니다.

### Rust 생태계: UI는 있고, 런타임은 직접 만들어야 한다

노드 에디터 UI로는 **egui-snarl 0.12.0(2026-08-26)** 이 확실한 선두입니다. 타입이 붙은 데이터 전용 노드 모델을 쓰고, 그래프 자체를 직렬화할 수 있습니다 ([crates.io](https://crates.io/api/v1/crates/egui-snarl), [docs.rs](https://docs.rs/egui-snarl/latest/egui_snarl/)). 옛 `egui_node_graph`는 모든 버전이 yank되어 사실상 버려졌고 ([crates.io](https://crates.io/api/v1/crates/egui_node_graph)), 그 포크인 `egui_graph_edit`는 유지되지만 쓰는 사람이 적습니다 ([crates.io](https://crates.io/api/v1/crates/egui_graph_edit)). **범용 Bevy 비주얼 스크립팅 런타임은 찾지 못했습니다.** egui-snarl이 "UI와 분리된 데이터 전용 그래프"를 다룬다는 점은 "RON이 진실이고 UI는 뷰"라는 우리 구조와 잘 맞습니다.

### 권고: 범용 VS는 만들지 않고, 도메인 그래프 인프라를 만든다

1단계에서는 블루프린트 이벤트 그래프 같은 범용 게임플레이 VS를 만들지 않습니다. 게임플레이 로직은 Rust 시스템(핫패치 포함)과 Luau 스크립트로 짭니다. 그래프는 셰이더/머티리얼, VFX, 애니메이션 블렌드 트리와 상태 머신, AI 비헤이비어 트리/StateTree류, 대화와 퀘스트 흐름에만 씁니다. UE로 말하면 "Event Graph가 아니라 Material Editor, AnimGraph, StateTree"입니다.

이 그래프들을 위한 공용 인프라는 다음과 같이 설계합니다. **[우리 추론]**

- **저장 형식은 RON 텍스트이고, diff를 염두에 두고 설계합니다.**
  - 노드는 벡터 인덱스가 아니라 사람이 읽을 수 있는 **안정 ID를 키로 하는 맵**에 둡니다.
  - 엣지는 이름 붙은 핀 사이의 `(from: "node.pin", to: "node.pin")` 항목으로 쓰고 정렬합니다.
  - 노드 위치, 색, 코멘트 박스는 **별도 사이드카 파일**(`foo.graph.layout.ron`)에 둬서, 노드를 옮겨도 로직 diff가 생기지 않게 합니다.
  - 정규화 포매터와 CI 검사, 그리고 스키마 버전(`version: 1`)을 둡니다.
  - 이렇게 하면 Unity의 "YAML 안에 한 줄로 박힌 JSON"이나 UE의 바이너리 `.uasset` 같은 함정을 피할 수 있습니다. 두 포맷에 대한 설명은 **[배경지식, 미검증]** 이지만, Unity Smart Merge가 기본적으로 `.asset`을 병합하지 않는다는 점은 확인됩니다 ([Unity 문서](https://docs.unity.com/en-us/engine/current/manual/get-started/project-configuration/version-control/smart-merge)).
- **노드 카탈로그는 리플렉션 레지스트리에서 자동 생성합니다.** 노드 타입은 등록된 Rust 타입이고 핀 타입은 레지스트리에서 옵니다. 그래서 사람과 AI가 같은 목록을 조회할 수 있습니다.
- **헤드리스 검사 CLI를 둡니다.** `graph check`가 타입 오류, 끊긴 핀, 데이터 흐름의 순환을 노드 ID와 줄 번호로 보고합니다. AI 에이전트가 피드백을 받는 경로이자 CI 게이트입니다.
- **실행 방식은 로드할 때 타입이 정해진 클로저 열(또는 슬롯이 타입 지정된 작은 바이트코드)로 컴파일하는 것**입니다. Unity의 리플렉션 + 박싱 인터프리터 방식은 쓰지 않습니다. 셰이더 그래프는 WGSL을 생성합니다. 노드는 **굵게**(엔진 연산 단위로) 설계합니다.
- **그래프 → Rust 트랜스파일러는 만들지 않습니다.** Nativization과 Bolt 2의 교훈입니다. 대신 "서브그래프를 Rust 노드로 승격하기"를 쉬운 공식 작업 흐름으로 만듭니다. UE에서 무거운 블루프린트 함수를 C++ `UFUNCTION`으로 옮기는 것과 같습니다.

**재검토 조건**: 실제 비프로그래머 사용자가 생기고 도메인 그래프와 데이터 주도 RON 컴포넌트만으로 부족할 때만 범용 VS를 다시 검토합니다. 그때도 같은 인프라 위에 **고수준 노드**로 만듭니다. API를 1:1로 옮겨 놓은 VS는 실패한다는 것이 Godot의 교훈입니다.

---

## Luau로 빠르게 짜고, 자동 변환 대신 "같은 모양 API + AI 이식"으로 출시한다

### Luau와 GDScript는 둘 다 소스를 변환하지 않았다

Roblox는 2006년 무렵부터 Lua 5.1을 써 왔고, 하위 호환을 깨지 않으면서 성능을 올리고 **점진적 타입 시스템**(타입 표기를 선택적으로 붙이는 방식)으로 견고성을 높이려고 Luau를 만들었습니다. 인터프리터는 C로 구현했는데도 "LuaJIT 인터프리터에 가까운 성능"을 냅니다 ([luau.org/why](https://luau.org/why)). 나중에 추가된 **네이티브 코드 생성**은 바이트코드를 기계어로 바꾸면서 **동작은 그대로** 유지합니다. 기본값은 꺼져 있고, 계산이 많은 함수에서 1.5~2.5배 빨라질 것으로 Roblox는 예상했습니다 ([Roblox 문서](https://create.roblox.com/docs/luau/native-code-gen)). 개발자 보고는 제각각입니다. NES 에뮬레이터가 256ms에서 64ms로 줄었다는 사례도 있고 효과가 없었다는 사례도 있으며, 엔진(C)과 Luau 사이를 오가는 호출은 빨라지지 않습니다 ([DevForum](https://devforum.roblox.com/t/luau-native-code-generation-preview-studio-beta/2572587?page=4)). **[일화적 보고]** 새 타입 솔버는 2026년에 정식 출시되어 계속 다듬어지고 있습니다 ([DevForum](https://devforum.roblox.com/t/general-release-luau%E2%80%99s-new-type-solver/4084991)).

GDScript도 정적 타입을 붙이면 "최적화된 opcode"를 생성하는 방식으로 빨라집니다 ([Godot 문서](https://docs.godotengine.org/en/stable/tutorials/scripting/gdscript/static_typing.html)). Godot 4 개발 중 합성 벤치마크에서는 10~50% 빨랐습니다 ([Godot 블로그](https://godotengine.org/article/gdscript-progress-report-typed-instructions)). 2025년 이전 데이터입니다. GDScript를 LuaJIT로 변환하자는 제안은 당일 "계획 없음"으로 닫혔습니다. 이유는 **iOS가 JIT를 금지하므로 한 플랫폼에서만 성능이 떨어지는 것은 나쁜 경험**이라는 것과 무거운 일은 대부분 엔진이 한다는 것이었습니다 ([godot-proposals #5217](https://github.com/godotengine/godot-proposals/issues/5217)). Godot FAQ의 공식 답도 "핫 코드는 GDExtension C++로 옮겨라"입니다 ([Godot FAQ](https://docs.godotengine.org/en/stable/about/faq.html)).

두 엔진 모두 **소스 변환 없이** 다음 조합으로 속도 문제를 풀었습니다. **이것이 우리 설계에 가장 강한 신호입니다.**

- 빠른 인터프리터
- 최적화 힌트로서의 타입
- 같은 바이트코드 위의 선택적 네이티브 백엔드
- 핫 경로는 엔진 네이티브 언어로 직접 작성

### Rust에 넣을 스크립트 언어 비교

| 선택지 | 성능 | 정적 타입 | 샌드박스 | 2026 성숙도 | LLM 친숙도 |
|---|---|---|---|---|---|
| **mlua + Luau** | 빠른 인터프리터 + 선택적 코드 생성 | 점진적 | Luau 내장 샌드박스 | 높음 (0.12.3, 2026-11-22) | 높음 (Lua 계열) |
| mlua + LuaJIT | JIT 허용 플랫폼에서 최고 | 없음 | 수동 | 높음, iOS/콘솔은 JIT 금지 | 높음 |
| Rhai | 느림 ("제어 계층" 지향) | 동적 | 강함 (순수 안전 Rust) | 안정 1.x | 낮음 |
| Rune | 불명 | 동적 | 보통 | 정체 (2026 릴리스 못 찾음) | 매우 낮음 |
| WASM 컴포넌트 (wasmtime) | 네이티브에 근접 | 원본 언어에 따름 | 강함 (권한 기반) | 런타임은 높음, WASI 0.3 | 원본 언어에 따름 |
| Rust + subsecond | 네이티브 | 완전 | 없음 | Bevy 0.17+ (실험) | 매우 높음 |

표의 등급 가운데 인용이 붙지 않은 칸은 조사 노트의 종합 판단입니다. 근거는 다음과 같습니다.

- mlua는 Luau, `Lua::sandbox`, `luau-jit`, async, serde를 지원합니다. 다만 "대량의 unsafe 코드를 포함"하며 버그가 남아 있을 것이라고 스스로 경고합니다 ([docs.rs mlua](https://docs.rs/crate/mlua/latest)).
- Rhai는 스스로 "핵심 기능은 Rust로, Rhai는 동적 제어 계층"이라고 규정합니다 ([Rhai book](https://rhai.rs/book/about/benchmarks.html)).
- Rune의 마지막 업데이트가 2024-07이라는 정보는 오래된 미러 사이트에서 왔습니다 ([rust-digger](https://rust-digger.code-maven.com/crates/rune)). **[미검증]**
- WASI 0.3은 2026-06-11에 나왔습니다 ([wasi.dev](https://wasi.dev/releases/wasi-p3)). 2월이라고 쓴 출처도 있는데, 아마 RC였던 것으로 보입니다.
- LLM 친숙도 근거는 오래된 모델 연구입니다. Code Llama 13B의 통과율은 Python 44.5%, **Lua 32.6%**, Racket 15.2%였습니다 ([arXiv 2501.19085](https://arxiv.org/html/2501.19085v1)). 2026년 프런티어 모델은 전반적으로 더 낫겠지만 상대 순위는 유지될 것으로 봅니다. **[추정]**
- 순수 Rust로 구현한 Luau("ulua")도 발표되었지만 ([users.rust-lang.org](https://users.rust-lang.org/t/ulua-pure-rust-implementation-of-the-luau-language-with-jit-and-webassembly/142724)) 성숙도는 평가하지 않았습니다. **[미검증]**

참고 설계로는 **bevy_mod_scripting(BMS)** 이 가장 가깝습니다. `bevy_reflect`를 통해 **Reflect를 구현한 모든 타입을 바인딩 정의 하나로 여러 언어에 노출**하고, Bevy 바인딩을 릴리스마다 코드 생성하며, 스크립트가 동적으로 시스템과 컴포넌트를 등록할 수 있습니다. 대신 스스로 "작업 중, 최적화도 완성도 안 됨"이라고 밝히고, WASM을 지원하지 않으며, Bevy 패치 버전에 고정됩니다 ([BMS README](https://github.com/makspll/bevy_mod_scripting)). BMS가 보여 주는 핵심은 **엔진의 리플렉션 레지스트리가 곧 스크립팅 ABI**라는 점입니다. UE에서 UPROPERTY/UFUNCTION 리플렉션이 블루프린트에 그대로 공급되는 것과 같은 구조입니다.

### 스크립트 → 네이티브 변환의 성공과 실패를 가른 것

| 사례 | 결과 | 핵심 |
|---|---|---|
| Unity IL2CPP (C# IL → C++) | 성공, 제약 있음 | `dynamic`과 `Reflection.Emit` 금지, 리플렉션으로만 쓰는 제네릭은 빠질 수 있음 ([Unity 매뉴얼](https://docs.unity.com/en-us/engine/6000.3/manual/programming-environment/scripting-backends/il2cpp/scripting-restrictions)) |
| Static TypeScript (MakeCode) | 성공 | "모든 타입을 컴파일 시점에 아는" TS 부분집합을 기계어로 컴파일, GC는 유지 ([MSR](https://www.microsoft.com/en-us/research/publication/static-typescript/)) |
| Haxe/HashLink (Northgard, Dead Cells) | 성공 | 개발은 VM, 출시는 C. 처음부터 두 타깃을 위해 설계된 정적 타입 언어 ([Haxe 블로그](https://haxe.org/blog/shirogames-stack/)) |
| UE Blueprint Nativization | 제거 (5.0) | 크래시와 동작 차이 보고 **[커뮤니티 주장]** ([UE 포럼](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490)) |
| Facebook HipHop PHP → C++ | 폐기 (~2013) | `eval` 불가, 개발과 운영이 서로 다른 도구 → 단일 엔진 JIT(HHVM)로 대체 ([Wikipedia](https://en.wikipedia.org/wiki/HipHop_for_PHP), [FB Engineering](https://engineering.fb.com/2012/11/29/open-source/speeding-up-php-based-development-with-hiphop-vm/)) |

여기서 다섯 가지 법칙이 나옵니다. **[우리 추론]**

1. **정적 타입이 필수**입니다.
2. 의미 차이는 흉내 내기가 아니라 **언어를 제한해서** 메웁니다.
3. **개발 경로와 출시 경로가 둘로 갈라지면 서로 어긋나는 버그가 생깁니다.** HPHPc의 교훈은 "개발과 운영에서 같은 엔진을 돌려라"였습니다.
4. IL2CPP도 STS도 GC를 유지했습니다. 그러니 Lua의 테이블, 메타테이블, 코루틴, GC 클로저를 소유권 기반의 관용적인 Rust로 옮기는 것은 C# → C++보다 **훨씬 큰 간극**입니다. 결과물은 전부 `Rc<RefCell<Value>>`가 되어 좋은 VM보다 빠르지 않거나, 사용자에게 제한된 부분집합만 쓰라고 요구하게 됩니다.
5. 성능 이득은 대부분 스크립트가 아니라 엔진에서 나옵니다.

Lua → Rust나 GDScript → C++ 변환기가 상용 게임에 출시된 사례는 **찾지 못했습니다**.

### 실현 가능성 판정과 권고

| 목표 | 판정 |
|---|---|
| 임의의 Luau → 관용적 Rust 자동 변환 | **사실상 불가능**. 비용 대비 효과가 없고 두 경로가 어긋나는 문제를 떠안음 |
| 제한된 정적 타입 Luau 부분집합 → Rust 자동 변환 | **기술적으로 가능** (STS와 유사). 타입 IR, Rust로의 하강, 차등 테스트 하네스가 필요한 연구급 투자 |
| Rust 골격 자동 생성 + AI 본문 이식 + 차등 테스트 | **지금 바로 권고** |
| 이식하지 않고 Luau 바이트코드로 출시 | **기본값** |

권고 구조는 이렇습니다.

- **주력 게임플레이 언어는 Rust + 핫패치**입니다.
- **빠른 반복과 샌드박스가 필요한 계층은 mlua + Luau**이고, 리플렉션 레지스트리로 연결합니다. 손으로 쓴 바인딩은 만들지 않습니다.
- 레지스트리에서 Luau 타입 정의 파일(`.d.luau`)을 자동 생성해서, 스크립트 타입 검사와 AI 자동완성의 근거로 씁니다.
- **스크립트 API는 Rust ECS API를 그대로 본뜹니다**(`Query`, `Res`, `Commands`, `EventReader`라는 같은 이름, 같은 방식의 스케줄 선언). 예를 들어 Luau 시스템의 선언부 `Query(Transform, Velocity)`는 Rust 시그니처 `Query<(&mut Transform, &Velocity)>`와 거의 한 줄씩 대응하므로, 도구가 Rust 시그니처 골격을 만들고 AI 에이전트가 본문만 옮기면 됩니다.
- 옮긴 뒤에는 **같은 RON 월드 스냅샷에서 Luau 시스템과 Rust 시스템을 각각 한 틱 돌려 컴포넌트 상태를 비교하는 차등 테스트**로 검증합니다. 라이브 코딩 2단을 위해 만든 스냅샷 기능이 여기서 다시 쓰입니다. 게임 엔진에서 이런 차등 테스트를 쓴 공개 사례는 찾지 못했으므로 직접 설계해야 합니다.
- 컴포넌트는 Rust(또는 RON 스키마)에서 정의합니다. 스크립트에서 정의한 컴포넌트는 프로토타입 용도로만 허용하고 "출시 전 Rust로 승격 필요" 표시를 붙입니다.

UE로 비유하면 이렇습니다. Luau는 블루프린트, 리플렉션 레지스트리는 UHT/UPROPERTY, "보조 이식"은 UE 개발자가 무거운 블루프린트 로직을 손으로 C++로 옮기던 일입니다. 차이는 **API가 같은 모양이고 AI가 도와서 그 작업이 기계적으로 된다**는 것입니다. 자동 버전인 Nativization은 Epic이 포기했습니다.

남은 불확실성은 세 가지입니다. **[미검증]**

- 리플렉션 브리지를 거친 Luau와 네이티브 Rust 시스템의 성능 차이 수치가 없습니다. 엔티티 1만 개 Transform 갱신 같은 마이크로벤치마크를 직접 돌려야 합니다.
- Roblox Studio 밖에서 Luau 디버거(VS Code DAP)가 얼마나 쓸 만한지 확인하지 못했습니다.
- `luau-jit`가 실행 가능 메모리를 쓰는 JIT이므로 콘솔이나 iOS에서는 쓸 수 없다고 보고, 해당 플랫폼은 인터프리터로 간다고 가정해야 합니다.

---

## 언제든 양방향 변환은 "같이 설계된 부분집합"에서만 무손실이다

### 선례: Enso는 가장 가까이 갔고, MakeCode는 손실 없이 보존하는 법을 보여 줬다

**Enso**는 처음부터 "필요할 때마다 오갈 수 있는 두 개의 동등한 표현"으로 설계된 거의 유일한 시스템입니다. 공유 Rust 파서 하나가 GUI(WebAssembly)와 엔진(JNI) 양쪽에 공급됩니다 ([Enso README](https://github.com/enso-org/enso-staging)). 그런데 역사는 고생의 기록입니다.

- 2020년 개발 블로그에는 동기화 모듈의 "수많은 버그" 수정 기록이 있습니다 ([Enso 블로그](https://medium.com/@enso_org/enso-dev-blog-19th-june-2020-335e528d50b)).
- 2021년 Launch HN에서 창업자는 두 표현의 일관성을 맞추는 데 드는 시간을 **과소평가했다**고 인정했고, 텍스트 에디터가 "지금 정말 망가져 있다"고 말했습니다 ([HN](https://news.ycombinator.com/item?id=27748738)).
- 노드 ID는 **코드 위치(문자 오프셋 구간)에 매핑**되었습니다. 그래서 외부에서 텍스트를 편집해 구간이 어긋나면 노드가 새 ID를 받고 **위치 정보가 사라졌습니다** ([jdunkerley/enso PR #482](https://github.com/jdunkerley/enso/pull/482)). **[포크 PR 근거, 공식 사양 아님]**
- 2023년 설계 토론에서는 텍스트 대신 **트리 구조를 단일 원본으로 바꾸자**고 제안했습니다. 내용은 텍스트 편집을 diff로 트리 편집에 맞추고, 바뀐 서브트리만 다시 출력·파싱해 정규화하며, 평문 CRDT 병합은 "우리 목적에 맞지 않다"는 것이었습니다 ([Enso #8233](https://github.com/enso-org/enso/discussions/8233)).

그 제안이 완전히 출시되었는지는 확인하지 못했습니다. 회사는 지금 데이터 준비 제품(Enso Analytics)으로 방향을 틀었습니다 ([Enso Analytics](https://www.ensoanalytics.com/news/enso-2025-3-geospatial-analysis)).

**MakeCode**는 실제 운영되는 양방향 시스템의 대표 사례입니다. 블록은 Static TypeScript로 컴파일되고, 디컴파일러가 텍스트를 다시 블록으로 바꿉니다. 블록 모양은 TS 함수에 붙은 주석 메타데이터로 결정됩니다 ([MakeCode 언어](https://makecode.com/language), [SPLASH-E 2019](https://microsoft.com/en-us/research/uploads/prod/2019/10/splashws19splashemain-p8-p-41a6cf2-42682-final.pdf)). 블록으로 표현할 수 없는 코드는 **회색 "JavaScript 블록"에 원문 그대로 보존**하고, 다시 텍스트로 전환하면 원문이 그대로 돌아옵니다. 회색 블록은 옮기거나 복사할 수는 있지만 편집할 수는 없습니다. 문제는 **for 루프에서 `<` 대신 `>`를 쓰는 정도의 사소한 형태 차이만으로도 회색 블록이 된다**는 점입니다. 문서도 "블록이 생성하는 형태와 최대한 비슷하게 쓰라"고 권합니다 ([MakeCode 문서](https://makecode.microbit.org/blocks/javascript-blocks)). 사용자들은 주석이 사라지고, 큰 프로그램은 디컴파일되지 않는다고 보고합니다 ([포럼](https://forum.makecode.com/t/makecode-blocks-comments-disappear/38464), [포럼](https://forum.makecode.com/t/my-code-seems-to-big-to-be-decompile-in-block/28637)).

나머지 업계 사례는 거의 모두 **그래프가 원본이고 코드는 한 방향으로만 생성**됩니다.

- Houdini VOP → VEX는 단방향이고 역방향은 "수작업"입니다 ([SideFX 포럼](https://sidefx.com/forum/post/442142)).
- Shader Graph가 생성한 코드는 고쳐도 다시 생성하면 덮어써집니다 ([Unity 포럼](https://forum.unity.com/threads/converting-shader-graphs-to-editable-usable-shader-code.709007/)).
- 블루프린트 클립보드 텍스트(T3D)는 내부 GUID가 가득해서 "사람이 읽을 수 없다"는 평을 받습니다 ([UE 포럼](https://forums.unrealengine.com/t/is-there-a-way-to-convert-blueprints-to-text-and-convert-text-back-to-blueprints/1534975)).
- Node-RED JSON은 노드 위치와 의미가 한 객체에 섞여 있습니다 ([Node-RED](https://nodered.org/docs/api/admin/types)).

이런 "그래프 덤프 텍스트"는 diff는 가능해도 프로그램처럼 읽고 쓸 수는 없습니다. 2026년 말 기준으로 **노드 그래프 ↔ 스크립트 텍스트를 완전히 오가는 기능을 출시한 게임 엔진은 조사 범위에서 찾지 못했습니다.**

### 이론과 AI 증거가 가리키는 설계

양방향 변환 이론의 **렌즈 법칙**이 "무손실 왕복"을 정의합니다. GetPut은 "꺼내 본 것을 그대로 다시 넣으면 아무것도 바뀌지 않는다", PutGet은 "넣은 것은 다시 꺼냈을 때 그대로 보인다"입니다 ([Voigtländer](https://jvoigtlaender.github.io/papers/ThreeComplementaryApproachesToBidirectionalProgramming.pdf)). 그런데 그래프와 텍스트는 서로 상대에게 없는 정보를 가집니다. 그래프에는 노드 위치가, 텍스트에는 서식과 주석이 있습니다. 그래서 둘은 일대일 대응(동형)이 아닙니다. 현실적인 목표는 **각자 고유 정보를 안정 ID로 키를 잡은 "보완 데이터"로 따로 들고 있는 구조**입니다. **[우리 추론]**

미완성 상태도 다뤄야 합니다. Hazel은 **타입이 붙은 구멍(hole)** 으로 편집 도중의 모든 상태에 의미를 부여합니다 ([POPL'19](https://arxiv.org/abs/1805.00155v4)). 그래프에서 아직 연결하지 않은 핀을 텍스트에서 `_` 같은 구멍으로 표현하면, 반쯤 편집한 그래프도 유효한 텍스트로 저장됩니다. JetBrains MPS처럼 트리(AST) 자체를 원본으로 저장하면 전용 병합 드라이버가 필요해진다는 점도 텍스트 원본을 택할 이유가 됩니다 ([MPS 문서](https://jetbrains.com/help/mps/resolving-conflicts.html)).

AI 쪽 증거도 있습니다. ComfyUI-R1 연구는 워크플로 JSON을 위상 순서로 나열한 "Python 같은 함수 호출 목록"으로 바꿔 학습시켰는데, 모든 지표에서 JSON보다 나았습니다. 형식 유효성 0.95 대 0.92, 노드 F1 0.60 대 0.57, 그래프 F1 0.48 대 0.45였습니다 ([arXiv 2506.09790](https://arxiv.org/html/2506.09790v1)). **[단일 논문, 차이는 작음]** 그래프 설정을 텍스트로 바로 생성하면 "매우 불안정"하고, 설치된 노드 카탈로그와 이름을 대조해 검증하는 파이프라인이 통한다는 다른 연구들은 **[검색 요약 수준, 미검증]** 입니다 ([ComfyGPT](https://arxiv.org/html/2503.17671v1), [ComfyUI-Copilot](https://arxiv.org/html/2506.05010v1)). 정리하면 **AI 에이전트는 코드처럼 생긴 텍스트를 편집하고, 도구가 카탈로그와 대조해 검증하는 것**이 맞는 방향입니다.

### 권고: Luau 부분집합 텍스트가 원본이고, 그래프는 투영(projection)이다

이 절의 설계는 선례를 조합한 **[우리 추론]** 이고, 게임 엔진에서 검증된 적은 없습니다. 구조는 다음과 같습니다.

- **디스크에 저장되는 원본은 텍스트 스크립트**입니다. 앞 절에서 고른 Luau, 그중 **타입이 붙은 "그래프 가능 부분집합"** 을 씁니다. 별도의 새 DSL을 만들면 LLM이 학습 때 거의 본 적이 없다는 문제가 생깁니다. 스위니가 Verse에 대해 같은 점을 인정했습니다 ([Inven Global](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6)). **[단일 출처]**
- **편집 중에는 안정 ID를 가진 타입 IR(중간 표현, 즉 파싱된 트리)이 메모리상의 단일 원본**입니다.
  - 텍스트를 편집하면: 파싱 → IR과 diff → 최소한의 IR 편집
  - 그래프를 편집하면: IR 편집 → 바뀐 서브트리만 다시 출력
  - Enso가 2023년에 제안한 방향과 같습니다.
- **안정 ID는 텍스트 안에 둡니다.** 예를 들어 문장 끝 주석 `--@n7` 같은 짧은 표기를 포매터가 유지하게 합니다. Enso처럼 문자 위치에 ID를 걸면 외부 편집에 약합니다. ID가 텍스트에 있으면 사람이나 LLM이 편집해도 ID가 함께 따라갑니다. ID 없이 작성된 새 코드는 첫 파싱 때 ID를 받고, 대규모 외부 편집으로 ID가 꼬이면 diff 매칭으로 복구합니다.
- **노드 위치, 색, 코멘트 박스는 사이드카(`foo.luau.layout.ron`)** 에 둡니다. 이 파일을 지워도 프로그램은 똑같고 자동 배치만 다시 됩니다. 에이전트는 이 파일을 건드리지 않습니다.
- **서식 보존 문제는 강제 포매터로 없앱니다.** rustfmt처럼 정규 포맷을 강제하면 "서식이 사라진다"는 문제 자체가 정의상 사라집니다. 원문 서식을 보존하는 CST 방식보다 싸고 튼튼합니다. 주석은 IR 노드에 붙여서 그래프의 노드 코멘트로 넘어가게 합니다. MakeCode에서 주석이 사라진 문제를 피하기 위해서입니다.
- **한쪽에만 있는 구문은 이렇게 처리합니다.**
  - 텍스트 전용 구문(클로저, 복잡한 식): 원문을 담은 **"코드 노드"** 로 표시합니다. MakeCode의 회색 블록과 달리 자유 변수에서 추론한 입출력 핀을 달고, 노드 안에서 텍스트로 편집할 수 있게 합니다.
  - 그래프 전용 구문(Delay 같은 지연 실행, 이벤트): 텍스트 쪽에 `await delay(1.0)`나 `on Event {}` 같은 대응 구문을 미리 설계해 둡니다.
  - 연결 안 된 핀은 구멍 리터럴로 표현합니다.
- **디컴파일러는 관대하게 만듭니다.** `<`와 `>`처럼 의미가 같은 형태는 같은 그래프로 정규화하고, 코드 노드가 된 경우에는 "왜 코드 노드가 되었는지" 이유를 보여 줍니다.
- **노드는 고수준 ECS 연산 단위로 만듭니다**(query, spawn, on-event, timeline). 복잡한 수학은 식 노드 하나에 텍스트로 둡니다. 이 매핑은 MakeCode처럼 리플렉션 레지스트리의 함수 메타데이터에서 나오게 합니다. 그러면 노드 카탈로그, `.d.luau`, 도메인 그래프가 같은 원천을 공유합니다.
- **왕복 법칙은 속성 기반 테스트(proptest)로 강제합니다.** `parse(print(ir)) == ir`와 `graph_to_ir(ir_to_graph(ir)) == ir`를 무작위로 생성한 IR에 대해 CI에서 계속 검사합니다. 순수 데이터 노드는 순서가 없으므로, 텍스트로 출력할 때는 결정적인 위상 순서를 써서 diff가 흔들리지 않게 합니다.

**범위 경고**: Enso는 이 문제에 몇 년을 썼고, MakeCode는 언어를 제한해서 풀었습니다. 작은 식/문장 언어에서 시작해 왕복 테스트를 통과하는 범위 안에서만 넓혀 가야 합니다.

---

## 통합 아키텍처: 레지스트리 하나, 텍스트 원본, 승격 사다리

### 한 장으로 보는 구조

네 기능은 서로 다른 시스템이 아니라 **리플렉션 레지스트리를 중심으로 한 하나의 시스템**입니다. UE에서 UHT가 생성한 리플렉션이 디테일 패널, 블루프린트, 직렬화, Live Coding Reinstancing을 모두 떠받치는 것과 같은 자리입니다.

```
                    ┌──────────────────────────────────────────┐
                    │  리플렉션 타입 레지스트리 (UHT/UPROPERTY 대응)  │
                    │  컴포넌트·리소스·이벤트·함수 메타데이터          │
                    └──────────────────────────────────────────┘
     ┌──────────┬──────────┬──────────┬──────────┬──────────┐
     ▼          ▼          ▼          ▼          ▼          ▼
  RON 직렬화  스키마 해시  Luau 바인딩  노드 카탈로그  MCP 카탈로그  Rust 골격
  (에셋·월드  (라이브코딩  + .d.luau    (도메인 그래프 (에이전트가   생성기
   스냅샷)     단계 판정)  타입 정의     + 로직 그래프)  조회)      (이식용)

  작성 "승격 사다리" — 같은 ECS API 모양을 공유
  [로직 그래프 뷰] ⇄ [Luau 그래프 가능 부분집합] ⊂ [Luau 전체] ──AI 이식+차등테스트──▶ [Rust 시스템]
       (4)                    (3)·(4)                (3)                              (1) 핫패치 대상
  [도메인 그래프: 머티리얼·VFX·애님·BT·대화]  (2) — RON 원본, 클로저/WGSL로 컴파일
```

**승격 사다리**는 UE 개발자가 블루프린트로 프로토타입을 만든 뒤 무거운 부분을 C++로 옮기던 흐름을 공식화한 것입니다. 사다리의 모든 칸이 같은 컴포넌트 타입과 같은 `Query`/`Res`/`Commands` 개념을 쓰기 때문에, 한 칸 올라갈 때 바뀌는 것은 "표기법"뿐이고 "의미"는 그대로입니다. HHVM과 Nativization이 남긴 "두 경로가 어긋난다"는 교훈에 대한 우리의 답이 이것입니다. 경로를 자동 변환으로 잇는 대신, **같은 의미를 유지하고 차등 테스트로 동치를 확인**합니다. **[우리 추론]**

### 사람과 AI가 같은 명령 계층을 쓴다

모든 기능은 명령/MCP 계층의 명령으로 노출됩니다. 에디터 버튼도 이 명령을 호출하므로 사람과 에이전트가 같은 결과를 봅니다.

| 명령 | 하는 일 | 대응 기능 |
|---|---|---|
| `live.apply` / `live.status` | 빌드 후 단계 자동 선택. "함수 3개 핫패치" 또는 "재시작: `Health`에 `max` 필드 추가, 엔티티 120개 이전" 같은 결과와 이유를 보고 | (1) |
| `world.snapshot` / `world.restore` | 리플렉션 → RON 월드 저장/복원 | (1), (3) 차등 테스트 |
| `live.doctor` | MSVC 환경, VS 개발자 프롬프트, 경로 길이, dx 버전, `codegen-units` 점검 | (1) |
| `script.check` | Luau 타입 검사, `.d.luau` 기준 진단 | (3) |
| `graph.catalog` / `graph.check` | 노드 카탈로그 조회, 헤드리스 타입 검사, 노드 ID와 줄 번호 진단 | (2), (4) |
| `graph.diff` | 노드·엣지 단위의 의미 diff (리뷰용) | (2), (4) |
| `port.skeleton` / `port.difftest` | Luau 시스템 → Rust 시그니처 골격 생성, 같은 스냅샷에서 결과 비교 | (3) |

공통 불변 규칙은 다음과 같습니다.

- 원본은 항상 텍스트(Rust, Luau, RON)입니다.
- 레이아웃은 절대 의미를 갖지 않습니다.
- 스키마가 바뀌면 재시작합니다.
- dirty-schema 상태에서는 에셋을 저장하지 않습니다.
- 엔티티 참조는 포인터가 아니라 `Entity` ID로, 타입 식별은 TypeId가 아니라 타입 경로 문자열로 합니다.
- 에이전트는 텍스트를 편집하고, 검사 명령으로 피드백을 받습니다.

### 학습 커리큘럼에 맞춘 구현 순서

| 순서 | 구현 | 배우는 것 | 위험도 |
|---|---|---|---|
| 1 | 리플렉션 레지스트리 → RON 직렬화 → 월드 스냅샷/복원 (라이브 코딩 2단) | 리플렉션, 직렬화, 스키마 이전 | 낮음 |
| 2 | mlua + Luau로 컴포넌트 하나 노출 → 스크립트에서 선언하는 시스템 → `.d.luau` 생성 | 스크립팅 ABI, 샌드박스 | 낮음~중간 |
| 3 | 도메인 그래프 1종 (예: 상태 머신): RON 형식, `graph.check`, egui-snarl 뷰, 클로저 컴파일 | 그래프 IR, 에디터 UI | 중간 |
| 4 | subsecond 1단 핫패치 + 스키마 해시 판정 + dirty-schema 저장 차단 | 링커, 점프 테이블, Windows 툴체인 | 중간 (실험 단계 의존성) |
| 5 | `port.skeleton` + `port.difftest` | API 미러링, 동치 검증 | 중간 |
| 6 | 그래프 가능 Luau 부분집합 + 로직 그래프 뷰 + 왕복 속성 테스트 | 양방향 변환, IR 설계 | **높음 (연구급)** |
| 7 (선택) | 부분집합 → Rust 자동 하강 | 컴파일러 백엔드 | 높음, 프로파일링 결과가 정당화할 때만 |

### 남은 위험과 확인할 항목

가장 큰 외부 위험은 **subsecond가 실험 단계**라는 점과, Windows/MSVC에서 비Bevy 호스트로 실제 검증된 적이 없다는 점입니다. 그래서 핫패치 백엔드를 트레잇 뒤에 두고, Dioxus/Bevy 릴리스마다 다시 평가해야 합니다. 직접 측정해야 할 숫자는 세 가지입니다.

- 월드 스냅샷 → 재시작 → 복원에 걸리는 시간
- 리플렉션 브리지를 거친 Luau와 Rust 시스템의 성능 차이
- 클로저로 컴파일한 그래프와 바이트코드 VM의 비교

외부 문서로 확인되지 않은 항목은 다음과 같습니다.

- Luau 디버거 품질
- 콘솔에서 `luau-jit`를 쓸 수 있는지
- Bevy 0.20 이후 핫패칭 상태
- UE6 블루프린트 제거의 공식 범위와 일정 **[단일 출처]**
- Unity VS 유지보수 모드의 공식 여부 **[커뮤니티 전언]**

---

## 결론

네 요구를 따로 풀면 엔진 네 개를 만들게 되지만, 정리해 보면 결정은 두 가지뿐입니다. **"진실을 어디에 둘 것인가"** 와 **"모양이 바뀔 때 무엇을 할 것인가"** 입니다. 진실은 텍스트와 리플렉션 레지스트리에 두고, 모양이 바뀌면 메모리 수술 대신 데이터 변환(스냅샷 → 재시작)을 합니다. 이렇게 정하면 라이브 코딩, 스크립트 브리지, 노드 카탈로그, 차등 테스트, AI 명령 계층이 모두 같은 인프라를 재사용합니다. 특히 "릴리스 때 Rust로 변환"하고 싶다는 바람은 변환기를 만드는 것보다 **처음부터 두 언어의 의미를 같게 유지하는 쪽**으로 더 잘 충족됩니다. Luau와 GDScript가 소스 변환 없이 속도를 얻었고, 변환에 기댄 HPHPc와 Nativization이 사라졌다는 사실이 그 근거입니다.

새롭게 드러난 점도 있습니다. (3)에서 "언젠가 자동 변환이 가능해지는 조건"과 (4)에서 "무손실 양방향이 가능해지는 조건"은 **똑같이 "정적 타입이 붙은 제한된 Luau 부분집합"** 입니다. 그래서 이 부분집합을 잘 설계하는 일 하나가 두 기능을 함께 풀 수 있습니다. 다만 Enso가 몇 년을 쏟고도 범용화하지 못한 영역이므로, 이 투자는 로드맵의 가장 마지막에 두는 것이 맞습니다. 먼저 리플렉션 → RON 스냅샷이라는 가장 단순하고 항상 정확한 기반부터 쌓으세요. 그 기반이 나머지 세 기능의 안전망이자 검증 도구가 됩니다.
