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

/// 요청 줄 길이 제한: 짧은 줄은 그대로, 긴 줄은 끝까지 읽지 않고 멈춘다.
#[test]
fn line_length_is_capped() {
    use crate::server::{LineRead, read_line_limited};
    let mut input = std::io::Cursor::new(b"abc\r\nde\n0123456789AB\nlast".to_vec());
    let mut reader = BufReader::with_capacity(4, &mut input);
    let mut next = || read_line_limited(&mut reader, 10).unwrap();
    assert_eq!(next(), LineRead::Line("abc".into()));
    assert_eq!(next(), LineRead::Line("de".into()));
    assert_eq!(next(), LineRead::TooLong);
    let mut exact = BufReader::new(std::io::Cursor::new(b"0123456789\n".to_vec()));
    assert_eq!(
        read_line_limited(&mut exact, 10).unwrap(),
        LineRead::Line("0123456789".into()),
        "딱 맞는 길이는 받는다"
    );
    let mut tail = BufReader::new(std::io::Cursor::new(b"last".to_vec()));
    assert_eq!(
        read_line_limited(&mut tail, 10).unwrap(),
        LineRead::Line("last".into())
    );
    assert_eq!(read_line_limited(&mut tail, 10).unwrap(), LineRead::Eof);
}

/// 너무 긴 줄을 보내면 서버가 JSON-RPC 에러로 답하고 연결을 끊는다 (메모리를 끝없이 쓰지 않는다).
#[test]
fn oversized_request_line_drops_the_connection() {
    let info = std::env::temp_dir().join(format!(
        "rustengine-remote-long-{}.json",
        std::process::id()
    ));
    let mut app = App::new();
    app.insert_resource(AppArgs {
        remote: Some(0),
        remote_info: info,
        journal_dir: std::env::temp_dir().join("rustengine-test-journal"),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(ScenePlugin)
    .add_plugins(CommandPlugin)
    .add_plugins(RemotePlugin);
    let addr = app.world().resource::<RemoteServer>().unwrap().addr();
    let stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    // 줄바꿈 없이 제한을 넘게 보낸다. 서버가 끊으면 쓰기가 실패할 수 있다 (그래도 된다)
    engine_platform::thread::spawn_named("test-long-writer", move || {
        let chunk = vec![b'x'; 1024 * 1024];
        for _ in 0..=crate::MAX_LINE / chunk.len() {
            if writer.write_all(&chunk).is_err() {
                return;
            }
        }
        let _ = writer.flush();
    })
    .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    // 서버가 먼저 끊어 RST가 오면 응답을 못 읽을 수도 있다 → 읽었으면 에러 응답이어야 하고, 어쨌든 연결은 끝난다
    let ended = |result: std::io::Result<usize>| match result {
        Ok(n) => n == 0,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    };
    let first = reader.read_line(&mut line);
    if first.as_ref().is_ok_and(|n| *n > 0) {
        let value: Json = serde_json::from_str(&line).unwrap();
        assert_eq!(value["error"]["code"], -32600, "{line}");
        line.clear();
        assert!(ended(reader.read_line(&mut line)), "응답 뒤 연결이 끊겼다");
    } else {
        assert!(ended(first), "시간 초과가 아니라 끊겼다");
    }
}
