//! Deterministic chunked tilemap culling and atlas/layer batching.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind};
use crate::camera::Camera2D;

/// Single tile cell inside a [`TileChunk`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TileCell {
    /// Local column index within the chunk (`0..chunk_cols`).
    pub col: u32,
    /// Local row index within the chunk (`0..chunk_rows`).
    pub row: u32,
    /// Logical tile identifier in the tileset.
    pub tile_id: u32,
    /// Texture atlas identifier for batch grouping.
    pub atlas_id: u32,
    /// Rendering layer index for deterministic draw ordering.
    pub layer: u32,
    /// Normalized atlas UV rectangle `[u0, v0, u1, v1]`.
    pub uv_rect: [f32; 4],
    /// Straight-alpha RGBA tint normalized to `[0.0, 1.0]`.
    pub tint: [f32; 4],
    /// Flips tile UVs horizontally.
    pub flip_x: bool,
    /// Flips tile UVs vertically.
    pub flip_y: bool,
}

impl TileCell {
    /// Creates a tile cell with neutral white tint and no UV flipping.
    #[must_use]
    pub const fn new(
        col: u32,
        row: u32,
        tile_id: u32,
        atlas_id: u32,
        layer: u32,
        uv_rect: [f32; 4],
    ) -> Self {
        Self {
            col,
            row,
            tile_id,
            atlas_id,
            layer,
            uv_rect,
            tint: [1.0, 1.0, 1.0, 1.0],
            flip_x: false,
            flip_y: false,
        }
    }

    /// Sets per-tile RGBA tint.
    #[must_use]
    pub fn with_tint(mut self, tint: [f32; 4]) -> Self {
        self.tint = [
            sanitize_unit(tint[0]),
            sanitize_unit(tint[1]),
            sanitize_unit(tint[2]),
            sanitize_unit(tint[3]),
        ];
        self
    }

    /// Sets horizontal/vertical UV flipping flags.
    #[must_use]
    pub const fn with_flip(mut self, flip_x: bool, flip_y: bool) -> Self {
        self.flip_x = flip_x;
        self.flip_y = flip_y;
        self
    }

    /// Returns effective `[u0, v0, u1, v1]` with `flip_x`/`flip_y` applied.
    #[must_use]
    pub fn effective_uv_rect(&self) -> [f32; 4] {
        let [u0, v0, u1, v1] = self.uv_rect;
        let (eu0, eu1) = if self.flip_x { (u1, u0) } else { (u0, u1) };
        let (ev0, ev1) = if self.flip_y { (v1, v0) } else { (v0, v1) };
        [
            canonicalize_f32(eu0),
            canonicalize_f32(ev0),
            canonicalize_f32(eu1),
            canonicalize_f32(ev1),
        ]
    }
}

/// Rectangular chunk of tiles in Y-down world space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TileChunk {
    /// Chunk grid X coordinate (`world_x = chunk_x * chunk_cols * tile_size[0]`).
    pub chunk_x: i32,
    /// Chunk grid Y coordinate (`world_y = chunk_y * chunk_rows * tile_size[1]`).
    pub chunk_y: i32,
    /// Number of tile columns per chunk (`>= 1`).
    pub chunk_cols: u32,
    /// Number of tile rows per chunk (`>= 1`).
    pub chunk_rows: u32,
    /// World dimensions `[tile_w, tile_h]` of each tile (`>= 1.0`).
    pub tile_size: [f32; 2],
    /// Occupied tiles inside this chunk.
    pub cells: Vec<TileCell>,
}

impl TileChunk {
    /// Creates an empty [`TileChunk`].
    #[must_use]
    pub fn new(
        chunk_x: i32,
        chunk_y: i32,
        chunk_cols: u32,
        chunk_rows: u32,
        tile_size: [f32; 2],
    ) -> Self {
        Self {
            chunk_x,
            chunk_y,
            chunk_cols: chunk_cols.max(1),
            chunk_rows: chunk_rows.max(1),
            tile_size: [
                if tile_size[0].is_finite() {
                    canonicalize_f32(tile_size[0].max(1.0))
                } else {
                    16.0
                },
                if tile_size[1].is_finite() {
                    canonicalize_f32(tile_size[1].max(1.0))
                } else {
                    16.0
                },
            ],
            cells: Vec::new(),
        }
    }

