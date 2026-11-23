//! 번들: 스폰할 때 한 번에 넣는 컴포넌트 묶음. `world.spawn((Position(..), Velocity(..)))`.

use crate::archetype::Archetype;
use crate::component::{Component, ComponentId, Components};

/// 컴포넌트 묶음. 컴포넌트 하나 또는 컴포넌트 튜플(최대 12개).
pub trait Bundle: Send + Sync + 'static {
    /// 묶음에 든 컴포넌트 타입을 등록하고 번호를 `out`에 넣는다.
    fn register(components: &mut Components, out: &mut Vec<ComponentId>);

    /// 값을 아키타입의 각 열 끝에 넣는다.
    fn write(self, archetype: &mut Archetype, components: &Components);
}

fn push<T: Component>(value: T, archetype: &mut Archetype, components: &Components) {
    let column = components
        .id::<T>()
        .and_then(|id| archetype.column_mut::<T>(id));
    let Some(column) = column else {
        engine_diag::engine_check_no_entry!("번들 컴포넌트의 열이 아키타입에 없습니다");
    };
    column.push(value);
}

impl<T: Component> Bundle for T {
    fn register(components: &mut Components, out: &mut Vec<ComponentId>) {
        out.push(components.register::<T>());
    }
    fn write(self, archetype: &mut Archetype, components: &Components) {
        push(self, archetype, components);
    }
}

macro_rules! tuple_bundle {
    ($($name:ident),+) => {
        impl<$($name: Component),+> Bundle for ($($name,)+) {
            fn register(components: &mut Components, out: &mut Vec<ComponentId>) {
                $( out.push(components.register::<$name>()); )+
            }
            #[expect(non_snake_case, reason = "매크로가 타입 이름을 변수 이름으로 재사용")]
            fn write(self, archetype: &mut Archetype, components: &Components) {
                let ($($name,)+) = self;
                $( push($name, archetype, components); )+
            }
        }
    };
}

tuple_bundle!(A);
tuple_bundle!(A, B);
tuple_bundle!(A, B, C);
tuple_bundle!(A, B, C, D);
tuple_bundle!(A, B, C, D, E);
tuple_bundle!(A, B, C, D, E, F);
tuple_bundle!(A, B, C, D, E, F, G);
tuple_bundle!(A, B, C, D, E, F, G, H);
tuple_bundle!(A, B, C, D, E, F, G, H, I);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J, K);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J, K, L);
