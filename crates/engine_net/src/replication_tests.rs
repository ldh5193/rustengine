//! N1 완료 기준 (엔진 수준): 서버 1 + 클라이언트 2를 한 프로세스에서, 나쁜 링크로 돌린 뒤
//! 링크를 고치면 두 클라이언트의 복제 엔티티가 서버와 **바이트 단위로** 같아진다. 지운 엔티티는 남지 않는다.

use engine_app::{App, AppArgs, ClockMode, Stage};
use engine_ecs::{Component, Entity, Name, With, World};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::Transform;

use crate::{
    ClientEndpoint, LinkConditioner, MemoryNetwork, NetClient, NetLink, NetPlugin, NetServer,
    ReplicationAppExt, ServerEndpoint,
};

/// 움직이는 테스트 물체.
#[derive(Component, Reflect, Default, Debug, Clone, PartialEq)]
struct Mover {
    speed: f64,
    age: u32,
}

/// 가끔 붙었다 떨어지는 컴포넌트 (구조 변경 시험).
#[derive(Component, Reflect, Default, Debug, Clone, PartialEq)]
struct Glow {
    level: f32,
}

/// 서버 전용 상태 (복제하지 않음).
#[derive(Component, Reflect, Default, Debug, Clone, PartialEq)]
struct Secret {
    code: u32,
}

/// 클라이언트에만 등록된 컴포넌트 (사전 불일치 시험).
#[derive(Component, Reflect, Default)]
struct OnlyOnClient {
    x: u8,
}

/// 서버 게임이 멈췄는지 (수렴 확인용).
struct Frozen(bool);

fn base(args: AppArgs) -> App {
    let mut app = App::new();
    app.insert_resource(args)
        .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
        .add_plugins(engine_scene::ScenePlugin)
        .add_plugins(engine_command::CommandPlugin)
        .add_plugins(engine_transform::TransformPlugin)
        .add_plugins(NetPlugin)
        .register_component::<Mover>()
        .register_component::<Glow>()
        .register_component::<Secret>();
    app
}

fn args(name: &str) -> AppArgs {
    AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir()
            .join(format!("rustengine-net-{name}-{}", std::process::id())),
        ..AppArgs::default()
    }
}

/// 서버 게임: 프레임마다 물체를 움직이고, 5프레임마다 하나 만들고, 오래된 것은 지우고, `Glow`를 붙였다 뗀다.
fn server_game(world: &mut World) {
    if world.resource::<Frozen>().is_some_and(|f| f.0) {
        return;
    }
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let mut expired = Vec::new();
    let mut toggles = Vec::new();
    for (entity, transform, mover) in world.query::<(Entity, &mut Transform, &mut Mover)>() {
        transform.translation.x += mover.speed / 60.0;
        mover.age += 1;
        if mover.age > 200 {
            expired.push(entity);
        } else if mover.age % 37 == 0 {
            toggles.push(entity);
        }
    }
    for entity in expired {
        world.despawn(entity);
    }
    for entity in toggles {
        if world.remove::<Glow>(entity).is_none() {
            #[expect(clippy::cast_precision_loss, reason = "테스트 값")]
            world.insert(
                entity,
                Glow {
                    level: frame as f32 * 0.5,
                },
            );
        }
    }
    if frame.is_multiple_of(5) {
        let small = |n: u64| f64::from(u32::try_from(n).unwrap_or(0));
        let speed = small(frame % 13) * 7.0 - 40.0;
        world.spawn((
            Name::new(format!("Mover{frame}")),
            Transform::from_xyz(0.0, small(frame % 50), 0.0),
            Mover { speed, age: 0 },
            Secret { code: 7 },
        ));
    }
}

struct Session {
    net: MemoryNetwork,
    server: App,
    clients: Vec<App>,
}

fn session(seed: u64) -> Session {
    let net = MemoryNetwork::new(seed);
    let mut server = base(args("server"));
    server
        .insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))
        .insert_resource(NetLink(net.clone()))
        .insert_resource(Frozen(false))
        .replicate::<Mover>()
        .replicate_exclude("Secret")
        .add_systems(Stage::Update, server_game);
    let clients = (1..=2)
        .map(|id| {
            let mut app = base(args(&format!("client{id}")));
            app.insert_resource(NetClient::new(ClientEndpoint::connect_memory(
                net.socket(id),
                0,
            )));
            app
        })
        .collect();
    Session {
        net,
        server,
        clients,
    }
}

impl Session {
    fn run(&mut self, frames: u32) {
        for _ in 0..frames {
            self.server.update();
            for client in &mut self.clients {
                client.update();
            }
        }
    }
}

fn mirror(world: &mut World) -> crate::ReplicatedState {
    crate::replicated_state(world)
}

