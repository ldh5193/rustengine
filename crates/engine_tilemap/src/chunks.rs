//! 청크 갱신: 바뀐 청크만 스프라이트 묶음으로 다시 만들어 내보낸다.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use engine_anim::{SpriteSheet, SpriteSheets};
use engine_asset::{AssetRef, AssetServer};
use engine_ecs::{Entity, World};
use engine_graphics::{BatchChunk, BatchSprite, Color, SpriteBatch, SpriteBatches};
use engine_transform::GlobalTransform;
use glam::Vec2;

use crate::colliders::{ChunkColliders, ColliderJob, rebuild_colliders, remove_old_colliders};
use crate::map::REVISION;
use crate::{CHUNK, EMPTY, Grid, TileLegend, TileShape, Tilemap};

/// 칸 하나의 프레임 고르기.
#[derive(Debug, Clone, Default)]
pub(crate) struct TileFrames {
    frames: Vec<u32>,
    fps: f32,
    auto: Vec<u32>,
}

impl TileFrames {
    pub(crate) fn of(legend: &TileLegend) -> Self {
        Self {
            frames: if legend.frames.is_empty() {
                vec![legend.frame]
            } else {
                legend.frames.clone()
            },
            fps: legend.fps,
            auto: legend.auto.clone(),
        }
    }

    fn animated(&self) -> bool {
        self.auto.is_empty() && self.frames.len() > 1 && self.fps > 0.0
    }

    /// `elapsed`초 시점의 애니메이션 순번.
    pub(crate) fn tick(&self, elapsed: f64) -> u64 {
        if !self.animated() {
            return 0;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0 이상 순번"
        )]
        let tick = (elapsed * f64::from(self.fps)).max(0.0) as u64;
        tick
    }
}

/// 같은 글자 이웃 마스크 (위 1, 오른쪽 2, 아래 4, 왼쪽 8). 맵 밖은 다른 칸.
fn neighbor_mask(grid: &Grid, x: usize, y: usize, cell: u16) -> usize {
    let same = |nx: Option<usize>, ny: Option<usize>| match (nx, ny) {
        (Some(nx), Some(ny)) if nx < grid.width && ny < grid.height => grid.get(nx, ny) == cell,
        _ => false,
    };
    usize::from(same(Some(x), y.checked_sub(1)))
        | usize::from(same(x.checked_add(1), Some(y))) << 1
        | usize::from(same(Some(x), y.checked_add(1))) << 2
        | usize::from(same(x.checked_sub(1), Some(y))) << 3
}

/// 칸의 프레임과 애니메이션 여부.
pub(crate) fn cell_frame(
    tiles: &[TileFrames],
    ticks: &[u64],
    grid: &Grid,
    (x, y): (usize, usize),
    cell: u16,
) -> Option<(u32, bool)> {
    let tile = tiles.get(usize::from(cell))?;
    if !tile.auto.is_empty() {
        return tile
            .auto
            .get(neighbor_mask(grid, x, y, cell))
            .map(|f| (*f, false));
    }
    let tick = ticks.get(usize::from(cell)).copied().unwrap_or(0);
    let len = tile.frames.len().max(1) as u64;
    let index = usize::try_from(tick % len).unwrap_or(0);
    tile.frames.get(index).map(|f| (*f, tile.animated()))
}

/// `Tilemap`의 풀어 놓은 격자와 청크. 내용은 엔진만 쓴다.
#[derive(Debug, Clone, Default)]
pub struct TilemapCache(pub(crate) Option<Box<MapState>>);

