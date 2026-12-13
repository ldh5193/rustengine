//! 함수를 시스템으로: 매개변수 함수·독점 함수를 `BoxedSystem`으로 감싼다.

use std::any::type_name;
use std::marker::PhantomData;

use crate::world::World;

use super::context::{ResourceStore, missing_resource, put_resources, take_resources};
use super::{Access, CtxBuffers, Job, SystemCtx, SystemParam, SystemParamItem};

/// 매개변수를 받는 시스템 함수. `fn(P1, P2, ..)` 모양이면 자동으로 구현된다.
pub trait SystemParamFunction<Marker>: Send + 'static {
    /// 매개변수 묶음.
    type Param: SystemParam;
    /// 함수를 부른다.
    fn run(&mut self, param: SystemParamItem<'_, '_, Self::Param>);
}

macro_rules! impl_system_function {
    ($($P:ident),*) => {
        #[cfg(not(feature = "hotpatch"))]
        impl<Func, $($P: SystemParam),*> SystemParamFunction<fn($($P,)*)> for Func
        where
            Func: Send + 'static,
            for<'a> &'a mut Func: FnMut($($P),*) + FnMut($(SystemParamItem<$P>),*),
        {
            type Param = ($($P,)*);

            fn run(&mut self, param: SystemParamItem<'_, '_, ($($P,)*)>) {
                // 함수 타입을 매개변수 Item 타입으로 고정해 호출한다.
                fn call_inner<$($P),*>(mut f: impl FnMut($($P),*), $($P: $P),*) {
                    f($($P),*);
                }
                let ($($P,)*) = param;
                call_inner(self, $($P),*);
            }
        }

        #[cfg(feature = "hotpatch")]
        impl<Func, $($P: SystemParam),*> SystemParamFunction<fn($($P,)*)> for Func
        where
            Func: Send + 'static + FnMut($(SystemParamItem<$P>),*),
            for<'a> &'a mut Func: FnMut($($P),*) + FnMut($(SystemParamItem<$P>),*),
        {
            type Param = ($($P,)*);

            fn run(&mut self, param: SystemParamItem<'_, '_, ($($P,)*)>) {
                fn call_inner<$($P),*>(mut f: impl FnMut($($P),*), $($P: $P),*) {
                    f($($P),*);
                }
                let ($($P,)*) = param;
                match engine_platform::hotpatch::zst_copy(&*self) {
                    Some(f) => subsecond::HotFn::current(f).call(($($P,)*)),
                    None => call_inner(self, $($P),*),
                }
            }
        }
    };
}

#[expect(
    non_snake_case,
    clippy::too_many_arguments,
    reason = "매크로가 타입 이름을 변수 이름으로 재사용, 매개변수 8개까지 지원"
)]
mod system_functions {
    use super::{SystemParam, SystemParamFunction, SystemParamItem};

    impl_system_function!();
    impl_system_function!(A);
    impl_system_function!(A, B);
    impl_system_function!(A, B, C);
    impl_system_function!(A, B, C, D);
    impl_system_function!(A, B, C, D, E);
    impl_system_function!(A, B, C, D, E, F);
    impl_system_function!(A, B, C, D, E, F, G);
    impl_system_function!(A, B, C, D, E, F, G, H);
}

/// 독점 시스템을 실행 함수로 감싼다 (핫패치 빌드는 `HotFn` 경유).
mod hot {
    use super::World;

    #[cfg(not(feature = "hotpatch"))]
    pub(super) fn exclusive<F: FnMut(&mut World) + Send + 'static>(
        f: F,
    ) -> Box<dyn FnMut(&mut World) + Send> {
        Box::new(f)
    }

    #[cfg(feature = "hotpatch")]
    pub(super) fn exclusive<F: FnMut(&mut World) + Send + 'static>(
        mut f: F,
    ) -> Box<dyn FnMut(&mut World) + Send> {
        if size_of::<F>() != 0 {
            return Box::new(f);
        }
        Box::new(
            move |world: &mut World| match engine_platform::hotpatch::zst_copy(&f) {
                Some(copy) => subsecond::HotFn::current(copy).call((world,)),
                None => f(world),
            },
        )
    }
}

/// 실행 가능한 시스템 (등록 후).
pub struct BoxedSystem {
    /// 시스템 이름 (Rust 경로).
    pub name: &'static str,
    /// 실행 방식.
    pub kind: SystemKind,
    /// 핫패치로 본문을 바꿀 수 있는지 (함수 아이템·캡처 없는 클로저만).
    pub hot_patchable: bool,
}

/// 시스템의 두 모양.
pub enum SystemKind {
    /// `fn(&mut World)`: 언제나 혼자 실행한다.
    Exclusive(Box<dyn FnMut(&mut World) + Send>),
    /// 매개변수 함수: 겹치지 않는 시스템과 함께 실행할 수 있다.
    Params(Box<dyn ParamSystem>),
}

