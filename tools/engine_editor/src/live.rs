//! 실행 중 보기: Play 중인 게임의 엔티티 목록과 컴포넌트 값을 읽고 바로 고친다 (씬 파일은 그대로).

use std::time::{Duration, Instant};

use engine_ecs::World;
use serde_json::{Value as Json, json};

use crate::play::{self, PlaySession, PlayState};
use crate::{BottomTab, EditorState};

/// 목록을 다시 읽는 간격.
const POLL: Duration = Duration::from_millis(500);
/// 한 번에 읽는 엔티티 수.
const LIMIT: u32 = 500;

/// 실행 중인 게임의 엔티티 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEntity {
    /// 엔티티 ID (`3v0`).
    pub id: String,
    /// 이름 (없으면 빈 문자열).
    pub name: String,
    /// 씬 키 (없으면 빈 문자열).
    pub key: String,
    /// 붙은 컴포넌트 이름.
    pub components: Vec<String>,
}

impl LiveEntity {
    /// 목록에 보일 이름: 이름, 없으면 씬 키, 없으면 ID.
    #[must_use]
    pub fn label(&self) -> &str {
        [&self.name, &self.key]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or(&self.id)
    }
}

/// 실행 중 보기 상태.
#[derive(Debug, Default)]
pub struct LiveView {
    /// 게임의 엔티티들.
    pub entities: Vec<LiveEntity>,
    /// 게임의 전체 엔티티 수.
    pub count: u64,
    /// 고른 엔티티 ID.
    pub selected: Option<String>,
    /// 고른 엔티티의 컴포넌트 값 (컴포넌트 이름 → JSON).
    pub detail: Option<Json>,
    /// 마지막 실패.
    pub error: Option<String>,
    /// 목록 검색어.
    pub filter: String,
    polled: Option<Instant>,
}

fn text(row: &Json, name: &str) -> String {
    row[name].as_str().unwrap_or_default().to_owned()
}

/// 게임에서 목록과 고른 엔티티의 값을 다시 읽는다.
pub fn refresh(world: &mut World) {
    let listed = play::call(world, "world.query", &json!({ "limit": LIMIT }));
    let selected = world
        .resource::<LiveView>()
        .and_then(|l| l.selected.clone());
    let detail = selected
        .as_ref()
        .map(|id| play::call(world, "entity.get", &json!({ "entity": id })));
    let Some(live) = world.resource_mut::<LiveView>() else {
        return;
    };
    live.polled = Some(Instant::now());
    match listed {
        Ok(result) => {
            live.count = result["count"].as_u64().unwrap_or(0);
            live.entities = result["entities"].as_array().map_or_else(Vec::new, |rows| {
                rows.iter()
                    .map(|row| LiveEntity {
                        id: text(row, "id"),
                        name: text(row, "name"),
                        key: text(row, "key"),
                        components: row["components"].as_array().map_or_else(Vec::new, |c| {
                            c.iter()
                                .filter_map(|n| n.as_str().map(str::to_owned))
                                .collect()
                        }),
                    })
                    .collect()
            });
            live.error = None;
        }
        Err(e) => live.error = Some(e),
    }
    match detail {
        Some(Ok(entity)) => live.detail = Some(entity["components"].clone()),
        Some(Err(_)) => {
            live.selected = None;
            live.detail = None;
        }
        None => live.detail = None,
    }
}

/// 엔티티를 고르고(`None` = 해제) 값을 읽는다. 이름·씬 키·ID 모두 된다.
pub fn select(world: &mut World, entity: Option<String>) {
    let id = entity.and_then(
        |e| match play::call(world, "entity.get", &json!({ "entity": e })) {
            Ok(found) => found["id"].as_str().map(str::to_owned),
            Err(error) => {
                if let Some(s) = world.resource_mut::<EditorState>() {
                    s.log(format!("실행 중 보기: `{e}`를 찾지 못함: {error}"));
                }
                None
            }
        },
    );
    if let Some(live) = world.resource_mut::<LiveView>() {
        live.selected = id;
    }
    refresh(world);
}

/// 실행 중인 게임의 컴포넌트 필드 하나를 바꾼다 (`path`가 비면 컴포넌트 전체).
pub fn set(world: &mut World, entity: &str, component: &str, path: &str, value: &Json) {
    let mut params = json!({ "entity": entity, "component": component, "value": value });
    if !path.is_empty() {
        params["path"] = json!(path);
    }
    if let Err(e) = play::call(world, "component.set", &params)
        && let Some(s) = world.resource_mut::<EditorState>()
    {
        s.log(format!("실행 중 값 바꾸기 실패 ({component}.{path}): {e}"));
    }
    refresh(world);
}

/// 실행 중 탭을 보는 동안 주기적으로 다시 읽고, 게임이 끝나면 비운다 (`Update`).
pub fn tick(world: &mut World) {
    let running = world
        .resource::<PlaySession>()
        .is_some_and(|p| p.state == PlayState::Running && !p.reloading);
    let watching = world
        .resource::<EditorState>()
        .is_some_and(|s| s.bottom_tab == BottomTab::Live);
    let Some(live) = world.resource_mut::<LiveView>() else {
        return;
    };
    if !running {
        if live.polled.is_some() {
            *live = LiveView {
                filter: std::mem::take(&mut live.filter),
                ..LiveView::default()
            };
        }
        return;
    }
    if watching && live.polled.is_none_or(|t| t.elapsed() >= POLL) {
        refresh(world);
    }
}

/// 실행 중 보기 상태 JSON.
#[must_use]
pub fn to_json(world: &World) -> Json {
    let Some(live) = world.resource::<LiveView>() else {
        return Json::Null;
    };
    let entities: Vec<Json> = live
        .entities
        .iter()
        .map(|e| json!({ "id": e.id, "name": e.name, "key": e.key, "components": e.components }))
        .collect();
    json!({
        "count": live.count,
        "entities": entities,
        "selected": live.selected,
        "components": live.detail,
        "error": live.error,
    })
}
