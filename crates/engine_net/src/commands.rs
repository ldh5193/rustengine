//! `net.*` 명령 (MCP 도구 `net_stats` 등). UE의 `stat net`, `Net PktLag`/`PktLoss`.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::{Name, World};
use engine_reflect::Reflect;

use crate::{LinkConditioner, MemoryNetwork, NetClient, NetServer};

/// 프로세스 안 가상 네트워크 핸들 (테스트·한 프로세스 실행). 있으면 `net.conditioner`가 쓴다.
#[derive(Debug, Clone)]
pub struct NetLink(pub MemoryNetwork);

fn name_of(world: &World, entity: engine_ecs::Entity) -> Json {
    world
        .get::<Name>(entity)
        .map_or(Json::Null, |n| Json::String(n.as_str().to_owned()))
}

/// 네트워크 상태: 역할, 연결, 왕복 지연(RTT), 손실, 대역폭, 복제 통계.
#[derive(Reflect, Default)]
pub struct NetStats {}

impl Command for NetStats {
    const NAME: &'static str = "net.stats";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        if let Some(server) = world.resource::<NetServer>() {
            let renet = &server.endpoint.renet;
            let clients: Vec<Json> = server
                .clients()
                .into_iter()
                .map(|id| {
                    json!({
                        "id": id,
                        "rtt_ms": renet.rtt(id) * 1000.0,
                        "packet_loss": renet.packet_loss(id),
                        "sent_bytes_per_sec": renet.bytes_sent_per_sec(id),
                        "received_bytes_per_sec": renet.bytes_received_per_sec(id),
                    })
                })
                .collect();
            let s = server.stats;
            return Ok(json!({
                "role": "server", "tick": server.tick(), "clients": clients,
                "address": server.endpoint.local_addr().map(|a| a.to_string()),
                "entities": server.entities().count(),
                "updates": s.updates, "mutations": s.mutations, "resent": s.resent,
            }));
        }
        if let Some(client) = world.resource::<NetClient>() {
            let renet = &client.endpoint.renet;
            let s = client.stats;
            return Ok(json!({
                "role": "client", "connected": renet.is_connected(),
                "server_tick": client.server_tick(), "entities": client.entities().count(),
                "rtt_ms": renet.rtt() * 1000.0, "packet_loss": renet.packet_loss(),
                "sent_bytes_per_sec": renet.bytes_sent_per_sec(),
                "received_bytes_per_sec": renet.bytes_received_per_sec(),
                "updates": s.updates, "mutations": s.mutations, "stale": s.stale,
                "buffered": s.buffered, "errors": s.errors, "mismatch": client.mismatch,
                "client_id": client.client_id(), "input_ack": client.input_ack(),
                "corrections": client.corrections(),
            }));
        }
        Ok(json!({ "role": "offline" }))
    }
}

/// 복제 중인 엔티티 목록: 네트워크 ID ↔ 로컬 엔티티 ↔ 이름.
#[derive(Reflect, Default)]
pub struct NetEntities {}

impl Command for NetEntities {
    const NAME: &'static str = "net.entities";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let pairs: Vec<(crate::NetId, engine_ecs::Entity)> =
            if let Some(server) = world.resource::<NetServer>() {
                server.entities().collect()
            } else if let Some(client) = world.resource::<NetClient>() {
                client.entities().collect()
            } else {
                Vec::new()
            };
        let list: Vec<Json> = pairs
            .into_iter()
            .map(|(id, e)| json!({ "net_id": id.to_string(), "entity": e.to_string(), "name": name_of(world, e) }))
            .collect();
        Ok(json!({ "count": list.len(), "entities": list }))
    }
}

/// 가상 네트워크의 지연·지터·손실을 바꾼다 (모든 링크). 인자를 모두 빼면 완벽한 링크.
#[derive(Reflect, Default)]
pub struct NetConditioner {
    /// 한 방향 지연 (ms)
    latency_ms: Option<u32>,
    /// 지터 (ms)
    jitter_ms: Option<u32>,
    /// 평균 손실률 0~1
    loss: Option<f64>,
    /// 평균 연속 손실 길이 (패킷)
    burst: Option<f64>,
}

impl Command for NetConditioner {
    const NAME: &'static str = "net.conditioner";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let conditioner = LinkConditioner::new(
            u64::from(self.latency_ms.unwrap_or(0)),
            self.loss.unwrap_or(0.0),
        )
        .with_jitter(u64::from(self.jitter_ms.unwrap_or(0)))
        .with_burst(self.burst.unwrap_or(1.0));
        // 가상 네트워크면 모든 링크에, 실제 UDP면 이 프로세스가 **보내는** 패킷에 (양쪽에 걸면 왕복)
        let applied = if let Some(NetLink(net)) = ctx.world.resource::<NetLink>() {
            net.set_conditioner(conditioner);
            "memory"
        } else if let Some(server) = ctx.world.resource_mut::<NetServer>()
            && server.endpoint.set_conditioner(conditioner)
        {
            "udp-server-outgoing"
        } else if let Some(client) = ctx.world.resource_mut::<NetClient>()
            && client.endpoint.set_conditioner(conditioner)
        {
            "udp-client-outgoing"
        } else {
            return Err(CommandError::new(
                codes::UNSUPPORTED,
                "네트워크 역할이 없습니다 (--serve / --connect)",
            ));
        };
        Ok(json!({
            "latency_ms": conditioner.latency.as_millis(), "jitter_ms": conditioner.jitter.as_millis(),
            "loss": conditioner.loss, "burst": conditioner.burst, "applied": applied,
        }))
    }
}
