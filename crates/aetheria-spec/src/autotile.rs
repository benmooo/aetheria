//! Deterministic 4-bit (16-tile) and 8-bit (47-tile blob) auto-tiling resolver.
//!
//! Resolves Y-down tile neighbor bitmasks into static UV/atlas tile indices during level
//! compilation (ADR-0009 §3.2) without mutating authoritative level grids or `spec_hash`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::Diagnostic;
use crate::levels::{CompiledLevel, LevelFile, compile_level};

/// 4-bit cardinal neighbor mask bit for North `(col, row - 1)`.
pub const BIT4_N: u8 = 1 << 0;
/// 4-bit cardinal neighbor mask bit for East `(col + 1, row)`.
pub const BIT4_E: u8 = 1 << 1;
/// 4-bit cardinal neighbor mask bit for South `(col, row + 1)`.
pub const BIT4_S: u8 = 1 << 2;
/// 4-bit cardinal neighbor mask bit for West `(col - 1, row)`.
pub const BIT4_W: u8 = 1 << 3;

/// 8-bit blob neighbor mask bit for North `(col, row - 1)`.
pub const BIT8_N: u8 = 1 << 0;
/// 8-bit blob neighbor mask bit for North-East `(col + 1, row - 1)` (gated by `N && E`).
pub const BIT8_NE: u8 = 1 << 1;
/// 8-bit blob neighbor mask bit for East `(col + 1, row)`.
pub const BIT8_E: u8 = 1 << 2;
/// 8-bit blob neighbor mask bit for South-East `(col + 1, row + 1)` (gated by `S && E`).
pub const BIT8_SE: u8 = 1 << 3;
/// 8-bit blob neighbor mask bit for South `(col, row + 1)`.
pub const BIT8_S: u8 = 1 << 4;
/// 8-bit blob neighbor mask bit for South-West `(col - 1, row + 1)` (gated by `S && W`).
pub const BIT8_SW: u8 = 1 << 5;
/// 8-bit blob neighbor mask bit for West `(col - 1, row)`.
pub const BIT8_W: u8 = 1 << 6;
/// 8-bit blob neighbor mask bit for North-West `(col - 1, row - 1)` (gated by `N && W`).
pub const BIT8_NW: u8 = 1 << 7;

/// Auto-tiling resolution mode.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoTileMode {
    /// 4-bit cardinal bitmask producing tile indices in `0..16`.
    Cardinal4Bit,
    /// 8-bit corner-gated blob bitmask producing canonical tile indices in `0..47`.
    #[default]
    Blob8Bit,
}

impl AutoTileMode {
    /// Returns the number of distinct tile variants produced by this mode (`16` or `47`).
    #[inline]
    pub const fn tile_count(self) -> u8 {
        match self {
            Self::Cardinal4Bit => 16,
            Self::Blob8Bit => 47,
        }
    }
}

/// Applies corner gating to a raw 8-bit neighbor mask so diagonal bits are set only when
/// both adjacent cardinal bits are also set.
#[inline]
pub const fn gate_blob_8bit_mask(raw_mask: u8) -> u8 {
    let n = (raw_mask & BIT8_N) != 0;
    let e = (raw_mask & BIT8_E) != 0;
    let s = (raw_mask & BIT8_S) != 0;
    let w = (raw_mask & BIT8_W) != 0;

    let mut gated = raw_mask & (BIT8_N | BIT8_E | BIT8_S | BIT8_W);
    if n && e && (raw_mask & BIT8_NE) != 0 {
        gated |= BIT8_NE;
    }
    if s && e && (raw_mask & BIT8_SE) != 0 {
        gated |= BIT8_SE;
    }
    if s && w && (raw_mask & BIT8_SW) != 0 {
        gated |= BIT8_SW;
    }
    if n && w && (raw_mask & BIT8_NW) != 0 {
        gated |= BIT8_NW;
    }
    gated
}

const fn build_blob_47_table() -> [u8; 47] {
    let mut table = [0u8; 47];
    let mut count = 0usize;
    let mut raw: u16 = 0;
    while raw < 256 {
        let m = raw as u8;
        if gate_blob_8bit_mask(m) == m {
            table[count] = m;
            count += 1;
        }
        raw += 1;
    }
    assert!(count == 47);
    table
}

