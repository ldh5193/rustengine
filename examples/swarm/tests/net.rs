//! M8: swarm 서버 1 + 클라이언트 2를 한 프로세스에서 (가상 네트워크, 지연 100ms·손실 5%).
//!
//! - N1: 서버가 웨이브를 돌리는 동안 클라이언트가 적·총알·플레이어를 따라가고, 링크를 고치면 바이트 단위로 같아진다.
//! - N2: 두 클라이언트가 각자 키를 눌러 **자기** 플레이어를 움직이고 쏜다 (입력 → 서버 → 복제로 돌아옴).

use std::path::PathBuf;

use engine::net::{
    ClientEndpoint, LinkConditioner, MemoryNetwork, NetClient, NetLink, NetServer, Owner,
    ServerEndpoint, replicated_state,
};
use engine::prelude::*;
use engine_test::TestApp;
use serde_json::json;
use swarm::{Bullet, Enemy, Player, SwarmClientPlugin, SwarmPlugin, Wave};

fn args() -> AppArgs {
    AppArgs {
        assets: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        seed: 7,
        ..AppArgs::default()
    }
}

fn count<T: Component>(app: &mut TestApp) -> usize {
    app.world().query::<&T>().count()
}

struct Match {
    server: TestApp,
    clients: Vec<TestApp>,
}

impl Match {
    fn new(net: &MemoryNetwork) -> Self {
        let server = TestApp::with_args(args(), |app| {
            app.add_plugins(SwarmPlugin)
                .insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))
                .insert_resource(NetLink(net.clone()));
        });
        let clients = (1..=2)
            .map(|id| {
                let socket = net.socket(id);
                TestApp::with_args(args(), |app| {
                    app.add_plugins(SwarmClientPlugin)
                        .insert_resource(NetClient::new(ClientEndpoint::connect_memory(socket, 0)));
                })
            })
            .collect();
        Self { server, clients }
    }

    fn step(&mut self, frames: u32) {
        for _ in 0..frames {
            self.server.step(1);
            for client in &mut self.clients {
                client.step(1);
            }
        }
    }
}

/// 이 앱에서 `client` 번 클라이언트가 조종하는 플레이어의 (x, slot).
fn owned(app: &mut TestApp, client: u64) -> Option<(f64, u32)> {
    app.world()
        .query::<(&Owner, &Transform, &Player)>()
        .find(|(o, _, _)| o.client == client)
        .map(|(_, t, p)| (t.translation.x, p.slot))
}

