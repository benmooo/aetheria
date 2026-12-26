//! Configuration, error, input, and output types for asset ingestion.

use std::collections::BTreeMap;

use aetheria_math::StateHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::assets::AssetManifest;
use crate::diagnostic::{Diagnostic, is_safe_relative_path};
use crate::manifest::ProjectBudgets;

use super::audio::AudioStats;
use super::collider::FrameCollider;
use super::palette::PaletteCheckStats;

/// Palette handling mode during asset ingestion (`--mode report` default).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaletteMode {
    /// Non-destructive diagnostics reporting off-palette CIE76 Lab outliers (default).
    #[default]
    Report,
    /// Quantize opaque pixels to nearest `[palette].allowed_hex` swatch in CIE76 Lab space.
    Quantize,
}

/// Dithering kernel applied when [`PaletteMode::Quantize`] is enabled.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DitherMode {
    /// Nearest-swatch quantization with no dithering.
    #[default]
    None,
    /// Deterministic 4×4 ordered Bayer dithering before Lab palette matching.
    Bayer4x4,
}

/// Heightfield source used by the deterministic 3×3 Sobel 2D normal-map synthesizer.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NormalHeightMode {
    /// Rec.709 luminance heightfield.
    Luminance,
    /// Silhouette distance bevel derived from pixel alpha coverage.
    AlphaBevel,
    /// Weighted blend of Rec.709 luminance and alpha bevel heightfields (default).
    #[default]
    Hybrid,
}

/// Audio loudness normalization strategy for ingested WAV assets.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioNormMode {
    /// Leave sample amplitude unchanged (still trims silence if enabled).
    None,
    /// Scale samples uniformly so absolute peak matches `target_peak_dbfs` (default).
    #[default]
    Peak,
    /// Scale samples to match `target_rms_dbfs`, clamped by `target_peak_dbfs` ceiling.
    Rms,
}

/// Errors returned by asset ingestion primitives.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum IngestError {
    /// A path attempted to escape or leave the project root (`ERR_PATH_ESCAPE`).
    #[error("ERR_PATH_ESCAPE: path `{0}` escapes the project root")]
    PathEscape(String),
    /// Invalid or unsupported PNG payload.
    #[error("invalid PNG payload: {0}")]
    InvalidPng(String),
    /// Invalid or unsupported WAV payload.
    #[error("invalid WAV payload: {0}")]
    InvalidWav(String),
    /// Invalid ingestion configuration parameter.
    #[error("invalid ingest config: {0}")]
    InvalidConfig(String),
    /// Serialization error while emitting TOML manifest or sprite metadata.
    #[error("serialization failed: {0}")]
    Serialize(String),
    /// Filesystem I/O failure on native targets.
    #[error("filesystem error: {0}")]
    Io(String),
}

impl IngestError {
    /// Returns the canonical protocol error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::PathEscape(_) => "ERR_PATH_ESCAPE",
            Self::InvalidPng(_) => "ERR_INVALID_PNG",
            Self::InvalidWav(_) => "ERR_INVALID_WAV",
            Self::InvalidConfig(_) => "ERR_INVALID_INGEST_CONFIG",
            Self::Serialize(_) => "ERR_SERIALIZE",
            Self::Io(_) => "ERR_IO",
        }
    }
}

