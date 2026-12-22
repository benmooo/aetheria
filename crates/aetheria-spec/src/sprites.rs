//! `assets/sprites/*.toml` declarative sprite sheet and animation clip specification.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetEntry, AssetManifest};
use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col};

const fn default_true() -> bool {
    true
}

/// Declarative sprite sheet specification (`assets/sprites/*.toml`).
///
/// Matches `docs/specs/horizons-4-to-7-execution-spec.md` §2.2 and ADR-0009 §3.2.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpriteSheetSpec {
    /// Core sprite sheet metadata (`[sprite]`).
    pub sprite: SpriteDef,
    /// Named animation clips (`[clips.<name>]`).
    #[serde(default)]
    pub clips: BTreeMap<String, AnimationClipDef>,
}

/// `[sprite]` metadata block inside `assets/sprites/*.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpriteDef {
    /// Stable sprite sheet identifier.
    pub id: String,
    /// Albedo texture asset ID declared in `assets/manifest.toml`.
    pub texture: String,
    /// Optional 2D tangent-space normal map asset ID in `assets/manifest.toml`.
    #[serde(default)]
    pub normal_map: Option<String>,
    /// Optional HDR emissive mask asset ID in `assets/manifest.toml`.
    #[serde(default)]
    pub emissive_map: Option<String>,
    /// Cell width in pixels (must be `> 0`).
    pub cell_w: u32,
    /// Cell height in pixels (must be `> 0`).
    pub cell_h: u32,
    /// Horizontal anchor/pivot offset in pixels from cell left.
    #[serde(default)]
    pub pivot_x: f32,
    /// Vertical anchor/pivot offset in pixels from cell top.
    #[serde(default)]
    pub pivot_y: f32,
}

/// `[clips.<name>]` animation clip entry inside `assets/sprites/*.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnimationClipDef {
    /// Ordered frame cell indices in row-major order within the sprite sheet.
    pub frames: Vec<u32>,
    /// Playback speed in frames per second (finite, `> 0.0`).
    pub fps: f32,
    /// Whether playback wraps after the final frame (default `true`).
    #[serde(default = "default_true")]
    pub looping: bool,
}

impl AnimationClipDef {
    /// Evaluates the active cell frame index deterministically from `(state_enter_tick, current_tick)`.
    ///
    /// Returns `None` if the clip has no frames, `tick_hz == 0`, or `fps` is non-positive/non-finite.
    #[must_use]
    pub fn frame_at_tick(
        &self,
        state_enter_tick: u64,
        current_tick: u64,
        tick_hz: u32,
    ) -> Option<u32> {
        if self.frames.is_empty() || tick_hz == 0 || !self.fps.is_finite() || self.fps <= 0.0 {
            return None;
        }
        let elapsed_ticks = current_tick.saturating_sub(state_enter_tick);
        let raw_step = ((elapsed_ticks as f64) * (self.fps as f64)) / (tick_hz as f64);
        if !raw_step.is_finite() || raw_step < 0.0 {
            return self.frames.first().copied();
        }
        let frame_count = self.frames.len();
        let raw_idx = raw_step.floor() as u64;
        let idx = if self.looping {
            (raw_idx % (frame_count as u64)) as usize
        } else {
            (raw_idx as usize).min(frame_count - 1)
        };
        self.frames.get(idx).copied()
    }
}

/// Parses a single `assets/sprites/*.toml` document.
pub fn parse_sprite_sheet(source: &str) -> Result<SpriteSheetSpec, toml::de::Error> {
    toml::from_str::<SpriteSheetSpec>(source)
}

/// Normalizes floating-point fields (`pivot_x`, `pivot_y`, `clip.fps`) to canonical IEEE-754 bits.
pub fn canonicalize_sprite_sheet(spec: &mut SpriteSheetSpec) {
    spec.sprite.pivot_x = canonicalize_f32(spec.sprite.pivot_x);
    spec.sprite.pivot_y = canonicalize_f32(spec.sprite.pivot_y);
    for clip in spec.clips.values_mut() {
        clip.fps = canonicalize_f32(clip.fps);
    }
}