#[test]
fn two_clients_play_together() {
    let net = MemoryNetwork::new(5);
    net.set_conditioner(
        LinkConditioner::new(100, 0.05)
            .with_jitter(20)
            .with_burst(2.0),
    );
    let mut m = Match::new(&net);

    // 클라이언트 1: 오른쪽으로 가며 위로 쏜다. 클라이언트 2: 왼쪽으로 가며 아래로 쏜다.
    m.clients[0].hold(KeyCode::D).hold(KeyCode::ArrowUp);
    m.clients[1].hold(KeyCode::A).hold(KeyCode::ArrowDown);
    m.step(30);
    let start = (owned(&mut m.server, 1), owned(&mut m.server, 2));
    let mut saw_bullets = false;
    let mut worst = 0usize;
    for frame in 1..=600u32 {
        m.step(1);
        for client in &mut m.clients {
            saw_bullets |= count::<Bullet>(client) > 0;
        }
        if frame % 60 == 0 && frame > 120 {
            let expected = count::<Enemy>(&mut m.server);
            for client in &mut m.clients {
                worst = worst.max(count::<Enemy>(client).abs_diff(expected));
            }
        }
    }

    // 서버: 두 플레이어가 각자 입력대로 움직였다 (경기장 끝까지)
    let (Some((x1, slot1)), Some((x2, slot2))) = (owned(&mut m.server, 1), owned(&mut m.server, 2))
    else {
        panic!("플레이어 배정: {start:?}");
    };
    // 먼저 연결된 쪽이 씬의 Player(0), 다음이 Player2(1) — 인사 패킷도 지터를 겪으므로 순서는 정해지지 않는다
    assert_eq!(slot1 + slot2, 1, "서로 다른 플레이어: {slot1} {slot2}");
    assert!(x1 > 250.0 && x2 < -250.0, "각자 자기 방향으로: {x1} {x2}");
    assert_eq!(count::<Player>(&mut m.server), 2);
    // 두 사람이 쏜 총알이 모두 있다 (점수는 쏜 사람에게 간다)
    let shooters: Vec<u32> = m
        .server
        .world()
        .query::<&Bullet>()
        .map(|b| b.shooter)
        .collect();
    assert!(
        shooters.contains(&0) && shooters.contains(&1),
        "{shooters:?}"
    );

    // 클라이언트: 서버가 알려 준 번호로 내 플레이어를 안다, 둘 다 보인다
    for (index, client) in (1u64..).zip(m.clients.iter_mut()) {
        let me = client.world().resource::<NetClient>().unwrap().client_id();
        assert_eq!(me, Some(index));
        assert_eq!(count::<Player>(client), 2, "두 플레이어 모두 보임");
        assert!(owned(client, index).is_some(), "내 플레이어 표시(Owner)");
        assert!(
            client
                .world()
                .query::<&Wave>()
                .next()
                .is_some_and(|w| w.number >= 1)
        );
        let c = client.world().resource::<NetClient>().unwrap();
        assert_eq!((c.stats.errors, c.mismatch), (0, false), "{:?}", c.stats);
    }
    assert!(saw_bullets, "총알도 복제된다");
    assert!(worst <= 3, "적 수는 지연만큼만 어긋난다: 최대 {worst}");

    // 서버를 멈추고 링크를 고치면 바이트 단위로 같다 (보간 지연이 지나도록 기다린다)
    m.server.command("time.pause", json!({})).unwrap();
    m.server.command("net.conditioner", json!({})).unwrap();
    m.step(40);
    let expected = replicated_state(m.server.world());
    assert!(expected.len() > 5, "복제 엔티티 {}", expected.len());
    for client in &mut m.clients {
        assert_eq!(replicated_state(client.world()), expected);
    }
    let stats = m.server.command("net.stats", json!({})).unwrap();
    assert_eq!(
        stats["clients"].as_array().map(Vec::len),
        Some(2),
        "{stats}"
    );
}

/// N3: 지연 100ms에서도 내 플레이어는 키를 누른 그 프레임에 움직이고 (예측), 서버와 같은 계산이라 보정이 없다.
/// 다른 클라이언트에게 내 플레이어는 지연 + 보간만큼 늦게 보인다.
#[test]
fn own_player_is_predicted() {
    let net = MemoryNetwork::new(8);
    net.set_conditioner(
        LinkConditioner::new(100, 0.05)
            .with_jitter(20)
            .with_burst(2.0),
    );
    let mut m = Match::new(&net);
    m.step(60);
    let me = |app: &mut TestApp| owned(app, 1).map(|(x, _)| x).unwrap();
    let (mine, server, other) = (
        me(&mut m.clients[0]),
        me(&mut m.server),
        me(&mut m.clients[1]),
    );

    m.clients[0].hold(KeyCode::D);
    m.step(1);
    assert!(me(&mut m.clients[0]) > mine, "누른 그 프레임에 움직인다");
    assert_eq!(me(&mut m.server), server, "서버는 아직 모른다");
    let mut lag = 1;
    while me(&mut m.clients[1]) <= other {
        m.step(1);
        lag += 1;
    }
    assert!(
        lag >= 10,
        "다른 사람 화면에는 지연 + 보간만큼 늦게: {lag}프레임"
    );

    m.step(90);
    m.clients[0].release(KeyCode::D);
    m.step(60);
    let client = m.clients[0].world().resource::<NetClient>().unwrap();
    assert_eq!(client.corrections(), 0, "서버와 같은 move_ship → 보정 없음");
    assert_eq!(
        me(&mut m.clients[0]).to_bits(),
        me(&mut m.server).to_bits(),
        "멈추면 서버와 같은 위치"
    );
}
