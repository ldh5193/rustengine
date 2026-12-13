//! 타일 동작: 문서의 타일맵 칸 칠하기.

use engine_ecs::World;
use engine_reflect::{Reflect, Value};

use super::{Action, apply_one};
use crate::EditorState;
use crate::doc::{EditOp, EditorDoc};
use crate::schema::EditorSchema;

/// 문서의 타일맵 칸을 칠한다.
pub(super) fn paint_tiles(
    world: &mut World,
    schema: &EditorSchema,
    key: &str,
    layer: usize,
    cells: &[(usize, usize)],
    symbol: char,
    gesture: Option<String>,
) {
    let result = (|| {
        let doc = world.resource::<EditorDoc>().ok_or("문서가 없습니다")?;
        let stored = doc
            .component(key, "Tilemap")
            .ok_or_else(|| format!("`{key}`에 Tilemap이 없습니다"))?;
        let mut map = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored))
            .map_err(|e| e.to_string())?;
        for &(x, y) in cells {
            map.set_tile(layer, x, y, symbol)
                .map_err(|e| e.to_string())?;
        }
        Ok::<Value, String>(schema.stored("Tilemap", &map.to_value()))
    })();
    match result {
        Ok(value) => apply_one(
            world,
            Action::Edit {
                label: format!("{key} 타일 칠하기"),
                op: EditOp::SetComponent {
                    key: key.to_owned(),
                    name: "Tilemap".to_owned(),
                    value: Some(value),
                },
                gesture,
            },
        ),
        Err(error) => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.log(format!("타일 칠하기 실패: {error}"));
            }
        }
    }
}