#[test]
fn clients_converge_to_server_under_bad_link() {
    let mut s = session(11);
    s.net.set_conditioner(
        LinkConditioner::new(100, 0.1)
            .with_jitter(30)
            .with_burst(3.0),
    );
    s.run(400);
    let server_count = s
        .server
        .world()
        .resource::<NetServer>()
        .unwrap()
        .entities()
        .count();
    assert!(server_count > 30, "물체가 충분히 있다: {server_count}");
    for client in &s.clients {
        let c = client.world().resource::<NetClient>().unwrap();
        assert!(c.stats.mutations > 1000, "값이 계속 흘렀다: {:?}", c.stats);
        assert_eq!(c.stats.errors, 0, "{:?}", c.stats);
        assert!(!c.mismatch);
    }
    let moving = s.server.world().resource::<NetServer>().unwrap().stats;

    // 서버 게임을 멈추고 링크를 고치면 수렴한다 (확인 대기 + 지연이 빠질 시간)
    s.server.world_mut().insert_resource(Frozen(true));
    s.net.set_conditioner(LinkConditioner::default());
    s.run(30);
    // 값이 멈추면 확인이 올 때까지 같은 값을 다시 보낸다 (잃었을 수도 있으니까)
    let stopped = s.server.world().resource::<NetServer>().unwrap().stats;
    assert!(
        stopped.resent > moving.resent,
        "멈춘 값은 확인 전까지 다시 간다: {moving:?} → {stopped:?}"
    );
    let expected = mirror(s.server.world_mut());
    assert_eq!(expected.len(), server_count);
    for client in &mut s.clients {
        assert_eq!(mirror(client.world_mut()), expected, "클라이언트 = 서버");
        let extra = client
            .world_mut()
            .query_filtered::<Entity, With<crate::Replicated>>()
            .count();
        assert_eq!(extra, expected.len(), "지운 엔티티가 남지 않음");
        // 서버 전용 컴포넌트는 오지 않는다
        assert_eq!(client.world_mut().query::<&Secret>().count(), 0);
    }
}

#[test]
fn values_arrive_with_latency_only() {
    // 손실 없이 지연 50ms(3프레임): 클라이언트 위치 = 서버의 몇 프레임 전 위치
    let mut s = session(3);
    s.net.set_conditioner(LinkConditioner::new(50, 0.0));
    s.run(60);
    let probe = |world: &mut World| -> Option<f64> {
        world
            .query::<(&Name, &Transform)>()
            .find(|(n, _)| n.as_str() == "Mover5")
            .map(|(_, t)| t.translation.x)
    };
    let server_x = probe(s.server.world_mut()).unwrap();
    let client_x = probe(s.clients[0].world_mut()).unwrap();
    // Mover5: 속도 = 5*7-40 = -5 → 프레임당 -1/12. 네트워크 3~5프레임 + 보간 지연 6프레임
    let lag = (client_x - server_x) * 12.0;
    assert!((8.5..=11.5).contains(&lag), "뒤처진 프레임 {lag}");
}

fn mover5_x(world: &mut World) -> Option<f64> {
    world
        .query::<(&Name, &Transform)>()
        .find(|(n, _)| n.as_str() == "Mover5")
        .map(|(_, t)| t.translation.x)
}

/// 프레임마다 Mover5가 움직인 거리 (60프레임).
fn steps(s: &mut Session) -> Vec<f64> {
    let mut xs = Vec::new();
    for _ in 0..60 {
        s.run(1);
        xs.extend(mover5_x(s.clients[0].world_mut()));
    }
    xs.windows(2).map(|w| w[1] - w[0]).collect()
}

/// 지터·버스트 손실에서도 원격 물체가 일정하게 움직인다 (보간). 보간을 끄면 멈칫거린다.
#[test]
fn interpolation_smooths_jittery_arrivals() {
    let bad = LinkConditioner::new(80, 0.15)
        .with_jitter(40)
        .with_burst(3.0);
    let expected = -5.0 / 60.0;

    let mut smooth = session(21);
    smooth.net.set_conditioner(bad);
    smooth.run(100);
    let worst = steps(&mut smooth)
        .iter()
        .map(|d| (d - expected).abs() / expected.abs())
        .fold(0.0, f64::max);
    assert!(
        worst < 0.35,
        "보간: 한 프레임 이동량이 일정 (최대 오차 {worst:.2})"
    );

    let mut raw = session(21);
    raw.net.set_conditioner(bad);
    for client in &mut raw.clients {
        client
            .world_mut()
            .resource_mut::<NetClient>()
            .unwrap()
            .interpolation_delay = 0.0;
    }
    raw.run(100);
    let raw_steps = steps(&mut raw);
    let stalls = raw_steps.iter().filter(|d| d.abs() < 1e-12).count();
    assert!(
        stalls >= 5,
        "보간 없이는 값이 안 온 프레임마다 멈춘다: {stalls}번"
    );
}

