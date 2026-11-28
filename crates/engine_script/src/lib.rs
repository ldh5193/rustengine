//! Luau 스크립팅 (설계 §4.9, P13): 엔티티에 `.luau` 스크립트를 붙여 게임 로직을 쓴다.
//!
//! ```lua
//! --!strict
//! -- assets/scripts/coin.luau  (씬: "Script": (source: (path: "scripts/coin.luau")))
//! local Coin = {}
//!
//! function Coin.on_start(self: Entity)
//!     self.phase = self.Transform.translation.x * 0.05   -- 컴포넌트가 아닌 이름 = 엔티티별 상태
//! end
//!
//! function Coin.on_update(self: Entity, dt: number)
//!     local s = 1 + 0.15 * math.sin(time.elapsed() * 4 + self.phase)
//!     self.Transform.scale.x = s                          -- Rust 컴포넌트를 그대로 읽고 쓴다
//! end
//!
//! return Coin
//! ```
//!
//! | 항목 | 동작 | UE 대응 |
//! |---|---|---|
//! | 바인딩 | 수작업 없음 — 씬에 등록된 컴포넌트(리플렉션)가 곧 스크립트 API | `UPROPERTY(BlueprintReadWrite)` 자동화 |
//! | 실행 | `Update` 스테이지, 엔티티마다 `on_start`(처음 한 번)·`on_update(self, dt)` | 액터 `BeginPlay`·`Tick` |
//! | 기다리기 | `on_start`·`task.spawn` 안에서 `wait(초)` — 게임 시간 기준, 일시정지 중엔 멈춤 | `Delay` 노드·타이머 |
//! | 리로드 | 파일을 저장하면 다음 프레임에 새 코드. **엔티티별 상태(`self.x`)는 유지** | 블루프린트 컴파일 (PIE 유지) |
//! | 오류 | 그 스크립트만 멈추고 로그 (`파일:줄`). 고쳐서 저장하면 다시 돈다. 게임은 계속 | 블루프린트 런타임 에러 |
//! | 무한 루프 | 한 번 호출이 0.25초를 넘으면 중단 | 블루프린트 무한 루프 감지 |
//! | 샌드박스 | 파일·OS 접근 없음, 전역 표는 읽기 전용, 스크립트마다 별도 전역 | — |
//! | 승격 | `port.skeleton`으로 Rust 골격 → 본문 이식 → `app.port_script::<C>(경로)` → `engine_test::port_difftest`로 동등성 확인 | 블루프린트 → C++ |
//! | 확장 | 다른 플러그인이 `add_script_function`(예: `physics.raycast`)·`add_script_callback`(예: `on_collision_start`)으로 더함 | `UFUNCTION(BlueprintCallable)`, 블루프린트 이벤트 |
//! | 타입 | `script.types`가 `.d.luau`(luau-lsp 정의 파일) 생성 → 에디터 자동완성·`--!strict` 검사 | 블루프린트 핀 타입 |
//!
//! Luau ↔ Rust 경계 비용(측정, Windows x64 릴리스): Luau→Rust 함수 호출 ≈ 43ns, Rust→Luau ≈ 63ns.
//! 엔티티 수천 개를 매 프레임 도는 로직은 Rust 시스템으로 (설계 §4.9.1 "경계 비용").

mod commands;
pub mod convert;
mod extend;
pub mod port;
pub mod types;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_input::Actions;
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, TypeRegistry};
use engine_time::Time;
use mlua::{Function, Lua, MultiValue, Table, Value as LuaValue, VmState};

pub use commands::{PortSkeleton, ScriptCheck, ScriptEval, ScriptList, ScriptReload, ScriptTypes};
pub use extend::{ScriptCallbacks, ScriptExtendExt, ScriptFn, ScriptFunctions, ScriptValue};
pub use port::{ScriptAppExt, ScriptPorts};

use crate::convert::{from_lua, to_lua};

/// 엔티티에 붙이는 Luau 스크립트.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct Script {
    /// 스크립트 에셋 (예: scripts/coin.luau). 모듈 표를 돌려줘야 한다: `on_start(self)`, `on_update(self, dt)`
    pub source: AssetRef,
}

