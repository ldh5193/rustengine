//! 승격 동등성 검사 (`port.difftest`, 설계 §4.9 P11): 같은 게임을 Luau 버전과 Rust 버전으로 나란히 돌려
//! 매 프레임 모든 컴포넌트를 비교한다. 처음 어긋난 프레임·엔티티·필드를 알려 준다.
//!
//! ```ignore
//! #[test]
//! fn chaser_port_matches_luau() {
//!     let report = port_difftest(args(), |app| { app.add_plugins(SwarmPlugin); }, 600, 1e-4, |app, frame| {
//!         if frame == 10 { app.hold(KeyCode::D); }
//!     });
//!     assert!(report.matches(), "{report}");
//! }
//! ```
//!
//! 두 앱 모두 헤드리스·고정 시간이라, Luau와 Rust가 같은 일을 하면 같은 프레임에 같은 값이 나온다.

use std::fmt;

use engine::prelude::*;
use engine::reflect::Value;
use engine::scene::TypeRegistry;
use engine::script::{Script, ScriptPorts};

use crate::TestApp;

/// 처음 어긋난 곳.
#[derive(Debug, Clone)]
pub struct Mismatch {
    /// 프레임.
    pub frame: u64,
    /// 엔티티 (이름 또는 ID).
    pub entity: String,
    /// 컴포넌트와 필드 경로 (`Transform.translation.x`).
    pub path: String,
    /// Luau 버전의 값.
    pub luau: String,
    /// Rust 버전의 값.
    pub rust: String,
}

/// 비교 결과.
#[derive(Debug, Clone)]
pub struct PortReport {
    /// 돌린 프레임 수.
    pub frames: u64,
    /// 비교한 (엔티티, 컴포넌트) 수 (모든 프레임 합).
    pub compared: usize,
    /// 승격된 스크립트 (경로, Rust 컴포넌트).
    pub ports: Vec<(String, String)>,
    /// Luau 버전에서 승격 대상 스크립트가 실제로 붙어 있던 엔티티 수 (0이면 검사가 의미 없음).
    pub covered: usize,
    /// 가장 큰 실수 차이.
    pub max_error: f64,
    /// 처음 어긋난 곳 (없으면 같음).
    pub mismatch: Option<Mismatch>,
}

impl PortReport {
    /// 끝까지 같았고, 승격 대상이 실제로 돌았는지.
    #[must_use]
    pub fn matches(&self) -> bool {
        self.mismatch.is_none() && self.covered > 0
    }
}

impl fmt::Display for PortReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ports: Vec<String> = self
            .ports
            .iter()
            .map(|(p, c)| format!("{p} → {c}"))
            .collect();
        match &self.mismatch {
            None if self.covered == 0 => write!(
                f,
                "승격 대상 스크립트가 붙은 엔티티가 없습니다 ({}) — 비교할 것이 없음",
                ports.join(", ")
            ),
            None => write!(
                f,
                "{}프레임 동안 같음 ({}; 엔티티 {}개, 비교 {}회, 최대 오차 {:.2e})",
                self.frames,
                ports.join(", "),
                self.covered,
                self.compared,
                self.max_error
            ),
            Some(m) => write!(
                f,
                "프레임 {}에서 어긋남: {} {} — Luau {} / Rust {}",
                m.frame, m.entity, m.path, m.luau, m.rust
            ),
        }
    }
}

/// 두 값을 비교한다 (실수는 `tolerance` 이내면 같음). 다르면 경로.
fn compare(a: &Value, b: &Value, tolerance: f64, path: &str, max: &mut f64) -> Option<String> {
    let close = |x: f64, y: f64, max: &mut f64| {
        let error = (x - y).abs() / x.abs().max(y.abs()).max(1.0);
        *max = max.max(error);
        error <= tolerance
    };
    match (a, b) {
        (Value::F32(x), Value::F32(y)) => {
            (!close(f64::from(*x), f64::from(*y), max)).then(|| path.to_owned())
        }
        (Value::F64(x), Value::F64(y)) => (!close(*x, *y, max)).then(|| path.to_owned()),
        (Value::Struct(xs), Value::Struct(ys)) if xs.len() == ys.len() => {
            xs.iter().zip(ys).find_map(|((name, x), (_, y))| {
                compare(x, y, tolerance, &format!("{path}.{name}"), max)
            })
        }
        (Value::List(xs), Value::List(ys)) | (Value::Tuple(xs), Value::Tuple(ys))
            if xs.len() == ys.len() =>
        {
            xs.iter()
                .zip(ys)
                .enumerate()
                .find_map(|(i, (x, y))| compare(x, y, tolerance, &format!("{path}[{i}]"), max))
        }
        (
            Value::Enum {
                variant: va,
                data: da,
            },
            Value::Enum {
                variant: vb,
                data: db,
            },
        ) if va == vb => compare(da, db, tolerance, path, max),
        (Value::Option(Some(x)), Value::Option(Some(y))) => compare(x, y, tolerance, path, max),
        _ => (a != b).then(|| path.to_owned()),
    }
}

