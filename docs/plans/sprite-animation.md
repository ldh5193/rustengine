# M19 스프라이트 애니메이션 + 아틀라스

로드맵(`docs/plans/roadmap.md`)의 첫 단계. 2D 게임에서 가장 크게 빠진 기능인 플립북 애니메이션을 넣는다.

| UE (Paper2D) | rustengine |
|---|---|
| Sprite (텍스처 안 영역) | `Sprite.rect` (`ImageRect`, 픽셀, 왼쪽 위 기준. 크기 0 = 이미지 전체) |
| Sprite Sheet 임포트 / Flipbook 에셋 | `*.sheet.ron` 하나에 이미지·격자 자르기·클립 (UID `sht_`) |
| PaperFlipbookComponent | `SpriteAnimator` 컴포넌트 (`engine_anim`, 기능 `anim`) |
| Flipbook 키프레임 이벤트 / Anim Notify | 클립 `events` → `AnimationEvents` 리소스, Luau `on_animation_event(self, name, clip)` |

## 1. 형식

```ron
(
    image: (uid: "img_1246db78", path: "images/ship.png"),
    grid: (cell: (x: 16.0, y: 16.0), columns: 4, rows: 1, margin: (x: 0.0, y: 0.0), spacing: (x: 0.0, y: 0.0)),
    rects: [(x: 0.0, y: 40.0, w: 8.0, h: 8.0)],
    clips: [
        (name: "idle", frames: [0, 1], fps: 4.0),
        (name: "hit", frames: [2, 3], mode: Once, durations: [0.05, 0.1], events: [(frame: 1, name: "flash")]),
    ],
)
```

- 프레임 번호: 격자 칸(왼쪽 위부터 행 우선), 그 뒤 `rects`.
- `mode`: `Loop`(기본) / `Once`(마지막 프레임에서 멈추고 `end` 이벤트) / `PingPong`(양 끝 반복 없이 되돌아옴).
- 빠진 필드는 기본값. 읽을 때 검사: 없는 프레임, 같은 클립 이름, 빈 클립, `durations` 수, 클립 밖 이벤트.

## 2. 실행

- `SpriteAnimator { sheet, clip, speed, playing, step, time }`. `clip`을 바꾸면 처음부터, 같은 클립이면 이어서 (`play()`). Luau에서는 `self.SpriteAnimator.clip = "walk"`.
- `PostUpdate`에서 게임 시간(`Time::delta_secs`)으로 진행 → 일시정지·배속·헤드리스 고정 틱을 따르고 결정적이다. 큰 `dt`는 여러 프레임을 한 번에 넘기며 지나간 이벤트를 모두 낸다.
- `Sprite`가 없으면 붙이고, `Sprite.image`·`rect`를 프레임으로 바꾼다. `Sprite.size`가 0이면 프레임 크기.
- 시트는 처음 쓸 때 읽고 파일을 저장하면 다시 읽는다 (실패하면 이전 시트 유지). 애니메이터마다 시트 참조를 붙잡아 두어 매 프레임 해시 찾기를 하지 않는다.
- `step`·`time`은 씬·라이브 스냅샷에 저장되어 복원 후 같은 프레임에서 이어진다.

## 3. 렌더 품질

- 선형 필터 이미지는 프레임 영역을 반 텍셀 안쪽으로 잘라 이웃 프레임이 번지지 않는다.
- 최근접 필터(픽셀 아트)는 자르지 않는다: 3배 확대에서도 텍셀이 같은 크기로 보인다.

## 4. 명령·도구

- `anim.play {"entity", "clip"?, "restart"?, "speed"?}` — 없는 클립이면 `INVALID_VALUE` + 있는 클립 목록 힌트.
- `anim.status {"entity"?}` — 클립·시트 프레임 번호·`rect`·`time`·`finished`·시트의 클립 목록, 시트 오류. 엔티티를 빼면 전체 목록.
- `rengine asset check`가 `*.sheet.ron`을 검사(형식·이미지 존재), `rengine asset mv`가 시트 안 이미지 경로도 바꾼다.
- 에디터: 에셋 패널 `[시트]`, 뷰포트로 끌어 놓으면 첫 클립을 재생하는 엔티티(`Sprite` 첫 프레임 + `SpriteAnimator`), 미리 보기에서 재생, 선택 범위 = 프레임 크기.

## 5. 결과 (2026-12-02)

- dodge 우주선: `images/ship.png`를 16×16 4프레임 띠로 (0번은 원래 그림과 같다), `ship.sheet.ron`의 `idle`(4fps 배기 깜박임)·`thrust`(12fps 긴 불꽃), `steer`가 움직이면 `thrust`.
- 테스트: `engine_anim` 단위 5개 (격자·rects 프레임 순서와 기본값, 시트 오류 모두 보고, 반복 진행·이벤트, 한 번 재생 `end` 한 번, 핑퐁 순서), dodge 시나리오 1개 (대기 0 → 16틱 뒤 1, W를 누르면 thrust 프레임 2부터, 떼면 idle 0).
- `smoke-m19` 통과 (3.3초): 클립 목록 → idle 0 → 15틱 뒤 1, 우주선 주변 픽셀 36개 바뀜(시트 4픽셀 × 3배 확대²), 가운데 [70, 140, 255] 그대로 → W 누름 = thrust 프레임 2 → 없는 클립 = `INVALID_VALUE`·목록 힌트 → 시트 수정 0.3초 뒤 다시 읽음 → `asset check` 통과.
- 비용 (릴리스, 애니메이터 1만 개): `animate` 프레임당 0.23 ms (23 ns/개). 처음 구현(매 프레임 시트 해시 찾기 + 별도 읽기 시스템) 0.59 ms에서 줄였다. 남은 비용은 클립·시트 이름이 바뀌었는지 보는 문자열 비교의 메모리 접근.

하지 않은 것: 프레임별 피벗·충돌 모양, Aseprite JSON 가져오기, 에디터 시트 편집기(격자 미리 보기·클립 재생 UI), 클립 블렌드(2D에서는 불필요), 병렬 진행(1만 개 0.23 ms라 아직 불필요).
