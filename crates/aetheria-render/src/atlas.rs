//! Content-addressed PNG atlas loader and deterministic sprite animation UV evaluator.
//!
//! Strictly read-only and `wasm32-unknown-unknown`-portable (uses the existing `png`
//! crate + `blake3` digest verification against [`aetheria_spec::AssetManifest`] and
//! [`aetheria_spec::ProjectBudgets`]).

use std::collections::BTreeMap;
use std::io::Cursor;

use aetheria_spec::{AssetEntry, AssetManifest, ProjectBudgets, SpriteDef, SpriteSheetSpec};
use png::{ColorType, Decoder, Transformations};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::scene::{AtlasRegion, SpriteAtlas};
use crate::types::RenderError;

/// Decoded RGBA8 texture metadata produced from a verified PNG asset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedTexture {
    /// Asset identifier matching [`AssetEntry::id`].
    pub id: String,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
    /// Lowercase 64-character `BLAKE3` hex digest of the encoded PNG bytes.
    pub blake3_hex: String,
}

impl LoadedTexture {
    /// Converts this decoded texture into a [`SpriteAtlas`] containing a `"full"` region.
    #[must_use]
    pub fn into_sprite_atlas(self) -> SpriteAtlas {
        let mut regions = BTreeMap::new();
        regions.insert(
            "full".to_string(),
            AtlasRegion {
                u0: 0.0,
                v0: 0.0,
                u1: 1.0,
                v1: 1.0,
                width_px: self.width,
                height_px: self.height,
            },
        );
        SpriteAtlas {
            width: self.width,
            height: self.height,
            rgba: self.rgba,
            regions,
        }
    }
}

/// Deterministic UV rectangle and pivot evaluated for a single sprite sheet cell.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpriteFrameEval {
    /// Row-major cell index inside the sprite sheet.
    pub frame_index: u32,
    /// Grid column index (`0..cols`).
    pub col: u32,
    /// Grid row index (`0..rows`).
    pub row: u32,
    /// Normalized UV rectangle `[u0, v0, u1, v1]`.
    pub uv_rect: [f32; 4],
    /// Horizontal anchor/pivot offset in pixels.
    pub pivot_x: f32,
    /// Vertical anchor/pivot offset in pixels.
    pub pivot_y: f32,
}

