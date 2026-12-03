//! 타일맵: 글자 격자 층을 32×32 청크 단위로 그리고, 충돌 층을 합친 정적 콜라이더로 만든다.

mod commands;
mod grid;
#[cfg(feature = "script")]
mod script;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use engine_anim::{SpriteSheet, SpriteSheets};
use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetRef, AssetServer};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graphics::{BatchChunk, BatchSprite, Color, SpriteBatch, SpriteBatches};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_transform::GlobalTransform;
use glam::{DVec2, Vec2};

pub use commands::{TilemapFill, TilemapGet, TilemapPick, TilemapSet};
pub use grid::{CHUNK, EMPTY, Grid, is_blank};

/// 범례 한 줄: 글자 → 타일셋 프레임.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct TileLegend {
    /// 글자 한 개 (`.`·공백은 빈 칸)
    pub symbol: String,
    /// 타일셋 시트의 프레임 번호
    pub frame: u32,
}

/// 타일 층.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TileLayer {
    /// 이름
    pub name: String,
    /// 앞뒤 (엔티티 z에 더함)
    pub z: f32,
    /// 곱할 색
    pub color: Color,
    /// 채워진 칸이 정적 콜라이더가 된다
    pub collision: bool,
    /// 충돌 칸이 한쪽 방향 발판 (위에서 내려오는 것만 막음)
    pub one_way: bool,
    /// 위에서 아래로 한 줄씩. 범례 글자, `.`·공백 = 빈 칸
    pub rows: Vec<String>,
}

impl Default for TileLayer {
    fn default() -> Self {
        Self {
            name: String::new(),
            z: 0.0,
            color: Color::WHITE,
            collision: false,
            one_way: false,
            rows: Vec::new(),
        }
    }
}

/// 타일맵. 엔티티 위치 = 왼쪽 위 모서리, 칸 (x, y)는 오른쪽·아래로 센다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Tilemap {
    /// 타일셋 (`*.sheet.ron`의 프레임)
    pub tileset: AssetRef,
    /// 칸 크기 (월드 단위)
    pub tile_size: Vec2,
    /// 글자 → 프레임
    pub legend: Vec<TileLegend>,
    /// 층 (앞의 것부터 그림)
    pub layers: Vec<TileLayer>,
    /// 풀어 놓은 격자·청크 (저장하지 않음, `..Default::default()`로 채운다)
    #[reflect(skip)]
    pub cache: TilemapCache,
}

impl Default for Tilemap {
    fn default() -> Self {
        Self {
            tileset: AssetRef::default(),
            tile_size: Vec2::splat(16.0),
            legend: Vec::new(),
            layers: Vec::new(),
            cache: TilemapCache::default(),
        }
    }
}

/// `Tilemap`의 풀어 놓은 격자와 청크. 내용은 엔진만 쓴다.
#[derive(Debug, Clone, Default)]
pub struct TilemapCache(Option<Box<MapState>>);

impl PartialEq for TilemapCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone)]
struct MapState {
    revision: u64,
    frames: Vec<u32>,
    sheet_generation: u64,
    layers: Vec<LayerState>,
    errors: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct LayerState {
    grid: Grid,
    chunks: HashMap<(usize, usize), ChunkState>,
    dirty: HashSet<(usize, usize)>,
    /// 마지막으로 내보낸 조각 목록 (청크가 바뀌면 다시 만든다)
    published: Option<Arc<[BatchChunk]>>,
}

#[derive(Debug, Clone)]
struct ChunkState {
    revision: u64,
    sprites: Arc<[BatchSprite]>,
    bounds: [Vec2; 2],
    colliders: Vec<Entity>,
}

/// 타일맵이 만든 충돌 엔티티 표시 (저장하지 않는다).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct TileCollider;

static REVISION: AtomicU64 = AtomicU64::new(1);

impl Tilemap {
    /// 층 번호 (이름 또는 숫자, 빈 문자열 = 0).
    #[must_use]
    pub fn layer_index(&self, layer: &str) -> Option<usize> {
        if layer.is_empty() {
            return (!self.layers.is_empty()).then_some(0);
        }
        self.layers
            .iter()
            .position(|l| l.name == layer)
            .or_else(|| layer.parse().ok().filter(|i| *i < self.layers.len()))
    }