impl BoxedSystem {
    /// 혼자 한 번 실행한다.
    pub fn run(&mut self, world: &mut World) {
        match &mut self.kind {
            SystemKind::Exclusive(run) => run(world),
            SystemKind::Params(system) => system.run(world),
        }
    }

    /// 매개변수 시스템이면 접근 기록.
    #[must_use]
    pub fn access(&self) -> Option<&Access> {
        match &self.kind {
            SystemKind::Exclusive(_) => None,
            SystemKind::Params(system) => Some(system.access()),
        }
    }
}

/// 시스템으로 바꿀 수 있는 것: `fn(&mut World)` 독점 시스템, 또는 매개변수를 받는 함수.
pub trait IntoSystem<Marker> {
    /// 월드에 맞춰 준비한다 (컴포넌트 등록, 접근 충돌 검사).
    fn into_system(self, world: &mut World) -> BoxedSystem;
}

/// `fn(&mut World)` 표식.
pub struct ExclusiveMarker;

/// 매개변수 함수 표식.
pub struct ParamMarker;

impl<F: FnMut(&mut World) + Send + 'static> IntoSystem<ExclusiveMarker> for F {
    fn into_system(self, _world: &mut World) -> BoxedSystem {
        BoxedSystem {
            name: type_name::<F>(),
            hot_patchable: size_of::<F>() == 0,
            kind: SystemKind::Exclusive(hot::exclusive(self)),
        }
    }
}

impl<Marker: 'static, F: SystemParamFunction<Marker>> IntoSystem<(ParamMarker, Marker)> for F {
    fn into_system(self, world: &mut World) -> BoxedSystem {
        let name = type_name::<F>();
        let mut access = Access::default();
        let state = F::Param::init(world, &mut access);
        engine_diag::engine_check!(
            access.conflicts().is_empty(),
            "시스템 `{name}`의 매개변수가 충돌합니다: {}",
            access.conflicts().join("; ")
        );
        BoxedSystem {
            name,
            hot_patchable: size_of::<F>() == 0,
            kind: SystemKind::Params(Box::new(FunctionSystem::<F, Marker> {
                func: self,
                state,
                access,
                name,
                warned: false,
                buffers: CtxBuffers::default(),
                store: Vec::new(),
                _marker: PhantomData,
            })),
        }
    }
}

/// 매개변수 시스템의 실행 단계 (혼자는 `run`, 배치는 `ready` → `job` → `finish`).
pub trait ParamSystem: Send {
    /// 접근 기록.
    fn access(&self) -> &Access;
    /// 필요한 리소스가 모두 있는지 (없으면 이번 실행을 건너뜀).
    fn ready(&mut self, world: &World) -> bool;
    /// 혼자 한 번 실행한다.
    fn run(&mut self, world: &mut World);
    /// 배치용: 쪼갠 월드에서 매개변수를 꺼내 호출을 잡으로 만든다.
    fn job<'w>(&'w mut self, ctx: &mut SystemCtx<'w>) -> Job<'w>;
    /// 배치용: 잡이 끝난 뒤 지연 명령을 적용한다.
    fn finish(&mut self, world: &mut World);
}

struct FunctionSystem<F: SystemParamFunction<M>, M> {
    func: F,
    state: <F::Param as SystemParam>::State,
    access: Access,
    name: &'static str,
    warned: bool,
    buffers: CtxBuffers,
    store: ResourceStore,
    _marker: PhantomData<fn() -> M>,
}

impl<M: 'static, F: SystemParamFunction<M>> ParamSystem for FunctionSystem<F, M> {
    fn access(&self) -> &Access {
        &self.access
    }

    fn ready(&mut self, world: &World) -> bool {
        let Some(missing) = missing_resource(world, &self.access) else {
            return true;
        };
        if !self.warned {
            self.warned = true;
            engine_diag::__tracing::warn!(
                system = self.name,
                missing,
                "필요한 리소스가 없어 시스템을 건너뜁니다 (다음부터는 알리지 않음)"
            );
        }
        false
    }

    fn run(&mut self, world: &mut World) {
        if take_resources(world, &self.access, &mut self.store) {
            let mut ctx = self.buffers.lend(world, &mut self.store);
            let item = F::Param::fetch(&mut self.state, &mut ctx);
            self.func.run(item);
            self.buffers.give_back(ctx);
            put_resources(world, &mut self.store);
        } else {
            put_resources(world, &mut self.store);
            self.ready(world); // 경고 (처음 한 번)
        }
        F::Param::finish(&mut self.state, world);
    }

    fn job<'w>(&'w mut self, ctx: &mut SystemCtx<'w>) -> Job<'w> {
        let item = F::Param::fetch(&mut self.state, ctx);
        let func = &mut self.func;
        Box::new(move || func.run(item))
    }

    fn finish(&mut self, world: &mut World) {
        F::Param::finish(&mut self.state, world);
    }
}