/// Configuration for [`ingest_assets`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestConfig {
    /// Minimum alpha (`0..=255`) treating a pixel as opaque/solid (default `16`).
    #[serde(default = "default_alpha_threshold")]
    pub alpha_threshold: u8,
    /// Trim transparent outer borders and clear stray semi-transparent pixels below `alpha_threshold`.
    #[serde(default = "default_true")]
    pub alpha_trim: bool,
    /// Optional sprite grid cell width in pixels (`None` keeps full image as one frame).
    #[serde(default)]
    pub cell_w: Option<u32>,
    /// Optional sprite grid cell height in pixels (`None` keeps full image as one frame).
    #[serde(default)]
    pub cell_h: Option<u32>,
    /// Palette check mode (`report` default; opt-in `quantize`).
    #[serde(default)]
    pub palette_mode: PaletteMode,
    /// Dithering mode used when `palette_mode == PaletteMode::Quantize`.
    #[serde(default)]
    pub dither_mode: DitherMode,
    /// Dithering spread in sRGB channel units (`0.0..=64.0`, default `16.0`) for `bayer4x4`.
    #[serde(default = "default_dither_strength")]
    pub dither_strength: f32,
    /// Maximum allowed squared CIE76 Lab distance (`ΔE²`) in `report` mode (`0.0` = exact match).
    #[serde(default = "default_max_palette_distance_sq")]
    pub max_palette_distance_sq: f32,
    /// Enable 3×3 Sobel 2D normal-map synthesis for sprite/texture PNGs (default `true`).
    #[serde(default = "default_true")]
    pub generate_normals: bool,
    /// Heightfield mode for Sobel normal synthesis (default `hybrid`).
    #[serde(default)]
    pub normal_mode: NormalHeightMode,
    /// Gradient scale factor controlling normal-map steepness (default `2.0`).
    #[serde(default = "default_normal_strength")]
    pub normal_strength: f32,
    /// Weight of alpha-bevel vs luminance in `hybrid` mode (`0.0..=1.0`, default `0.5`).
    #[serde(default = "default_bevel_weight")]
    pub bevel_weight: f32,
    /// Maximum bevel ramp radius in pixels for `alpha-bevel` / `hybrid` modes (default `4`).
    #[serde(default = "default_bevel_radius")]
    pub bevel_radius: u32,
    /// Extract per-frame tight AABB + convex-hull auto-colliders and TOML snippets.
    #[serde(default = "default_true")]
    pub extract_colliders: bool,
    /// Trim leading and trailing silence from ingested WAV assets.
    #[serde(default = "default_true")]
    pub trim_audio_silence: bool,
    /// Linear sample magnitude threshold below which audio frames count as silence (`0.0..=1.0`).
    #[serde(default = "default_silence_threshold")]
    pub silence_threshold: f32,
    /// Padding frames retained on each side when trimming audio silence (default `0`).
    #[serde(default)]
    pub silence_pad_frames: u32,
    /// Loudness normalization strategy for WAV assets.
    #[serde(default)]
    pub audio_norm_mode: AudioNormMode,
    /// Target peak ceiling in dBFS (default `-1.0`).
    #[serde(default = "default_target_peak_dbfs")]
    pub target_peak_dbfs: f32,
    /// Target RMS loudness in dBFS when `audio_norm_mode == AudioNormMode::Rms` (default `-18.0`).
    #[serde(default = "default_target_rms_dbfs")]
    pub target_rms_dbfs: f32,
    /// Optional project budgets overriding `ProjectBudgets::default()`.
    #[serde(default)]
    pub budgets: ProjectBudgets,
}

const fn default_true() -> bool {
    true
}
const fn default_alpha_threshold() -> u8 {
    16
}
const fn default_dither_strength() -> f32 {
    16.0
}
const fn default_max_palette_distance_sq() -> f32 {
    0.0
}
const fn default_normal_strength() -> f32 {
    2.0
}
const fn default_bevel_weight() -> f32 {
    0.5
}
const fn default_bevel_radius() -> u32 {
    4
}
const fn default_silence_threshold() -> f32 {
    0.001
}
const fn default_target_peak_dbfs() -> f32 {
    -1.0
}
const fn default_target_rms_dbfs() -> f32 {
    -18.0
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            alpha_threshold: default_alpha_threshold(),
            alpha_trim: true,
            cell_w: None,
            cell_h: None,
            palette_mode: PaletteMode::Report,
            dither_mode: DitherMode::None,
            dither_strength: default_dither_strength(),
            max_palette_distance_sq: default_max_palette_distance_sq(),
            generate_normals: true,
            normal_mode: NormalHeightMode::Hybrid,
            normal_strength: default_normal_strength(),
            bevel_weight: default_bevel_weight(),
            bevel_radius: default_bevel_radius(),
            extract_colliders: true,
            trim_audio_silence: true,
            silence_threshold: default_silence_threshold(),
            silence_pad_frames: 0,
            audio_norm_mode: AudioNormMode::Peak,
            target_peak_dbfs: default_target_peak_dbfs(),
            target_rms_dbfs: default_target_rms_dbfs(),
            budgets: ProjectBudgets::default(),
        }
    }
}

