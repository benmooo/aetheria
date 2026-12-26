//! Annotated visual diff with Rec.709 integer luma delta and connected-component
//! tight bounding-box region clustering (`ai3.visual_diff_annotated`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by [`diff_frames_with_regions`].
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum VisualDiffError {
    /// Width or height was zero or overflowed pixel/byte size limits.
    #[error("invalid visual diff dimensions {width}x{height}")]
    DimensionMismatch {
        /// Frame width in pixels.
        width: u32,
        /// Frame height in pixels.
        height: u32,
    },
    /// One of the input RGBA8 buffers did not match `width * height * 4`.
    #[error("buffer length mismatch for {label}: expected {expected} bytes, got {actual}")]
    BufferLengthMismatch {
        /// Which input buffer failed validation (`"frame_a_rgba"` or `"frame_b_rgba"`).
        label: &'static str,
        /// Expected byte length.
        expected: usize,
        /// Actual byte length.
        actual: usize,
    },
}

/// Tight pixel-exact axis-aligned bounding box for a connected cluster of changed tiles.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VisualDiffRegion {
    /// Leftmost changed pixel X coordinate (inclusive).
    pub x: u32,
    /// Topmost changed pixel Y coordinate (inclusive).
    pub y: u32,
    /// Tight region width in pixels (`>= 1`).
    pub width: u32,
    /// Tight region height in pixels (`>= 1`).
    pub height: u32,
    /// Number of changed pixels belonging to this region.
    pub changed_pixels: u64,
    /// Maximum pixel delta observed within this region.
    pub max_luma_delta: u8,
}

/// Structured, serializable visual diff report with tight region bounding boxes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VisualDiffReport {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Total pixel count (`width * height`).
    pub total_pixels: u64,
    /// Number of pixels exceeding `luma_threshold`.
    pub changed_pixels: u64,
    /// Percentage (`0.0..=100.0`) of changed pixels, canonicalized via `canonicalize_f32`.
    pub changed_pct: f32,
    /// Maximum pixel delta across the entire frame.
    pub max_luma_delta: u8,
    /// Mean pixel delta across all pixels, canonicalized via `canonicalize_f32`.
    pub mean_luma_delta: f32,
    /// Connected dirty-tile clusters sorted ascending by `(y, x)`.
    pub regions: Vec<VisualDiffRegion>,
    /// `true` iff `changed_pixels == 0`.
    pub identical: bool,
}

#[derive(Copy, Clone, Debug)]
struct TileStats {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    changed_pixels: u64,
    max_luma_delta: u8,
}

impl TileStats {
    fn new(x: u32, y: u32, delta: u8) -> Self {
        Self {
            min_x: x,
            min_y: y,
            max_x: x,
            max_y: y,
            changed_pixels: 1,
            max_luma_delta: delta,
        }
    }

    fn record(&mut self, x: u32, y: u32, delta: u8) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
        self.changed_pixels += 1;
        self.max_luma_delta = self.max_luma_delta.max(delta);
    }

    fn merge(&mut self, other: Self) {
        self.min_x = self.min_x.min(other.min_x);
        self.min_y = self.min_y.min(other.min_y);
        self.max_x = self.max_x.max(other.max_x);
        self.max_y = self.max_y.max(other.max_y);
        self.changed_pixels += other.changed_pixels;
        self.max_luma_delta = self.max_luma_delta.max(other.max_luma_delta);
    }
}

/// Computes integer Rec.709 luma delta `(2126*dr + 7152*dg + 722*db) / 10000`.
#[inline]
fn rec709_luma_delta(dr: u8, dg: u8, db: u8) -> u8 {
    ((2126u32 * u32::from(dr) + 7152u32 * u32::from(dg) + 722u32 * u32::from(db)) / 10000u32) as u8
}