    /// Appends a tile cell to this chunk.
    pub fn push_cell(&mut self, cell: TileCell) {
        self.cells.push(cell);
    }

    /// Builder helper setting all cells on this chunk.
    #[must_use]
    pub fn with_cells(mut self, cells: Vec<TileCell>) -> Self {
        self.cells = cells;
        self
    }

    /// Returns this chunk's Y-down world AABB `(min_x, min_y, max_x, max_y)`.
    #[must_use]
    pub fn world_bounds(&self) -> (f32, f32, f32, f32) {
        let chunk_w = self.chunk_cols.max(1) as f32 * self.tile_size[0].max(1.0);
        let chunk_h = self.chunk_rows.max(1) as f32 * self.tile_size[1].max(1.0);
        let min_x = self.chunk_x as f32 * chunk_w;
        let min_y = self.chunk_y as f32 * chunk_h;
        (
            canonicalize_f32(min_x),
            canonicalize_f32(min_y),
            canonicalize_f32(min_x + chunk_w),
            canonicalize_f32(min_y + chunk_h),
        )
    }

    /// Returns `true` when this chunk's AABB overlaps `viewport_bounds` `(min_x, min_y, max_x, max_y)`.
    #[must_use]
    pub fn intersects_aabb(&self, viewport_bounds: (f32, f32, f32, f32)) -> bool {
        let (vmin_x, vmin_y, vmax_x, vmax_y) = normalize_aabb(viewport_bounds);
        let (cmin_x, cmin_y, cmax_x, cmax_y) = self.world_bounds();
        cmax_x > vmin_x && cmin_x < vmax_x && cmax_y > vmin_y && cmin_y < vmax_y
    }
}

/// Draw batch grouped deterministically by `(layer, atlas_id)`.
#[derive(Clone, Debug, PartialEq)]
pub struct TileBatch {
    /// Rendering layer index.
    pub layer: u32,
    /// Texture atlas identifier.
    pub atlas_id: u32,
    /// Ordered `TexturedQuad` instances ready for GPU upload.
    pub instances: Vec<GpuPrimitiveInstance>,
}

/// Filters `chunks` to those intersecting `viewport_bounds` `(min_x, min_y, max_x, max_y)`
/// in deterministic `(chunk_y, chunk_x)` order.
#[must_use]
pub fn cull_tile_chunks(
    chunks: &[TileChunk],
    viewport_bounds: (f32, f32, f32, f32),
) -> Vec<&TileChunk> {
    let mut visible: Vec<&TileChunk> = chunks
        .iter()
        .filter(|chunk| chunk.intersects_aabb(viewport_bounds))
        .collect();
    visible.sort_by_key(|c| (c.chunk_y, c.chunk_x));
    visible
}

/// Convenience helper culling tile chunks against a [`Camera2D`]'s visible world bounds.
#[must_use]
pub fn cull_tile_chunks_for_camera<'a>(
    chunks: &'a [TileChunk],
    camera: &Camera2D,
) -> Vec<&'a TileChunk> {
    cull_tile_chunks(chunks, camera.visible_bounds())
}

/// Deterministic chunked tilemap cull-and-batch pipeline.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TilemapBatcher {
    chunks: Vec<TileChunk>,
}

impl TilemapBatcher {
    /// Creates an empty [`TilemapBatcher`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes all registered chunks.
    pub fn clear(&mut self) {
        self.chunks.clear();
    }

    /// Registers a [`TileChunk`].
    pub fn add_chunk(&mut self, chunk: TileChunk) {
        self.chunks.push(chunk);
    }

    /// Returns all registered chunks.
    #[must_use]
    pub fn chunks(&self) -> &[TileChunk] {
        &self.chunks
    }

    /// Returns all chunks intersecting `viewport_bounds` `(min_x, min_y, max_x, max_y)`.
    #[must_use]
    pub fn cull_chunks(&self, viewport_bounds: (f32, f32, f32, f32)) -> Vec<&TileChunk> {
        cull_tile_chunks(&self.chunks, viewport_bounds)
    }