impl PartialEq for TilemapCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MapState {
    pub(crate) revision: u64,
    pub(crate) tiles: Vec<TileFrames>,
    pub(crate) ticks: Vec<u64>,
    pub(crate) shapes: Vec<TileShape>,
    pub(crate) sheet_generation: u64,
    pub(crate) layers: Vec<LayerState>,
    pub(crate) errors: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LayerState {
    pub(crate) grid: Grid,
    pub(crate) chunks: HashMap<(usize, usize), ChunkState>,
    pub(crate) dirty: HashSet<(usize, usize)>,
    /// 애니메이션 프레임만 바뀐 청크 (충돌은 그대로)
    pub(crate) retint: HashSet<(usize, usize)>,
    /// 마지막으로 내보낸 조각 목록 (청크가 바뀌면 다시 만든다)
    pub(crate) published: Option<Arc<[BatchChunk]>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ChunkState {
    revision: u64,
    animated: bool,
    sprites: Arc<[BatchSprite]>,
    bounds: [Vec2; 2],
    colliders: Vec<Entity>,
}

pub(crate) fn update_tilemaps(world: &mut World) {
    engine_diag::profile_scope!("tilemaps");
    let maps: Vec<(Entity, GlobalTransform, AssetRef)> = world
        .query::<(Entity, &Tilemap, &GlobalTransform)>()
        .map(|(e, m, g)| (e, *g, m.tileset.clone()))
        .collect();
    for (entity, global, tileset) in maps {
        let sheet = sheet_for(world, &tileset);
        let generation = world
            .resource::<SpriteSheets>()
            .map_or(0, SpriteSheets::generation);
        let elapsed = world
            .resource::<engine_time::Time>()
            .map_or(0.0, engine_time::Time::elapsed_secs);
        let fresh = world
            .get::<Tilemap>(entity)
            .is_some_and(|m| m.cache.0.is_none());
        if fresh {
            remove_old_colliders(world, entity);
        }
        let Some(map) = world.get_mut::<Tilemap>(entity) else {
            continue;
        };
        if map.cache.0.is_none() {
            map.cache.0 = Some(Box::new(map.decode()));
        }
        let scale = Vec2::new(global.scale.x, global.scale.y);
        let tile = map.tile_size;
        let meta: Vec<(f32, Color, bool)> = map
            .layers
            .iter()
            .map(|l| (l.z, l.color, l.collision))
            .collect();
        let sorts: Vec<(String, i32)> = map
            .layers
            .iter()
            .map(|l| (l.sort_layer.clone(), l.order))
            .collect();
        let Some(state) = map.cache.0.as_deref_mut() else {
            continue;
        };
        let jobs = sheet.as_ref().map_or_else(Vec::new, |sheet| {
            rebuild_dirty(state, sheet, (generation, elapsed), &meta, (tile, scale))
        });
        let image = sheet.as_ref().map(|s| s.image.clone());
        let batches = publish(entity, state, &meta, &sorts, &global, image.as_ref());
        if let Some(out) = world.resource_mut::<SpriteBatches>() {
            out.batches.extend(batches);
        }
        for (layer, chunk, old, rects, shaped) in jobs {
            let one_way = world
                .get::<Tilemap>(entity)
                .and_then(|m| m.layers.get(layer))
                .is_some_and(|l| l.one_way);
            let occluders = world
                .get::<Tilemap>(entity)
                .and_then(|m| m.layers.get(layer))
                .is_some_and(|l| l.occluders);
            let rects = if one_way {
                rects
                    .iter()
                    .flat_map(|&(x, y, w, h)| (y..y + h).map(move |row| (x, row, w, 1)))
                    .collect()
            } else {
                rects
            };
            let job = ChunkColliders {
                map: entity,
                global: &global,
                tile,
                rects: &rects,
                shaped: &shaped,
                one_way,
                occluders,
            };
            let made = rebuild_colliders(world, old, &job);
            if let Some(state) = world
                .get_mut::<Tilemap>(entity)
                .and_then(|m| m.cache.0.as_deref_mut())
                && let Some(c) = state
                    .layers
                    .get_mut(layer)
                    .and_then(|l| l.chunks.get_mut(&chunk))
            {
                c.colliders = made;
            } else {
                for e in made {
                    world.despawn_recursive(e);
                }
            }
        }
    }
}

/// 시트가 바뀌었으면 전부, 아니면 고친 청크만 다시 만든다. 충돌을 다시 만들 일을 돌려준다.
fn rebuild_dirty(
    state: &mut MapState,
    sheet: &SpriteSheet,
    (generation, elapsed): (u64, f64),
    meta: &[(f32, Color, bool)],
    (tile, scale): (Vec2, Vec2),
) -> Vec<ColliderJob> {
    let mut jobs: Vec<ColliderJob> = Vec::new();
    let mut ticked = false;
    for (tile, last) in state.tiles.iter().zip(&mut state.ticks) {
        let now = tile.tick(elapsed);
        if now != *last {
            *last = now;
            ticked = true;
        }
    }
    if ticked {
        for l in &mut state.layers {
            let animated: Vec<_> = l
                .chunks
                .iter()
                .filter(|(_, c)| c.animated)
                .map(|(k, _)| *k)
                .collect();
            l.retint.extend(animated);
        }
    }
    if state.sheet_generation != generation {
        state.sheet_generation = generation;
        for l in &mut state.layers {
            let (cw, ch) = l.grid.chunks();
            l.dirty
                .extend((0..ch).flat_map(|cy| (0..cw).map(move |cx| (cx, cy))));
        }
    }
    for (index, layer) in state.layers.iter_mut().enumerate() {
        let (_, color, collision) = meta
            .get(index)
            .copied()
            .unwrap_or((0.0, Color::WHITE, false));
        let mut dirty: Vec<_> = layer.dirty.drain().collect();
        dirty.sort_unstable();
        let mut retint: Vec<_> = layer
            .retint
            .drain()
            .filter(|c| !dirty.contains(c))
            .collect();
        retint.sort_unstable();
        if !dirty.is_empty() || !retint.is_empty() {
            layer.published = None;
        }
        let style = ChunkStyle {
            tiles: &state.tiles,
            ticks: &state.ticks,
            sheet,
            size: tile * scale,
            color,
        };
        let legend_shapes = state.shapes.as_slice();
        let full = |c: u16| {
            legend_shapes
                .get(usize::from(c))
                .is_none_or(|s| *s == TileShape::Full)
        };
        let pick = |c: u16| {
            legend_shapes
                .get(usize::from(c))
                .copied()
                .filter(|s| !matches!(s, TileShape::Full | TileShape::None))
        };
        for chunk in retint {
            let colliders = layer
                .chunks
                .remove(&chunk)
                .map_or_else(Vec::new, |c| c.colliders);
            if let Some(mut built) = build_chunk(&layer.grid, chunk, &style) {
                built.colliders = colliders;
                layer.chunks.insert(chunk, built);
            }
        }
        for chunk in dirty {
            let old = layer
                .chunks
                .remove(&chunk)
                .map_or_else(Vec::new, |c| c.colliders);
            let built = build_chunk(&layer.grid, chunk, &style);
            if collision || !old.is_empty() {
                let (rects, shaped) = if collision {
                    (
                        layer.grid.solid_rects(chunk.0, chunk.1, &full),
                        layer.grid.shaped(chunk.0, chunk.1, &pick),
                    )
                } else {
                    (Vec::new(), Vec::new())
                };
                jobs.push((index, chunk, old, rects, shaped));
            }
            if let Some(built) = built {
                layer.chunks.insert(chunk, built);
            }
        }
    }
    jobs
}

/// 층마다 그리기 묶음 하나 (조각 목록은 청크가 바뀔 때만 다시 만든다).
fn publish(
    entity: Entity,
    state: &mut MapState,
    meta: &[(f32, Color, bool)],
    sorts: &[(String, i32)],
    global: &GlobalTransform,
    image: Option<&AssetRef>,
) -> Vec<SpriteBatch> {
    let mut batches = Vec::new();
    for (index, layer) in state.layers.iter_mut().enumerate() {
        let (z, ..) = meta
            .get(index)
            .copied()
            .unwrap_or((0.0, Color::WHITE, false));
        let chunks = layer
            .published
            .get_or_insert_with(|| {
                let mut list: Vec<BatchChunk> = layer
                    .chunks
                    .iter()
                    .map(|(&(cx, cy), chunk)| BatchChunk {
                        key: batch_key(entity, index, cx, cy),
                        revision: chunk.revision,
                        sprites: Arc::clone(&chunk.sprites),
                        bounds: chunk.bounds,
                    })
                    .collect();
                list.sort_by_key(|c| c.key);
                list.into()
            })
            .clone();
        batches.push(SpriteBatch {
            origin: global.translation + glam::DVec3::new(0.0, 0.0, f64::from(z)),
            image: image.cloned(),
            chunks,
            layer: sorts.get(index).map_or_else(String::new, |s| s.0.clone()),
            order: sorts.get(index).map_or(0, |s| s.1),
        });
    }
    batches
}

fn sheet_for(world: &mut World, reference: &AssetRef) -> Option<Arc<SpriteSheet>> {
    let mut sheets = world.remove_resource::<SpriteSheets>()?;
    let sheet = world
        .resource_mut::<AssetServer>()
        .and_then(|server| sheets.load(server, reference));
    world.insert_resource(sheets);
    sheet
}

fn batch_key(entity: Entity, layer: usize, cx: usize, cy: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (entity.to_bits(), layer, cx, cy).hash(&mut h);
    h.finish()
}

/// 청크 스프라이트를 만드는 데 쓰는 맵 값.
struct ChunkStyle<'a> {
    tiles: &'a [TileFrames],
    ticks: &'a [u64],
    sheet: &'a SpriteSheet,
    /// 칸 하나의 월드 크기
    size: Vec2,
    color: Color,
}

fn build_chunk(
    grid: &Grid,
    (cx, cy): (usize, usize),
    style: &ChunkStyle<'_>,
) -> Option<ChunkState> {
    let ChunkStyle {
        tiles,
        ticks,
        sheet,
        size,
        color,
    } = *style;
    let rects = sheet.frames();
    let mut sprites = Vec::new();
    let mut animated = false;
    for y in cy * CHUNK..((cy + 1) * CHUNK).min(grid.height) {
        for x in cx * CHUNK..((cx + 1) * CHUNK).min(grid.width) {
            let cell = grid.get(x, y);
            if cell == EMPTY {
                continue;
            }
            let Some((frame, moving)) = cell_frame(tiles, ticks, grid, (x, y), cell) else {
                continue;
            };
            let Some(rect) = rects.get(frame as usize) else {
                continue;
            };
            animated |= moving;
            #[expect(
                clippy::cast_precision_loss,
                reason = "칸 좌표는 f32·f64가 정확히 담는 작은 정수"
            )]
            let (fx, fy) = (x as f32, y as f32);
            sprites.push(BatchSprite {
                center: Vec2::new((fx + 0.5) * size.x, -(fy + 0.5) * size.y),
                size,
                rect: *rect,
                color,
            });
        }
    }
    if sprites.is_empty() {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "칸 좌표는 f32·f64가 정확히 담는 작은 정수"
    )]
    let (x0, y0, span) = ((cx * CHUNK) as f32, (cy * CHUNK) as f32, CHUNK as f32);
    Some(ChunkState {
        revision: REVISION.fetch_add(1, Ordering::Relaxed),
        animated,
        sprites: sprites.into(),
        bounds: [
            Vec2::new(x0 * size.x, -(y0 + span) * size.y),
            Vec2::new((x0 + span) * size.x, -y0 * size.y),
        ],
        colliders: Vec::new(),
    })
}