/// A single raw input file supplied to [`ingest_assets`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IngestInputFile {
    /// Stable asset ID (if omitted, derived deterministically from file stem).
    pub id: Option<String>,
    /// Project-relative destination path (e.g., `"assets/sprites/hero.png"` or `"assets/audio/hit.wav"`).
    pub path: String,
    /// Asset kind override (e.g., `"spritesheet"`, `"texture"`, `"audio"`, `"normal_map"`).
    pub kind: Option<String>,
    /// Raw source bytes (PNG or WAV).
    pub bytes: Vec<u8>,
}

/// Sprite ↔ normal-map link generated during ingestion.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpriteNormalLink {
    /// Sprite / albedo asset ID.
    pub sprite_id: String,
    /// Albedo texture asset ID.
    pub texture_id: String,
    /// Linked normal-map asset ID.
    pub normal_map_id: String,
    /// Project-relative path to the normal-map PNG.
    pub normal_map_path: String,
    /// Project-relative path to the updated/generated sprite TOML descriptor.
    pub sprite_spec_path: String,
    /// `true` if synthesized by Sobel, `false` if artist-authored `*_n.png` override was used.
    pub synthesized: bool,
}

/// Summary metadata for a single processed asset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessedAsset {
    /// Asset identifier in `assets/manifest.toml`.
    pub id: String,
    /// Project-relative output path.
    pub path: String,
    /// Asset kind (`"spritesheet"`, `"texture"`, `"normal_map"`, `"audio"`).
    pub kind: String,
    /// Lowercase 64-character `BLAKE3` hex digest of the emitted bytes.
    pub blake3: String,
    /// Output byte length.
    pub bytes: u64,
    /// Output width in pixels (`0` for audio).
    pub width_px: u32,
    /// Output height in pixels (`0` for audio).
    pub height_px: u32,
    /// Sprite frame count (`1` for audio / static textures).
    pub frame_count: u32,
    /// Optional normal-map asset ID linked to this albedo sprite.
    pub normal_map_id: Option<String>,
    /// `true` when an artist-authored `*_n.png` override bypassed Sobel synthesis.
    pub normal_overridden: bool,
    /// Stray pixels cleared below `alpha_threshold`.
    pub cleared_stray_pixels: u64,
    /// Optional CIE76 Lab palette diagnostics summary.
    pub palette_stats: Option<PaletteCheckStats>,
    /// Optional per-frame auto-colliders and TOML snippets.
    pub colliders: Vec<FrameCollider>,
    /// Optional audio processing summary.
    pub audio_stats: Option<AudioStats>,
}

/// Complete deterministic result returned by [`ingest_assets`].
#[derive(Clone, Debug, PartialEq)]
pub struct IngestOutput {
    /// Output file payloads keyed by project-relative path (includes `assets/manifest.toml`
    /// and any generated/updated `assets/sprites/*.toml`).
    pub files: BTreeMap<String, Vec<u8>>,
    /// Per-asset processing metadata sorted canonically by asset `id`.
    pub processed: Vec<ProcessedAsset>,
    /// Sprite ↔ normal-map link records sorted by `sprite_id`.
    pub normal_links: Vec<SpriteNormalLink>,
    /// Updated [`AssetManifest`].
    pub manifest: AssetManifest,
    /// Canonical TOML string for `assets/manifest.toml`.
    pub manifest_toml: String,
    /// Lowercase 64-character `BLAKE3` digest of `manifest_toml`.
    pub manifest_hash: StateHash,
    /// Canonically sorted diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

pub(super) fn validate_path_safe(path: &str) -> Result<(), IngestError> {
    if !is_safe_relative_path(path) || path.contains('\0') {
        return Err(IngestError::PathEscape(path.to_string()));
    }
    Ok(())
}
