//! 지연 명령: 쿼리로 순회하는 동안에는 월드 구조(엔티티 추가·삭제, 컴포넌트 추가·제거)를 바꿀 수 없다.
//! 바꿀 내용을 `Commands`에 적어 두었다가 순회가 끝난 뒤 한꺼번에 적용한다.
//!
//! ```ignore
//! let mut commands = Commands::default();
//! for (entity, hp) in world.query::<(Entity, &Health)>() {
//!     if hp.current <= 0.0 {
//!         commands.despawn(entity);   // 지금은 기록만
//!     }
//! }
//! commands.apply(world);              // 여기서 실제로 삭제
//! ```
//!
//! UE 대응: 액터 배열을 순회하다 `Destroy()`를 부르면 안 되는 문제를 "나중에 처리" 큐로 해결하는 것과 같다.
//! Rust에서는 빌림 검사기가 순회 중 변경을 **컴파일 단계에서** 막기 때문에 이 패턴이 필수다.

use crate::bundle::Bundle;
use crate::component::Component;
use crate::entity::Entity;
use crate::world::World;

type Command = Box<dyn FnOnce(&mut World) + Send>;

/// 나중에 적용할 월드 변경 목록.
#[derive(Default)]
pub struct Commands {
    queue: Vec<Command>,
}

impl Commands {
    /// 엔티티를 스폰한다 (적용 시점에 ID가 정해짐).
    pub fn spawn<B: Bundle>(&mut self, bundle: B) {
        self.add(move |world| {
            world.spawn(bundle);
        });
    }

    /// 엔티티와 자손을 삭제한다. 이미 없으면 무시.
    pub fn despawn(&mut self, entity: Entity) {
        self.add(move |world| {
            world.despawn_recursive(entity);
        });
    }

    /// 컴포넌트를 넣는다 (있으면 교체).
    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) {
        self.add(move |world| {
            world.insert(entity, component);
        });
    }

    /// 컴포넌트를 뺀다.
    pub fn remove<T: Component>(&mut self, entity: Entity) {
        self.add(move |world| {
            world.remove::<T>(entity);
        });
    }

    /// 부모를 지정한다 ([`World::set_parent`]). 실패(엔티티 없음·순환)하면 경고 로그만 남긴다.
    pub fn set_parent(&mut self, child: Entity, parent: Entity) {
        self.add(move |world| {
            if let Err(error) = world.set_parent(child, parent) {
                tracing::warn!(%error, "Commands::set_parent 실패");
            }
        });
    }

    /// 부모에서 떼어 루트로 만든다 ([`World::remove_parent`]).
    pub fn remove_parent(&mut self, child: Entity) {
        self.add(move |world| {
            world.remove_parent(child);
        });
    }

    /// 임의의 월드 변경을 예약한다.
    pub fn add(&mut self, command: impl FnOnce(&mut World) + Send + 'static) {
        self.queue.push(Box::new(command));
    }

    /// 예약된 명령 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// 예약된 명령이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// 예약 순서대로 모두 적용하고 비운다.
    pub fn apply(&mut self, world: &mut World) {
        for command in self.queue.drain(..) {
            command(world);
        }
    }
}