    /// 칸 글자 (`.` = 빈 칸).
    #[must_use]
    pub fn tile(&self, layer: usize, x: usize, y: usize) -> char {
        self.layers
            .get(layer)
            .map_or('.', |l| grid::symbol_at(&l.rows, x, y))
    }

    /// 칸을 바꾼다. 맵 밖이면 늘린다.
    ///
    /// # Errors
    /// 층이 없거나 범례에 없는 글자.
    pub fn set_tile(
        &mut self,
        layer: usize,
        x: usize,
        y: usize,
        symbol: char,
    ) -> Result<(), String> {
        self.fill(layer, x, y, 1, 1, symbol)
    }

    /// 사각형을 한 글자로 채운다.
    ///
    /// # Errors
    /// 층이 없거나 범례에 없는 글자.
    pub fn fill(
        &mut self,
        layer: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        symbol: char,
    ) -> Result<(), String> {
        let tile = if is_blank(symbol) {
            EMPTY
        } else {
            let index = self
                .legend
                .iter()
                .position(|l| l.symbol.chars().eq([symbol]))
                .ok_or_else(|| format!("범례에 없는 글자 `{symbol}`"))?;
            u16::try_from(index).map_err(|_| "범례가 너무 큽니다".to_owned())?
        };
        let rows = &mut self
            .layers
            .get_mut(layer)
            .ok_or_else(|| format!("층 {layer}이 없습니다"))?
            .rows;
        for yy in y..y + h {
            for xx in x..x + w {
                grid::set_symbol(rows, xx, yy, if is_blank(symbol) { '.' } else { symbol });
            }
        }
        if let Some(state) = &mut self.cache.0 {
            state.revision = REVISION.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(state) = &mut self.cache.0
            && let Some(l) = state.layers.get_mut(layer)
        {
            for yy in y..y + h {
                for xx in x..x + w {
                    l.grid.set(xx, yy, tile);
                    l.dirty.insert((xx / CHUNK, yy / CHUNK));
                }
            }
        }
        Ok(())
    }

    /// 충돌 층에 채워진 칸인지.
    #[must_use]
    pub fn solid(&self, x: usize, y: usize) -> bool {
        match &self.cache.0 {
            Some(state) => self
                .layers
                .iter()
                .zip(&state.layers)
                .any(|(l, s)| l.collision && s.grid.get(x, y) != EMPTY),
            None => self
                .layers
                .iter()
                .any(|l| l.collision && !is_blank(grid::symbol_at(&l.rows, x, y))),
        }
    }

    /// 격자 크기 (칸, 가장 넓은·높은 층 기준).
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let width = self
            .layers
            .iter()
            .flat_map(|l| l.rows.iter().map(|r| r.chars().count()))
            .max()
            .unwrap_or(0);
        let height = self.layers.iter().map(|l| l.rows.len()).max().unwrap_or(0);
        (width, height)
    }

    /// 칸이 바뀔 때마다 바뀌는 번호 (아직 풀지 않았으면 0).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.cache.0.as_ref().map_or(0, |s| s.revision)
    }

    /// 줄 글자를 코드에서 직접 바꾼 뒤 부른다: 다음 프레임에 전부 다시 푼다.
    pub fn mark_changed(&mut self) {
        self.cache.0 = None;
    }

    /// 마지막으로 풀 때의 오류 (범례에 없는 글자 등).
    #[must_use]
    pub fn errors(&self) -> &[String] {
        self.cache.0.as_ref().map_or(&[], |s| &s.errors)
    }

    /// 칸 (x, y)의 가운데 (맵 기준, 스케일 전).
    #[must_use]
    pub fn cell_center(&self, x: usize, y: usize) -> DVec2 {
        #[expect(clippy::cast_precision_loss, reason = "칸 좌표")]
        let (x, y) = (x as f64, y as f64);
        DVec2::new(
            (x + 0.5) * f64::from(self.tile_size.x),
            -(y + 0.5) * f64::from(self.tile_size.y),
        )
    }