    /// Returns all chunks intersecting `camera.visible_bounds()`.
    #[must_use]
    pub fn cull_chunks_for_camera(&self, camera: &Camera2D) -> Vec<&TileChunk> {
        cull_tile_chunks_for_camera(&self.chunks, camera)
    }

    /// Culls chunks against `viewport_bounds` and produces deterministic [`TileBatch`] groups
    /// ordered by `(layer, atlas_id)` and internally sorted by `(chunk_y, chunk_x, row, col, tile_id)`.
    #[must_use]
    pub fn build_batches(&self, viewport_bounds: (f32, f32, f32, f32)) -> Vec<TileBatch> {
        type TileSortKey = (i32, i32, u32, u32, u32);
        let visible_chunks = self.cull_chunks(viewport_bounds);
        let mut grouped: BTreeMap<(u32, u32), Vec<(TileSortKey, GpuPrimitiveInstance)>> =
            BTreeMap::new();

        for chunk in visible_chunks {
            let (origin_x, origin_y, _, _) = chunk.world_bounds();
            let tw = chunk.tile_size[0].max(1.0);
            let th = chunk.tile_size[1].max(1.0);
            let hw = canonicalize_f32(tw * 0.5);
            let hh = canonicalize_f32(th * 0.5);

            for cell in &chunk.cells {
                let cx = canonicalize_f32(origin_x + (cell.col as f32 + 0.5) * tw);
                let cy = canonicalize_f32(origin_y + (cell.row as f32 + 0.5) * th);
                let inst = GpuPrimitiveInstance {
                    center_half: [cx, cy, hw, hh],
                    geom: [cx, cy, 0.0, 0.0],
                    color: cell.tint,
                    emissive: [0.0; 4],
                    uv_rect: cell.effective_uv_rect(),
                    params: [0.0, 0.0, 0.0, 1.0],
                    meta: [PrimitiveKind::TexturedQuad as u32, cell.layer, 0, 0],
                };
                let sort_key = (
                    chunk.chunk_y,
                    chunk.chunk_x,
                    cell.row,
                    cell.col,
                    cell.tile_id,
                );
                grouped
                    .entry((cell.layer, cell.atlas_id))
                    .or_default()
                    .push((sort_key, inst));
            }
        }

        let mut batches = Vec::with_capacity(grouped.len());
        for ((layer, atlas_id), mut items) in grouped {
            items.sort_by_key(|(key, _)| *key);
            let instances = items.into_iter().map(|(_, inst)| inst).collect();
            batches.push(TileBatch {
                layer,
                atlas_id,
                instances,
            });
        }
        batches
    }

    /// Builds deterministic tile batches visible from `camera`.
    #[must_use]
    pub fn build_batches_for_camera(&self, camera: &Camera2D) -> Vec<TileBatch> {
        self.build_batches(camera.visible_bounds())
    }

    /// Flattens all visible [`TileBatch`]es into a single ordered instance vector.
    #[must_use]
    pub fn flatten_instances(
        &self,
        viewport_bounds: (f32, f32, f32, f32),
    ) -> Vec<GpuPrimitiveInstance> {
        let batches = self.build_batches(viewport_bounds);
        let total: usize = batches.iter().map(|b| b.instances.len()).sum();
        let mut out = Vec::with_capacity(total);
        for batch in batches {
            out.extend(batch.instances);
        }
        out
    }
}

fn normalize_aabb(bounds: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (x0, y0, x1, y1) = bounds;
    let min_x = if x0.is_finite() && x1.is_finite() {
        x0.min(x1)
    } else {
        0.0
    };
    let max_x = if x0.is_finite() && x1.is_finite() {
        x0.max(x1)
    } else {
        0.0
    };
    let min_y = if y0.is_finite() && y1.is_finite() {
        y0.min(y1)
    } else {
        0.0
    };
    let max_y = if y0.is_finite() && y1.is_finite() {
        y0.max(y1)
    } else {
        0.0
    };
    (min_x, min_y, max_x, max_y)
}

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        canonicalize_f32(v.clamp(0.0, 1.0))
    } else {
        1.0
    }
}
