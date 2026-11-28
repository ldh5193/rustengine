//! N0 완료 기준: 비트 보존 직렬화, 나쁜 링크에서도 신뢰 채널이 순서대로 전부 배달, 같은 시드면 같은 결과.

use std::time::Duration;

use engine_app::Rng;
use engine_reflect::{Reflect, Value};
use engine_transform::Transform;
use glam::Quat;

use crate::codec::{DecodeError, Dictionary, from_bytes, to_bytes};
use crate::{
    ClientChannel, ClientEndpoint, LinkConditioner, MemoryNetwork, ServerChannel, ServerEndpoint,
};

fn sample_values() -> Vec<Value> {
    vec![
        Value::Unit,
        Value::Bool(true),
        Value::Int(0),
        Value::Int(-1),
        Value::Int(i128::MIN),
        Value::Int(i128::MAX),
        Value::Int(i128::from(u64::MAX)),
        Value::F32(f32::NAN),
        Value::F32(-0.0),
        Value::F64(f64::from_bits(0x7ff8_dead_beef_0001)),
        Value::F64(-0.0),
        Value::F64(f64::MIN_POSITIVE / 3.0),
        Value::String("한글 ünïcödé".to_owned()),
        Value::List(vec![Value::Int(1), Value::Option(None)]),
        Value::Tuple(vec![]),
        Value::Map(vec![(Value::String("k".into()), Value::F32(1.5))]),
        Value::Enum {
            variant: "Move".into(),
            data: Box::new(Value::Struct(vec![("x".into(), Value::F64(1.0))])),
        },
        Value::Option(Some(Box::new(Value::Option(Some(Box::new(Value::Unit)))))),
        Transform::from_xyz(1.0 / 3.0, -2.5e300, 7.0)
            .with_rotation(Quat::from_xyzw(0.0, 0.0, 0.3, 0.95).normalize())
            .to_value(),
    ]
}

/// 비트 단위 비교 (`NaN != NaN`이라 `==`로는 못 한다): 다시 인코딩한 바이트가 같은지.
fn dict() -> Dictionary {
    Dictionary::from_types([Transform::type_info()])
}

#[test]
fn codec_round_trip_preserves_bits() {
    for dict in [Dictionary::default(), dict()] {
        for value in sample_values() {
            let bytes = to_bytes(&value, &dict);
            let back = from_bytes(&bytes, &dict).unwrap_or_else(|e| panic!("{value:?}: {e}"));
            assert_eq!(to_bytes(&back, &dict), bytes, "{value:?}");
        }
    }
    let t = Transform::from_xyz(1.0 / 3.0, 2.0, 0.0);
    let bytes = to_bytes(&t.to_value(), &dict());
    let back = Transform::from_value(&from_bytes(&bytes, &dict()).unwrap()).unwrap();
    assert_eq!(back.translation.x.to_bits(), t.translation.x.to_bits());
}

#[test]
fn codec_is_compact() {
    // Transform의 순수 데이터는 52바이트 (f64×3 + f32×4 + f32×3)
    let value = Transform::from_xyz(1.0 / 3.0, 2.0 / 3.0, 0.0).to_value();
    let ron = engine_reflect::ron::to_string(&value).len();
    let plain = to_bytes(&value, &Dictionary::default()).len();
    let packed = to_bytes(&value, &dict()).len();
    assert!(dict().len() >= 7, "translation·rotation·scale·x·y·z·w");
    assert!(
        packed < plain && packed < ron,
        "사전 {packed} / 이름 그대로 {plain} / RON {ron}"
    );
    // 실측 83바이트 (이름 그대로 117, RON 161): 값마다 태그 1 + 이름 번호 1바이트가 붙는다
    assert!(packed <= 52 * 17 / 10, "데이터의 1.7배 이하: {packed}");
    // 사전이 다르면 읽지 못한다 → 같은 바이너리끼리만 통신
    assert!(from_bytes(&to_bytes(&value, &dict()), &Dictionary::default()).is_err());
}