    /// 맵 기준 점의 칸 (맵 왼쪽·위 밖이면 `None`).
    #[must_use]
    pub fn cell_at(&self, local: DVec2) -> Option<(usize, usize)> {
        let x = local.x / f64::from(self.tile_size.x);
        let y = -local.y / f64::from(self.tile_size.y);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0 이상만 칸으로 바꾼다"
        )]
        (x >= 0.0 && y >= 0.0).then_some((x as usize, y as usize))
    }

    fn decode(&self) -> MapState {
        let mut symbols = HashMap::new();
        let mut errors = Vec::new();
        for (i, entry) in self.legend.iter().enumerate() {
            let mut chars = entry.symbol.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if !is_blank(c) => {
                    symbols.insert(c, u16::try_from(i).unwrap_or(EMPTY - 1));
                }
                _ => errors.push(format!(
                    "legend[{i}]: 글자 하나여야 합니다 (`{}`)",
                    entry.symbol
                )),
            }
        }
        let layers = self
            .layers
            .iter()
            .map(|layer| {
                let (grid, problems) = Grid::decode(&layer.rows, &symbols);
                errors.extend(
                    problems
                        .into_iter()
                        .map(|p| format!("층 `{}` {p}", layer.name)),
                );
                let (cw, ch) = grid.chunks();
                LayerState {
                    grid,
                    chunks: HashMap::new(),
                    dirty: (0..ch)
                        .flat_map(|cy| (0..cw).map(move |cx| (cx, cy)))
                        .collect(),
                    published: None,
                }
            })
            .collect();
        MapState {
            revision: REVISION.fetch_add(1, Ordering::Relaxed),
            frames: self.legend.iter().map(|l| l.frame).collect(),
            sheet_generation: u64::MAX,
            layers,
            errors,
        }
    }
}

/// 타일맵 기능: `Tilemap` 등록, 청크 그리기 묶음·충돌, `tilemap.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct TilemapPlugin;

impl Plugin for TilemapPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Tilemap>()
            .register_command::<TilemapSet>()
            .register_command::<TilemapFill>()
            .register_command::<TilemapGet>()
            .register_command::<TilemapPick>()
            .add_systems(Stage::PostUpdate, update_tilemaps);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

/// 다시 만든 청크의 충돌 (층, 청크, 옛 엔티티, 새 사각형).
type ColliderJob = (
    usize,
    (usize, usize),
    Vec<Entity>,
    Vec<(usize, usize, usize, usize)>,
);

