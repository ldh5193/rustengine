# M28 트윈·연출

| UE / Unity | rustengine (`engine_tween`, 기능 `tween`) |
|---|---|
| Timeline·Curve, Timeline 노드 / DOTween `DOMove`·`DOScale`·`DOColor` | `Tween { tracks: [TweenTrack { path, to, duration, ease, .. }] }` |
| Ease 함수 / DOTween `SetEase` | `Ease::{Linear, InQuad, OutQuad, InOutQuad, InCubic, OutCubic, InOutCubic, InOutSine, OutBack, OutElastic, OutBounce}` |
| `SetLoops(n, Yoyo)`, `SetDelay`, `SetRelative` | `repeat`(-1 무한)·`yoyo`·`delay`·`relative` |
| `OnComplete` | `Res<TweenEvents>.finished`, Luau `on_tween_done(self, name)` |

## 1. 동작

- 트랙 하나 = 필드 하나. 엔티티의 트랙들은 각자 진행하고, 순서는 `delay`로 만든다.
- 경로: `Transform.translation`(.x/.y/.z), `Transform.scale`, `Transform.angle`(z 회전, 도), `Sprite.color`(.r/.g/.b/.a), `Sprite.size`는 직접 읽고 쓴다. 그 밖의 등록된 컴포넌트의 수 필드(`Player.speed`, 수로 된 구조체 `Foo.offset`)는 리플렉션으로 — 단 저장하지 않는 필드(`#[reflect(skip)]`, 예: 실행 중 캐시)는 쓸 때마다 기본값이 된다.
- 시작 값은 트랙이 시작할 때(지연 뒤) 읽는다 (`from`이 없으면). `to`가 성분보다 짧으면 마지막 값을 채운다 (`[2.0]` → 모든 성분 2).
- 값 = 시작 + (끝 - 시작) × ease(이번 회차 진행), 왕복이면 홀수 회차는 거꾸로. 끝나면 마지막 값을 쓰고 `TweenEvents`에 한 번.
- 경로 오류는 트랙에 남기고(`tween.status`의 `error`) 경고 로그 한 번, 그 트랙은 끝난 것으로.

## 2. 쓰는 법

- Rust: `commands.insert(e, Tween::new(TweenTrack::to("Sprite.color", [1.0, 0.25, 0.25, 1.0], 0.08).yoyo().repeat(3).named("hit")))`, 실행 중 `tween.add(..)`, `despawn_when_done`.
- 씬: `"Tween": (tracks: [(path: "Transform.scale", to: [1.2], duration: 0.6, ease: InOutSine, yoyo: true, repeat: -1)])`.
- Luau: `tween.to(entity, "Transform.translation.y", 40, 0.3, "OutBack", "jump")`, `on_tween_done(self, name)`.
- 명령: `tween.play {"entity", "path", "to", "from"?, "duration"?, "ease"?, "delay"?, "repeat"?, "yoyo"?, "relative"?, "name"?}`, `tween.status {"entity"}`(진행·끝남·오류·지금 값), `tween.stop {"entity", "name"?}`.

## 3. 결과 (2026-12-03)

- dodge: 피격 때 우주선이 빨갛게 두 번 깜박임 (`hit_flash`).
- 테스트: Linear 0.5초 왕복 1회 — 0.25초에 절반, 끝 값까지 갔다가 처음 값으로, 끝 이벤트 한 번; 게임 컴포넌트 수 필드를 리플렉션으로 상대값 트윈, 없는 필드는 오류.
- `smoke-m28` 통과: `tween_play` InQuad +20 → 15틱에 5.00 (진행 0.50) → 45틱에 20.00·끝남 → Luau `tween.to`로 크기 8틱 1.533 (= 1 + 8/15) → 2.00.

하지 않은 것: 시퀀스 묶음 객체(지금은 `delay`로), 베지어·사용자 곡선(`Curve` 에셋), 경로를 따라 움직이기(스플라인), 회전 3축, 시간 배율 무시(일시정지 중 UI 트윈), 대량 트윈 비용 측정(리플렉션 경로는 프레임마다 값 트리를 만든다 — 많으면 직접 경로를 써야 함, 아직 재지 않음).
