//! 엔티티 ID와 할당기.
//!
//! UE 대응: `AActor*` 포인터 대신 쓰는 "번호". 포인터가 아니라서 댕글링이 없고,
//! **세대(generation)** 로 이미 삭제된 엔티티를 가리키는 오래된 ID를 감지한다 (UE의 `TWeakObjectPtr`과 비슷한 효과).
//!
//! ```text
//! Entity { index: 3, generation: 0 }  ← 스폰
//! despawn → 슬롯 3의 세대가 1로 증가, 슬롯은 재사용 대기
//! Entity { index: 3, generation: 1 }  ← 새 엔티티가 슬롯 3 재사용
//! 옛 ID(3v0)로 조회 → 세대 불일치 → None (엉뚱한 엔티티를 건드리지 않음)
//! ```

use std::fmt;

use crate::archetype::ArchetypeId;

/// 엔티티 식별자: 32비트 인덱스 + 32비트 세대.
///
/// 실행마다 값이 달라지므로 파일·네트워크에 저장하지 않는다 (설계 §4.7.5, §4.12).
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

    /// 인덱스와 세대로 ID를 만든다. 도구가 `3v0` 같은 문자열을 되돌릴 때 쓴다.
    /// 살아 있는 엔티티인지는 [`World::contains`](crate::World::contains)로 확인해야 한다.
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

/// 엔티티 슬롯 할당기. 빈 슬롯은 free 목록에서 재사용한다.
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

    /// 엔티티를 해제한다. 이미 죽은 ID면 `false`.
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