/// 한 번 호출의 시간 한도. 넘으면 무한 루프로 보고 중단한다.
const CALL_BUDGET: Duration = Duration::from_millis(250);

const PRELUDE: &str = include_str!("prelude.luau");

/// 불러온 스크립트 모듈 하나.
struct Module {
    path: String,
    exports: Option<Table>,
    /// 마지막 오류 (컴파일 또는 실행).
    error: Option<String>,
    /// 실행 오류로 멈췄는지 (파일을 고치면 풀린다).
    halted: bool,
    version: u32,
}

/// Luau 가상 머신과 프렐류드가 돌려준 내부 함수.
struct Vm {
    lua: Lua,
    api: Table,
    proxy: Function,
    flush: Function,
    discard: Function,
    forget: Function,
    ids: Function,
    start: Function,
    tick: Function,
    update: Function,
    make_ext: Function,
    /// 확장 이름공간 표 (`physics` 등). 스크립트 전역 → 이 표 → 엔진 전역 순으로 찾는다.
    extras: Table,
    /// `extras`에 설치한 확장 함수 수.
    installed: usize,
    deadline: Arc<AtomicU64>,
    epoch: Instant,
}

/// 스크립트 실행기 리소스.
pub struct ScriptRuntime {
    vm: Vm,
    modules: BTreeMap<AssetId, Module>,
    started: HashSet<Entity>,
}

fn runtime_error(message: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(message.into())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "엔티티 ID(세대<<32 | 인덱스)는 세대가 2^21 미만이면 f64로 정확"
)]
fn id_of(entity: Entity) -> f64 {
    entity.to_bits() as f64
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "id_of의 역변환"
)]
pub(crate) fn entity_of(id: f64) -> Entity {
    let bits = id as u64;
    Entity::from_raw(bits as u32, (bits >> 32) as u32)
}

fn live(world: &World, id: f64) -> Option<Entity> {
    let entity = entity_of(id);
    world.contains(entity).then_some(entity)
}

/// 오류 메시지를 한 덩어리로 (호출 스택 줄은 들여쓴다).
fn describe(error: &mlua::Error) -> String {
    let text = error.to_string();
    text.trim()
        .strip_prefix("runtime error: ")
        .unwrap_or(text.trim())
        .to_owned()
}

impl Vm {
    fn new() -> mlua::Result<Self> {
        let lua = Lua::new();
        let api = lua.create_table()?;
        let internals: Table = lua
            .load(PRELUDE)
            .set_name("=engine/prelude.luau")
            .call(api.clone())?;
        lua.sandbox(true)?;
        let extras = lua.create_table()?;
        let extras_meta = lua.create_table()?;
        extras_meta.raw_set("__index", lua.globals())?;
        extras.set_metatable(Some(extras_meta))?;
        let deadline = Arc::new(AtomicU64::new(u64::MAX));
        let epoch = Instant::now();
        let watch = Arc::clone(&deadline);
        lua.set_interrupt(move |_| {
            let now = u64::try_from(epoch.elapsed().as_micros()).unwrap_or(u64::MAX);
            if now > watch.load(Ordering::Relaxed) {
                return Err(runtime_error(format!(
                    "스크립트 한 번 호출이 {}ms를 넘었습니다 (무한 루프?)",
                    CALL_BUDGET.as_millis()
                )));
            }
            Ok(VmState::Continue)
        });
        Ok(Self {
            proxy: internals.get("proxy")?,
            flush: internals.get("flush")?,
            discard: internals.get("discard")?,
            forget: internals.get("forget")?,
            ids: internals.get("ids")?,
            start: internals.get("start")?,
            tick: internals.get("tick")?,
            update: internals.get("update")?,
            make_ext: internals.get("make_ext")?,
            extras,
            installed: 0,
            lua,
            api,
            deadline,
            epoch,
        })
    }

