//! ECS (Entity Component System).
//!
//! | 개념 | 뜻 | UE 대응 |
//! |---|---|---|
//! | [`Entity`] | 번호표 (인덱스 + 세대) | `AActor*` 대신 쓰는 ID |
//! | [`Component`] | 엔티티에 붙는 순수 데이터 | `UActorComponent`의 데이터 부분 |
//! | 시스템 | 컴포넌트를 처리하는 함수 | `Tick()`의 로직 부분 |
//! | [`World`] | 모든 엔티티·컴포넌트·리소스의 소유자 | `UWorld` |
//! | 리소스 | 월드에 하나뿐인 전역 데이터 | 서브시스템 |
//!
//! 저장 방식은 아키타입(표)이며 `unsafe` 없이 구현했다 (`archetype` 모듈 문서 참고).
//! 시스템은 필요한 것을 인자로 선언한다: `fn movement(time: Res<Time>, mut q: Query<(&mut Pos, &Vel)>)` ([`system`] 모듈).

mod archetype;
mod bundle;
mod commands;
mod component;
mod entity;
mod hierarchy;
mod name;
mod query;
pub mod system;
mod type_map;
mod world;

pub use archetype::{Archetype, ArchetypeId};
pub use bundle::Bundle;
pub use commands::Commands;
pub use component::{Component, ComponentId, ComponentInfo, Components};
pub use engine_macros::Component;
pub use entity::Entity;
pub use hierarchy::{ChildOf, Children, HierarchyError};
pub use name::Name;
pub use query::{QueryData, QueryFilter, QueryIter, ReadOnlyQueryData, With, Without};
pub use system::{IntoSystem, Query, Res, ResMut, SystemParam};
pub use world::{Resource, World};

#[cfg(test)]
mod tests;
