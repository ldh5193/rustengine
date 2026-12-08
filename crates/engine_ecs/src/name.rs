//! 엔티티 이름 컴포넌트.

use engine_reflect::Reflect;

use crate::{Component, Entity, World};

/// 엔티티 이름.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Name(pub String);

impl Name {
    /// 이름을 만든다.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// 이름 문자열.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl World {
    /// 이름이 같은 첫 엔티티.
    pub fn find_named(&mut self, name: &str) -> Option<Entity> {
        self.query::<(Entity, &Name)>()
            .find(|(_, n)| n.as_str() == name)
            .map(|(e, _)| e)
    }
}