    fn arm(&self) {
        let limit = self.epoch.elapsed() + CALL_BUDGET;
        self.deadline.store(
            u64::try_from(limit.as_micros()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }

    fn disarm(&self) {
        self.deadline.store(u64::MAX, Ordering::Relaxed);
    }

    /// 새로 등록된 확장 함수를 이름공간 표에 넣는다 (`physics.raycast` → `api.ext("physics.raycast", ...)`).
    fn install(&mut self, functions: &ScriptFunctions) -> mlua::Result<()> {
        if functions.len() == self.installed {
            return Ok(());
        }
        for (namespace, list) in &functions.namespaces {
            let table = if let Some(table) = self.extras.raw_get::<Option<Table>>(*namespace)? {
                table
            } else {
                let table = self.lua.create_table()?;
                self.extras.raw_set(*namespace, table.clone())?;
                table
            };
            table.set_readonly(false);
            for function in list {
                let wrapper: Function = self
                    .make_ext
                    .call(format!("{namespace}.{}", function.name))?;
                table.raw_set(function.name, wrapper)?;
            }
            table.set_readonly(true);
        }
        self.installed = functions.len();
        Ok(())
    }

    /// 스크립트마다 따로 쓰는 전역 표 (읽기 전용 엔진 전역을 물려받는다).
    fn environment(&self) -> mlua::Result<Table> {
        let env = self.lua.create_table()?;
        let meta = self.lua.create_table()?;
        meta.raw_set("__index", self.extras.clone())?;
        env.set_metatable(Some(meta))?;
        Ok(env)
    }

    /// 소스를 실행해 결과를 돌려준다 (모듈 로드, `script.eval`).
    fn run_chunk(&self, name: &str, source: &str) -> mlua::Result<LuaValue> {
        let env = self.environment()?;
        self.arm();
        let result = self
            .lua
            .load(source)
            .set_name(format!("={name}"))
            .set_environment(env)
            .eval::<LuaValue>();
        self.disarm();
        result
    }

    /// 월드에 닿는 엔진 함수를 `api` 표에 채운 상태로 `body`를 실행한다. 함수는 이 호출이 끝나면 무효가 된다.
    #[expect(
        clippy::too_many_lines,
        reason = "엔진 API 함수 표 — 함수마다 짧은 블록 하나"
    )]
    fn scoped<R>(
        &self,
        world: &mut World,
        registry: &TypeRegistry,
        functions: &ScriptFunctions,
        body: impl FnOnce(&RefCell<&mut World>) -> mlua::Result<R>,
    ) -> mlua::Result<R> {
        let cell = RefCell::new(world);
        let w = &cell;
        self.lua.scope(|scope| {
            let api = &self.api;
            api.raw_set(
                "get",
                scope.create_function(move |lua, (id, name): (f64, String)| {
                    let world = w.borrow();
                    let (Some(registration), Some(entity)) =
                        (registry.get(&name), live(&world, id))
                    else {
                        return Ok(LuaValue::Nil);
                    };
                    match registration.value_of(&world, entity) {
                        Some(value) => to_lua(lua, &value),
                        None => Ok(LuaValue::Nil),
                    }
                })?,
            )?;
            api.raw_set(
                "set",
                scope.create_function(move |_, (id, name, value): (f64, String, LuaValue)| {
                    let mut world = w.borrow_mut();
                    let Some(registration) = registry.get(&name) else {
                        return Err(runtime_error(format!(
                            "`{name}`은(는) 등록된 컴포넌트가 아닙니다"
                        )));
                    };
                    let Some(entity) = live(&world, id) else {
                        return Ok(());
                    };
                    let template = registration
                        .value_of(&world, entity)
                        .unwrap_or_else(|| registration.default_value().clone());
                    let new = from_lua(&value, &template, "")
                        .map_err(|e| runtime_error(format!("{name}.{e}")))?;
                    if new != template {
                        registration
                            .insert(&mut world, entity, &new)
                            .map_err(|e| runtime_error(format!("{name}: {e}")))?;
                    }
                    Ok(())
                })?,
            )?;
            api.raw_set(
                "has",
                scope.create_function(move |_, (id, name): (f64, String)| {
                    let world = w.borrow();
                    Ok(registry
                        .get(&name)
                        .zip(live(&world, id))
                        .is_some_and(|(registration, entity)| registration.present(&world, entity)))
                })?,
            )?;
            api.raw_set(
                "is_component",
                scope.create_function(move |_, name: String| Ok(registry.get(&name).is_some()))?,
            )?;
            api.raw_set(
                "find",
                scope.create_function(move |_, name: String| {
                    let mut world = w.borrow_mut();
                    Ok(engine_command::resolve_entity(&mut world, &name)
                        .ok()
                        .map(id_of))
                })?,
            )?;
            api.raw_set(
                "spawn",
                scope.create_function(move |_, components: Table| {
                    let mut world = w.borrow_mut();
                    let entity = world.spawn_empty();
                    let mut fill = || -> mlua::Result<()> {
                        for pair in components.pairs::<String, LuaValue>() {
                            let (name, value) = pair?;
                            let Some(registration) = registry.get(&name) else {
                                return Err(runtime_error(format!(
                                    "spawn: `{name}`은(는) 등록된 컴포넌트가 아닙니다"
                                )));
                            };
                            let full = from_lua(&value, registration.default_value(), "")
                                .map_err(|e| runtime_error(format!("spawn: {name}.{e}")))?;
                            registration
                                .insert(&mut world, entity, &full)
                                .map_err(|e| runtime_error(format!("spawn: {name}: {e}")))?;
                        }
                        Ok(())
                    };
                    match fill() {
                        Ok(()) => Ok(id_of(entity)),
                        Err(error) => {
                            world.despawn(entity);
                            Err(error)
                        }
                    }
                })?,
            )?;
            api.raw_set(
                "despawn",
                scope.create_function(move |_, id: f64| {
                    let mut world = w.borrow_mut();
                    if let Some(entity) = live(&world, id) {
                        world.despawn_recursive(entity);
                    }
                    Ok(())
                })?,
            )?;
            api.raw_set(
                "each",
                scope.create_function(move |_, name: String| {
                    let world = w.borrow();
                    let Some(registration) = registry.get(&name) else {
                        return Ok(Vec::new());
                    };
                    Ok(world
                        .iter_entities()
                        .filter(|&e| registration.present(&world, e))
                        .map(id_of)
                        .collect::<Vec<f64>>())
                })?,
            )?;
            api.raw_set(
                "id_string",
                scope.create_function(move |_, id: f64| Ok(entity_of(id).to_string()))?,
            )?;
            api.raw_set(
                "pressed",
                scope.create_function(move |_, action: String| {
                    Ok(w.borrow()
                        .resource::<Actions>()
                        .is_some_and(|a| a.pressed(&action)))
                })?,
            )?;
            api.raw_set(
                "just_pressed",
                scope.create_function(move |_, action: String| {
                    Ok(w.borrow()
                        .resource::<Actions>()
                        .is_some_and(|a| a.just_pressed(&action)))
                })?,
            )?;
            api.raw_set(
                "axis",
                scope.create_function(move |_, (negative, positive): (String, String)| {
                    Ok(w.borrow()
                        .resource::<Actions>()
                        .map_or(0.0, |a| a.axis(&negative, &positive)))
                })?,
            )?;
            api.raw_set(
                "elapsed",
                scope.create_function(move |_, ()| {
                    Ok(w.borrow()
                        .resource::<Time>()
                        .map_or(0.0, Time::elapsed_secs))
                })?,
            )?;
            api.raw_set(
                "frame",
                scope.create_function(move |_, ()| {
                    Ok(w.borrow().resource::<Time>().map_or(0, Time::frame))
                })?,
            )?;
            api.raw_set(
                "random",
                scope.create_function(move |_, ()| {
                    // 엔진 시드(`--seed`)의 난수 — 저널 재생·동등성 검사에서 같은 값이 나온다
                    #[expect(clippy::cast_precision_loss, reason = "53비트만 써서 [0, 1) 실수로")]
                    Ok(w.borrow_mut()
                        .resource_mut::<engine_app::Rng>()
                        .map_or(0.0, |r| (r.next_u64() >> 11) as f64 / (1u64 << 53) as f64))
                })?,
            )?;
            let proxy = &self.proxy;
            api.raw_set(
                "ext",
                scope.create_function(move |lua, (name, args): (String, MultiValue)| {
                    let Some(function) = functions.find(&name) else {
                        return Err(runtime_error(format!("`{name}` 확장 함수가 없습니다")));
                    };
                    let values = args
                        .iter()
                        .map(|v| extend::from_lua(v, 0))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| runtime_error(format!("{name}: {e}")))?;
                    let result = {
                        let mut world = w.borrow_mut();
                        (function.call)(&mut world, &values)
                    };
                    match result {
                        Ok(value) => extend::to_lua(lua, proxy, &value),
                        Err(error) => Err(runtime_error(format!("{name}: {error}"))),
                    }
                })?,
            )?;
            api.raw_set(
                "log",
                scope.create_function(move |_, (level, message): (String, String)| {
                    match level.as_str() {
                        "error" => tracing::error!(target: "script", "{message}"),
                        "warn" => tracing::warn!(target: "script", "{message}"),
                        _ => tracing::info!(target: "script", "{message}"),
                    }
                    Ok(())
                })?,
            )?;
            body(w)
        })
    }
}