/// Decodes an in-memory PNG buffer into straight-alpha RGBA8 pixels.
pub fn decode_png_to_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), RenderError> {
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|err| RenderError::AssetDecode(format!("PNG header decode failed: {err}")))?;

    let buf_size = reader.output_buffer_size();
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|err| RenderError::AssetDecode(format!("PNG frame decode failed: {err}")))?;

    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 {
        return Err(RenderError::AssetDecode(format!(
            "PNG dimensions must be positive, got {width}x{height}"
        )));
    }

    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| RenderError::AssetDecode("PNG pixel count overflow".to_string()))?;
    let expected_rgba = pixel_count
        .checked_mul(4)
        .ok_or_else(|| RenderError::AssetDecode("PNG RGBA byte size overflow".to_string()))?;

    let src = &buf[..info.buffer_size()];
    let mut rgba = Vec::with_capacity(expected_rgba);
    match info.color_type {
        ColorType::Rgba => {
            if src.len() != expected_rgba {
                return Err(RenderError::AssetDecode(format!(
                    "RGBA PNG buffer length mismatch: expected {expected_rgba}, got {}",
                    src.len()
                )));
            }
            rgba.extend_from_slice(src);
        }
        ColorType::Rgb => {
            for px in src.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        ColorType::GrayscaleAlpha => {
            for px in src.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        ColorType::Grayscale => {
            for &g in src {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        ColorType::Indexed => {
            return Err(RenderError::AssetDecode(
                "indexed PNG was not expanded to RGB/RGBA".to_string(),
            ));
        }
    }

    if rgba.len() != expected_rgba {
        return Err(RenderError::AssetDecode(format!(
            "decoded RGBA length mismatch: expected {expected_rgba}, got {}",
            rgba.len()
        )));
    }

    Ok((width, height, rgba))
}

/// Verifies `bytes` against a manifest [`AssetEntry`] (`BLAKE3`, byte size, dimensions)
/// and [`ProjectBudgets`] before decoding the PNG into a [`SpriteAtlas`].
pub fn load_png_atlas_verified(
    entry: &AssetEntry,
    bytes: &[u8],
    budgets: &ProjectBudgets,
) -> Result<SpriteAtlas, RenderError> {
    let raw_len = bytes.len() as u64;
    if raw_len != entry.bytes {
        return Err(RenderError::AssetIntegrity(format!(
            "asset `{}` byte size mismatch: expected {}, got {raw_len}",
            entry.id, entry.bytes
        )));
    }

    let actual_hex = blake3::hash(bytes).to_hex().to_string();
    let expected_hex = entry.blake3.to_ascii_lowercase();
    if actual_hex != expected_hex {
        return Err(RenderError::AssetIntegrity(format!(
            "asset `{}` BLAKE3 mismatch: expected {expected_hex}, got {actual_hex}",
            entry.id
        )));
    }

    if raw_len > budgets.max_asset_memory_bytes {
        return Err(RenderError::AssetBudgetExceeded(format!(
            "asset `{}` encoded size {raw_len} exceeds max_asset_memory_bytes = {}",
            entry.id, budgets.max_asset_memory_bytes
        )));
    }

    if entry.width_px > budgets.max_texture_px || entry.height_px > budgets.max_texture_px {
        return Err(RenderError::AssetBudgetExceeded(format!(
            "asset `{}` declared dimensions {}x{} exceed max_texture_px = {}",
            entry.id, entry.width_px, entry.height_px, budgets.max_texture_px
        )));
    }

    let (width, height, rgba) = decode_png_to_rgba(bytes)?;
    if width > budgets.max_texture_px || height > budgets.max_texture_px {
        return Err(RenderError::AssetBudgetExceeded(format!(
            "asset `{}` decoded dimensions {width}x{height} exceed max_texture_px = {}",
            entry.id, budgets.max_texture_px
        )));
    }

    let decoded_bytes = rgba.len() as u64;
    if decoded_bytes > budgets.max_asset_memory_bytes {
        return Err(RenderError::AssetBudgetExceeded(format!(
            "asset `{}` decoded RGBA size {decoded_bytes} exceeds max_asset_memory_bytes = {}",
            entry.id, budgets.max_asset_memory_bytes
        )));
    }

    if (entry.width_px > 0 && width != entry.width_px)
        || (entry.height_px > 0 && height != entry.height_px)
    {
        return Err(RenderError::AssetDecode(format!(
            "asset `{}` PNG dimensions {width}x{height} do not match manifest {}x{}",
            entry.id, entry.width_px, entry.height_px
        )));
    }

    Ok(LoadedTexture {
        id: entry.id.clone(),
        width,
        height,
        rgba,
        blake3_hex: actual_hex,
    }
    .into_sprite_atlas())
}

/// Looks up `asset_id` in `manifest`, checks total manifest memory budget, verifies
/// `BLAKE3` + dimensions, and decodes the PNG into a [`SpriteAtlas`].
pub fn load_atlas_from_manifest(
    manifest: &AssetManifest,
    asset_id: &str,
    bytes: &[u8],
    budgets: &ProjectBudgets,
) -> Result<SpriteAtlas, RenderError> {
    let total_bytes: u64 = manifest
        .asset
        .iter()
        .fold(0u64, |acc, a| acc.saturating_add(a.bytes));
    if total_bytes > budgets.max_asset_memory_bytes {
        return Err(RenderError::AssetBudgetExceeded(format!(
            "manifest total asset bytes {total_bytes} exceeds max_asset_memory_bytes = {}",
            budgets.max_asset_memory_bytes
        )));
    }

    let entry = manifest
        .asset
        .iter()
        .find(|a| a.id == asset_id)
        .ok_or_else(|| {
            RenderError::AssetIntegrity(format!(
                "asset `{asset_id}` is not declared in assets/manifest.toml"
            ))
        })?;

    load_png_atlas_verified(entry, bytes, budgets)
}

/// Populates row-major cell UV regions (`"{sprite_id}:{frame_index}"`) on `atlas`
/// according to `spec`.
pub fn slice_sprite_sheet_atlas(
    atlas: &mut SpriteAtlas,
    spec: &SpriteSheetSpec,
) -> Result<u32, RenderError> {
    let sprite = &spec.sprite;
    if sprite.cell_w == 0 || sprite.cell_h == 0 {
        return Err(RenderError::AssetDecode(format!(
            "sprite `{}` cell size must be positive, got {}x{}",
            sprite.id, sprite.cell_w, sprite.cell_h
        )));
    }
    if atlas.width < sprite.cell_w
        || atlas.height < sprite.cell_h
        || !atlas.width.is_multiple_of(sprite.cell_w)
        || !atlas.height.is_multiple_of(sprite.cell_h)
    {
        return Err(RenderError::AssetDecode(format!(
            "sprite `{}` atlas {}x{} is not evenly divisible by cell {}x{}",
            sprite.id, atlas.width, atlas.height, sprite.cell_w, sprite.cell_h
        )));
    }

    let cols = atlas.width / sprite.cell_w;
    let rows = atlas.height / sprite.cell_h;
    let total = cols.checked_mul(rows).ok_or_else(|| {
        RenderError::AssetDecode(format!("sprite `{}` grid cell count overflow", sprite.id))
    })?;

    for idx in 0..total {
        let eval = eval_sprite_frame_uv(atlas.width, atlas.height, sprite, idx)?;
        atlas.regions.insert(
            format!("{}:{idx}", sprite.id),
            AtlasRegion {
                u0: eval.uv_rect[0],
                v0: eval.uv_rect[1],
                u1: eval.uv_rect[2],
                v1: eval.uv_rect[3],
                width_px: sprite.cell_w,
                height_px: sprite.cell_h,
            },
        );
    }

    Ok(total)
}

/// Purely computes the normalized UV rectangle for a row-major `frame_index` inside
/// a sprite sheet of dimensions `(sheet_width, sheet_height)`.
pub fn eval_sprite_frame_uv(
    sheet_width: u32,
    sheet_height: u32,
    sprite: &SpriteDef,
    frame_index: u32,
) -> Result<SpriteFrameEval, RenderError> {
    if sprite.cell_w == 0 || sprite.cell_h == 0 {
        return Err(RenderError::AssetDecode(format!(
            "sprite `{}` cell size must be positive, got {}x{}",
            sprite.id, sprite.cell_w, sprite.cell_h
        )));
    }
    if sheet_width < sprite.cell_w
        || sheet_height < sprite.cell_h
        || !sheet_width.is_multiple_of(sprite.cell_w)
        || !sheet_height.is_multiple_of(sprite.cell_h)
    {
        return Err(RenderError::AssetDecode(format!(
            "sprite `{}` sheet {sheet_width}x{sheet_height} is not evenly divisible by cell {}x{}",
            sprite.id, sprite.cell_w, sprite.cell_h
        )));
    }

    let cols = sheet_width / sprite.cell_w;
    let rows = sheet_height / sprite.cell_h;
    let total = cols.saturating_mul(rows);
    if frame_index >= total {
        return Err(RenderError::AssetDecode(format!(
            "sprite `{}` frame index {frame_index} out of bounds for {total} cell(s)",
            sprite.id
        )));
    }

    let col = frame_index % cols;
    let row = frame_index / cols;
    let x0 = col * sprite.cell_w;
    let y0 = row * sprite.cell_h;
    let sw = sheet_width as f32;
    let sh = sheet_height as f32;

    Ok(SpriteFrameEval {
        frame_index,
        col,
        row,
        uv_rect: [
            x0 as f32 / sw,
            y0 as f32 / sh,
            (x0 + sprite.cell_w) as f32 / sw,
            (y0 + sprite.cell_h) as f32 / sh,
        ],
        pivot_x: sprite.pivot_x,
        pivot_y: sprite.pivot_y,
    })
}

/// Evaluates the active animation clip frame UV deterministically from
/// `(state_enter_tick, current_tick, tick_hz)` via [`aetheria_spec::AnimationClipDef::frame_at_tick`].
///
/// Returns `None` if `clip_name` is missing, the clip cannot produce a frame index,
/// or the resolved frame index exceeds the sheet grid.
#[must_use]
pub fn eval_clip_uv_at_tick(
    spec: &SpriteSheetSpec,
    clip_name: &str,
    sheet_width: u32,
    sheet_height: u32,
    state_enter_tick: u64,
    current_tick: u64,
    tick_hz: u32,
) -> Option<SpriteFrameEval> {
    let clip = spec.clips.get(clip_name)?;
    let frame_idx = clip.frame_at_tick(state_enter_tick, current_tick, tick_hz)?;
    eval_sprite_frame_uv(sheet_width, sheet_height, &spec.sprite, frame_idx).ok()
}
