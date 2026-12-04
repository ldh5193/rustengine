# M39 다국어·글꼴 에셋

UI 글자를 씬에 직접 적고 있어서 언어를 바꿀 수 없었다. 게임 글꼴도 시스템 한글 글꼴 하나뿐이었다.

언리얼의 String Table·Localization Dashboard(`LOCTEXT`)·Font 에셋, 유니티 Localization 패키지(String Table·Locale)·TMP 글꼴 에셋에 대응한다.

## 설계
- **문자열 표** `*.strings.ron`(UID `str_`):
  - 모양: `(locale: "ko", name: "한국어", strings: {"title.start": "시작", "title.hello": "어서 와요, {title/name_input:UiTextInput.text}"})`
  - 번역문 안에 바인딩을 써도 된다(번역문 안의 번역은 안 됨).
  - 에셋 색인의 표를 처음에 모두 읽는다. 파일이 바뀌면 그 표만 다시 읽는다(핫 리로드).
- **리소스 `Localization`**:
  - `locale`·`tables`
  - `get(key)`·`tr(key)`(없으면 키 그대로, 빠진 키로 기록)
  - `set_locale(코드 또는 이름)`
  - `with_locale("ko")`: 시작 로캘. 그 표가 없으면 처음 표.
- **UI 글자 `{@키}`**:
  - `UiText`·`UiTextInput.placeholder`·`UiDropdown` 옵션 표시에 쓸 수 있다. 값으로 묶는 원문은 그대로라 번호 바인딩은 언어와 상관없다.
  - 없으면 `{?@키}`를 보이고, `ui_tree.errors`와 `locale.status.missing`(로캘, 키)에 남긴다.
- **글꼴 에셋** `*.ttf`·`*.otf`(UID `fnt_`):
  - `UiText.font`로 고른다. 게임 UI egui 글꼴 정의에 `FontFamily::Name(경로)`로 넣는다.
  - 이 글꼴에 없는 글자는 기본 + 한글 글꼴로 이어 그린다. 등록은 다음 배치부터 쓰인다.
- **명령**: `locale.set {"locale"}`(모르는 로캘이면 있는 로캘 힌트), `locale.status {"key"?}`(지금 로캘·표·빠진 키·표 오류·글자).
- **dodge**:
  - 타이틀 글자를 모두 `{@키}`로 바꾸고 `assets/strings/ko.strings.ron`·`en.strings.ron`을 두었다.
  - 설정에 언어 드롭다운을 넣었다(`DodgeSettings.language` = 표 이름, 게임이 로캘에 맞춤).
  - 로딩 화면 글자도 번역한다.

## 결과 (2026-12-04)
| 항목 | 확인 |
|---|---|
| 테스트 (dodge `tests/locale_fonts.rs`, 임시 에셋 폴더) | `{@start}` → "시작" → `locale.set English` → "Start". 번역문 안의 바인딩 `체력 {Hero:Hero.hp}` → "체력 7". 영어 표에 없는 키는 `{?@hp}`, 없는 키 `nope`는 `{?@nope}`이고 둘 다 `locale.status.missing`에 남는다. 모르는 로캘 `fr`은 거부한다. 글꼴: egui 기본 고정폭 글꼴(Hack)을 `fonts/mono.ttf`로 쓰면 "iiiiiiii" 폭이 기본 글꼴의 1.5배를 넘는다 |
| dodge | 타이틀·설정·도움말·로딩 화면 글자를 `{@키}`로 바꿨다. 한국어·영어 표, 언어 드롭다운(`DodgeSettings.language`), 시작 로캘 `ko` |
| `smoke-m39` (AI, MCP) | 타이틀 "시작"·"보통" → `ui_set` 언어 English → "Start"·"Normal", 로캘 en, 표 2개, 빠진 키 0, UI 오류 0 |

하지 않은 것:
- 복수형·성별 규칙(ICU MessageFormat). 지금은 바인딩 값을 그대로 넣는다.
- 오른쪽에서 왼쪽으로 쓰는 언어.
- 번역 키 추출 도구(씬의 글자 → 표 초안).
- Luau `tr`.
- 게임 HUD·게임 오버 화면 글자. dodge는 타이틀과 로딩 화면만 옮겼다.
- 글꼴 크기별 미리 굽기(SDF 글꼴). egui가 크기마다 그린다.