fn find_asset<'a>(manifest: &'a AssetManifest, id: &str) -> Option<&'a AssetEntry> {
    manifest.asset.iter().find(|entry| entry.id == id)
}

/// Validates a parsed [`SpriteSheetSpec`] and optionally cross-checks texture/map IDs and
/// frame bounds against [`AssetManifest`].
pub fn validate_sprite_sheet(
    file: &str,
    source: &str,
    spec: &SpriteSheetSpec,
    manifest: Option<&AssetManifest>,
    out: &mut Vec<Diagnostic>,
) {
    let sprite = &spec.sprite;

    if sprite.id.trim().is_empty() {
        let (line, col) = find_line_col(source, "id =");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_id",
            DiagnosticSeverity::Error,
            "Sprite id must not be empty.",
            "Set [sprite].id to a non-empty identifier.",
        ));
    }

    if sprite.texture.trim().is_empty() {
        let (line, col) = find_line_col(source, "texture");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_texture",
            DiagnosticSeverity::Error,
            format!("Sprite `{}` texture asset id must not be empty.", sprite.id),
            "Set [sprite].texture to an asset id declared in assets/manifest.toml.",
        ));
    }

    if sprite.cell_w == 0 || sprite.cell_h == 0 {
        let (line, col) = find_line_col(source, "cell_");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_cell_size",
            DiagnosticSeverity::Error,
            format!(
                "Sprite `{}` cell size ({}x{}) must be greater than 0 in both axes.",
                sprite.id, sprite.cell_w, sprite.cell_h
            ),
            "Set cell_w and cell_h to positive pixel integers (e.g., 16).",
        ));
    }

    if !sprite.pivot_x.is_finite() || !sprite.pivot_y.is_finite() {
        let (line, col) = find_line_col(source, "pivot_");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_pivot",
            DiagnosticSeverity::Error,
            format!(
                "Sprite `{}` pivot ({}, {}) must be finite.",
                sprite.id, sprite.pivot_x, sprite.pivot_y
            ),
            "Set pivot_x and pivot_y to finite floating-point pixel offsets.",
        ));
    }

    if let Some(normal_id) = &sprite.normal_map
        && normal_id.trim().is_empty()
    {
        let (line, col) = find_line_col(source, "normal_map");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_map_ref",
            DiagnosticSeverity::Error,
            format!("Sprite `{}` normal_map must not be empty.", sprite.id),
            "Remove normal_map or set it to a valid asset id in assets/manifest.toml.",
        ));
    }

    if let Some(emissive_id) = &sprite.emissive_map
        && emissive_id.trim().is_empty()
    {
        let (line, col) = find_line_col(source, "emissive_map");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_sprite_map_ref",
            DiagnosticSeverity::Error,
            format!("Sprite `{}` emissive_map must not be empty.", sprite.id),
            "Remove emissive_map or set it to a valid asset id in assets/manifest.toml.",
        ));
    }

    // Cross-validate against assets/manifest.toml when provided.
    let mut max_frame_count: Option<u32> = None;
    if let Some(assets) = manifest {
        let base_asset = if sprite.texture.trim().is_empty() {
            None
        } else {
            let found = find_asset(assets, &sprite.texture);
            if found.is_none() {
                let (line, col) = find_line_col(source, &sprite.texture);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "missing_asset_ref",
                    DiagnosticSeverity::Error,
                    format!(
                        "Sprite `{}` references unknown texture asset `{}`.",
                        sprite.id, sprite.texture
                    ),
                    "Add the texture entry to assets/manifest.toml or fix [sprite].texture.",
                ));
            }
            found
        };

        if let Some(tex) = base_asset
            && tex.width_px > 0
            && tex.height_px > 0
            && sprite.cell_w > 0
            && sprite.cell_h > 0
        {
            if tex.width_px < sprite.cell_w
                || tex.height_px < sprite.cell_h
                || !tex.width_px.is_multiple_of(sprite.cell_w)
                || !tex.height_px.is_multiple_of(sprite.cell_h)
            {
                let (line, col) = find_line_col(source, "cell_");
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "sprite_grid_mismatch",
                    DiagnosticSeverity::Error,
                    format!(
                        "Sprite `{}` texture `{}` ({}x{}) is not evenly divisible by cell size {}x{}.",
                        sprite.id, tex.id, tex.width_px, tex.height_px, sprite.cell_w, sprite.cell_h
                    ),
                    "Adjust cell_w/cell_h or pad the sprite sheet to an exact grid multiple.",
                ));
            } else {
                let cols = tex.width_px / sprite.cell_w;
                let rows = tex.height_px / sprite.cell_h;
                max_frame_count = cols.checked_mul(rows);
            }
        }

        for (field, opt_id) in [
            ("normal_map", sprite.normal_map.as_deref()),
            ("emissive_map", sprite.emissive_map.as_deref()),
        ] {
            let Some(map_id) = opt_id else {
                continue;
            };
            if map_id.trim().is_empty() {
                continue;
            }
            let Some(map_asset) = find_asset(assets, map_id) else {
                let (line, col) = find_line_col(source, map_id);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "missing_asset_ref",
                    DiagnosticSeverity::Error,
                    format!(
                        "Sprite `{}` {field} references unknown asset `{map_id}`.",
                        sprite.id
                    ),
                    format!("Add `{map_id}` to assets/manifest.toml or remove [sprite].{field}."),
                ));
                continue;
            };
            if let Some(tex) = base_asset
                && tex.width_px > 0
                && tex.height_px > 0
                && map_asset.width_px > 0
                && map_asset.height_px > 0
                && (map_asset.width_px != tex.width_px || map_asset.height_px != tex.height_px)
            {
                let (line, col) = find_line_col(source, field);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "sprite_map_dimension_mismatch",
                    DiagnosticSeverity::Error,
                    format!(
                        "Sprite `{}` {field} `{map_id}` ({}x{}) does not match albedo `{}` ({}x{}).",
                        sprite.id,
                        map_asset.width_px,
                        map_asset.height_px,
                        tex.id,
                        tex.width_px,
                        tex.height_px
                    ),
                    "Export aligned albedo/normal/emissive sheets with identical pixel dimensions.",
                ));
            }
        }
    }

    for (clip_name, clip) in &spec.clips {
        if clip_name.trim().is_empty() {
            let (line, col) = find_line_col(source, "[clips.");
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_clip_name",
                DiagnosticSeverity::Error,
                format!(
                    "Sprite `{}` contains an empty animation clip name.",
                    sprite.id
                ),
                "Name every clip with a non-empty identifier such as [clips.idle].",
            ));
        }

        if clip.frames.is_empty() {
            let (line, col) = find_line_col(source, &format!("clips.{clip_name}"));
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "empty_clip_frames",
                DiagnosticSeverity::Error,
                format!(
                    "Sprite `{}` clip `{clip_name}` must contain at least one frame index.",
                    sprite.id
                ),
                "Add one or more cell indices to `frames = [...]`.",
            ));
        }

        if !clip.fps.is_finite() || clip.fps <= 0.0 {
            let (line, col) = find_line_col(source, &format!("clips.{clip_name}"));
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_clip_fps",
                DiagnosticSeverity::Error,
                format!(
                    "Sprite `{}` clip `{clip_name}` fps ({}) must be finite and > 0.",
                    sprite.id, clip.fps
                ),
                "Set `fps` to a positive value such as 12.0.",
            ));
        }

        if let Some(limit) = max_frame_count {
            for &frame_idx in &clip.frames {
                if frame_idx >= limit {
                    let (line, col) = find_line_col(source, &format!("clips.{clip_name}"));
                    out.push(Diagnostic::new(
                        file,
                        line,
                        col,
                        "sprite_frame_out_of_bounds",
                        DiagnosticSeverity::Error,
                        format!(
                            "Sprite `{}` clip `{clip_name}` references frame {frame_idx}, but sheet has only {limit} cell(s).",
                            sprite.id
                        ),
                        format!("Use frame indices in 0..{limit}."),
                    ));
                }
            }
        }
    }
}
