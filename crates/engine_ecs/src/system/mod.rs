//! 시스템 매개변수(`Res`·`ResMut`·`Query`·`Commands`)와 시스템 실행.

use std::any::TypeId;

use crate::component::ComponentId;
use crate::query::ComponentList;

mod context;
mod function;
mod param;
mod query;
mod runner;

pub(crate) use context::CtxBuffers;
pub use context::SystemCtx;
pub use function::{
    BoxedSystem, ExclusiveMarker, IntoSystem, ParamMarker, ParamSystem, SystemKind,
    SystemParamFunction,
};
pub use param::{Res, ResMut, SystemParam, SystemParamItem};
pub use query::{PAR_CHUNK_MIN, Query, QueryIterMut, QueryIterRef, QueryState};
pub use runner::{BatchRunner, Job, JobTiming};

/// 시스템이 읽고 쓰는 것. 등록 때 충돌 검사와 병렬 배치 판단에 쓴다.
#[derive(Debug, Default, Clone)]
pub struct Access {
    /// (컴포넌트, 쓰기 여부, 이름, 조건 번호)
    components: Vec<(ComponentId, bool, &'static str, usize)>,
    resources: Vec<(TypeId, bool, &'static str)>,
    /// 쿼리별 조건 (있어야 할 것, 없어야 할 것). 0번은 조건 없음.
    filters: Vec<(ComponentList, ComponentList)>,
    current: usize,
    conflicts: Vec<String>,
    /// 지연 명령(`Commands`)을 쓰는지 (쓰면 배치가 거기서 끝난다).
    deferred: bool,
}

impl Access {
    /// 이후 기록하는 접근이 이 조건의 쿼리에서 나온 것임을 알린다. [`Access::end_query`]로 끝낸다.
    pub fn begin_query(&mut self, with: ComponentList, without: ComponentList) {
        if self.filters.is_empty() {
            self.filters.push(Default::default());
        }
        self.filters.push((with, without));
        self.current = self.filters.len() - 1;
    }

    /// [`Access::begin_query`]를 끝낸다.
    pub fn end_query(&mut self) {
        self.current = 0;
    }

    fn disjoint(&self, a: usize, b: usize) -> bool {
        Self::filters_disjoint(self.filters.get(a), self.filters.get(b))
    }

    fn filters_disjoint(
        a: Option<&(ComponentList, ComponentList)>,
        b: Option<&(ComponentList, ComponentList)>,
    ) -> bool {
        let (Some((with_a, without_a)), Some((with_b, without_b))) = (a, b) else {
            return false;
        };
        with_a.iter().any(|id| without_b.contains(id))
            || with_b.iter().any(|id| without_a.contains(id))
    }

    /// 지연 명령을 쓴다고 표시한다 (`&mut Commands` 매개변수).
    pub fn defer(&mut self) {
        self.deferred = true;
    }

    /// 지연 명령을 쓰는지.
    #[must_use]
    pub fn is_deferred(&self) -> bool {
        self.deferred
    }

    /// 필요한 리소스 (타입 번호, 이름). 같은 리소스를 두 번 읽으면 두 번 나온다.
    pub fn resources(&self) -> impl Iterator<Item = (TypeId, &'static str)> + '_ {
        self.resources.iter().map(|(id, _, name)| (*id, *name))
    }

    /// 다른 시스템과 동시에 돌 수 없는 이유 (겹치지 않으면 `None`).
    #[must_use]
    pub fn overlap(&self, other: &Self) -> Option<String> {
        for &(id, write, name, filter) in &self.components {
            for &(other_id, other_write, _, other_filter) in &other.components {
                if id == other_id
                    && (write || other_write)
                    && !Self::filters_disjoint(
                        self.filters.get(filter),
                        other.filters.get(other_filter),
                    )
                {
                    let how = match (write, other_write) {
                        (true, true) => "둘 다 씀",
                        (true, false) => "이쪽이 쓰고 저쪽이 읽음",
                        _ => "이쪽이 읽고 저쪽이 씀",
                    };
                    return Some(format!("`{}` ({how})", short_name(name)));
                }
            }
        }
        for &(id, write, name) in &self.resources {
            if other
                .resources
                .iter()
                .any(|&(other_id, other_write, _)| id == other_id && (write || other_write))
            {
                return Some(format!("리소스 `{}`", short_name(name)));
            }
        }
        None
    }

    /// 컴포넌트 읽기.
    pub fn read(&mut self, id: ComponentId, name: &'static str) {
        self.add_component(id, false, name);
    }

    /// 컴포넌트 쓰기.
    pub fn write(&mut self, id: ComponentId, name: &'static str) {
        self.add_component(id, true, name);
    }

    fn add_component(&mut self, id: ComponentId, write: bool, name: &'static str) {
        let current = self.current;
        let clash = self.components.iter().any(|&(k, w, _, filter)| {
            k == id && (w || write) && (filter == current || !self.disjoint(filter, current))
        });
        if clash {
            self.conflicts.push(format!(
                "`{name}`를 쓰기(&mut)와 다른 접근으로 동시에 요청 (두 쿼리가 같은 엔티티를 고를 수 있음 — 한쪽에 `Without<..>`를 붙이면 배타적이 된다)"
            ));
        }
        self.components.push((id, write, name, current));
    }

    /// 리소스 읽기.
    pub fn read_resource(&mut self, id: TypeId, name: &'static str) {
        self.add_resource(id, false, name);
    }

    /// 리소스 쓰기.
    pub fn write_resource(&mut self, id: TypeId, name: &'static str) {
        self.add_resource(id, true, name);
    }

    fn add_resource(&mut self, id: TypeId, write: bool, name: &'static str) {
        if self
            .resources
            .iter()
            .any(|(k, w, _)| *k == id && (*w || write))
        {
            self.conflicts.push(format!(
                "`{name}`를 쓰기(ResMut)와 다른 접근으로 동시에 요청"
            ));
        }
        self.resources.push((id, write, name));
    }

    /// 충돌 목록 (비어 있으면 문제없음).
    #[must_use]
    pub fn conflicts(&self) -> &[String] {
        &self.conflicts
    }

    /// 쓰는 컴포넌트 이름 목록 (진단용).
    pub fn writes(&self) -> impl Iterator<Item = &'static str> + '_ {
        let components = self.components.iter().map(|(_, w, n, _)| (*w, *n));
        let resources = self.resources.iter().map(|(_, w, n)| (*w, *n));
        components
            .chain(resources)
            .filter(|(w, _)| *w)
            .map(|(_, n)| n)
    }
}

/// `engine_transform::Transform` → `Transform` (제네릭 인자 안의 경로도 줄인다).
#[must_use]
pub fn short_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut segment = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() || c == '_' || c == ':' {
            segment.push(c);
        } else {
            out.push_str(segment.rsplit("::").next().unwrap_or(""));
            segment.clear();
            out.push(c);
        }
    }
    out.push_str(segment.rsplit("::").next().unwrap_or(""));
    out
}
