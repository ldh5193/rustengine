use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::mpsc;
use std::time::Duration;

use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandPlugin, CommandQueue, Json, json};
use engine_ecs::Name;
use engine_scene::ScenePlugin;
use engine_time::Time;

use crate::{RemotePlugin, RemoteServer, handle_line};

#[test]
fn malformed_lines_get_jsonrpc_errors() {
    let queue = CommandQueue::default();
    let sender = queue.sender();
    let text = handle_line("{not json", &sender, Box::new(drop)).unwrap();
    let value: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(value["error"]["code"], -32700);

    let text = handle_line(r#"{"jsonrpc":"2.0","id":7}"#, &sender, Box::new(drop)).unwrap();
    let value: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (value["id"].as_i64(), value["error"]["code"].as_i64()),
        (Some(7), Some(-32600))
    );
}

/// 실제 TCP로 접속해 명령을 보내고, 앱 프레임을 돌려 응답을 받는다.
#[test]
fn tcp_round_trip_through_frames() {
    let info = std::env::temp_dir().join(format!("rustengine-remote-{}.json", std::process::id()));
    let mut app = App::new();
    app.insert_resource(AppArgs {
        remote: Some(0),
        remote_info: info.clone(),
        journal_dir: std::env::temp_dir().join("rustengine-test-journal"),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(ScenePlugin)
    .add_plugins(CommandPlugin)
    .add_plugins(RemotePlugin);
    app.world_mut().spawn(Name::new("Slime"));
    let addr = app.world().resource::<RemoteServer>().unwrap().addr();
    let written: Json =
        serde_json::from_str(&engine_platform::fs::read_text(&info).unwrap()).unwrap();
    assert_eq!(written["port"], addr.port());

    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = BufReader::new(stream.try_clone().unwrap());
    engine_platform::thread::spawn_named("test-reader", move || {
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    })
    .unwrap();
    writeln!(
        stream,
        r#"{{"jsonrpc":"2.0","id":1,"method":"time.pause"}}"#
    )
    .unwrap();
    writeln!(
        stream,
        r#"{{"jsonrpc":"2.0","id":2,"method":"entity.get","params":{{"entity":"Slme"}}}}"#
    )
    .unwrap();

    let mut replies = Vec::new();
    for _ in 0..500 {
        app.update();
        while let Ok(line) = rx.try_recv() {
            replies.push(serde_json::from_str::<Json>(&line).unwrap());
        }
        if replies.len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(replies.len(), 2, "응답 2개: {replies:?}");
    assert_eq!(replies[0]["result"]["paused"], true);
    assert!(
        replies[0]["result"]["frame"].as_u64().is_some(),
        "프레임 번호 포함"
    );
    assert_eq!(replies[1]["error"]["data"]["code"], "ENTITY_NOT_FOUND");
    assert_eq!(
        replies[1]["error"]["data"]["hint"],
        json!("world.query로 목록을 확인하세요. 비슷한 이름: Slime")
    );
}
