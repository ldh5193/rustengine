//! 원격 제어 서버: 실행 중인 엔진에 다른 프로세스(MCP 브리지, 스크립트, 테스트)가 명령을 보낸다.
//!
//! UE 대응: Remote Control API (HTTP/WebSocket). 차이점: 명령은 사람용 콘솔과 같은 레지스트리를 거치고,
//! 프레임 맨 앞에서만 실행된다.
//!
//! ```text
//! 프로토콜: JSON-RPC 2.0, TCP 위에 한 줄에 메시지 하나 (줄바꿈 구분 JSON). 127.0.0.1 전용.
//!
//! → {"jsonrpc":"2.0","id":1,"method":"time.step","params":{"frames":1}}
//! ← {"jsonrpc":"2.0","id":1,"result":{"frame":212,"first_frame":212,"last_frame":212,...}}
//! → {"jsonrpc":"2.0","id":2,"method":"entity.get","params":{"entity":"Slme"}}
//! ← {"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"`Slme`라는 ...",
//!     "data":{"code":"ENTITY_NOT_FOUND","hint":"... 비슷한 이름: Slime","frame":213}}}
//! ```
//!
//! `WebSocket`이 아닌 이유: 표준 라이브러리만으로 되고(의존성 0, P14), `nc`·Python 몇 줄로도 붙을 수 있다.
//! 서버 주소는 `--remote-info` 파일(기본 `.engine/remote.json`)에 적어 MCP 브리지가 찾게 한다.

mod server;

use std::time::Duration;

use engine_app::{App, AppArgs, Plugin};
use engine_command::CommandQueue;
use engine_time::Time;

pub use server::{MAX_LINE, RemoteServer, SendLine, handle_line};

/// 원격 제어 기능. `--remote <PORT>`가 있을 때만 서버를 연다 (없으면 아무것도 하지 않음).
#[derive(Debug, Clone, Copy, Default)]
pub struct RemotePlugin;

impl Plugin for RemotePlugin {
    fn build(&self, app: &mut App) {
        let Some(args) = app.world().resource::<AppArgs>().cloned() else {
            return;
        };
        let Some(port) = args.remote else {
            return;
        };
        let Some(sender) = app
            .world()
            .resource::<CommandQueue>()
            .map(CommandQueue::sender)
        else {
            tracing::error!("원격 제어에는 CommandPlugin이 필요합니다");
            return;
        };
        match RemoteServer::start(port, sender, &args.remote_info) {
            Ok(server) => {
                tracing::info!(
                    addr = %server.addr(),
                    info = %args.remote_info.display(),
                    "원격 제어 대기 (JSON-RPC 2.0, 줄 단위)"
                );
                if args.headless {
                    // 헤드리스는 기본적으로 최대 속도로 돈다. 원격 제어 중에는 실시간으로 늦춘다.
                    app.set_headless_pacing(Some(Duration::from_nanos(
                        Time::DEFAULT_FIXED_STEP_NANOS,
                    )));
                }
                app.insert_resource(server);
            }
            Err(error) => {
                tracing::error!(port, %error, "원격 제어 서버를 열 수 없습니다");
            }
        }
    }
}

#[cfg(test)]
mod tests;
