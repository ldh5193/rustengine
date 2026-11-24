//! 메모리 안 월드 상태 저장·복원 (되감기). 씬 파일과 달리 **같은 엔티티 ID에 값을 되돌린다**.
//!
//! ```ignore
//! let saved = capture_state(world, &registry);   // 프레임 N
//! // ... M프레임 진행 ...
//! restore_state(world, &registry, &saved);       // 프레임 N의 값으로 (같은 엔티티)
//! // ... 다시 M프레임 → 같은 입력이면 비트 단위로 같은 결과 (결정적 시뮬레이션)
//! ```
//!
//! 용도: 네트워크 클라이언트 예측의 되감기 재시뮬레이션 (M8, UE Chaos 네트워크 물리의 resim), 테스트.
//! 대상: 등록된 컴포넌트(씬에 저장되는 것)만. 등록되지 않은 파생 상태(`GlobalTransform` 등)는 다음 프레임에 다시 계산된다.
//!
//! 한계: 저장 뒤에 **지워진** 엔티티는 같은 ID로 되살릴 수 없다 → [`RestoreReport::lost`]로 알린다.
//! 저장 뒤에 **생긴** 엔티티(등록된 컴포넌트를 가진 것)는 지운다.

use engine_ecs::{Entity, World};
use engine_reflect::Value;

use crate::registry::TypeRegistry;

/// 저장된 월드 상태: 엔티티별 (컴포넌트 이름, 값).
#[derive(Debug, Clone, Default)]
pub struct WorldState {
    entities: Vec<(Entity, Vec<(&'static str, Value)>)>,
}

impl WorldState {
    /// 저장된 엔티티 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

/// 복원 결과.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// 값을 되돌린 엔티티 수
    pub restored: usize,
    /// 저장 뒤에 생겨서 지운 엔티티 수
    pub despawned: usize,
    /// 저장 뒤에 지워져서 되살리지 못한 엔티티 수 (0이 아니면 결과가 달라질 수 있다)
    pub lost: usize,
}

fn has_registered(world: &World, registry: &TypeRegistry, entity: Entity) -> bool {
    registry.iter().any(|r| r.present(world, entity))
}

/// 등록된 컴포넌트를 가진 모든 엔티티의 값을 저장한다 (엔티티 번호순).
#[must_use]
pub fn capture_state(world: &World, registry: &TypeRegistry) -> WorldState {
    let mut entities: Vec<(Entity, Vec<(&'static str, Value)>)> = world
        .iter_entities()
        .filter_map(|entity| {
            let components: Vec<(&'static str, Value)> = registry
                .iter()
                .filter_map(|r| r.value_of(world, entity).map(|v| (r.name(), v)))
                .collect();
            (!components.is_empty()).then_some((entity, components))
        })
        .collect();
    entities.sort_by_key(|(e, _)| e.to_bits());
    WorldState { entities }
}

/// 저장한 값으로 되돌린다: 같은 엔티티에 값을 쓰고, 저장 때 없던 등록 컴포넌트는 떼고, 저장 뒤에 생긴 엔티티는 지운다.
pub fn restore_state(
    world: &mut World,
    registry: &TypeRegistry,
    state: &WorldState,
) -> RestoreReport {
    let mut report = RestoreReport::default();
    let newer: Vec<Entity> = world
        .iter_entities()
        .filter(|e| {
            state
                .entities
                .binary_search_by_key(&e.to_bits(), |(s, _)| s.to_bits())
                .is_err()
                && has_registered(world, registry, *e)
        })
        .collect();
    for entity in newer {
        if world.despawn(entity) {
            report.despawned += 1;
        }
    }
    for (entity, components) in &state.entities {
        if !world.contains(*entity) {
            report.lost += 1;
            continue;
        }
        for registration in registry.iter() {
            match components
                .iter()
                .find(|(name, _)| *name == registration.name())
            {
                Some((_, value)) => {
                    // 같은 값이면 쓰지 않는다 (불필요한 구조 변경·비용 방지)
                    if registration.value_of(world, *entity).as_ref() != Some(value)
                        && let Err(error) = registration.insert(world, *entity, value)
                    {
                        tracing::warn!(%entity, component = registration.name(), %error, "되감기: 값을 쓸 수 없습니다");
                    }
                }
                None => {
                    registration.remove(world, *entity);
                }
            }
        }
        report.restored += 1;
    }
    report
}
