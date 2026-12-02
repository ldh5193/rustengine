//! 원격 제어 서버: 127.0.0.1 TCP, 한 줄에 JSON-RPC 2.0 메시지 하나로 엔진 명령을 받는다.

mod server;

use std::time::Duration;

use engine_app::{App, AppArgs, Plugin};
use engine_command::CommandQueue;
use engine_time::Time;

pub use server::{MAX_LINE, RemoteServer, SendLine, handle_line};

/// 원격 제어 기능. `--remote <PORT>`가 있을 때만 서버를 연다.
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