impl ScriptRuntime {
    /// 새 실행기 (Luau VM + 프렐류드 + 샌드박스).
    ///
    /// # Errors
    /// 프렐류드를 실행할 수 없으면 (엔진 버그).
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            vm: Vm::new().map_err(|e| describe(&e))?,
            modules: BTreeMap::new(),
            started: HashSet::new(),
        })
    }

    /// (경로, 버전, 오류) 목록 — `script.list`.
    pub fn modules(&self) -> impl Iterator<Item = (AssetId, &str, u32, Option<&str>)> {
        self.modules
            .iter()
            .map(|(id, m)| (*id, m.path.as_str(), m.version, m.error.as_deref()))
    }

    /// 지워진 엔티티의 스크립트 상태를 버린다: 스크립트가 붙었던 엔티티뿐 아니라 Luau에 건넨 모든 엔티티 객체
    /// (`world.spawn`·`world.find`·`world.each`·확장 함수 결과)도. 안 그러면 객체·상태가 쌓이기만 한다.
    fn forget_dead(&mut self, world: &World) {
        self.started.retain(|&e| world.contains(e));
        let held: Vec<f64> = match self.vm.ids.call::<Vec<f64>>(()) {
            Ok(ids) => ids,
            Err(error) => {
                tracing::error!(target: "script", "엔티티 객체 목록을 얻지 못했습니다: {}", describe(&error));
                return;
            }
        };
        for id in held {
            if live(world, id).is_none() {
                let _ = self.vm.forget.call::<()>(id);
            }
        }
    }

    /// Luau가 붙잡고 있는 엔티티 객체 수 (테스트·진단용).
    #[cfg(test)]
    fn held_entities(&self) -> usize {
        self.vm.ids.call::<Vec<f64>>(()).map_or(0, |ids| ids.len())
    }

    /// 한 프레임: 바뀐 파일 리로드 → 스크립트가 붙은 엔티티마다 실행.
    #[expect(
        clippy::too_many_arguments,
        reason = "한 프레임 실행에 필요한 입력 묶음 (내부 함수)"
    )]
    fn frame(
        &mut self,
        world: &mut World,
        registry: &TypeRegistry,
        functions: &ScriptFunctions,
        changed: &[AssetId],
        targets: &[(Entity, AssetId)],
        callbacks: Vec<(Entity, &'static str, Vec<ScriptValue>)>,
        dt: f32,
    ) {
        let Self {
            vm,
            modules,
            started,
        } = self;
        if let Err(error) = vm.install(functions) {
            tracing::error!(target: "script", "확장 함수 설치 실패: {}", describe(&error));
        }
        let vm = &*vm;
        let result = vm.scoped(world, registry, functions, |cell| {
            for &id in changed {
                load_module(vm, modules, cell, id);
            }
            for &(entity, id) in targets {
                if !modules.contains_key(&id) {
                    load_module(vm, modules, cell, id);
                }
                call_module(vm, modules, started, cell, entity, id, dt);
            }
            for (entity, name, args) in callbacks {
                // targets는 엔티티 번호순으로 정렬돼 있다
                let Ok(index) =
                    targets.binary_search_by_key(&entity.to_bits(), |(e, _)| e.to_bits())
                else {
                    continue;
                };
                let id = targets[index].1;
                if started.contains(&entity) {
                    call_callback(vm, modules, cell, entity, id, name, args);
                }
            }
            Ok(())
        });
        if let Err(error) = result {
            tracing::error!(target: "script", "스크립트 실행 준비 실패: {}", describe(&error));
        }
    }

    /// 실행 중인 월드에서 Luau 코드를 실행하고 결과를 돌려준다 (`script.eval`).
    ///
    /// # Errors
    /// 컴파일·실행 오류 메시지.
    pub fn eval(&mut self, world: &mut World, code: &str) -> Result<serde_json::Value, String> {
        let Some(registry) = world.remove_resource::<TypeRegistry>() else {
            return Err("TypeRegistry가 없습니다".to_owned());
        };
        let functions = world
            .remove_resource::<ScriptFunctions>()
            .unwrap_or_default();
        if let Err(error) = self.vm.install(&functions) {
            tracing::error!(target: "script", "확장 함수 설치 실패: {}", describe(&error));
        }
        let vm = &self.vm;
        let result = vm.scoped(world, &registry, &functions, |_| {
            let value = vm.run_chunk("eval", code);
            match value {
                Ok(value) => {
                    vm.flush.call::<()>(())?;
                    Ok(Ok(convert::to_json(&value)))
                }
                Err(error) => {
                    let _ = vm.discard.call::<()>(());
                    Ok(Err(describe(&error)))
                }
            }
        });
        world.insert_resource(registry);
        world.insert_resource(functions);
        result.map_err(|e| describe(&e))?
    }

    /// 불러온 스크립트를 모두 다시 불러온다 (`script.reload`). 다시 불러온 모듈 수.
    pub fn reload_all(&mut self, world: &mut World) -> usize {
        let ids: Vec<AssetId> = self.modules.keys().copied().collect();
        let Some(registry) = world.remove_resource::<TypeRegistry>() else {
            return 0;
        };
        let functions = world
            .remove_resource::<ScriptFunctions>()
            .unwrap_or_default();
        self.frame(world, &registry, &functions, &ids, &[], Vec::new(), 0.0);
        world.insert_resource(registry);
        world.insert_resource(functions);
        ids.len()
    }
}

