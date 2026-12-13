//! 시스템 실행 문맥: 월드에서 빌린 자원과 재사용 버퍼.

use std::any::{Any, TypeId};

use crate::archetype::{ArchetypeView, Slot};
use crate::component::Components;
use crate::entity::Entities;
use crate::world::{Resource, ResourceBox, World};

use super::Access;

/// 시스템 실행 동안 쪼갠 월드: 열·리소스 대여 상태.
pub struct SystemCtx<'w> {
    pub(crate) views: Vec<ArchetypeView<'w>>,
    pub(crate) slots: Vec<Slot<'w>>,
    pub(crate) resources: Vec<ResSlot<'w>>,
    pub(crate) entities: &'w Entities,
    pub(crate) components: &'w Components,
}

/// 리소스 하나의 대여 상태.
pub(crate) struct ResSlot<'w> {
    id: TypeId,
    borrow: ResBorrow<'w>,
}

enum ResBorrow<'w> {
    Free(&'w mut ResourceBox),
    Shared(&'w (dyn Any + Send + Sync)),
    Taken,
}

impl<'w> SystemCtx<'w> {
    fn resource_slot(&mut self, id: TypeId) -> &mut ResBorrow<'w> {
        let Some(slot) = self.resources.iter_mut().find(|s| s.id == id) else {
            engine_diag::engine_check_no_entry!("꺼내 두지 않은 리소스를 빌리려 했습니다");
        };
        &mut slot.borrow
    }

    /// 리소스를 읽기로 빌린다.
    pub(super) fn resource<T: Resource>(&mut self) -> &'w T {
        let slot = self.resource_slot(TypeId::of::<T>());
        let shared: &'w (dyn Any + Send + Sync) = match std::mem::replace(slot, ResBorrow::Taken) {
            ResBorrow::Free(boxed) => {
                let boxed: &'w ResourceBox = boxed;
                &**boxed
            }
            ResBorrow::Shared(shared) => shared,
            ResBorrow::Taken => {
                engine_diag::engine_check_no_entry!("쓰기로 빌려준 리소스를 다시 읽으려 했습니다")
            }
        };
        *slot = ResBorrow::Shared(shared);
        let Some(value) = shared.downcast_ref::<T>() else {
            engine_diag::engine_check_no_entry!("리소스 타입이 다릅니다");
        };
        value
    }

    /// 리소스를 쓰기로 빌린다.
    pub(super) fn resource_mut<T: Resource>(&mut self) -> &'w mut T {
        let slot = self.resource_slot(TypeId::of::<T>());
        let ResBorrow::Free(boxed) = std::mem::replace(slot, ResBorrow::Taken) else {
            engine_diag::engine_check_no_entry!("이미 빌려준 리소스를 쓰기로 빌리려 했습니다");
        };
        let Some(value) = (**boxed).downcast_mut::<T>() else {
            engine_diag::engine_check_no_entry!("리소스 타입이 다릅니다");
        };
        value
    }
}

/// 실행 사이에 재사용하는 버퍼.
#[derive(Default)]
pub(crate) struct CtxBuffers {
    views: Vec<ArchetypeView<'static>>,
    slots: Vec<Slot<'static>>,
    resources: Vec<ResSlot<'static>>,
}

/// 실행 동안 월드에서 꺼내 둔 리소스 (실행이 끝나면 되돌린다).
pub(super) type ResourceStore = Vec<(TypeId, ResourceBox)>;

/// `access`가 필요한 리소스를 월드에서 꺼내 `store`에 더한다 (이미 꺼낸 것은 건너뜀). 모두 있었으면 `true`.
pub(super) fn take_resources(
    world: &mut World,
    access: &Access,
    store: &mut ResourceStore,
) -> bool {
    let mut all = true;
    for (id, _) in access.resources() {
        if store.iter().any(|(k, _)| *k == id) {
            continue;
        }
        match world.take_resource_raw(id) {
            Some(value) => store.push((id, value)),
            None => all = false,
        }
    }
    all
}

pub(super) fn put_resources(world: &mut World, store: &mut ResourceStore) {
    for (id, value) in store.drain(..) {
        world.put_resource_raw(id, value);
    }
}

pub(super) fn missing_resource(world: &World, access: &Access) -> Option<&'static str> {
    access
        .resources()
        .find(|(id, _)| !world.has_resource_id(*id))
        .map(|(_, name)| name)
}

/// 빈 `Vec`의 할당을 다른 수명의 `Vec`으로 넘긴다 (`collect`가 할당을 재사용).
fn recycle<T, U>(mut buffer: Vec<T>) -> Vec<U> {
    buffer.clear();
    buffer.into_iter().filter_map(|_| None).collect()
}

impl CtxBuffers {
    pub(super) fn lend<'w>(
        &mut self,
        world: &'w mut World,
        store: &'w mut ResourceStore,
    ) -> SystemCtx<'w> {
        let mut ctx = world.split(
            recycle(std::mem::take(&mut self.views)),
            recycle(std::mem::take(&mut self.slots)),
        );
        let mut resources = recycle(std::mem::take(&mut self.resources));
        resources.extend(store.iter_mut().map(|(id, value)| ResSlot {
            id: *id,
            borrow: ResBorrow::Free(value),
        }));
        ctx.resources = resources;
        ctx
    }

    pub(super) fn give_back(&mut self, ctx: SystemCtx<'_>) {
        self.views = recycle(ctx.views);
        self.slots = recycle(ctx.slots);
        self.resources = recycle(ctx.resources);
    }
}
