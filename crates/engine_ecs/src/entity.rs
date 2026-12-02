//! 엔티티 ID(인덱스 + 세대)와 할당기.

use std::fmt;

use crate::archetype::ArchetypeId;

/// 엔티티 식별자: 32비트 인덱스 + 32비트 세대. 실행마다 달라지므로 저장하지 않는다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
    index: u32,
    generation: u32,
}

impl Entity {
    /// 슬롯 인덱스.
    #[must_use]
    pub fn index(self) -> u32 {
        self.index
    }

    /// 세대. 같은 슬롯이 재사용될 때마다 1씩 증가한다.
    #[must_use]
    pub fn generation(self) -> u32 {
        self.generation
    }

    /// 64비트 정수로 묶는다 (로그·디버그용).
    #[must_use]
    pub fn to_bits(self) -> u64 {
        (u64::from(self.generation) << 32) | u64::from(self.index)
    }

    /// 인덱스와 세대로 ID를 만든다. 살아 있는지는 검사하지 않는다.
    #[must_use]
    pub fn from_raw(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }

    /// `3v0` 형식(표시 형식)을 해석한다.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (index, generation) = text.split_once('v')?;
        Some(Self::from_raw(
            index.parse().ok()?,
            generation.parse().ok()?,
        ))
    }
}

impl fmt::Debug for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}v{}", self.index, self.generation)
    }
}

impl fmt::Display for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// 엔티티가 저장된 위치: 어느 아키타입의 몇 번째 행인가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntityLocation {
    pub archetype: ArchetypeId,
    pub row: usize,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    generation: u32,
    location: Option<EntityLocation>,
}

/// 엔티티 슬롯 할당기.
#[derive(Debug, Default)]
pub(crate) struct Entities {
    slots: Vec<Slot>,
    free: Vec<u32>,
    alive: usize,
}

impl Entities {
    pub fn alloc(&mut self) -> Entity {
        self.alive += 1;
        if let Some(index) = self.free.pop() {
            let generation = self.slots[index as usize].generation;
            return Entity { index, generation };
        }
        let Ok(index) = u32::try_from(self.slots.len()) else {
            engine_diag::engine_check_no_entry!("엔티티 슬롯이 u32 범위를 넘었습니다");
        };
        self.slots.push(Slot {
            generation: 0,
            location: None,
        });
        Entity {
            index,
            generation: 0,
        }
    }

    pub fn free(&mut self, entity: Entity) -> bool {
        let Some(slot) = self.slot_mut(entity) else {
            return false;
        };
        slot.generation = slot.generation.wrapping_add(1);
        slot.location = None;
        self.free.push(entity.index);
        self.alive -= 1;
        true
    }

    pub fn location(&self, entity: Entity) -> Option<EntityLocation> {
        self.slots
            .get(entity.index as usize)
            .filter(|slot| slot.generation == entity.generation)
            .and_then(|slot| slot.location)
    }

    pub fn set_location(&mut self, entity: Entity, location: EntityLocation) {
        if let Some(slot) = self.slot_mut(entity) {
            slot.location = Some(location);
        }
    }

    pub fn alive(&self) -> usize {
        self.alive
    }

    fn slot_mut(&mut self, entity: Entity) -> Option<&mut Slot> {
        self.slots
            .get_mut(entity.index as usize)
            .filter(|slot| slot.generation == entity.generation)
    }
}