/// 모듈을 (다시) 불러온다. 실패하면 이전 버전을 그대로 쓴다.
fn load_module(
    vm: &Vm,
    modules: &mut BTreeMap<AssetId, Module>,
    world: &RefCell<&mut World>,
    id: AssetId,
) {
    let (path, source) = {
        let mut world = world.borrow_mut();
        let Some(server) = world.resource_mut::<AssetServer>() else {
            return;
        };
        let path = server
            .entry(id)
            .map_or_else(|| format!("{id:?}"), |e| e.path.clone());
        let source = server.read_text(id);
        (path, source)
    };
    let module = modules.entry(id).or_insert_with(|| Module {
        path: path.clone(),
        exports: None,
        error: None,
        halted: false,
        version: 0,
    });
    module.path.clone_from(&path);
    let result = source.and_then(|text| match vm.run_chunk(&path, &text) {
        Ok(LuaValue::Table(exports)) => Ok(exports),
        Ok(other) => Err(format!(
            "{path}: 스크립트는 모듈 표를 돌려줘야 합니다 (`return Module`), 받은 값: {}",
            convert::lua_kind(&other)
        )),
        Err(error) => Err(describe(&error)),
    });
    match result {
        Ok(exports) => {
            module.version += 1;
            if module.version > 1 {
                tracing::info!(target: "script", path, version = module.version, "스크립트 리로드");
            }
            module.exports = Some(exports);
            module.error = None;
            module.halted = false;
        }
        Err(error) => {
            if module.exports.is_some() {
                tracing::error!(target: "script", path, "스크립트 컴파일 실패 — 이전 버전으로 계속 실행: {error}");
            } else {
                tracing::error!(target: "script", path, "스크립트 컴파일 실패: {error}");
            }
            module.error = Some(error);
        }
    }
}

