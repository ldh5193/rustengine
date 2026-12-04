# M35 오디오 믹서: 버스·버스 볼륨·페이드·덕킹

지금까지는 마스터 볼륨 하나뿐이라 배경 음악과 효과음을 따로 조절할 수 없었다. 대사나 효과음이 날 때 음악을 줄이는 일(덕킹)도 할 수 없었다.

언리얼의 Sound Class·Submix와 Sound Mix(덕킹), 유니티의 Audio Mixer 그룹·스냅숏·Duck Volume에 대응한다.

## 설계
- **버스**: 리소스 `AudioBuses`에 `AudioBus { name, volume_db, muted, fade, duck }`를 담는다.
  - 기본 버스는 `music`, `sfx`, `ui`이다. 이름을 처음 쓰면 0 dB로 만든다.
  - 마스터는 예전처럼 `AudioSettings`이다.
- **소리를 버스로 보내기**: `AudioSource.bus`·`PlayRequest.bus`로 정한다. 비면 `sfx`이다. `Audio::play_on("ui", clip)`도 쓸 수 있다.
  - 믹서에서는 버스마다 kira 하위 트랙을 하나 만든다. 위치 소리는 버스 트랙 아래 공간 트랙으로 간다. 그래서 버스 크기가 거리 감쇠와 곱해진다.
- **크기 바꾸기**:
  - 버스 크기는 프레임 끝(`Last`)에 트랙에 반영한다.
  - `fade`(초)가 있으면 그 시간에 걸쳐 바뀐다. dB 단위로 바뀐다.
  - `AudioBuses::fade_to(name, db, seconds)`를 쓴다.
- **덕킹** `Ducking { trigger, db, attack, release }`:
  - `trigger` 버스에서 소리가 나는 동안 이 버스를 `db`만큼 줄인다. 줄어드는 시간은 `attack`, 돌아오는 시간은 `release`이다.
  - 소리가 나는지는 재생 중인 목소리가 있는지로 정한다. 그래서 음소거한 버스의 소리도 덕킹을 일으킨다.
- **헤드리스 결정성**: 게임 시간 구동 출력이라 페이드와 덕킹도 같은 입력이면 같은 샘플이 나온다.
- **명령**:
  - `audio.bus {"name", "db"?, "muted"?, "fade"?, "duck_by"?, "duck_db"?}`
  - `audio.play`의 `bus`
  - `audio.status`의 `buses`(크기·덕킹 중·목소리 수)와 목소리별 `bus`
- **Luau**: `audio.play(clip, bus?)`, `audio.bus(name, db, fade?)`.

## 결과 (2026-12-04)
| 항목 | 확인 |
|---|---|
| 테스트 (게임 시간 구동, 소리를 듣는다) | music 버스의 반복음은 `audio.bus` -12 dB에서 진폭 0.251배가 된다. 이어서 `fade` 1초로 0 dB로 돌리면 0.5초에 중간, 1.2초에 원래 크기이다. `Ducking::by("sfx", -20)`이면 음소거한 sfx 버스에 소리가 있는 동안 0.1배가 되고, `audio.status`의 music `ducked`가 true이다 |
| swarm | `audio/music.wav`(`cargo xtask gen-sounds`가 합성한 4초 아르페지오 반복)를 music 버스로 보낸다. music 버스는 -6 dB이고 효과음(sfx) 동안 4 dB 더 줄인다(`SwarmPlugin`의 `AudioBuses`) |
| `smoke-m35` (AI, MCP, swarm) | music 버스 목소리 1개, RMS 0.024 → `audio_bus` -16 dB → 0.008(진폭 0.333배, 3자리 반올림 안에서 -10 dB). 음악 한 바퀴 뒤 같은 박자에서 잰다. `audio_play` hum(sfx) 동안 music `ducked` true, 끝난 뒤 false |

하지 않은 것:
- 버스 안의 버스(계층). 지금은 마스터 아래 한 층이다.
- 버스 효과: 리버브·필터·컴프레서. kira 효과를 버스 트랙에 붙이면 된다.
- 스냅숏(여러 버스 값을 이름으로 저장하고 바꾸기).
- 소리 우선순위와 동시 재생 수 제한.
- 다이내믹 음악(층 섞기·마디 맞춰 바꾸기).