fn update_tilemaps(world: &mut World) {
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
        let Some(state) = map.cache.0.as_deref_mut() else {
            continue;
        };
        let jobs = sheet.as_ref().map_or_else(Vec::new, |sheet| {
            rebuild_dirty(state, sheet, generation, &meta, (tile, scale))
        });
        let image = sheet.as_ref().map(|s| s.image.clone());
        let batches = publish(entity, state, &meta, &global, image.as_ref());
        if let Some(out) = world.resource_mut::<SpriteBatches>() {
            out.batches.extend(batches);
        }
        for (layer, chunk, old, rects) in jobs {
            let one_way = world
                .get::<Tilemap>(entity)
                .and_then(|m| m.layers.get(layer))
                .is_some_and(|l| l.one_way);
            let rects = if one_way {
                rects
                    .iter()
                    .flat_map(|&(x, y, w, h)| (y..y + h).map(move |row| (x, row, w, 1)))
                    .collect()
            } else {
                rects
            };
            let made = rebuild_colliders(world, entity, &global, tile, old, &rects, one_way);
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
    generation: u64,
    meta: &[(f32, Color, bool)],
    (tile, scale): (Vec2, Vec2),
) -> Vec<ColliderJob> {
    let mut jobs: Vec<ColliderJob> = Vec::new();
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
        if !dirty.is_empty() {
            layer.published = None;
        }
        for chunk in dirty {
            let old = layer
                .chunks
                .remove(&chunk)
                .map_or_else(Vec::new, |c| c.colliders);
            let built = build_chunk(
                &layer.grid,
                chunk,
                &state.frames,
                sheet,
                (tile, scale),
                color,
            );
            if collision || !old.is_empty() {
                let rects = if collision {
                    layer.grid.solid_rects(chunk.0, chunk.1)
                } else {
                    Vec::new()
                };
                jobs.push((index, chunk, old, rects));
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

fn build_chunk(
    grid: &Grid,
    (cx, cy): (usize, usize),
    frames: &[u32],
    sheet: &SpriteSheet,
    (tile, scale): (Vec2, Vec2),
    color: Color,
) -> Option<ChunkState> {
    let size = tile * scale;
    let rects = sheet.frames();
    let mut sprites = Vec::new();
    for y in cy * CHUNK..((cy + 1) * CHUNK).min(grid.height) {
        for x in cx * CHUNK..((cx + 1) * CHUNK).min(grid.width) {
            let cell = grid.get(x, y);
            if cell == EMPTY {
                continue;
            }
            let Some(rect) = frames
                .get(usize::from(cell))
                .and_then(|f| rects.get(*f as usize))
            else {
                continue;
            };
            #[expect(clippy::cast_precision_loss, reason = "칸 좌표")]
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
    #[expect(clippy::cast_precision_loss, reason = "칸 좌표")]
    let (x0, y0, span) = ((cx * CHUNK) as f32, (cy * CHUNK) as f32, CHUNK as f32);
    Some(ChunkState {
        revision: REVISION.fetch_add(1, Ordering::Relaxed),
        sprites: sprites.into(),
        bounds: [
            Vec2::new(x0 * size.x, -(y0 + span) * size.y),
            Vec2::new((x0 + span) * size.x, -y0 * size.y),
        ],
        colliders: Vec::new(),
    })
}

fn remove_old_colliders(world: &mut World, map: Entity) {
    let old: Vec<Entity> = world
        .children(map)
        .iter()
        .copied()
        .filter(|c| world.has::<TileCollider>(*c))
        .collect();
    for e in old {
        world.despawn_recursive(e);
    }
}

#[cfg(feature = "physics")]
fn rebuild_colliders(
    world: &mut World,
    map: Entity,
    global: &GlobalTransform,
    tile: Vec2,
    old: Vec<Entity>,
    rects: &[(usize, usize, usize, usize)],
    one_way: bool,
) -> Vec<Entity> {
    use engine_physics_2d::{Collider, RigidBody};
    use engine_scene::Transient;
    use engine_transform::Transform;
    for e in old {
        world.despawn_recursive(e);
    }
    let (tw, th) = (f64::from(tile.x), f64::from(tile.y));
    rects
        .iter()
        .map(|&(left, top, width, height)| {
            #[expect(clippy::cast_precision_loss, reason = "칸 좌표")]
            let (left, top, width, height) = (left as f64, top as f64, width as f64, height as f64);
            let local =
                Transform::from_xyz((left + width / 2.0) * tw, -(top + height / 2.0) * th, 0.0);
            let world_pos = global.translation
                + (global.rotation * (local.translation.as_vec3() * global.scale)).as_dvec3();
            let placed = GlobalTransform {
                translation: world_pos,
                rotation: global.rotation,
                scale: global.scale,
            };
            let collider = world.spawn((
                local,
                placed,
                Collider {
                    one_way,
                    ..Collider::rect(width * tw, height * th)
                },
                RigidBody::fixed(),
                Transient,
                TileCollider,
            ));
            // 방금 만든 자식이라 순환이 생길 수 없다.
            let _ = world.set_parent(collider, map);
            collider
        })
        .collect()
}

#[cfg(not(feature = "physics"))]
fn rebuild_colliders(
    world: &mut World,
    _map: Entity,
    _global: &GlobalTransform,
    _tile: Vec2,
    old: Vec<Entity>,
    _rects: &[(usize, usize, usize, usize)],
    _one_way: bool,
) -> Vec<Entity> {
    for e in old {
        world.despawn_recursive(e);
    }
    Vec::new()
}

#[cfg(test)]
mod tests;