/// Canonical ascending-sorted table of the 47 valid corner-gated 8-bit blob bitmasks.
pub const BLOB_47_CANONICAL_MASKS: [u8; 47] = build_blob_47_table();

const fn build_blob_47_lookup() -> [u8; 256] {
    let mut lut = [0u8; 256];
    let mut raw: usize = 0;
    while raw < 256 {
        let gated = gate_blob_8bit_mask(raw as u8);
        let mut idx = 0usize;
        let mut found = false;
        while idx < 47 {
            if BLOB_47_CANONICAL_MASKS[idx] == gated {
                lut[raw] = idx as u8;
                found = true;
                break;
            }
            idx += 1;
        }
        assert!(found);
        raw += 1;
    }
    lut
}

const BLOB_47_LOOKUP: [u8; 256] = build_blob_47_lookup();

/// Maps any raw 8-bit neighbor bitmask into its canonical compact blob tile index (`0..47`).
#[inline]
pub const fn blob_8bit_to_tile_index(raw_mask: u8) -> u8 {
    BLOB_47_LOOKUP[raw_mask as usize]
}

/// Default semantic tile predicate selecting structural wall tiles for auto-tiling.
#[inline]
pub fn is_default_autotile_tag(tag: &str) -> bool {
    tag == "wall_solid" || tag.starts_with("wall_") || tag.starts_with("wall:")
}

/// Precomputed row-major Y-down auto-tile variant indices for a [`CompiledLevel`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LevelAutotileMap {
    /// Auto-tiling mode used to produce `tile_indices`.
    pub mode: AutoTileMode,
    /// Grid width in tiles.
    pub width: u32,
    /// Grid height in tiles.
    pub height: u32,
    /// Row-major Y-down resolved variant indices (`Some(0..16)` or `Some(0..47)`).
    pub tile_indices: Vec<Option<u8>>,
}

impl LevelAutotileMap {
    /// Returns the resolved auto-tile index at `(col, row)`, or `None` if out of bounds or
    /// the tile did not match the auto-tiling predicate.
    #[inline]
    pub fn get(&self, col: u32, row: u32) -> Option<u8> {
        if col >= self.width || row >= self.height {
            return None;
        }
        let idx = (row as usize) * (self.width as usize) + (col as usize);
        self.tile_indices.get(idx).copied().flatten()
    }
}

#[inline]
fn sample_neighbor(
    width: u32,
    height: u32,
    col: i64,
    row: i64,
    treat_oob_as_match: bool,
    matches_at: &impl Fn(u32, u32) -> bool,
) -> bool {
    if col < 0 || row < 0 || col >= i64::from(width) || row >= i64::from(height) {
        return treat_oob_as_match;
    }
    matches_at(col as u32, row as u32)
}

/// Computes the deterministic 4-bit cardinal auto-tile index (`0..16`) for `(col, row)`.
pub fn resolve_autotile_4bit(
    width: u32,
    height: u32,
    col: u32,
    row: u32,
    treat_oob_as_match: bool,
    matches_at: impl Fn(u32, u32) -> bool,
) -> u8 {
    let cx = i64::from(col);
    let cy = i64::from(row);
    let mut mask = 0u8;
    if sample_neighbor(width, height, cx, cy - 1, treat_oob_as_match, &matches_at) {
        mask |= BIT4_N;
    }
    if sample_neighbor(width, height, cx + 1, cy, treat_oob_as_match, &matches_at) {
        mask |= BIT4_E;
    }
    if sample_neighbor(width, height, cx, cy + 1, treat_oob_as_match, &matches_at) {
        mask |= BIT4_S;
    }
    if sample_neighbor(width, height, cx - 1, cy, treat_oob_as_match, &matches_at) {
        mask |= BIT4_W;
    }
    mask
}