#[test]
fn codec_rejects_hostile_input() {
    // 거대 길이 → 할당 전에 거부
    let mut huge = vec![7]; // LIST
    crate::codec::write_varint(&mut huge, u128::from(u64::MAX));
    assert!(matches!(
        from_bytes(&huge, &dict()),
        Err(DecodeError::BadLength(_))
    ));
    // 깊은 중첩 → 스택 넘침 대신 에러
    let deep = vec![13; 10_000]; // SOME SOME SOME ...
    assert_eq!(from_bytes(&deep, &dict()), Err(DecodeError::TooDeep));
    // 뒤에 남은 바이트
    assert_eq!(from_bytes(&[0, 0], &dict()), Err(DecodeError::Trailing(1)));
    // 무작위 바이트: 패닉 없이 Ok 또는 Err
    let mut rng = Rng::new(7);
    for _ in 0..20_000 {
        let len = rng.range_u32(0, 40) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| u8::try_from(rng.next_u64() & 0xff).unwrap_or(0))
            .collect();
        let _ = from_bytes(&bytes, &dict());
    }
}

#[test]
fn burst_loss_matches_configured_rate() {
    let mut link = crate::Link::new(LinkConditioner::new(0, 0.2).with_burst(4.0), 1);
    let mut runs = Vec::new();
    let mut current = 0;
    for _ in 0..100_000 {
        if link.schedule().is_empty() {
            current += 1;
        } else if current > 0 {
            runs.push(current);
            current = 0;
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "통계")]
    let (rate, mean_burst) = (
        link.dropped as f64 / link.sent as f64,
        runs.iter().sum::<u64>() as f64 / runs.len() as f64,
    );
    assert!((rate - 0.2).abs() < 0.02, "손실률 {rate}");
    assert!((mean_burst - 4.0).abs() < 0.4, "연속 손실 {mean_burst}");
}

/// 손실이 50%를 넘어도 설정한 손실률이 나온다 (burst 1이면 p가 1을 넘는다 → r을 줄여 맞춘다).
#[test]
fn high_loss_rates_are_reachable() {
    for (loss, burst) in [(0.8, 1.0), (0.95, 1.0), (0.7, 2.0), (1.0, 1.0)] {
        let mut link = crate::Link::new(LinkConditioner::new(0, loss).with_burst(burst), 3);
        for _ in 0..100_000 {
            link.schedule();
        }
        #[expect(clippy::cast_precision_loss, reason = "통계")]
        let rate = link.dropped as f64 / link.sent as f64;
        assert!(
            (rate - loss).abs() < 0.02,
            "손실 {loss}·burst {burst}: {rate}"
        );
    }
}

/// 서버가 보내는 값도 깊이 제한을 지킨다 (받는 쪽이 거부할 값은 보내지 않는다).
#[test]
fn nesting_matches_decoder_limit() {
    let wrap = |n: usize| {
        let mut v = Value::Unit;
        for _ in 0..n {
            v = Value::Option(Some(Box::new(v)));
        }
        v
    };
    let ok = wrap(crate::codec::MAX_DEPTH);
    let deep = wrap(crate::codec::MAX_DEPTH + 1);
    assert_eq!(crate::codec::nesting(&ok), crate::codec::MAX_DEPTH);
    assert!(from_bytes(&to_bytes(&ok, &dict()), &dict()).is_ok());
    assert_eq!(
        from_bytes(&to_bytes(&deep, &dict()), &dict()),
        Err(DecodeError::TooDeep)
    );
    assert!(crate::codec::fits_depth(&ok));
    assert!(!crate::codec::fits_depth(&deep));
}

const TICK: Duration = Duration::from_nanos(16_666_667);
const SERVER: u64 = 0;
const CLIENT: u64 = 1;

