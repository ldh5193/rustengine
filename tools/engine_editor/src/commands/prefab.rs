//! 프리팹 명령: 만들기, 풀기, 덮어쓰기 되돌리기·적용.

use engine_reflect::Reflect;

use crate::actions::Action;

/// 엔티티(자손 포함)를 프리팹 파일로 만들고 그 자리를 인스턴스로 바꾼다. 결과 `messages`에 만든 경로.
#[derive(Reflect, Default)]
pub struct EditorPrefabCreate {
    /// 엔티티 키
    key: String,
    /// 저장 경로 (에셋 폴더 기준, 예: prefabs/enemy.prefab.ron). 없으면 prefabs/<이름>.prefab.ron
    path: Option<String>,
}

action_command!(EditorPrefabCreate, "editor.prefab_create", |this| {
    Action::MakePrefab {
        key: this.key,
        path: this.path,
    }
});

/// 프리팹 인스턴스를 보통 엔티티로 푼다 (덮어쓴 값 반영, 안쪽 프리팹까지). Undo 한 칸.
#[derive(Reflect, Default)]
pub struct EditorPrefabUnpack {
    /// 인스턴스 키
    key: String,
}

action_command!(EditorPrefabUnpack, "editor.prefab_unpack", |this| {
    Action::UnpackPrefab { key: this.key }
});

/// 프리팹에서 온 엔티티의 덮어쓰기를 지워 프리팹 값으로 되돌린다.
#[derive(Reflect, Default)]
pub struct EditorRevert {
    /// 엔티티 키 (펼친 키, 예: `slime_a` 또는 `slime_a/eye`)
    key: String,
    /// 컴포넌트 (없으면 이 엔티티의 덮어쓰기 전부)
    component: Option<String>,
}

action_command!(EditorRevert, "editor.revert", |this| {
    Action::RevertOverride {
        key: this.key,
        component: this.component,
    }
});

/// 프리팹 안 엔티티의 덮어쓰기를 프리팹 파일에 써 넣는다. 다른 인스턴스·실행 중 게임도 따라온다.
/// Undo는 이 문서의 덮어쓰기만 되살린다.
#[derive(Reflect, Default)]
pub struct EditorPrefabApply {
    /// 엔티티 키 (펼친 키, 예: `slime_b` 또는 `slime_b/eye`)
    key: String,
    /// 컴포넌트 (없으면 이 엔티티의 덮어쓰기 전부)
    component: Option<String>,
}

action_command!(EditorPrefabApply, "editor.prefab_apply", |this| {
    Action::ApplyOverride {
        key: this.key,
        component: this.component,
    }
});