/// Computes the deterministic corner-gated 8-bit blob mask for `(col, row)`.
pub fn resolve_autotile_8bit_mask(
    width: u32,
    height: u32,
    col: u32,
    row: u32,
    treat_oob_as_match: bool,
    matches_at: impl Fn(u32, u32) -> bool,
) -> u8 {
    let cx = i64::from(col);
    let cy = i64::from(row);
    let mut raw = 0u8;
    if sample_neighbor(width, height, cx, cy - 1, treat_oob_as_match, &matches_at) {
        raw |= BIT8_N;
    }
    if sample_neighbor(
        width,
        height,
        cx + 1,
        cy - 1,
        treat_oob_as_match,
        &matches_at,
    ) {
        raw |= BIT8_NE;
    }
    if sample_neighbor(width, height, cx + 1, cy, treat_oob_as_match, &matches_at) {
        raw |= BIT8_E;
    }
    if sample_neighbor(
        width,
        height,
        cx + 1,
        cy + 1,
        treat_oob_as_match,
        &matches_at,
    ) {
        raw |= BIT8_SE;
    }
    if sample_neighbor(width, height, cx, cy + 1, treat_oob_as_match, &matches_at) {
        raw |= BIT8_S;
    }
    if sample_neighbor(
        width,
        height,
        cx - 1,
        cy + 1,
        treat_oob_as_match,
        &matches_at,
    ) {
        raw |= BIT8_SW;
    }
    if sample_neighbor(width, height, cx - 1, cy, treat_oob_as_match, &matches_at) {
        raw |= BIT8_W;
    }
    if sample_neighbor(
        width,
        height,
        cx - 1,
        cy - 1,
        treat_oob_as_match,
        &matches_at,
    ) {
        raw |= BIT8_NW;
    }
    gate_blob_8bit_mask(raw)
}

/// Computes the deterministic canonical 47-tile blob index (`0..47`) for `(col, row)`.
#[inline]
pub fn resolve_autotile_8bit_index(
    width: u32,
    height: u32,
    col: u32,
    row: u32,
    treat_oob_as_match: bool,
    matches_at: impl Fn(u32, u32) -> bool,
) -> u8 {
    let gated = resolve_autotile_8bit_mask(width, height, col, row, treat_oob_as_match, matches_at);
    blob_8bit_to_tile_index(gated)
}

/// Resolves auto-tile indices across a [`CompiledLevel`] using a caller-supplied tile tag predicate.
pub fn resolve_level_autotiles_with<F>(
    level: &CompiledLevel,
    mode: AutoTileMode,
    treat_oob_as_match: bool,
    matches_tag: F,
) -> LevelAutotileMap
where
    F: Fn(&str) -> bool,
{
    let total = (level.width as usize).saturating_mul(level.height as usize);
    let mut tile_indices = Vec::with_capacity(total);
    let matches_at = |c: u32, r: u32| level.tile_at(c, r).is_some_and(&matches_tag);

    for row in 0..level.height {
        for col in 0..level.width {
            if !matches_at(col, row) {
                tile_indices.push(None);
                continue;
            }
            let idx = match mode {
                AutoTileMode::Cardinal4Bit => resolve_autotile_4bit(
                    level.width,
                    level.height,
                    col,
                    row,
                    treat_oob_as_match,
                    matches_at,
                ),
                AutoTileMode::Blob8Bit => resolve_autotile_8bit_index(
                    level.width,
                    level.height,
                    col,
                    row,
                    treat_oob_as_match,
                    matches_at,
                ),
            };
            tile_indices.push(Some(idx));
        }
    }

    LevelAutotileMap {
        mode,
        width: level.width,
        height: level.height,
        tile_indices,
    }
}

/// Resolves auto-tile indices across a [`CompiledLevel`] using [`is_default_autotile_tag`].
pub fn resolve_level_autotiles(
    level: &CompiledLevel,
    mode: AutoTileMode,
    treat_oob_as_match: bool,
) -> LevelAutotileMap {
    resolve_level_autotiles_with(level, mode, treat_oob_as_match, is_default_autotile_tag)
}

/// Compiles a single [`LevelFile`] and resolves its deterministic auto-tile map without
/// altering [`CompiledLevel`].
pub fn compile_level_with_autotiles(
    file: &str,
    source: &str,
    raw: &LevelFile,
    mode: AutoTileMode,
    treat_oob_as_match: bool,
    out: &mut Vec<Diagnostic>,
) -> Option<(CompiledLevel, LevelAutotileMap)> {
    let compiled = compile_level(file, source, raw, out)?;
    let autotiles = resolve_level_autotiles(&compiled, mode, treat_oob_as_match);
    Some((compiled, autotiles))
}