/// 결과: (서버→클라 신뢰 메시지가 도착한 틱 목록, 클라→서버 신뢰, 비신뢰 도착 수, 서버→클라 버린 패킷 수)
fn session(conditioner: LinkConditioner, seed: u64) -> (Vec<(u64, u32)>, Vec<u32>, usize, u64) {
    let net = MemoryNetwork::new(seed);
    net.set_conditioner(conditioner);
    let mut server = ServerEndpoint::new(net.socket(SERVER));
    let mut client = ClientEndpoint::connect_memory(net.socket(CLIENT), SERVER);
    let (mut to_client, mut to_server, mut unreliable) = (Vec::new(), Vec::new(), 0);
    let mut counter = 0u32;
    for tick in 0..60 * 60u64 {
        server.receive(TICK);
        client.receive(TICK);
        // 0.1초 동안 연결이 자리 잡은 뒤 100틱 동안 틱마다 10개씩 보낸다
        if (6..106).contains(&tick) {
            for _ in 0..10 {
                let msg = counter.to_le_bytes().to_vec();
                server
                    .renet
                    .send_message(CLIENT, ServerChannel::Updates, msg.clone());
                client.renet.send_message(ClientChannel::Events, msg);
                counter += 1;
            }
            server
                .renet
                .send_message(CLIENT, ServerChannel::Mutations, vec![0u8; 8]);
        }
        while let Some(m) = client.renet.receive_message(ServerChannel::Updates) {
            to_client.push((tick, u32::from_le_bytes(m[..4].try_into().unwrap())));
        }
        while client
            .renet
            .receive_message(ServerChannel::Mutations)
            .is_some()
        {
            unreliable += 1;
        }
        while let Some(m) = server.renet.receive_message(CLIENT, ClientChannel::Events) {
            to_server.push(u32::from_le_bytes(m[..4].try_into().unwrap()));
        }
        server.flush();
        client.flush();
        if to_client.len() == 1000 && to_server.len() == 1000 {
            break;
        }
    }
    assert!(client.renet.is_connected(), "연결 유지");
    (
        to_client,
        to_server,
        unreliable,
        net.stats(SERVER, CLIENT).dropped,
    )
}

#[test]
fn reliable_channel_survives_bad_link() {
    let bad = LinkConditioner::new(100, 0.2)
        .with_jitter(20)
        .with_burst(3.0)
        .with_duplicate(0.05);
    let (to_client, to_server, unreliable, dropped) = session(bad, 42);
    let order: Vec<u32> = to_client.iter().map(|(_, m)| *m).collect();
    assert_eq!(
        order,
        (0..1000).collect::<Vec<_>>(),
        "서버→클라 순서대로 전부"
    );
    assert_eq!(
        to_server,
        (0..1000).collect::<Vec<_>>(),
        "클라→서버 순서대로 전부"
    );
    assert!(dropped > 20, "실제로 잃었다: {dropped}");
    assert!(unreliable < 100, "비신뢰는 일부 잃는다: {unreliable}/100");
    // 마지막 메시지는 105틱에 보냈다 → 지연 100ms(6틱) 이상 걸려 도착
    let last = to_client.last().map_or(0, |(t, _)| *t);
    assert!(last >= 111, "지연이 적용됐다: {last}");

    // 완벽한 링크: 지연 없이 다음 틱에, 하나도 잃지 않음
    let (perfect, _, unreliable, dropped) = session(LinkConditioner::default(), 42);
    assert_eq!((unreliable, dropped), (100, 0));
    assert!(perfect.last().map_or(0, |(t, _)| *t) <= 107);
}

#[test]
fn same_seed_same_network_behavior() {
    let bad = LinkConditioner::new(80, 0.15)
        .with_jitter(30)
        .with_burst(2.0);
    assert_eq!(session(bad, 7), session(bad, 7), "같은 시드 → 같은 도착 틱");
    assert_ne!(
        session(bad, 7).0,
        session(bad, 8).0,
        "다른 시드 → 다른 손실"
    );
}
