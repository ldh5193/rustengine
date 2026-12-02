//! 클라이언트 예측 테스트.

use engine_app::{App, AppArgs, ClockMode, Stage};
use engine_ecs::{Component, Entity, Name, With, World};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::Transform;

use crate::{
    ClientEndpoint, LinkConditioner, MemoryNetwork, NetClient, NetPlugin, NetServer, Owner,
    PredictionAppExt, ReplicationAppExt, ServerEndpoint,
};

#[derive(Component, Reflect, Default, Debug, Clone, PartialEq)]
struct Pilot {
    speed: f64,
}

#[derive(Reflect, Default, Debug, Clone, PartialEq)]
struct Thrust {
    dx: f32,
}

fn fly(world: &mut World, ship: Entity, input: &Thrust, dt: f32) {
    let speed = world.get::<Pilot>(ship).map_or(0.0, |p| p.speed);
    if let Some(t) = world.get_mut::<Transform>(ship) {
        t.translation.x =
            (t.translation.x + f64::from(input.dx) * speed * f64::from(dt)).clamp(-300.0, 300.0);
    }
}

struct Rooted(bool);

fn server_fly(world: &mut World) {
    let Some(ship) = world.query_filtered::<Entity, With<Pilot>>().next() else {
        return;
    };
    let moves = world
        .resource_mut::<NetServer>()
        .map_or_else(Vec::new, |s| s.take_inputs::<Thrust>(1));
    if world.resource::<Rooted>().is_some_and(|r| r.0) {
        return;
    }
    for (_, dt, input) in moves {
        fly(world, ship, &input, dt);
    }
}

fn app(name: &str) -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir()
            .join(format!("rustengine-predict-{name}-{}", std::process::id())),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_transform::TransformPlugin)
    .add_plugins(NetPlugin)
    .register_component::<Pilot>();
    app
}

struct Duel {
    server: App,
    client: App,
}

fn duel(conditioner: LinkConditioner, seed: u64) -> Duel {
    let net = MemoryNetwork::new(seed);
    net.set_conditioner(conditioner);
    let mut server = app("server");
    server
        .insert_resource(NetServer::new(ServerEndpoint::new(net.socket(0))))
        .replicate::<Pilot>()
        .add_systems(Stage::Update, server_fly);
    server.world_mut().spawn((
        Name::new("Ship"),
        Transform::default(),
        Pilot { speed: 120.0 },
        Owner { client: 1 },
    ));
    let mut client = app("client");
    client
        .insert_resource(NetClient::new(ClientEndpoint::connect_memory(
            net.socket(1),
            0,
        )))
        .predict::<Thrust>(fly);
    Duel { server, client }
}

fn ship_x(app: &mut App) -> Option<f64> {
    app.world_mut()
        .query_filtered::<&Transform, With<Pilot>>()
        .next()
        .map(|t| t.translation.x)
}

impl Duel {
    fn frame(&mut self, dx: f32) {
        self.server.update();
        if let Some(client) = self.client.world_mut().resource_mut::<NetClient>() {
            client.set_input(&Thrust { dx }, 1.0 / 60.0);
        }
        self.client.update();
    }

    fn client(&self) -> &NetClient {
        self.client.world().resource::<NetClient>().unwrap()
    }
}

#[test]
fn prediction_is_immediate_and_needs_no_correction() {
    for seed in 1..=8 {
        immediate_without_correction(seed);
    }
}

fn immediate_without_correction(seed: u64) {
    let mut d = duel(
        LinkConditioner::new(100, 0.1)
            .with_jitter(20)
            .with_burst(2.0),
        seed,
    );
    for _ in 0..40 {
        d.frame(0.0);
    }
    let before = ship_x(&mut d.client).unwrap();
    d.frame(1.0);
    let client_now = ship_x(&mut d.client).unwrap();
    let server_now = ship_x(&mut d.server).unwrap();
    assert!(
        client_now > before,
        "입력한 그 프레임에 움직인다: {before} → {client_now}"
    );
    assert!((server_now - before).abs() < 1e-12, "서버는 아직 모른다");

    let mut lag = 0;
    while ship_x(&mut d.server).unwrap() <= before {
        d.frame(1.0);
        lag += 1;
    }
    assert!(lag >= 5, "서버는 지연만큼 늦다: {lag}프레임");
    for _ in 0..60 {
        d.frame(1.0);
    }
    for _ in 0..30 {
        d.frame(-1.0);
    }
    for _ in 0..40 {
        d.frame(0.0);
    }
    let (client_x, server_x) = (
        ship_x(&mut d.client).unwrap(),
        ship_x(&mut d.server).unwrap(),
    );
    assert_eq!(
        client_x.to_bits(),
        server_x.to_bits(),
        "멈추면 서버와 비트 단위로 같다"
    );
    assert_eq!(
        d.client().corrections(),
        0,
        "같은 함수·같은 입력 → 보정 없음 (시드 {seed})"
    );
    assert!(d.client().input_ack() > 100, "서버가 입력을 처리했다");
}

#[test]
fn server_authority_corrects_the_prediction() {
    let mut d = duel(LinkConditioner::new(80, 0.0), 17);
    for _ in 0..40 {
        d.frame(0.0);
    }
    for _ in 0..30 {
        d.frame(1.0);
    }
    if let Some(t) = d
        .server
        .world_mut()
        .query_filtered::<&mut Transform, With<Pilot>>()
        .next()
    {
        t.translation.x -= 50.0;
    }
    for _ in 0..30 {
        d.frame(1.0);
    }
    for _ in 0..30 {
        d.frame(0.0);
    }
    assert!(d.client().corrections() >= 1, "보정이 일어났다");
    let (client_x, server_x) = (
        ship_x(&mut d.client).unwrap(),
        ship_x(&mut d.server).unwrap(),
    );
    assert_eq!(
        client_x.to_bits(),
        server_x.to_bits(),
        "보정 후 서버와 같다"
    );
}

#[test]
fn unchanged_server_value_still_corrects_the_prediction() {
    let mut d = duel(LinkConditioner::new(80, 0.0), 5);
    for _ in 0..40 {
        d.frame(0.0);
    }
    d.server.world_mut().insert_resource(Rooted(true));
    for _ in 0..30 {
        d.frame(1.0);
    }
    for _ in 0..30 {
        d.frame(0.0);
    }
    let (client_x, server_x) = (
        ship_x(&mut d.client).unwrap(),
        ship_x(&mut d.server).unwrap(),
    );
    assert_eq!(
        server_x.to_bits(),
        0.0f64.to_bits(),
        "서버에서는 움직이지 않았다"
    );
    assert!(d.client().corrections() >= 1, "보정이 일어났다");
    assert_eq!(
        client_x.to_bits(),
        server_x.to_bits(),
        "보정 후 서버와 같다: {client_x}"
    );
}
