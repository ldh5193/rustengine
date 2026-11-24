//! 게임 시나리오 테스트 도구 (설계 §5.5). UE의 Functional Test·Automation Spec에 해당한다.
//!
//! ```ignore
//! #[test]
//! fn ship_collects_coin() {
//!     let mut app = TestApp::new(|app| { app.add_plugins(DodgePlugin); });
//!     app.hold(KeyCode::W);
//!     app.step(90);                                     // 고정 1/60초 × 90 = 1.5초
//!     assert_eq!(app.get::<Player>("Player").coins, 1);
//! }
//! ```
//!
//! - 헤드리스·고정 시간: 같은 테스트는 항상 같은 프레임에 같은 결과 (설계 P9)
//! - 입력은 실제 키보드와 같은 경로(`input.key` 명령)로 들어간다
//! - 엔티티는 이름·씬 키·ID로 찾는다 (AI가 MCP로 쓰는 것과 같은 규칙)
//! - 전역 로깅·크래시 핸들러는 설치하지 않는다 (테스트 프레임워크가 패닉을 다룬다)

mod port;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use engine::command::{CommandError, CommandRegistry, Source};
use engine::prelude::*;

pub use port::{Mismatch, PortReport, port_difftest};

/// 헤드리스 테스트용 앱.
pub struct TestApp {
    app: App,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

/// 테스트마다 겹치지 않는 임시 폴더 (저널·로그용).
fn scratch() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("rustengine-test-{}-{n}", std::process::id()))
}

impl TestApp {
    /// `DefaultPlugins`(헤드리스) 위에 `setup`으로 게임을 올린다. 시작 시스템은 첫 `step`에서 돈다.
    #[must_use]
    pub fn new(setup: impl FnOnce(&mut App)) -> Self {
        Self::with_args(AppArgs::default(), setup)
    }

    /// 인자를 바꿔서 (예: `assets` 폴더). `headless`·저널 폴더는 테스트용으로 덮어쓴다.
    #[must_use]
    pub fn with_args(args: AppArgs, setup: impl FnOnce(&mut App)) -> Self {
        let dir = scratch();
        let args = AppArgs {
            headless: true,
            journal_dir: dir.join("journal"),
            log_dir: dir.join("logs"),
            crash_dir: dir.join("crashes"),
            ..args
        };
        let mut app = App::new();
        app.add_plugins(DefaultPlugins::new(args).without_diagnostics());
        setup(&mut app);
        Self { app }
    }

    /// N프레임 진행한다 (헤드리스: 프레임마다 고정 1/60초).
    pub fn step(&mut self, frames: u32) -> &mut Self {
        for _ in 0..frames {
            self.app.update();
        }
        self
    }

    /// 현재 프레임 번호.
    #[must_use]
    pub fn frame(&self) -> u64 {
        self.app.world().resource::<Time>().map_or(0, Time::frame)
    }

    /// 명령을 바로 실행한다 (AI·콘솔과 같은 명령).
    ///
    /// # Errors
    /// 명령이 실패하면 그 에러 (코드·힌트 포함).
    pub fn command(&mut self, method: &str, params: Json) -> Result<Json, CommandError> {
        let world = self.app.world_mut();
        let Some(registry) = world.remove_resource::<CommandRegistry>() else {
            return Err(CommandError::new("INTERNAL", "CommandRegistry가 없습니다"));
        };
        let result = registry.execute(world, Source::Local, method, &params);
        world.insert_resource(registry);
        result
    }

    /// 키를 누른 채로 둔다 (다음 프레임부터 눌림).
    ///
    /// # Panics
    /// 입력 기능(`InputPlugin`)이 없어 `input.key` 명령이 실패할 때.
    pub fn hold(&mut self, key: KeyCode) -> &mut Self {
        self.input(key, "Press")
    }

    /// 키를 뗀다.
    ///
    /// # Panics
    /// 입력 기능(`InputPlugin`)이 없어 `input.key` 명령이 실패할 때.
    pub fn release(&mut self, key: KeyCode) -> &mut Self {
        self.input(key, "Release")
    }

    /// 키를 한 프레임만 누른다.
    ///
    /// # Panics
    /// 입력 기능(`InputPlugin`)이 없어 `input.key` 명령이 실패할 때.
    pub fn tap(&mut self, key: KeyCode) -> &mut Self {
        self.input(key, "Tap")
    }

    #[expect(
        clippy::panic,
        reason = "테스트 도우미: 잘못 쓴 테스트는 즉시 실패해야 한다"
    )]
    fn input(&mut self, key: KeyCode, mode: &str) -> &mut Self {
        if let Err(error) = self.command("input.key", json!({ "key": key.name(), "mode": mode })) {
            panic!("input.key 실패: {error}");
        }
        self
    }

    /// 이름(`Name`)·씬 키·ID로 엔티티를 찾는다.
    #[must_use]
    pub fn entity(&mut self, name: &str) -> Option<Entity> {
        engine::command::resolve_entity(self.app.world_mut(), name).ok()
    }

    /// 엔티티의 컴포넌트 사본. 없으면 `None`.
    #[must_use]
    pub fn try_get<T: Component + Clone>(&mut self, name: &str) -> Option<T> {
        let entity = self.entity(name)?;
        self.app.world().get::<T>(entity).cloned()
    }

    /// 엔티티의 컴포넌트 사본. 엔티티나 컴포넌트가 없으면 테스트를 실패시킨다.
    ///
    /// # Panics
    /// 엔티티를 찾지 못하거나 그 컴포넌트가 없을 때 (테스트 실패로 보고하려는 의도).
    #[must_use]
    #[expect(clippy::panic, reason = "테스트 도우미: 없는 엔티티는 테스트 실패")]
    pub fn get<T: Component + Clone>(&mut self, name: &str) -> T {
        let frame = self.frame();
        match self.try_get(name) {
            Some(value) => value,
            None => panic!(
                "프레임 {frame}: `{name}`에 {}가 없습니다 (엔티티가 삭제됐거나 이름이 다름)",
                std::any::type_name::<T>()
            ),
        }
    }

    /// 앱 (리소스를 넣거나 월드를 직접 볼 때).
    pub fn app(&mut self) -> &mut App {
        &mut self.app
    }

    /// 월드.
    pub fn world(&mut self) -> &mut World {
        self.app.world_mut()
    }
}
