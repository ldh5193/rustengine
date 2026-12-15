//! 명령 입력줄: 한 줄을 엔진 명령으로 실행하고 결과를 로그에 남긴다.

use engine_command::{CommandRegistry, Json, Source, json};
use engine_ecs::World;

use super::common::log;
use crate::play::{self, PlaySession, PlayState};

/// 로그에 남기는 결과의 최대 줄 수.
const MAX_LINES: usize = 40;

/// 에디터 프로세스의 명령을 바로 실행한다.
fn run_local(world: &mut World, name: &str, params: &Json) -> Result<Json, String> {
    let Some(registry) = world.remove_resource::<CommandRegistry>() else {
        return Err("명령 레지스트리가 없습니다".to_owned());
    };
    let result = registry.execute(world, Source::Local, name, params);
    world.insert_resource(registry);
    result.map_err(|e| match e.hint {
        Some(hint) => format!("{} ({}) — {hint}", e.message, e.code),
        None => format!("{} ({})", e.message, e.code),
    })
}

/// `이름 {JSON 인자}` 한 줄을 실행한다: `editor.*`와 게임이 돌지 않을 때는 에디터에서, 그 밖에는 실행 중인 게임에서.
pub(super) fn run(world: &mut World, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    log(world, format!("> {line}"));
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let params = if rest.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str::<Json>(rest) {
            Ok(params) => params,
            Err(e) => {
                log(world, format!("인자가 JSON이 아닙니다: {e}"));
                return;
            }
        }
    };
    let playing = world
        .resource::<PlaySession>()
        .is_some_and(|p| p.state == PlayState::Running);
    let result = if playing && !name.starts_with("editor.") {
        play::call(world, name, &params)
    } else {
        run_local(world, name, &params)
    };
    match result {
        Ok(value) => {
            let text = serde_json::to_string_pretty(&value).unwrap_or_default();
            let total = text.lines().count();
            for row in text.lines().take(MAX_LINES) {
                log(world, row.to_owned());
            }
            if total > MAX_LINES {
                log(world, format!("… ({}줄 더)", total - MAX_LINES));
            }
        }
        Err(e) => log(world, format!("실패: {e}")),
    }
}
