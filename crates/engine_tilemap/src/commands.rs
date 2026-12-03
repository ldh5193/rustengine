//! `tilemap.*` 명령.

use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_ecs::{Entity, World};
use engine_reflect::Reflect;
use engine_transform::GlobalTransform;
use glam::DVec2;
use serde_json::{Value as Json, json};

use crate::Tilemap;

fn map_of<'w>(
    world: &'w mut World,
    entity: Entity,
    text: &str,
) -> Result<&'w mut Tilemap, CommandError> {
    world.get_mut::<Tilemap>(entity).ok_or_else(|| {
        CommandError::new(
            codes::COMPONENT_MISSING,
            format!("{text}에 Tilemap이 없습니다"),
        )
    })
}

fn layer_of(map: &Tilemap, layer: Option<&str>) -> Result<usize, CommandError> {
    let name = layer.unwrap_or_default();
    map.layer_index(name).ok_or_else(|| {
        let names: Vec<&str> = map.layers.iter().map(|l| l.name.as_str()).collect();
        CommandError::new(codes::INVALID_VALUE, format!("층 `{name}`이 없습니다"))
            .hint(format!("있는 층: {}", names.join(", ")))
    })
}

fn symbol_of(tile: Option<&str>) -> Result<char, CommandError> {
    let text = tile.unwrap_or(".");
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(CommandError::new(
            codes::INVALID_VALUE,
            format!("tile은 글자 하나여야 합니다 (`{text}`)"),
        )),
    }
}

fn paint(
    ctx: &mut CommandContext<'_>,
    text: &str,
    layer: Option<&str>,
    rect: (usize, usize, usize, usize),
    tile: Option<&str>,
) -> Result<Json, CommandError> {
    let entity = ctx.resolve_entity(text)?;
    let symbol = symbol_of(tile)?;
    let map = map_of(ctx.world, entity, text)?;
    let index = layer_of(map, layer)?;
    let (x, y, w, h) = rect;
    map.fill(index, x, y, w, h, symbol).map_err(|e| {
        let legend: Vec<&str> = map.legend.iter().map(|l| l.symbol.as_str()).collect();
        CommandError::new(codes::INVALID_VALUE, e).hint(format!("범례: {}", legend.join(" ")))
    })?;
    Ok(
        json!({ "entity": entity.to_string(), "layer": map.layers[index].name, "cells": w * h, "tile": symbol.to_string() }),
    )
}

/// 타일 한 칸을 바꾼다 (`tile`을 빼거나 "."이면 지움). 맵 밖이면 맵을 늘린다. 충돌·그림은 다음 프레임에 반영.
#[derive(Reflect, Default)]
pub struct TilemapSet {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 칸 x (왼쪽부터 0)
    pub x: u32,
    /// 칸 y (위부터 0)
    pub y: u32,
    /// 범례 글자 하나
    pub tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    pub layer: Option<String>,
}

impl Command for TilemapSet {
    const NAME: &'static str = "tilemap.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let rect = (self.x as usize, self.y as usize, 1, 1);
        paint(
            ctx,
            &self.entity,
            self.layer.as_deref(),
            rect,
            self.tile.as_deref(),
        )
    }
}

/// 사각형을 한 타일로 채운다 (`tile`을 빼면 지움).
#[derive(Reflect, Default)]
pub struct TilemapFill {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 왼쪽 칸
    pub x: u32,
    /// 위 칸
    pub y: u32,
    /// 너비 (칸)
    pub w: u32,
    /// 높이 (칸)
    pub h: u32,
    /// 범례 글자 하나
    pub tile: Option<String>,
    /// 층 이름 또는 번호 (기본 첫 층)
    pub layer: Option<String>,
}

impl Command for TilemapFill {
    const NAME: &'static str = "tilemap.fill";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let rect = (
            self.x as usize,
            self.y as usize,
            self.w as usize,
            self.h as usize,
        );
        paint(
            ctx,
            &self.entity,
            self.layer.as_deref(),
            rect,
            self.tile.as_deref(),
        )
    }
}

/// 타일맵 내용: 층·크기·범례, 줄 글자 (`x`·`y`·`w`·`h`로 일부만), 풀기 오류.
#[derive(Reflect, Default)]
pub struct TilemapGet {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 층 이름 또는 번호 (기본 첫 층)
    pub layer: Option<String>,
    /// 왼쪽 칸
    pub x: Option<u32>,
    /// 위 칸
    pub y: Option<u32>,
    /// 너비 (칸)
    pub w: Option<u32>,
    /// 높이 (칸)
    pub h: Option<u32>,
}

impl Command for TilemapGet {
    const NAME: &'static str = "tilemap.get";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let map = map_of(ctx.world, entity, &self.entity)?;
        let index = layer_of(map, self.layer.as_deref())?;
        let layer = &map.layers[index];
        let width = layer
            .rows
            .iter()
            .map(|r| r.chars().count())
            .max()
            .unwrap_or(0);
        let x = self.x.unwrap_or(0) as usize;
        let y = self.y.unwrap_or(0) as usize;
        let w = self.w.map_or(width.saturating_sub(x), |w| w as usize);
        let h = self
            .h
            .map_or(layer.rows.len().saturating_sub(y), |h| h as usize);
        let rows: Vec<String> = (y..y + h)
            .map(|yy| (x..x + w).map(|xx| map.tile(index, xx, yy)).collect())
            .collect();
        Ok(json!({
            "entity": entity.to_string(),
            "layers": map.layers.iter().map(|l| json!({
                "name": l.name,
                "width": l.rows.iter().map(|r| r.chars().count()).max().unwrap_or(0),
                "height": l.rows.len(),
                "collision": l.collision,
            })).collect::<Vec<_>>(),
            "legend": map.legend.iter().map(|l| json!({ "symbol": l.symbol, "frame": l.frame })).collect::<Vec<_>>(),
            "tile_size": [map.tile_size.x, map.tile_size.y],
            "origin": [x, y],
            "rows": rows,
            "errors": map.errors(),
        }))
    }
}

/// 월드 좌표의 칸과 층별 글자 (맵 밖이면 `cell`이 null).
#[derive(Reflect, Default)]
pub struct TilemapPick {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 월드 x
    pub x: f64,
    /// 월드 y
    pub y: f64,
}

impl Command for TilemapPick {
    const NAME: &'static str = "tilemap.pick";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let global = ctx
            .world
            .get::<GlobalTransform>(entity)
            .copied()
            .unwrap_or_default();
        let map = map_of(ctx.world, entity, &self.entity)?;
        let scale = DVec2::new(f64::from(global.scale.x), f64::from(global.scale.y));
        let local = (DVec2::new(self.x, self.y) - global.translation.truncate()) / scale;
        let Some((cx, cy)) = map.cell_at(local) else {
            return Ok(json!({ "cell": null }));
        };
        let tiles: Vec<Json> = map
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                json!({ "layer": l.name, "tile": map.tile(i, cx, cy).to_string(), "frame": map.frame_at(i, cx, cy) })
            })
            .collect();
        Ok(json!({ "cell": [cx, cy], "tiles": tiles }))
    }
}