fn label(world: &World, entity: Entity) -> String {
    world
        .get::<Name>(entity)
        .map_or_else(|| entity.to_string(), |n| n.as_str().to_owned())
}

/// 경로를 따라 값 하나를 찾아 글로 (`Transform.translation.x`의 `.translation.x` 부분).
fn at(value: &Value, path: &str) -> String {
    let mut current = value;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (name, index) = part.split_once('[').map_or((part, None), |(n, i)| {
            (n, i.trim_end_matches(']').parse::<usize>().ok())
        });
        if let Value::Struct(fields) = current
            && let Some((_, v)) = fields.iter().find(|(f, _)| f == name)
        {
            current = v;
        }
        if let (Some(i), Value::List(items) | Value::Tuple(items)) = (index, current)
            && let Some(v) = items.get(i)
        {
            current = v;
        }
    }
    format!("{current:?}")
}

/// 한 프레임의 두 월드를 비교한다.
fn diff_worlds(
    luau: &World,
    rust: &World,
    ignore: &[&str],
    tolerance: f64,
    frame: u64,
    report: &mut PortReport,
) -> Option<Mismatch> {
    let registry = luau.resource::<TypeRegistry>()?;
    let mut entities: Vec<Entity> = luau.iter_entities().collect();
    entities.sort_by_key(|e| e.to_bits());
    let mut others: Vec<Entity> = rust.iter_entities().collect();
    others.sort_by_key(|e| e.to_bits());
    if entities != others {
        let only_luau = entities.iter().find(|e| !others.contains(e));
        let only_rust = others.iter().find(|e| !entities.contains(e));
        return Some(Mismatch {
            frame,
            entity: only_luau
                .map(|&e| label(luau, e))
                .or_else(|| only_rust.map(|&e| label(rust, e)))
                .unwrap_or_default(),
            path: "(엔티티 목록)".to_owned(),
            luau: format!(
                "{}개{}",
                entities.len(),
                if only_luau.is_some() {
                    ", 이 엔티티 있음"
                } else {
                    ""
                }
            ),
            rust: format!(
                "{}개{}",
                others.len(),
                if only_rust.is_some() {
                    ", 이 엔티티 있음"
                } else {
                    ""
                }
            ),
        });
    }
    for &entity in &entities {
        for registration in registry.iter().filter(|r| !ignore.contains(&r.name())) {
            let a = registration.value_of(luau, entity);
            let b = registration.value_of(rust, entity);
            report.compared += 1;
            let path = match (&a, &b) {
                (Some(x), Some(y)) => compare(x, y, tolerance, "", &mut report.max_error),
                (None, None) => None,
                _ => Some(String::new()),
            };
            if let Some(path) = path {
                let show = |v: &Option<Value>| {
                    v.as_ref()
                        .map_or_else(|| "(없음)".to_owned(), |v| at(v, &path))
                };
                return Some(Mismatch {
                    frame,
                    entity: label(luau, entity),
                    path: format!("{}{path}", registration.name()),
                    luau: show(&a),
                    rust: show(&b),
                });
            }
        }
    }
    None
}

/// Luau 버전(`ScriptPorts::use_rust = false`)과 Rust 버전을 같은 입력으로 `frames`프레임 돌려 비교한다.
/// `drive(app, frame)`는 매 프레임 전에 두 앱에 똑같이 불린다 (입력 넣기).
/// `Script`와 승격 컴포넌트(한쪽에만 있음)는 비교에서 뺀다.
pub fn port_difftest(
    args: AppArgs,
    setup: impl Fn(&mut App),
    frames: u64,
    tolerance: f64,
    drive: impl Fn(&mut TestApp, u64),
) -> PortReport {
    let mut luau = TestApp::with_args(args.clone(), &setup);
    let mut rust = TestApp::with_args(args, &setup);
    if let Some(ports) = luau.world().resource_mut::<ScriptPorts>() {
        ports.use_rust = false;
    }
    let ports: Vec<(String, String)> =
        rust.world()
            .resource::<ScriptPorts>()
            .map_or_else(Vec::new, |p| {
                p.iter()
                    .map(|(path, c)| (path.to_owned(), c.to_owned()))
                    .collect()
            });
    let mut ignore: Vec<&str> = vec!["Script"];
    ignore.extend(ports.iter().map(|(_, c)| c.as_str()));
    let mut report = PortReport {
        frames: 0,
        compared: 0,
        ports: ports.clone(),
        covered: 0,
        max_error: 0.0,
        mismatch: None,
    };
    for frame in 1..=frames {
        drive(&mut luau, frame);
        drive(&mut rust, frame);
        luau.step(1);
        rust.step(1);
        report.frames = frame;
        let covered = luau
            .world()
            .query::<&Script>()
            .filter(|s| ports.iter().any(|(p, _)| s.source.path == *p))
            .count();
        report.covered = report.covered.max(covered);
        let (a, b) = (luau.app.world(), rust.app.world());
        if let Some(mismatch) = diff_worlds(a, b, &ignore, tolerance, frame, &mut report) {
            report.mismatch = Some(mismatch);
            break;
        }
    }
    report
}
