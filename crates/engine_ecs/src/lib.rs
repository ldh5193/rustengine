//! ECS: 엔티티·컴포넌트·리소스를 담는 월드와 시스템.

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
