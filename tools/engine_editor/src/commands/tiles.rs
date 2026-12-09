//! 타일 명령: 칸 칠하기, 사각형·채우기.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::World;
use engine_reflect::Reflect;

use super::{missing, run_action};
use crate::actions::Action;
use crate::doc::EditorDoc;
use crate::schema::EditorSchema;

/// 문서의 타일맵, 고른 층 번호, 칠할 글자 (`tile`이 없으면 지우개).
fn tile_target(
    world: &World,
    key: &str,
    layer: Option<&str>,
    tile: Option<&str>,
) -> Result<(engine::tilemap::Tilemap, usize, char), CommandError> {
    let schema = EditorSchema::of(world);
    let doc = world
        .resource::<EditorDoc>()
        .ok_or_else(|| missing("EditorDoc"))?;
    let stored = doc.component(key, "Tilemap").ok_or_else(|| {
        CommandError::new(
            codes::COMPONENT_MISSING,
            format!("`{key}`에 Tilemap이 없습니다"),
        )
    })?;
    let map = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored))
        .map_err(|e| CommandError::new(codes::INVALID_VALUE, e.to_string()))?;
    let layer = map
        .layer_index(layer.unwrap_or_default())
        .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "층이 없습니다"))?;
    let symbol = tile.and_then(|t| t.chars().next()).unwrap_or('.');
    Ok((map, layer, symbol))
}

/// 문서의 타일맵 칸을 칠한다 (Undo 한 칸). `tile`을 빼면 지운다.
#[derive(Reflect, Default)]
pub struct EditorTilePaint {
    /// 타일맵 엔티티 키
    key: String,
    /// 칸 목록 `[[x, y], ..]` (왼쪽 위부터)
    cells: Vec<Vec<u32>>,
    /// 범례 글자 하나
    tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    layer: Option<String>,
}

impl Command for EditorTilePaint {
    const NAME: &'static str = "editor.tile_paint";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (_, layer, symbol) = tile_target(
            ctx.world,
            &self.key,
            self.layer.as_deref(),
            self.tile.as_deref(),
        )?;
        let cells = self
            .cells
            .iter()
            .filter_map(|c| Some((*c.first()? as usize, *c.get(1)? as usize)))
            .collect();
        run_action(
            ctx,
            Action::PaintTiles {
                key: self.key,
                layer,
                cells,
                symbol,
                gesture: None,
            },
        )
    }
}

/// 타일맵을 사각형(`mode: "rect"`, `w`×`h`) 또는 이어진 같은 글자 칸(`mode: "fill"`)으로 칠한다 (Undo 한 칸). `tile`을 빼면 지운다.
#[derive(Reflect, Default)]
pub struct EditorTileFill {
    /// 타일맵 엔티티 키
    key: String,
    /// 시작 칸 x
    x: u32,
    /// 시작 칸 y
    y: u32,
    /// `rect`(기본) 또는 `fill`
    mode: Option<String>,
    /// 사각형 너비 (칸)
    w: Option<u32>,
    /// 사각형 높이 (칸)
    h: Option<u32>,
    /// 범례 글자 하나
    tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    layer: Option<String>,
}

impl Command for EditorTileFill {
    const NAME: &'static str = "editor.tile_fill";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (map, layer, symbol) = tile_target(
            ctx.world,
            &self.key,
            self.layer.as_deref(),
            self.tile.as_deref(),
        )?;
        let (x, y) = (self.x as usize, self.y as usize);
        let cells = match self.mode.as_deref().unwrap_or("rect") {
            "fill" => map.flood_cells(layer, x, y),
            "rect" => {
                let (w, h) = (
                    self.w.unwrap_or(1).max(1) as usize,
                    self.h.unwrap_or(1).max(1) as usize,
                );
                crate::ui::rect_cells((x, y), (x + w - 1, y + h - 1))
            }
            other => {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("mode `{other}` (rect·fill)"),
                ));
            }
        };
        let count = cells.len();
        let mut out = run_action(
            ctx,
            Action::PaintTiles {
                key: self.key,
                layer,
                cells,
                symbol,
                gesture: None,
            },
        )?;
        out["cells"] = json!(count);
        Ok(out)
    }
}