/// 엔티티 하나의 스크립트를 실행한다 (처음이면 `on_start`, 그리고 `on_update`).
fn call_module(
    vm: &Vm,
    modules: &mut BTreeMap<AssetId, Module>,
    started: &mut HashSet<Entity>,
    world: &RefCell<&mut World>,
    entity: Entity,
    id: AssetId,
    dt: f32,
) {
    // 대상 목록은 프레임 처음에 모았다: 그 뒤 다른 스크립트가 지운 엔티티는 건너뛴다 (`started`에도 넣지 않음)
    if !world.borrow().contains(entity) {
        return;
    }
    let Some(module) = modules.get_mut(&id) else {
        return;
    };
    let Some(exports) = module.exports.as_ref().filter(|_| !module.halted) else {
        return;
    };
    let first = started.insert(entity);
    let mut start_failed = false;
    vm.arm();
    let result = (|| -> mlua::Result<()> {
        let id = id_of(entity);
        let this: Table = vm.proxy.call(id)?;
        if first {
            if let Some(start) = exports.get::<Option<Function>>("on_start")? {
                start_failed = true;
                vm.start.call::<()>((id, start, this.clone()))?;
                start_failed = false;
            }
        } else {
            vm.tick.call::<()>(id)?;
        }
        if let Some(update) = exports.get::<Option<Function>>("on_update")? {
            vm.update.call::<()>((id, update, this, dt))?;
        }
        vm.flush.call::<()>(())
    })();
    vm.disarm();
    if let Err(error) = result {
        if start_failed {
            // on_start가 끝까지 돌지 못했다: 고쳐 저장하면(리로드) 다시 on_start부터
            started.remove(&entity);
        }
        halt(vm, module, world, entity, &error);
    }
}