/// 테스트 입력.
#[derive(Reflect, Default, Debug, Clone, PartialEq)]
struct Steer {
    frame: u32,
}

/// 손실이 커도 입력이 서버에 도착하고, 옛 입력으로 되돌아가지 않는다.
#[test]
fn inputs_reach_server_in_order() {
    let mut s = session(9);
    s.net.set_conditioner(
        LinkConditioner::new(60, 0.3)
            .with_jitter(30)
            .with_burst(2.0),
    );
    let mut seen = Vec::new();
    for frame in 1..=240u32 {
        s.clients[0]
            .world_mut()
            .resource_mut::<NetClient>()
            .unwrap()
            .set_input(&Steer { frame }, 1.0 / 60.0);
        s.run(1);
        let server = s.server.world().resource::<NetServer>().unwrap();
        if let Some(input) = server.input::<Steer>(1) {
            seen.push((frame, input.frame));
        }
    }
    assert_eq!(
        s.clients[0]
            .world()
            .resource::<NetClient>()
            .unwrap()
            .client_id(),
        Some(1),
        "서버가 알려 준 내 번호"
    );
    assert!(seen.windows(2).all(|w| w[1].1 >= w[0].1), "되돌아가지 않음");
    let (frame, latest) = *seen.last().unwrap();
    assert!(
        frame - latest <= 12,
        "최근 입력이 지연만큼만 늦다: {frame} vs {latest}"
    );
    assert!(
        s.server
            .world()
            .resource::<NetServer>()
            .unwrap()
            .input::<Steer>(2)
            .is_none(),
        "입력을 안 보낸 클라이언트"
    );
}

#[test]
fn different_component_sets_are_detected() {
    let net = MemoryNetwork::new(1);
    let mut server = base(args("mm-server"));
    server
        .insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))
        .replicate::<Mover>()
        .add_systems(Stage::Update, server_game)
        .insert_resource(Frozen(false));
    let mut client = base(args("mm-client"));
    client
        .register_component::<OnlyOnClient>()
        .insert_resource(NetClient::new(ClientEndpoint::connect_memory(
            net.socket(1),
            0,
        )));
    for _ in 0..30 {
        server.update();
        client.update();
    }
    let c = client.world().resource::<NetClient>().unwrap();
    assert!(c.mismatch, "사전이 다르면 알아챈다");
    assert_eq!(c.entities().count(), 0, "복제를 멈춘다");
}

/// N4: 실제 UDP(127.0.0.1) + netcode 연결로 서버 1 + 클라이언트 2. 연결되고, 복제되고, 서버가 준 번호 = netcode 번호.
#[test]
fn udp_clients_connect_and_replicate() {
    use crate::{UdpClientSocket, UdpServerSocket, protocol_id};
    let protocol = protocol_id("replication-test");
    let socket = UdpServerSocket::bind("127.0.0.1:0".parse().unwrap(), protocol).unwrap();
    let addr = crate::Socket::local_addr(&socket).unwrap();
    let mut server = base(args("udp-server"));
    server
        .insert_resource(NetServer::new(ServerEndpoint::new(socket)))
        .insert_resource(Frozen(false))
        .replicate::<Mover>()
        .replicate_exclude("Secret")
        .add_systems(Stage::Update, server_game);
    let mut ids = Vec::new();
    let mut clients: Vec<App> = (1..=2)
        .map(|seed| {
            let socket = UdpClientSocket::connect(addr, protocol, seed).unwrap();
            ids.push(socket.client_id());
            let mut app = base(args(&format!("udp-client{seed}")));
            app.insert_resource(NetClient::new(ClientEndpoint::connect(
                socket,
                crate::SERVER_PEER,
            )));
            app
        })
        .collect();
    for _ in 0..240 {
        server.update();
        for client in &mut clients {
            client.update();
        }
        // 실제 소켓: 같은 프로세스여도 OS를 거치므로 아주 잠깐 양보
        std::thread::yield_now();
    }
    let s = server.world().resource::<NetServer>().unwrap();
    assert_eq!(s.clients().len(), 2, "둘 다 연결");
    let expected = s.entities().count();
    assert!(expected > 20);
    for (client, id) in clients.iter_mut().zip(&ids) {
        let c = client.world().resource::<NetClient>().unwrap();
        assert!(c.endpoint.renet.is_connected());
        assert_eq!(
            c.client_id(),
            Some(*id),
            "서버가 부르는 번호 = netcode 번호"
        );
        assert_eq!(c.stats.errors, 0);
        let seen = c.entities().count();
        assert!(
            seen.abs_diff(expected) <= 2,
            "복제: 서버 {expected} / 클라이언트 {seen}"
        );
    }
}
