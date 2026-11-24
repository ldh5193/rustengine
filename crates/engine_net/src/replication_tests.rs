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
    // Mover5: 속도 = 5*7-40 = -5 → 프레임당 -1/12. 3~5프레임 뒤처짐
    let lag = (client_x - server_x) * 12.0;
    assert!((3.0..=5.5).contains(&lag), "뒤처진 프레임 {lag}");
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