/// 실행 오류: 캐시를 버리고 그 스크립트를 멈춘다.
fn halt(
    vm: &Vm,
    module: &mut Module,
    world: &RefCell<&mut World>,
    entity: Entity,
    error: &mlua::Error,
) {
    let _ = vm.discard.call::<()>(());
    let message = describe(error);
    let name = world
        .borrow()
        .get::<engine_ecs::Name>(entity)
        .map_or_else(|| entity.to_string(), |n| n.as_str().to_owned());
    tracing::error!(
        target: "script",
        path = module.path,
        entity = name,
        "스크립트 오류 — 이 스크립트를 멈춥니다 (파일을 고쳐 저장하면 다시 실행): {message}"
    );
    module.error = Some(message);
    module.halted = true;
}

/// 엔티티 스크립트의 콜백 하나를 코루틴으로 부른다 (`on_collision_start(self, other)` 등, 안에서 `wait` 가능).
fn call_callback(
    vm: &Vm,
    modules: &mut BTreeMap<AssetId, Module>,
    world: &RefCell<&mut World>,
    entity: Entity,
    id: AssetId,
    name: &str,
    args: Vec<ScriptValue>,
) {
    // 이번 프레임 앞쪽 스크립트가 지운 엔티티에는 콜백을 보내지 않는다
    if !world.borrow().contains(entity) {
        return;
    }
    let Some(module) = modules.get_mut(&id) else {
        return;
    };
    let Some(exports) = module.exports.as_ref().filter(|_| !module.halted) else {
        return;
    };
    let Ok(Some(callback)) = exports.get::<Option<Function>>(name) else {
        return;
    };
    vm.arm();
    let result = (|| -> mlua::Result<()> {
        let id = id_of(entity);
        let this: Table = vm.proxy.call(id)?;
        let mut values = vec![
            LuaValue::Number(id),
            LuaValue::Function(callback),
            LuaValue::Table(this),
        ];
        for arg in &args {
            values.push(extend::to_lua(&vm.lua, &vm.proxy, arg)?);
        }
        vm.start.call::<()>(MultiValue::from_iter(values))?;
        vm.flush.call::<()>(())
    })();
    vm.disarm();
    if let Err(error) = result {
        halt(vm, module, world, entity, &error);
    }
}

