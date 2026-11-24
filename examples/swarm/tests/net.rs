//! M8 N1: swarm 서버 1 + 클라이언트 2를 한 프로세스에서 (가상 네트워크, 지연 100ms·손실 5%).
//! 서버가 웨이브를 돌리는 동안 클라이언트가 적·총알·플레이어를 따라가고, 링크를 고치면 바이트 단위로 같아진다.

use std::path::PathBuf;

use engine::net::{
    ClientEndpoint, LinkConditioner, MemoryNetwork, NetClient, NetLink, NetServer, ServerEndpoint,
    replicated_state,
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

#[test]
fn two_clients_follow_server_waves() {
    let net = MemoryNetwork::new(5);
    net.set_conditioner(
        LinkConditioner::new(100, 0.05)
            .with_jitter(20)
            .with_burst(2.0),
    );
    let mut server = TestApp::with_args(args(), |app| {
        app.add_plugins(SwarmPlugin)
            .insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))
            .insert_resource(NetLink(net.clone()));
    });
    let mut clients: Vec<TestApp> = (1..=2)
        .map(|id| {
            let socket = net.socket(id);
            TestApp::with_args(args(), |app| {
                app.add_plugins(SwarmClientPlugin)
                    .insert_resource(NetClient::new(ClientEndpoint::connect_memory(socket, 0)));
            })
        })
        .collect();

    // 서버 플레이어는 오른쪽으로 쏘며 버틴다
    server.hold(KeyCode::ArrowRight);
    let mut saw_bullets = false;
    let mut worst = 0usize;
    for frame in 1..=900u32 {
        server.step(1);
        for client in &mut clients {
            client.step(1);
            saw_bullets |= count::<Bullet>(client) > 0;
        }
        if frame % 60 == 0 && frame > 120 {
            let expected = count::<Enemy>(&mut server);
            for client in &mut clients {
                worst = worst.max(count::<Enemy>(client).abs_diff(expected));
            }
        }
    }
    assert!(count::<Enemy>(&mut server) > 0, "웨이브가 진행 중");
    assert!(saw_bullets, "총알도 복제된다");
    assert!(worst <= 3, "적 수는 지연만큼만 어긋난다: 최대 {worst}");
    for client in &mut clients {
        assert_eq!(count::<Player>(client), 1);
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

    // 서버를 멈추고 링크를 고치면 바이트 단위로 같다
    server.command("time.pause", json!({})).unwrap();
    server.command("net.conditioner", json!({})).unwrap();
    for _ in 0..30 {
        server.step(1);
        for client in &mut clients {
            client.step(1);
        }
    }
    let expected = replicated_state(server.world());
    assert!(expected.len() > 5, "복제 엔티티 {}", expected.len());
    for client in &mut clients {
        assert_eq!(replicated_state(client.world()), expected);
    }
    let stats = server.command("net.stats", json!({})).unwrap();
    assert_eq!(
        stats["clients"].as_array().map(Vec::len),
        Some(2),
        "{stats}"
    );
}