/// Compares two straight-alpha RGBA8 frames, computes Rec.709 integer luma + alpha deltas,
/// clusters adjacent dirty tiles deterministically via 4-connected BFS, and emits tight
/// pixel-exact bounding-box [`VisualDiffRegion`]s sorted ascending by `(y, x)`.
pub fn diff_frames_with_regions(
    width: u32,
    height: u32,
    frame_a_rgba: &[u8],
    frame_b_rgba: &[u8],
    luma_threshold: u8,
    tile_size: u32,
) -> Result<VisualDiffReport, VisualDiffError> {
    if width == 0 || height == 0 {
        return Err(VisualDiffError::DimensionMismatch { width, height });
    }
    let total_pixels_usize = (width as usize)
        .checked_mul(height as usize)
        .ok_or(VisualDiffError::DimensionMismatch { width, height })?;
    let expected_bytes = total_pixels_usize
        .checked_mul(4)
        .ok_or(VisualDiffError::DimensionMismatch { width, height })?;

    if frame_a_rgba.len() != expected_bytes {
        return Err(VisualDiffError::BufferLengthMismatch {
            label: "frame_a_rgba",
            expected: expected_bytes,
            actual: frame_a_rgba.len(),
        });
    }
    if frame_b_rgba.len() != expected_bytes {
        return Err(VisualDiffError::BufferLengthMismatch {
            label: "frame_b_rgba",
            expected: expected_bytes,
            actual: frame_b_rgba.len(),
        });
    }

    let ts = tile_size.max(1);
    let tiles_x = width.div_ceil(ts);
    let tiles_y = height.div_ceil(ts);

    let mut dirty_tiles: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut tile_stats: BTreeMap<(u32, u32), TileStats> = BTreeMap::new();
    let mut changed_pixels: u64 = 0;
    let mut max_luma_delta: u8 = 0;
    let mut sum_luma_delta: u64 = 0;

    for y in 0..height {
        let row_base = (y as usize) * (width as usize) * 4;
        let ty = y / ts;
        for x in 0..width {
            let idx = row_base + (x as usize) * 4;
            let dr = frame_a_rgba[idx].abs_diff(frame_b_rgba[idx]);
            let dg = frame_a_rgba[idx + 1].abs_diff(frame_b_rgba[idx + 1]);
            let db = frame_a_rgba[idx + 2].abs_diff(frame_b_rgba[idx + 2]);
            let da = frame_a_rgba[idx + 3].abs_diff(frame_b_rgba[idx + 3]);
            let delta = rec709_luma_delta(dr, dg, db).max(da);

            sum_luma_delta += u64::from(delta);
            max_luma_delta = max_luma_delta.max(delta);

            if delta > luma_threshold {
                changed_pixels += 1;
                let tx = x / ts;
                let key = (ty, tx);
                dirty_tiles.insert(key);
                tile_stats
                    .entry(key)
                    .and_modify(|s| s.record(x, y, delta))
                    .or_insert_with(|| TileStats::new(x, y, delta));
            }
        }
    }

    let mut visited: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut queue: VecDeque<(u32, u32)> = VecDeque::new();
    let mut regions: Vec<VisualDiffRegion> = Vec::new();

    for &seed in &dirty_tiles {
        if !visited.insert(seed) {
            continue;
        }
        let Some(&first_stats) = tile_stats.get(&seed) else {
            continue;
        };
        let mut agg = first_stats;
        queue.push_back(seed);

        while let Some((ty, tx)) = queue.pop_front() {
            let neighbors = [
                ty.checked_sub(1).map(|ny| (ny, tx)),
                (ty + 1 < tiles_y).then_some((ty + 1, tx)),
                tx.checked_sub(1).map(|nx| (ty, nx)),
                (tx + 1 < tiles_x).then_some((ty, tx + 1)),
            ];
            for nb in neighbors.into_iter().flatten() {
                if dirty_tiles.contains(&nb)
                    && visited.insert(nb)
                    && let Some(&nb_stats) = tile_stats.get(&nb)
                {
                    agg.merge(nb_stats);
                    queue.push_back(nb);
                }
            }
        }

        regions.push(VisualDiffRegion {
            x: agg.min_x,
            y: agg.min_y,
            width: agg.max_x - agg.min_x + 1,
            height: agg.max_y - agg.min_y + 1,
            changed_pixels: agg.changed_pixels,
            max_luma_delta: agg.max_luma_delta,
        });
    }

    regions.sort_by_key(|r| (r.y, r.x, r.width, r.height));

    let total_pixels = total_pixels_usize as u64;
    let changed_pct =
        canonicalize_f32(((changed_pixels as f64 / total_pixels as f64) * 100.0) as f32);
    let mean_luma_delta = canonicalize_f32((sum_luma_delta as f64 / total_pixels as f64) as f32);

    Ok(VisualDiffReport {
        width,
        height,
        total_pixels,
        changed_pixels,
        changed_pct,
        max_luma_delta,
        mean_luma_delta,
        regions,
        identical: changed_pixels == 0,
    })
}