// ---------------------------------------------------------------- 플러그인

/// 스크립팅 기능: `Script` 컴포넌트 등록, `Update`에서 스크립트 실행, `script.*` 명령.
/// `--export-schema`가 있으면 같은 폴더에 `engine.d.luau`(타입 정의)도 쓴다.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScriptPlugin;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        match ScriptRuntime::new() {
            Ok(runtime) => {
                app.insert_resource(runtime);
            }
            Err(error) => {
                tracing::error!(%error, "Luau 실행기를 만들 수 없습니다 (스크립트 꺼짐)");
                return;
            }
        }
        app.register_component::<Script>()
            .add_systems(Stage::Update, run_scripts)
            .register_command::<ScriptList>()
            .register_command::<ScriptReload>()
            .register_command::<ScriptCheck>()
            .register_command::<ScriptEval>()
            .register_command::<ScriptTypes>()
            .register_command::<PortSkeleton>();
        if !app.world().contains_resource::<ScriptPorts>() {
            app.insert_resource(ScriptPorts::default());
        }
        if !app.world().contains_resource::<ScriptFunctions>() {
            app.insert_resource(ScriptFunctions::default());
        }
        if !app.world().contains_resource::<ScriptCallbacks>() {
            app.insert_resource(ScriptCallbacks::default());
        }
        let export = app
            .world()
            .resource::<AppArgs>()
            .and_then(|a| a.export_schema.clone());
        if let Some(schema) = export {
            let path = schema.with_file_name("engine.d.luau");
            app.add_startup_system(move |world: &mut World| {
                if let Err(error) = types::write(world, &path) {
                    tracing::error!(path = %path.display(), %error, "Luau 타입 정의를 쓸 수 없습니다");
                }
            });
        }
    }
}

/// `Update`: 스크립트가 붙은 엔티티마다 실행한다.
fn run_scripts(world: &mut World) {
    let changed = world
        .resource_mut::<AssetServer>()
        .map_or_else(Vec::new, |s| s.take_changed("script"));
    let mut targets: Vec<(Entity, AssetRef)> = world
        .query::<(Entity, &Script)>()
        .map(|(e, s)| (e, s.source.clone()))
        .collect();
    let callbacks = world
        .resource_mut::<ScriptCallbacks>()
        .map_or_else(Vec::new, |q| std::mem::take(&mut q.pending));
    if targets.is_empty() && changed.is_empty() {
        return;
    }
    // 실행 순서 고정 (결정성): 엔티티 번호순
    targets.sort_by_key(|(e, _)| e.to_bits());
    let mut resolved: Vec<(Entity, AssetId)> = match world.resource_mut::<AssetServer>() {
        Some(server) => targets
            .iter()
            .filter_map(|(e, r)| server.resolve(r).map(|id| (*e, id)))
            .collect(),
        None => return,
    };
    port::swap_ported(world, &mut resolved);
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let (Some(mut runtime), Some(registry)) = (
        world.remove_resource::<ScriptRuntime>(),
        world.remove_resource::<TypeRegistry>(),
    ) else {
        return;
    };
    let functions = world
        .remove_resource::<ScriptFunctions>()
        .unwrap_or_default();
    runtime.forget_dead(world);
    runtime.frame(
        world, &registry, &functions, &changed, &resolved, callbacks, dt,
    );
    world.insert_resource(registry);
    world.insert_resource(functions);
    world.insert_resource(runtime);
}

#[cfg(test)]
mod tests;
