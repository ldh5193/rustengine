//! 시스템 매개변수: `Res`·`ResMut`·`Commands`와 튜플.

use std::any::{TypeId, type_name};
use std::ops::{Deref, DerefMut};

use crate::commands::Commands;
use crate::world::{Resource, World};

use super::{Access, SystemCtx};

/// 시스템 함수의 인자가 될 수 있는 것.
pub trait SystemParam {
    /// 실행 사이에 유지되는 상태 (등록 시 한 번 만든다).
    type State: Send + 'static;
    /// 함수에 넘기는 값.
    type Item<'w, 's>: Send;

    /// 상태를 만들고 접근을 기록한다 (컴포넌트·리소스 등록 포함).
    fn init(world: &mut World, access: &mut Access) -> Self::State;

    /// 쪼갠 월드에서 값을 만든다.
    fn fetch<'w, 's>(state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's>;

    /// 실행 직후: 예약된 변경을 적용한다. 리소스가 없어 건너뛴 경우에도 호출된다.
    fn finish(_state: &mut Self::State, _world: &mut World) {}
}

/// 매개변수 `P`가 함수에 넘겨질 때의 타입.
pub type SystemParamItem<'w, 's, P> = <P as SystemParam>::Item<'w, 's>;

/// 리소스 읽기 매개변수.
pub struct Res<'w, T: Resource>(&'w T);

/// 리소스 쓰기 매개변수.
pub struct ResMut<'w, T: Resource>(&'w mut T);

impl<T: Resource> Deref for Res<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl<T: Resource> Deref for ResMut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl<T: Resource> DerefMut for ResMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0
    }
}

impl<T: Resource> SystemParam for Res<'_, T> {
    type State = ();
    type Item<'w, 's> = Res<'w, T>;

    fn init(_world: &mut World, access: &mut Access) -> Self::State {
        access.read_resource(TypeId::of::<T>(), type_name::<T>());
    }

    fn fetch<'w, 's>(_state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        Res(ctx.resource::<T>())
    }
}

impl<T: Resource> SystemParam for ResMut<'_, T> {
    type State = ();
    type Item<'w, 's> = ResMut<'w, T>;

    fn init(_world: &mut World, access: &mut Access) -> Self::State {
        access.write_resource(TypeId::of::<T>(), type_name::<T>());
    }

    fn fetch<'w, 's>(_state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        ResMut(ctx.resource_mut::<T>())
    }
}

impl SystemParam for &mut Commands {
    type State = Commands;
    type Item<'w, 's> = &'s mut Commands;

    fn init(_world: &mut World, access: &mut Access) -> Self::State {
        access.defer();
        Commands::default()
    }

    fn fetch<'w, 's>(state: &'s mut Self::State, _ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        state
    }

    fn finish(state: &mut Self::State, world: &mut World) {
        state.apply(world);
    }
}

macro_rules! tuple_param {
    ($($P:ident),*) => {
        impl<$($P: SystemParam),*> SystemParam for ($($P,)*) {
            type State = ($($P::State,)*);
            type Item<'w, 's> = ($($P::Item<'w, 's>,)*);

            fn init(world: &mut World, access: &mut Access) -> Self::State {
                let _ = (&world, &access);
                ($($P::init(world, access),)*)
            }

            fn fetch<'w, 's>(state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
                let _ = &ctx;
                let ($($P,)*) = state;
                ($($P::fetch($P, ctx),)*)
            }

            fn finish(state: &mut Self::State, world: &mut World) {
                let _ = &world;
                let ($($P,)*) = state;
                $( $P::finish($P, world); )*
            }
        }
    };
}

#[expect(
    non_snake_case,
    clippy::unused_unit,
    reason = "매크로가 타입 이름을 변수 이름으로 재사용, 매개변수 없는 시스템은 빈 튜플"
)]
mod tuple_params {
    use super::{Access, SystemCtx, SystemParam, World};

    tuple_param!();
    tuple_param!(A);
    tuple_param!(A, B);
    tuple_param!(A, B, C);
    tuple_param!(A, B, C, D);
    tuple_param!(A, B, C, D, E);
    tuple_param!(A, B, C, D, E, F);
    tuple_param!(A, B, C, D, E, F, G);
    tuple_param!(A, B, C, D, E, F, G, H);
}
