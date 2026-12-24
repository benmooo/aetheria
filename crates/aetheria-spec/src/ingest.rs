//! Deterministic offline CPU asset ingestion pipeline (`asset.ingest`, ADR-0011 §3).
//!
//! Pure, in-memory, `wasm32-unknown-unknown`-portable processing for raw PNG and WAV assets:
//! 1. Alpha-trim & stray-pixel cleanup + row-major grid slicing.
//! 2. Deterministic `libm` CIE76 Lab palette check (`report` default) and quantization
//!    (`none` / `bayer4x4` ordered dithering) against `[palette].allowed_hex`.
//! 3. Deterministic 3×3 Sobel 2D tangent-space normal-map synthesis (`luminance` |
//!    `alpha-bevel` | `hybrid`) matching `lighting_2d.wgsl` / `sdf_primitives.wgsl`,
//!    respecting artist-authored `*_n.png` overrides.
//! 4. Per-frame tight non-transparent AABB + simplified convex hull extraction with
//!    suggested TOML collider snippets.
//! 5. Deterministic RIFF/WAVE decoding, silence trimming, peak/RMS loudness normalization,
//!    and canonical 16-bit PCM WAV encoding.
//! 6. Canonical `assets/manifest.toml` updates with `BLAKE3`, byte size, dimensions,
//!    automatic `assets/sprites/*.toml` normal-map links, `ERR_PATH_ESCAPE` enforcement,
//!    and `game.toml` budget validation.
//!
//! Native hosts can additionally use [`canonicalize_under_root`] and
//! [`write_file_atomic`] / [`commit_ingest_outputs_atomic`] (gated behind
//! `#[cfg(not(target_arch = "wasm32"))]`) to persist outputs atomically.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{StateHash, canonicalize_f32, canonicalize_f64, log10_f64, powf_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::assets::{AssetEntry, AssetManifest, PaletteDef};
use crate::diagnostic::{Diagnostic, DiagnosticSeverity, is_safe_relative_path};
use crate::guardrails::{
    AutoCollider, Rgb8, RgbaImage, decode_png_rgba, generate_auto_collider,
};
use crate::manifest::ProjectBudgets;
use crate::sprites::{SpriteDef, SpriteSheetSpec, canonicalize_sprite_sheet, parse_sprite_sheet};

/// PNG file signature bytes.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
/// RIFF file header tag.
const RIFF_TAG: &[u8; 4] = b"RIFF";
/// WAVE form header tag.
const WAVE_TAG: &[u8; 4] = b"WAVE";

/// Normalized 4×4 Bayer ordered dithering threshold matrix (`0..16`).
const BAYER_4X4: [[u8; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

/// Palette handling mode during asset ingestion (`--mode report` default).
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PaletteMode {
    /// Non-destructive diagnostics reporting off-palette CIE76 Lab outliers (default).
    #[default]
    Report,
    /// Quantize opaque pixels to nearest `[palette].allowed_hex` swatch in CIE76 Lab space.
    Quantize,
}

/// Dithering kernel applied when [`PaletteMode::Quantize`] is enabled.
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DitherMode {
    /// Nearest-swatch quantization with no dithering.
    #[default]
    None,
    /// Deterministic 4×4 ordered Bayer dithering before Lab palette matching.
    Bayer4x4,
}

/// Heightfield source used by the deterministic 3×3 Sobel 2D normal-map synthesizer.
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema,
)]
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
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema,
)]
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

/// Perceptual CIE 1976 L*a*b* color (D65 reference white) computed with `libm`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LabColor {
    /// Lightness (`0.0..=100.0`).
    pub l: f64,
    /// Green–red opponent axis.
    pub a: f64,
    /// Blue–yellow opponent axis.
    pub b: f64,
}

#[inline]
fn srgb_to_linear(channel: u8) -> f64 {
    let s = (channel as f64) / 255.0;
    if s <= 0.04045 {
        canonicalize_f64(s / 12.92)
    } else {
        canonicalize_f64(powf_f64((s + 0.055) / 1.055, 2.4))
    }
}

#[inline]
fn lab_f(t: f64) -> f64 {
    const DELTA: f64 = 6.0 / 29.0;
    const DELTA_CUBED: f64 = DELTA * DELTA * DELTA;
    const INV_3_DELTA_SQ: f64 = 1.0 / (3.0 * DELTA * DELTA);
    if t > DELTA_CUBED {
        canonicalize_f64(powf_f64(t, 1.0 / 3.0))
    } else {
        canonicalize_f64(t * INV_3_DELTA_SQ + (4.0 / 29.0))
    }
}

/// Deterministically converts an sRGB [`Rgb8`] swatch into CIE L*a*b* (D65) using `libm`.
#[must_use]
pub fn rgb_to_lab(rgb: Rgb8) -> LabColor {
    let r = srgb_to_linear(rgb.r);
    let g = srgb_to_linear(rgb.g);
    let b = srgb_to_linear(rgb.b);

    // sRGB -> CIE XYZ (D65 illuminant, normalized to Y_n = 1.0).
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;

    const XN: f64 = 0.950_47;
    const YN: f64 = 1.000_00;
    const ZN: f64 = 1.088_83;

    let fx = lab_f(x / XN);
    let fy = lab_f(y / YN);
    let fz = lab_f(z / ZN);

    LabColor {
        l: canonicalize_f64(116.0 * fy - 16.0),
        a: canonicalize_f64(500.0 * (fx - fy)),
        b: canonicalize_f64(200.0 * (fy - fz)),
    }
}

/// Computes squared CIE76 Lab distance `(ΔL)² + (Δa)² + (Δb)²`.
#[must_use]
pub fn cie76_delta_e_sq(c1: LabColor, c2: LabColor) -> f64 {
    let dl = c1.l - c2.l;
    let da = c1.a - c2.a;
    let db = c1.b - c2.b;
    canonicalize_f64(dl * dl + da * da + db * db)
}

/// Computes CIE76 Lab perceptual distance `ΔE*ab`.
#[must_use]
pub fn cie76_delta_e(c1: LabColor, c2: LabColor) -> f64 {
    canonicalize_f64(cie76_delta_e_sq(c1, c2).sqrt())
}

/// Deterministic canonical encoder for straight-alpha 8-bit RGBA PNG images.
///
/// Uses fixed compression and filter settings with no timestamps or metadata chunks so
/// identical pixel buffers always serialize to byte-identical PNG output.
pub fn encode_png_rgba(image: &RgbaImage) -> Result<Vec<u8>, IngestError> {
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| IngestError::InvalidPng("image dimensions overflow".to_string()))?;
    if image.rgba.len() != expected {
        return Err(IngestError::InvalidPng(format!(
            "RGBA buffer length mismatch: got {}, expected {expected}",
            image.rgba.len()
        )));
    }
    if image.width == 0 || image.height == 0 {
        return Err(IngestError::InvalidPng(
            "image dimensions must be non-zero".to_string(),
        ));
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Default);
        encoder.set_filter(png::FilterType::NoFilter);
        let mut writer = encoder
            .write_header()
            .map_err(|e| IngestError::InvalidPng(format!("failed to write PNG header: {e}")))?;
        writer
            .write_image_data(&image.rgba)
            .map_err(|e| IngestError::InvalidPng(format!("failed to write PNG pixels: {e}")))?;
    }
    Ok(out)
}

/// A single sliced sprite cell produced by [`alpha_trim_and_slice`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameSlice {
    /// Row-major 0-based frame index.
    pub index: u32,
    /// Origin X inside the trimmed sheet.
    pub x: u32,
    /// Origin Y inside the trimmed sheet.
    pub y: u32,
    /// Cell width in pixels.
    pub width: u32,
    /// Cell height in pixels.
    pub height: u32,
    /// Horizontal pixels trimmed from the left edge of the original image.
    pub trim_offset_x: u32,
    /// Vertical pixels trimmed from the top edge of the original image.
    pub trim_offset_y: u32,
    /// Cell RGBA8 pixel buffer.
    pub image: RgbaImage,
}

/// Output of [`alpha_trim_and_slice`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrimmedSheet {
    /// Canonical sheet after alpha-cleanup (and optional trim).
    pub image: RgbaImage,
    /// Number of grid columns (`>= 1`).
    pub cols: u32,
    /// Number of grid rows (`>= 1`).
    pub rows: u32,
    /// Cell width in pixels.
    pub cell_w: u32,
    /// Cell height in pixels.
    pub cell_h: u32,
    /// Row-major frame slices.
    pub frames: Vec<FrameSlice>,
    /// Pixels trimmed from original left edge.
    pub trim_left: u32,
    /// Pixels trimmed from original top edge.
    pub trim_top: u32,
    /// Count of stray pixels cleared to `(0, 0, 0, 0)` because `alpha < alpha_threshold`.
    pub cleared_stray_pixels: u64,
}

/// Clears stray pixels below `alpha_threshold`, optionally trims transparent outer borders,
/// and slices the resulting image into row-major cells.
///
/// When `cell_w` and `cell_h` are both specified, trimming preserves exact grid alignment
/// (trim offsets snap outward to frame boundaries and partial edge cells are zero-padded so
/// `width % cell_w == 0` and `height % cell_h == 0`).
pub fn alpha_trim_and_slice(
    src: &RgbaImage,
    alpha_threshold: u8,
    trim: bool,
    cell_w: Option<u32>,
    cell_h: Option<u32>,
) -> Result<TrimmedSheet, IngestError> {
    if src.width == 0 || src.height == 0 {
        return Err(IngestError::InvalidPng(
            "source image must have non-zero dimensions".to_string(),
        ));
    }
    let expected = (src.width as usize)
        .checked_mul(src.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| IngestError::InvalidPng("image dimensions overflow".to_string()))?;
    if src.rgba.len() != expected {
        return Err(IngestError::InvalidPng(format!(
            "RGBA length mismatch: got {}, expected {expected}",
            src.rgba.len()
        )));
    }
    if matches!((cell_w, cell_h), (Some(0), _) | (_, Some(0))) {
        return Err(IngestError::InvalidConfig(
            "cell_w and cell_h must be > 0 when provided".to_string(),
        ));
    }

    // 1. Clean stray pixels below alpha_threshold and detect tight opaque bounds.
    let mut cleaned = src.rgba.clone();
    let mut cleared_stray_pixels: u64 = 0;
    let mut min_x = src.width;
    let mut min_y = src.height;
    let mut max_x: Option<u32> = None;
    let mut max_y: Option<u32> = None;

    for y in 0..src.height {
        for x in 0..src.width {
            let idx = ((y * src.width + x) * 4) as usize;
            let a = cleaned[idx + 3];
            if a < alpha_threshold {
                if cleaned[idx] != 0 || cleaned[idx + 1] != 0 || cleaned[idx + 2] != 0 || a != 0 {
                    cleaned[idx] = 0;
                    cleaned[idx + 1] = 0;
                    cleaned[idx + 2] = 0;
                    cleaned[idx + 3] = 0;
                    cleared_stray_pixels = cleared_stray_pixels.saturating_add(1);
                }
            } else {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = Some(max_x.map_or(x, |m| m.max(x)));
                max_y = Some(max_y.map_or(y, |m| m.max(y)));
            }
        }
    }

    let (trim_left, trim_top, crop_w, crop_h) = match (trim, max_x, max_y) {
        (true, Some(mx), Some(my)) => {
            if let (Some(cw), Some(ch)) = (cell_w, cell_h) {
                // Align trim bounds outward to grid cell boundaries to preserve animation pivots.
                let tl = (min_x / cw) * cw;
                let tt = (min_y / ch) * ch;
                let br_x = ((mx / cw) + 1) * cw;
                let br_y = ((my / ch) + 1) * ch;
                (tl, tt, br_x - tl, br_y - tt)
            } else {
                (min_x, min_y, mx - min_x + 1, my - min_y + 1)
            }
        }
        (false, _, _) | (true, None, _) | (true, _, None) => (0, 0, src.width, src.height),
    };

    // Resolve final cell dimensions & grid padding.
    let (resolved_cw, resolved_ch) = match (cell_w, cell_h) {
        (Some(cw), Some(ch)) => (cw, ch),
        (Some(cw), None) => (cw, crop_h),
        (None, Some(ch)) => (crop_w, ch),
        (None, None) => (crop_w, crop_h),
    };

    let cols = crop_w.div_ceil(resolved_cw).max(1);
    let rows = crop_h.div_ceil(resolved_ch).max(1);
    let out_w = cols
        .checked_mul(resolved_cw)
        .ok_or_else(|| IngestError::InvalidPng("sheet width overflow".to_string()))?;
    let out_h = rows
        .checked_mul(resolved_ch)
        .ok_or_else(|| IngestError::InvalidPng("sheet height overflow".to_string()))?;

    let mut out_rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    for y in 0..crop_h {
        let sy = trim_top + y;
        if sy >= src.height {
            break;
        }
        for x in 0..crop_w {
            let sx = trim_left + x;
            if sx >= src.width {
                break;
            }
            let src_idx = ((sy * src.width + sx) * 4) as usize;
            let dst_idx = ((y * out_w + x) * 4) as usize;
            out_rgba[dst_idx..dst_idx + 4].copy_from_slice(&cleaned[src_idx..src_idx + 4]);
        }
    }

    let sheet_img = RgbaImage {
        width: out_w,
        height: out_h,
        rgba: out_rgba,
    };

    // 2. Slice into row-major cell frames.
    let mut frames = Vec::with_capacity((cols * rows) as usize);
    let mut index: u32 = 0;
    for r in 0..rows {
        for c in 0..cols {
            let fx = c * resolved_cw;
            let fy = r * resolved_ch;
            let mut cell_rgba = vec![0u8; (resolved_cw as usize) * (resolved_ch as usize) * 4];
            for y in 0..resolved_ch {
                let src_start = (((fy + y) * out_w + fx) * 4) as usize;
                let dst_start = ((y * resolved_cw) * 4) as usize;
                let row_bytes = (resolved_cw as usize) * 4;
                cell_rgba[dst_start..dst_start + row_bytes]
                    .copy_from_slice(&sheet_img.rgba[src_start..src_start + row_bytes]);
            }
            frames.push(FrameSlice {
                index,
                x: fx,
                y: fy,
                width: resolved_cw,
                height: resolved_ch,
                trim_offset_x: trim_left,
                trim_offset_y: trim_top,
                image: RgbaImage {
                    width: resolved_cw,
                    height: resolved_ch,
                    rgba: cell_rgba,
                },
            });
            index = index.saturating_add(1);
        }
    }

    Ok(TrimmedSheet {
        image: sheet_img,
        cols,
        rows,
        cell_w: resolved_cw,
        cell_h: resolved_ch,
        frames,
        trim_left,
        trim_top,
        cleared_stray_pixels,
    })
}

/// Summary statistics produced by CIE76 Lab palette checking/quantization.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaletteCheckStats {
    /// Distinct opaque colors observed before processing.
    pub distinct_colors_before: u32,
    /// Distinct opaque colors present after processing.
    pub distinct_colors_after: u32,
    /// Count of opaque pixels whose nearest swatch exceeded `max_palette_distance_sq`.
    pub outlier_pixels: u64,
    /// Maximum observed squared CIE76 Lab distance (`ΔE²`).
    pub max_delta_e_sq: f32,
    /// Number of pixels modified by quantization.
    pub quantized_pixels: u64,
}

fn nearest_palette_swatch(color: Rgb8, swatches: &[(Rgb8, LabColor)]) -> (Rgb8, f64) {
    let target = rgb_to_lab(color);
    let mut best_rgb = swatches[0].0;
    let mut best_d2 = cie76_delta_e_sq(target, swatches[0].1);
    for &(sw_rgb, sw_lab) in &swatches[1..] {
        let d2 = cie76_delta_e_sq(target, sw_lab);
        if d2 < best_d2 || (d2 == best_d2 && sw_rgb < best_rgb) {
            best_d2 = d2;
            best_rgb = sw_rgb;
        }
    }
    (best_rgb, best_d2)
}

/// Checks or quantizes an [`RgbaImage`] against `[palette].allowed_hex` using deterministic
/// `libm` CIE76 Lab distance.
#[allow(clippy::too_many_arguments)]
pub fn check_or_quantize_palette(
    file: &str,
    asset_id: &str,
    image: &mut RgbaImage,
    palette: &PaletteDef,
    alpha_threshold: u8,
    max_palette_distance_sq: f32,
    mode: PaletteMode,
    dither: DitherMode,
    dither_strength: f32,
    out_diagnostics: &mut Vec<Diagnostic>,
) -> PaletteCheckStats {
    let mut stats = PaletteCheckStats::default();
    let mut swatches: Vec<(Rgb8, LabColor)> = palette
        .allowed_hex
        .iter()
        .filter_map(|hex| Rgb8::parse_hex(hex).map(|rgb| (rgb, rgb_to_lab(rgb))))
        .collect();
    // Deduplicate canonically so tie-breaking is deterministic regardless of manifest order.
    swatches.sort_by_key(|(rgb, _)| *rgb);
    swatches.dedup_by_key(|(rgb, _)| *rgb);

    let mut distinct_before: BTreeSet<Rgb8> = BTreeSet::new();
    for px in image.rgba.as_chunks::<4>().0 {
        if px[3] >= alpha_threshold {
            distinct_before.insert(Rgb8::new(px[0], px[1], px[2]));
        }
    }
    stats.distinct_colors_before = distinct_before.len() as u32;

    if swatches.is_empty() {
        stats.distinct_colors_after = stats.distinct_colors_before;
        return stats;
    }

    let max_d2 = canonicalize_f64((max_palette_distance_sq.max(0.0)) as f64);
    let spread = if dither_strength.is_finite() {
        dither_strength.clamp(0.0, 64.0) as f64
    } else {
        0.0
    };

    // Report mode checks unique opaque colors without mutating pixels.
    let mut reported_outliers: BTreeMap<Rgb8, (Rgb8, f64)> = BTreeMap::new();
    let mut max_d2_seen: f64 = 0.0;
    let w = image.width as usize;

    for y in 0..image.height as usize {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let a = image.rgba[idx + 3];
            if a < alpha_threshold {
                continue;
            }
            let orig = Rgb8::new(image.rgba[idx], image.rgba[idx + 1], image.rgba[idx + 2]);
            let (_, orig_d2) = nearest_palette_swatch(orig, &swatches);
            if orig_d2 > max_d2_seen {
                max_d2_seen = orig_d2;
            }
            if orig_d2 > max_d2 {
                stats.outlier_pixels = stats.outlier_pixels.saturating_add(1);
                if matches!(mode, PaletteMode::Report) {
                    reported_outliers
                        .entry(orig)
                        .or_insert_with(|| nearest_palette_swatch(orig, &swatches));
                }
            }

            if matches!(mode, PaletteMode::Quantize) {
                let query = match dither {
                    DitherMode::None => orig,
                    DitherMode::Bayer4x4 => {
                        let threshold = (BAYER_4X4[y & 3][x & 3] as f64 + 0.5) / 16.0 - 0.5;
                        let delta = threshold * spread;
                        let adj = |c: u8| -> u8 {
                            ((c as f64) + delta).round().clamp(0.0, 255.0) as u8
                        };
                        Rgb8::new(adj(orig.r), adj(orig.g), adj(orig.b))
                    }
                };
                let (snapped, _) = nearest_palette_swatch(query, &swatches);
                if snapped != orig {
                    image.rgba[idx] = snapped.r;
                    image.rgba[idx + 1] = snapped.g;
                    image.rgba[idx + 2] = snapped.b;
                    stats.quantized_pixels = stats.quantized_pixels.saturating_add(1);
                }
            }
        }
    }

    stats.max_delta_e_sq = canonicalize_f32(max_d2_seen as f32);

    let mut distinct_after: BTreeSet<Rgb8> = BTreeSet::new();
    for px in image.rgba.as_chunks::<4>().0 {
        if px[3] >= alpha_threshold {
            distinct_after.insert(Rgb8::new(px[0], px[1], px[2]));
        }
    }
    stats.distinct_colors_after = distinct_after.len() as u32;

    if stats.distinct_colors_after > palette.max_colors {
        out_diagnostics.push(Diagnostic::new(
            file,
            1,
            1,
            "palette_color_cap_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Asset `{asset_id}` uses {} distinct opaque colors, exceeding palette max_colors = {}.",
                stats.distinct_colors_after, palette.max_colors
            ),
            "Enable --quantize or raise [palette].max_colors in assets/manifest.toml.",
        ));
    }

    for (color, (nearest, d2)) in reported_outliers {
        out_diagnostics.push(Diagnostic::new(
            file,
            1,
            1,
            "palette_lab_outlier",
            DiagnosticSeverity::Warn,
            format!(
                "Asset `{asset_id}` color {} exceeds CIE76 Lab budget (ΔE² = {:.2} > {:.2}, ΔE = {:.2}).",
                color.to_hex(),
                d2,
                max_d2,
                d2.sqrt()
            ),
            format!(
                "Run with --quantize to snap {} to nearest allowed swatch {} or update [palette].allowed_hex.",
                color.to_hex(),
                nearest.to_hex()
            ),
        ));
    }

    stats
}

#[inline]
fn round_clamp_u8(v: f64) -> u8 {
    let r = if v >= 0.0 {
        (v + 0.5).floor()
    } else {
        (v - 0.5).ceil()
    };
    r.clamp(0.0, 255.0) as u8
}

/// Computes a deterministic bounded chamfer-style alpha bevel heightfield in `[0.0, 1.0]`.
fn compute_alpha_bevel_field(image: &RgbaImage, alpha_threshold: u8, radius: u32) -> Vec<f64> {
    let w = image.width as usize;
    let h = image.height as usize;
    let max_d = radius.max(1) as f64;
    let mut dist = vec![0.0_f64; w * h];

    // Initialize interior pixels to max_d, transparent pixels to 0.0.
    for y in 0..h {
        for x in 0..w {
            let a = image.rgba[(y * w + x) * 4 + 3];
            dist[y * w + x] = if a >= alpha_threshold { max_d } else { 0.0 };
        }
    }

    // Forward chamfer distance pass (exact deterministic two-pass transform).
    const DIAG: f64 = core::f64::consts::SQRT_2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut d = dist[i];
            if d == 0.0 {
                continue;
            }
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                d = d.min(1.0);
            }
            if x > 0 {
                d = d.min(dist[i - 1] + 1.0);
            }
            if y > 0 {
                d = d.min(dist[i - w] + 1.0);
                if x > 0 {
                    d = d.min(dist[i - w - 1] + DIAG);
                }
                if x + 1 < w {
                    d = d.min(dist[i - w + 1] + DIAG);
                }
            }
            dist[i] = d;
        }
    }

    // Backward chamfer distance pass.
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut d = dist[i];
            if d == 0.0 {
                continue;
            }
            if x + 1 < w {
                d = d.min(dist[i + 1] + 1.0);
            }
            if y + 1 < h {
                d = d.min(dist[i + w] + 1.0);
                if x + 1 < w {
                    d = d.min(dist[i + w + 1] + DIAG);
                }
                if x > 0 {
                    d = d.min(dist[i + w - 1] + DIAG);
                }
            }
            dist[i] = d;
        }
    }

    for v in &mut dist {
        *v = canonicalize_f64((*v / max_d).clamp(0.0, 1.0));
    }
    dist
}

/// Synthesizes a deterministic tangent-space `Normal2D` RGBA8 map using a 3×3 Sobel kernel.
///
/// Encoding convention matches `crates/aetheria-render/shaders/lighting_2d.wgsl` and
/// `sdf_primitives.wgsl`: `+X` right, `+Y` up, `+Z` out of screen, with flat normals
/// encoded as `(128, 128, 255)` and source alpha preserved in `.a`.
pub fn synthesize_normal_map(
    image: &RgbaImage,
    mode: NormalHeightMode,
    strength: f32,
    alpha_threshold: u8,
    bevel_weight: f32,
    bevel_radius: u32,
) -> RgbaImage {
    let w = image.width as usize;
    let h = image.height as usize;
    let count = w * h;

    let luma = |idx: usize| -> f64 {
        let a = image.rgba[idx + 3];
        if a < alpha_threshold {
            return 0.0;
        }
        let r = image.rgba[idx] as f64 / 255.0;
        let g = image.rgba[idx + 1] as f64 / 255.0;
        let b = image.rgba[idx + 2] as f64 / 255.0;
        canonicalize_f64(0.2126 * r + 0.7152 * g + 0.0722 * b)
    };

    let bevel = match mode {
        NormalHeightMode::Luminance => Vec::new(),
        NormalHeightMode::AlphaBevel | NormalHeightMode::Hybrid => {
            compute_alpha_bevel_field(image, alpha_threshold, bevel_radius)
        }
    };

    let bw = if bevel_weight.is_finite() {
        bevel_weight.clamp(0.0, 1.0) as f64
    } else {
        0.5
    };
    let mut height = vec![0.0_f64; count];
    for i in 0..count {
        let px_idx = i * 4;
        if image.rgba[px_idx + 3] < alpha_threshold {
            height[i] = 0.0;
            continue;
        }
        height[i] = match mode {
            NormalHeightMode::Luminance => luma(px_idx),
            NormalHeightMode::AlphaBevel => bevel[i],
            NormalHeightMode::Hybrid => canonicalize_f64((1.0 - bw) * luma(px_idx) + bw * bevel[i]),
        };
    }

    let sample_h = |sx: isize, sy: isize| -> f64 {
        if sx < 0 || sy < 0 || sx >= w as isize || sy >= h as isize {
            return 0.0;
        }
        height[(sy as usize) * w + (sx as usize)]
    };

    let s = if strength.is_finite() && strength >= 0.0 {
        strength as f64
    } else {
        2.0
    };

    let mut out_rgba = vec![0u8; count * 4];
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let xi = x as isize;
            let idx = (y * w + x) * 4;
            let src_a = image.rgba[idx + 3];
            if src_a < alpha_threshold {
                out_rgba[idx] = 128;
                out_rgba[idx + 1] = 128;
                out_rgba[idx + 2] = 255;
                out_rgba[idx + 3] = 0;
                continue;
            }

            let h00 = sample_h(xi - 1, yi - 1);
            let h10 = sample_h(xi, yi - 1);
            let h20 = sample_h(xi + 1, yi - 1);
            let h01 = sample_h(xi - 1, yi);
            let h21 = sample_h(xi + 1, yi);
            let h02 = sample_h(xi - 1, yi + 1);
            let h12 = sample_h(xi, yi + 1);
            let h22 = sample_h(xi + 1, yi + 1);

            // 3x3 Sobel gradients in image space (+X right, +Y down).
            let gx = (h20 + 2.0 * h21 + h22) - (h00 + 2.0 * h01 + h02);
            let gy = (h02 + 2.0 * h12 + h22) - (h00 + 2.0 * h10 + h20);

            // OpenGL tangent space (+X right, +Y up, +Z out of screen).
            let raw_nx = -gx * s;
            let raw_ny = gy * s;
            let raw_nz = 1.0_f64;

            let len_sq = raw_nx * raw_nx + raw_ny * raw_ny + raw_nz * raw_nz;
            let (nx, ny, nz) = if len_sq.is_finite() && len_sq > 0.0 {
                let inv = 1.0 / len_sq.sqrt();
                (
                    canonicalize_f64(raw_nx * inv),
                    canonicalize_f64(raw_ny * inv),
                    canonicalize_f64(raw_nz * inv),
                )
            } else {
                (0.0, 0.0, 1.0)
            };

            out_rgba[idx] = round_clamp_u8((nx * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 1] = round_clamp_u8((ny * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 2] = round_clamp_u8((nz * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 3] = src_a;
        }
    }

    RgbaImage {
        width: image.width,
        height: image.height,
        rgba: out_rgba,
    }
}

/// Extracted tight AABB + convex-hull collider for a single sprite frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameCollider {
    /// 0-based row-major frame index.
    pub frame_index: u32,
    /// Tight AABB and simplified convex hull.
    pub collider: AutoCollider,
    /// Suggested TOML collider snippet ready to paste into a prefab or sprite config.
    pub toml_snippet: String,
}

/// Extracts tight non-transparent AABB colliders and TOML snippets for every frame in `sheet`.
#[must_use]
pub fn extract_frame_colliders(
    asset_id: &str,
    sheet: &TrimmedSheet,
    alpha_threshold: u8,
    max_vertices: usize,
) -> Vec<FrameCollider> {
    let mut out = Vec::new();
    for frame in &sheet.frames {
        let Some(collider) =
            generate_auto_collider(&frame.image, 1, alpha_threshold, max_vertices)
        else {
            continue;
        };
        let a = &collider.aabb;
        let toml_snippet = format!(
            "[colliders.{asset_id}.frame_{idx}]\noffset_x = {ox:.4}\noffset_y = {oy:.4}\nhalf_width = {hw:.4}\nhalf_height = {hh:.4}\n",
            idx = frame.index,
            ox = canonicalize_f32(a.offset_x),
            oy = canonicalize_f32(a.offset_y),
            hw = canonicalize_f32(a.half_width),
            hh = canonicalize_f32(a.half_height),
        );
        out.push(FrameCollider {
            frame_index: frame.index,
            collider,
            toml_snippet,
        });
    }
    out
}

/// Decoded PCM audio buffer (interleaved normalized `f32` samples in `[-1.0, 1.0]`).
#[derive(Clone, Debug, PartialEq)]
pub struct WavData {
    /// Sample rate in Hz (e.g., `44100`, `48000`).
    pub sample_rate: u32,
    /// Number of audio channels (`>= 1`).
    pub channels: u16,
    /// Interleaved samples (`frame_count * channels`).
    pub samples: Vec<f32>,
}

/// Audio processing telemetry for a single ingested WAV asset.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioStats {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Frame count before silence trimming.
    pub frames_before: u32,
    /// Frame count after silence trimming.
    pub frames_after: u32,
    /// Leading silent frames removed.
    pub trimmed_leading_frames: u32,
    /// Trailing silent frames removed.
    pub trimmed_trailing_frames: u32,
    /// Linear gain multiplier applied during loudness normalization.
    pub gain_applied: f32,
    /// Peak sample level in dBFS after processing (`-120.0` if silent).
    pub peak_dbfs_after: f32,
    /// RMS loudness in dBFS after processing (`-120.0` if silent).
    pub rms_dbfs_after: f32,
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn db_to_linear(db: f64) -> f64 {
    canonicalize_f64(powf_f64(10.0, db / 20.0))
}

#[inline]
fn linear_to_db(lin: f64) -> f64 {
    if lin <= 1e-6 {
        -120.0
    } else {
        canonicalize_f64(20.0 * log10_f64(lin))
    }
}

/// Decodes a RIFF/WAVE byte slice into normalized interleaved `f32` samples.
///
/// Supports PCM 8/16/24/32-bit integer and 32-bit IEEE float (plus `WAVE_FORMAT_EXTENSIBLE`).
pub fn decode_wav(bytes: &[u8]) -> Result<WavData, IngestError> {
    if bytes.len() < 12 || &bytes[0..4] != RIFF_TAG || &bytes[8..12] != WAVE_TAG {
        return Err(IngestError::InvalidWav(
            "missing RIFF/WAVE header".to_string(),
        ));
    }

    let mut cursor = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    while cursor + 8 <= bytes.len() {
        let chunk_id = &bytes[cursor..cursor + 4];
        let chunk_size = read_u32_le(bytes, cursor + 4)
            .ok_or_else(|| IngestError::InvalidWav("truncated chunk size".to_string()))?
            as usize;
        let payload_start = cursor + 8;
        let payload_end = payload_start
            .checked_add(chunk_size)
            .ok_or_else(|| IngestError::InvalidWav("chunk size overflow".to_string()))?;
        if payload_end > bytes.len() {
            return Err(IngestError::InvalidWav(format!(
                "chunk `{}` extends past end of file",
                String::from_utf8_lossy(chunk_id)
            )));
        }
        let payload = &bytes[payload_start..payload_end];

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(IngestError::InvalidWav("fmt chunk too short".to_string()));
            }
            let mut fmt_tag = read_u16_le(payload, 0).unwrap_or(0);
            channels = read_u16_le(payload, 2).unwrap_or(0);
            sample_rate = read_u32_le(payload, 4).unwrap_or(0);
            bits_per_sample = read_u16_le(payload, 14).unwrap_or(0);

            if fmt_tag == 0xFFFE {
                // WAVE_FORMAT_EXTENSIBLE: subformat GUID starts at byte 24 (first 2 bytes = tag).
                if payload.len() < 26 {
                    return Err(IngestError::InvalidWav(
                        "extensible fmt chunk too short".to_string(),
                    ));
                }
                fmt_tag = read_u16_le(payload, 24).unwrap_or(0);
            }
            audio_format = Some(fmt_tag);
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        cursor = payload_end.saturating_add(chunk_size & 1);
    }

    let fmt =
        audio_format.ok_or_else(|| IngestError::InvalidWav("missing fmt chunk".to_string()))?;
    let data =
        data_slice.ok_or_else(|| IngestError::InvalidWav("missing data chunk".to_string()))?;

    if channels == 0 || sample_rate == 0 {
        return Err(IngestError::InvalidWav(
            "channels and sample_rate must be > 0".to_string(),
        ));
    }

    let sample_bytes = (bits_per_sample / 8) as usize;
    if sample_bytes == 0 {
        return Err(IngestError::InvalidWav("invalid bits_per_sample".to_string()));
    }
    let frame_bytes = sample_bytes
        .checked_mul(channels as usize)
        .ok_or_else(|| IngestError::InvalidWav("frame size overflow".to_string()))?;
    if !data.len().is_multiple_of(frame_bytes) {
        return Err(IngestError::InvalidWav(
            "data chunk is not aligned to channel frame size".to_string(),
        ));
    }

    let mut samples = Vec::with_capacity(data.len() / sample_bytes);
    match (fmt, bits_per_sample) {
        (1, 8) => {
            for &b in data {
                samples.push(canonicalize_f32((b as f32 - 128.0) / 128.0));
            }
        }
        (1, 16) => {
            for chunk in data.as_chunks::<2>().0 {
                let s = i16::from_le_bytes(*chunk) as f32 / 32768.0;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (1, 24) => {
            for chunk in data.as_chunks::<3>().0 {
                let raw = ((chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16))
                    << 8
                    >> 8;
                let s = raw as f32 / 8_388_608.0;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (1, 32) => {
            for chunk in data.as_chunks::<4>().0 {
                let s = (i32::from_le_bytes(*chunk) as f64 / 2_147_483_648.0) as f32;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (3, 32) => {
            for chunk in data.as_chunks::<4>().0 {
                let s = f32::from_le_bytes(*chunk);
                if s.is_finite() {
                    samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
                } else {
                    samples.push(0.0);
                }
            }
        }
        _ => {
            return Err(IngestError::InvalidWav(format!(
                "unsupported WAV format tag {fmt} with {bits_per_sample} bits/sample"
            )));
        }
    }

    Ok(WavData {
        sample_rate,
        channels,
        samples,
    })
}

/// Encodes [`WavData`] as canonical 16-bit signed little-endian PCM RIFF/WAVE bytes.
pub fn encode_wav_pcm16(wav: &WavData) -> Result<Vec<u8>, IngestError> {
    if wav.channels == 0 || wav.sample_rate == 0 {
        return Err(IngestError::InvalidWav(
            "channels and sample_rate must be > 0".to_string(),
        ));
    }
    let ch = wav.channels as usize;
    if !wav.samples.len().is_multiple_of(ch) {
        return Err(IngestError::InvalidWav(
            "sample count is not a multiple of channel count".to_string(),
        ));
    }

    let data_bytes: u32 = wav
        .samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| IngestError::InvalidWav("WAV data size exceeds u32".to_string()))?;
    let riff_size = 36u32
        .checked_add(data_bytes)
        .ok_or_else(|| IngestError::InvalidWav("WAV RIFF size exceeds u32".to_string()))?;
    let byte_rate = wav
        .sample_rate
        .checked_mul(wav.channels as u32)
        .and_then(|v| v.checked_mul(2))
        .ok_or_else(|| IngestError::InvalidWav("byte_rate overflow".to_string()))?;
    let block_align = wav
        .channels
        .checked_mul(2)
        .ok_or_else(|| IngestError::InvalidWav("block_align overflow".to_string()))?;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(RIFF_TAG);
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(WAVE_TAG);
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&wav.channels.to_le_bytes());
    out.extend_from_slice(&wav.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in &wav.samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let q = ((clamped as f64) * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }

    Ok(out)
}

/// Trims silence and normalizes peak/RMS loudness of a decoded [`WavData`] buffer.
pub fn process_wav(
    wav: &WavData,
    trim_silence: bool,
    silence_threshold: f32,
    silence_pad_frames: u32,
    norm_mode: AudioNormMode,
    target_peak_dbfs: f32,
    target_rms_dbfs: f32,
) -> (WavData, AudioStats) {
    let ch = wav.channels.max(1) as usize;
    let total_frames = wav.samples.len() / ch;
    let thresh = if silence_threshold.is_finite() {
        silence_threshold.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (start_frame, end_frame) = if trim_silence && total_frames > 0 {
        let mut first_active: Option<usize> = None;
        let mut last_active: Option<usize> = None;
        for f in 0..total_frames {
            let base = f * ch;
            let active = wav.samples[base..base + ch]
                .iter()
                .any(|&s| s.abs() >= thresh);
            if active {
                if first_active.is_none() {
                    first_active = Some(f);
                }
                last_active = Some(f);
            }
        }
        match (first_active, last_active) {
            (Some(lo), Some(hi)) => {
                let pad = silence_pad_frames as usize;
                (lo.saturating_sub(pad), (hi + 1 + pad).min(total_frames))
            }
            _ => (0, 0),
        }
    } else {
        (0, total_frames)
    };

    let mut samples: Vec<f32> = wav.samples[start_frame * ch..end_frame * ch].to_vec();
    let frames_after = samples.len() / ch;

    let mut peak: f64 = 0.0;
    let mut sum_sq: f64 = 0.0;
    for &s in &samples {
        let v = s as f64;
        peak = peak.max(v.abs());
        sum_sq += v * v;
    }
    let rms = if samples.is_empty() {
        0.0
    } else {
        (sum_sq / samples.len() as f64).sqrt()
    };

    let peak_ceiling = db_to_linear(target_peak_dbfs.min(0.0) as f64).clamp(0.0, 1.0);
    let gain = if peak <= 1e-9 {
        1.0
    } else {
        match norm_mode {
            AudioNormMode::None => 1.0,
            AudioNormMode::Peak => peak_ceiling / peak,
            AudioNormMode::Rms => {
                let target_rms = db_to_linear(target_rms_dbfs as f64);
                let desired = if rms > 1e-9 { target_rms / rms } else { 1.0 };
                // Apply peak ceiling so RMS boost never clips.
                desired.min(peak_ceiling / peak)
            }
        }
    };

    let gain = canonicalize_f64(gain);
    let mut peak_after: f64 = 0.0;
    let mut sum_sq_after: f64 = 0.0;
    for s in &mut samples {
        let out = ((*s as f64) * gain).clamp(-1.0, 1.0);
        *s = canonicalize_f32(out as f32);
        peak_after = peak_after.max(out.abs());
        sum_sq_after += out * out;
    }
    let rms_after = if samples.is_empty() {
        0.0
    } else {
        (sum_sq_after / samples.len() as f64).sqrt()
    };

    let stats = AudioStats {
        sample_rate: wav.sample_rate,
        channels: wav.channels,
        frames_before: total_frames as u32,
        frames_after: frames_after as u32,
        trimmed_leading_frames: start_frame as u32,
        trimmed_trailing_frames: (total_frames.saturating_sub(end_frame)) as u32,
        gain_applied: canonicalize_f32(gain as f32),
        peak_dbfs_after: canonicalize_f32(linear_to_db(peak_after) as f32),
        rms_dbfs_after: canonicalize_f32(linear_to_db(rms_after) as f32),
    };

    (
        WavData {
            sample_rate: wav.sample_rate,
            channels: wav.channels,
            samples,
        },
        stats,
    )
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

fn derive_asset_id(path: &str) -> String {
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = filename
        .rsplit_once('.')
        .map_or(filename, |(s, _)| s);
    let mut id = String::with_capacity(stem.len());
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            id.push(ch.to_ascii_lowercase());
        } else {
            id.push('_');
        }
    }
    if id.is_empty() {
        "asset".to_string()
    } else {
        id
    }
}

fn is_normal_override_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with("_n.png")
}

fn normal_path_for(albedo_path: &str) -> String {
    if let Some(stem) = albedo_path.strip_suffix(".png") {
        format!("{stem}_n.png")
    } else if let Some(stem) = albedo_path.strip_suffix(".PNG") {
        format!("{stem}_n.png")
    } else {
        format!("{albedo_path}_n.png")
    }
}

fn is_wav_bytes(path: &str, bytes: &[u8]) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".wav")
        || (bytes.len() >= 12 && &bytes[0..4] == RIFF_TAG && &bytes[8..12] == WAVE_TAG)
}

fn is_png_bytes(path: &str, bytes: &[u8]) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png") || bytes.starts_with(PNG_MAGIC)
}

fn validate_path_safe(path: &str) -> Result<(), IngestError> {
    if !is_safe_relative_path(path) || path.contains('\0') {
        return Err(IngestError::PathEscape(path.to_string()));
    }
    Ok(())
}

/// Runs the deterministic offline CPU ingestion pipeline in memory (`wasm32`-clean).
///
/// - `inputs`: raw PNG/WAV files (may include artist-authored `*_n.png` overrides).
/// - `existing_manifest`: starting `assets/manifest.toml` (supplies `[palette]` and existing entries).
/// - `existing_sprites`: optional existing `assets/sprites/*.toml` contents keyed by relative path
///   so existing animation clips are preserved when normal-map links are updated.
/// - `config`: pipeline flags and project budgets.
pub fn ingest_assets(
    inputs: &[IngestInputFile],
    existing_manifest: &AssetManifest,
    existing_sprites: &BTreeMap<String, String>,
    config: &IngestConfig,
) -> Result<IngestOutput, IngestError> {
    if config.budgets.max_texture_px == 0 {
        return Err(IngestError::InvalidConfig(
            "budgets.max_texture_px must be > 0".to_string(),
        ));
    }
    if config.budgets.max_asset_memory_bytes == 0 {
        return Err(IngestError::InvalidConfig(
            "budgets.max_asset_memory_bytes must be > 0".to_string(),
        ));
    }

    // Validate all input paths up front (fail-closed ERR_PATH_ESCAPE).
    for input in inputs {
        validate_path_safe(&input.path)?;
    }
    for sprite_path in existing_sprites.keys() {
        validate_path_safe(sprite_path)?;
    }

    // Sort inputs canonically by destination path for order-independent determinism.
    let mut ordered: Vec<&IngestInputFile> = inputs.iter().collect();
    ordered.sort_by(|a, b| a.path.cmp(&b.path));

    // Index artist-authored `*_n.png` overrides by normalized path.
    let mut normal_overrides: BTreeMap<String, &IngestInputFile> = BTreeMap::new();
    for &inp in &ordered {
        if is_normal_override_path(&inp.path) {
            normal_overrides.insert(inp.path.clone(), inp);
        }
    }

    let mut manifest = existing_manifest.clone();
    let mut out_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut processed: Vec<ProcessedAsset> = Vec::new();
    let mut normal_links: Vec<SpriteNormalLink> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut consumed_overrides: BTreeSet<String> = BTreeSet::new();

    for &inp in &ordered {
        if is_normal_override_path(&inp.path) {
            // Overrides are processed alongside their matching albedo sprite below.
            continue;
        }

        let id = inp.id.clone().unwrap_or_else(|| derive_asset_id(&inp.path));

        if is_png_bytes(&inp.path, &inp.bytes) {
            let decoded = decode_png_rgba(&inp.bytes).map_err(IngestError::InvalidPng)?;

            // 1. Alpha-trim & grid slice.
            let mut sheet = alpha_trim_and_slice(
                &decoded,
                config.alpha_threshold,
                config.alpha_trim,
                config.cell_w,
                config.cell_h,
            )?;

            // 2. CIE76 Lab palette check / quantization.
            let palette_stats = manifest.palette.as_ref().map(|pal| {
                check_or_quantize_palette(
                    &inp.path,
                    &id,
                    &mut sheet.image,
                    pal,
                    config.alpha_threshold,
                    config.max_palette_distance_sq,
                    config.palette_mode,
                    config.dither_mode,
                    config.dither_strength,
                    &mut diagnostics,
                )
            });

            // Refresh sliced frames if quantization modified sheet pixels.
            if matches!(config.palette_mode, PaletteMode::Quantize) {
                for frame in &mut sheet.frames {
                    for y in 0..frame.height {
                        let src_start = (((frame.y + y) * sheet.image.width + frame.x) * 4) as usize;
                        let dst_start = ((y * frame.width) * 4) as usize;
                        let row_bytes = (frame.width as usize) * 4;
                        frame.image.rgba[dst_start..dst_start + row_bytes]
                            .copy_from_slice(&sheet.image.rgba[src_start..src_start + row_bytes]);
                    }
                }
            }

            // Enforce dimension budget.
            if sheet.image.width > config.budgets.max_texture_px
                || sheet.image.height > config.budgets.max_texture_px
            {
                diagnostics.push(Diagnostic::new(
                    inp.path.clone(),
                    1,
                    1,
                    "asset_dimension_budget_exceeded",
                    DiagnosticSeverity::Error,
                    format!(
                        "Asset `{id}` dimensions {}x{} exceed max_texture_px = {}.",
                        sheet.image.width, sheet.image.height, config.budgets.max_texture_px
                    ),
                    "Resize the image or raise [budgets].max_texture_px in game.toml.",
                ));
            }

            let png_bytes = encode_png_rgba(&sheet.image)?;
            let hash_hex = StateHash::from(blake3::hash(&png_bytes)).to_hex();
            let frame_count = sheet.frames.len() as u32;
            let kind = inp.kind.clone().unwrap_or_else(|| {
                if frame_count > 1 {
                    "spritesheet".to_string()
                } else {
                    "texture".to_string()
                }
            });

            manifest.upsert_entry(AssetEntry {
                id: id.clone(),
                path: inp.path.clone(),
                kind: kind.clone(),
                blake3: hash_hex.clone(),
                width_px: sheet.image.width,
                height_px: sheet.image.height,
                frame_count,
                bytes: png_bytes.len() as u64,
            });
            out_files.insert(inp.path.clone(), png_bytes.clone());

            // 3. Extract per-frame auto-colliders.
            let colliders = if config.extract_colliders {
                extract_frame_colliders(
                    &id,
                    &sheet,
                    config.alpha_threshold,
                    config.budgets.max_collider_vertices as usize,
                )
            } else {
                Vec::new()
            };

            // 4. Normal-map override or Sobel synthesis + sprite TOML linking.
            let norm_path = normal_path_for(&inp.path);
            let mut linked_normal_id: Option<String> = None;
            let mut normal_overridden = false;

            if let Some(&override_inp) = normal_overrides.get(&norm_path) {
                consumed_overrides.insert(norm_path.clone());
                let ov_img = decode_png_rgba(&override_inp.bytes)
                    .map_err(IngestError::InvalidPng)?;
                if ov_img.width != sheet.image.width || ov_img.height != sheet.image.height {
                    diagnostics.push(Diagnostic::new(
                        norm_path.clone(),
                        1,
                        1,
                        "sprite_map_dimension_mismatch",
                        DiagnosticSeverity::Error,
                        format!(
                            "Artist normal override `{norm_path}` ({}x{}) does not match albedo `{}` ({}x{}).",
                            ov_img.width, ov_img.height, id, sheet.image.width, sheet.image.height
                        ),
                        "Export the artist *_n.png normal map at the same dimensions as the trimmed albedo sheet.",
                    ));
                }
                let ov_bytes = encode_png_rgba(&ov_img)?;
                let ov_hash = StateHash::from(blake3::hash(&ov_bytes)).to_hex();
                let ov_id = override_inp
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("{id}_normal"));
                manifest.upsert_entry(AssetEntry {
                    id: ov_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: ov_hash.clone(),
                    width_px: ov_img.width,
                    height_px: ov_img.height,
                    frame_count,
                    bytes: ov_bytes.len() as u64,
                });
                out_files.insert(norm_path.clone(), ov_bytes.clone());
                processed.push(ProcessedAsset {
                    id: ov_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: ov_hash,
                    bytes: ov_bytes.len() as u64,
                    width_px: ov_img.width,
                    height_px: ov_img.height,
                    frame_count,
                    normal_map_id: None,
                    normal_overridden: true,
                    cleared_stray_pixels: 0,
                    palette_stats: None,
                    colliders: Vec::new(),
                    audio_stats: None,
                });
                linked_normal_id = Some(ov_id);
                normal_overridden = true;
            } else if config.generate_normals {
                let norm_img = synthesize_normal_map(
                    &sheet.image,
                    config.normal_mode,
                    config.normal_strength,
                    config.alpha_threshold,
                    config.bevel_weight,
                    config.bevel_radius,
                );
                let norm_bytes = encode_png_rgba(&norm_img)?;
                let norm_hash = StateHash::from(blake3::hash(&norm_bytes)).to_hex();
                let norm_id = format!("{id}_normal");
                manifest.upsert_entry(AssetEntry {
                    id: norm_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: norm_hash.clone(),
                    width_px: norm_img.width,
                    height_px: norm_img.height,
                    frame_count,
                    bytes: norm_bytes.len() as u64,
                });
                out_files.insert(norm_path.clone(), norm_bytes.clone());
                processed.push(ProcessedAsset {
                    id: norm_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: norm_hash,
                    bytes: norm_bytes.len() as u64,
                    width_px: norm_img.width,
                    height_px: norm_img.height,
                    frame_count,
                    normal_map_id: None,
                    normal_overridden: false,
                    cleared_stray_pixels: 0,
                    palette_stats: None,
                    colliders: Vec::new(),
                    audio_stats: None,
                });
                linked_normal_id = Some(norm_id);
            }

            if let Some(ref norm_id) = linked_normal_id {
                let sprite_spec_path = format!("assets/sprites/{id}.toml");
                validate_path_safe(&sprite_spec_path)?;

                let mut sprite_spec = existing_sprites
                    .get(&sprite_spec_path)
                    .and_then(|src| parse_sprite_sheet(src).ok())
                    .unwrap_or_else(|| SpriteSheetSpec {
                        sprite: SpriteDef {
                            id: id.clone(),
                            texture: id.clone(),
                            normal_map: Some(norm_id.clone()),
                            emissive_map: None,
                            cell_w: sheet.cell_w,
                            cell_h: sheet.cell_h,
                            pivot_x: canonicalize_f32((sheet.cell_w as f32) * 0.5),
                            pivot_y: canonicalize_f32((sheet.cell_h as f32) * 0.5),
                        },
                        clips: BTreeMap::new(),
                    });
                sprite_spec.sprite.texture = id.clone();
                sprite_spec.sprite.normal_map = Some(norm_id.clone());
                sprite_spec.sprite.cell_w = sheet.cell_w;
                sprite_spec.sprite.cell_h = sheet.cell_h;
                canonicalize_sprite_sheet(&mut sprite_spec);

                let sprite_toml = toml::to_string_pretty(&sprite_spec)
                    .map_err(|e| IngestError::Serialize(e.to_string()))?;
                out_files.insert(sprite_spec_path.clone(), sprite_toml.into_bytes());

                normal_links.push(SpriteNormalLink {
                    sprite_id: id.clone(),
                    texture_id: id.clone(),
                    normal_map_id: norm_id.clone(),
                    normal_map_path: norm_path,
                    sprite_spec_path,
                    synthesized: !normal_overridden,
                });
            }

            processed.push(ProcessedAsset {
                id,
                path: inp.path.clone(),
                kind,
                blake3: hash_hex,
                bytes: png_bytes.len() as u64,
                width_px: sheet.image.width,
                height_px: sheet.image.height,
                frame_count,
                normal_map_id: linked_normal_id,
                normal_overridden,
                cleared_stray_pixels: sheet.cleared_stray_pixels,
                palette_stats,
                colliders,
                audio_stats: None,
            });
        } else if is_wav_bytes(&inp.path, &inp.bytes) {
            let decoded = decode_wav(&inp.bytes)?;
            let (norm_wav, audio_stats) = process_wav(
                &decoded,
                config.trim_audio_silence,
                config.silence_threshold,
                config.silence_pad_frames,
                config.audio_norm_mode,
                config.target_peak_dbfs,
                config.target_rms_dbfs,
            );
            if audio_stats.frames_after == 0 {
                diagnostics.push(Diagnostic::new(
                    inp.path.clone(),
                    1,
                    1,
                    "audio_all_silent",
                    DiagnosticSeverity::Warn,
                    format!("Audio asset `{id}` contained only samples below silence threshold."),
                    "Check source recording or lower silence_threshold.",
                ));
            }
            let wav_bytes = encode_wav_pcm16(&norm_wav)?;
            let hash_hex = StateHash::from(blake3::hash(&wav_bytes)).to_hex();
            let kind = inp.kind.clone().unwrap_or_else(|| "audio".to_string());

            manifest.upsert_entry(AssetEntry {
                id: id.clone(),
                path: inp.path.clone(),
                kind: kind.clone(),
                blake3: hash_hex.clone(),
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                bytes: wav_bytes.len() as u64,
            });
            out_files.insert(inp.path.clone(), wav_bytes.clone());
            processed.push(ProcessedAsset {
                id,
                path: inp.path.clone(),
                kind,
                blake3: hash_hex,
                bytes: wav_bytes.len() as u64,
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                normal_map_id: None,
                normal_overridden: false,
                cleared_stray_pixels: 0,
                palette_stats: None,
                colliders: Vec::new(),
                audio_stats: Some(audio_stats),
            });
        } else {
            diagnostics.push(Diagnostic::new(
                inp.path.clone(),
                1,
                1,
                "unsupported_asset_format",
                DiagnosticSeverity::Error,
                format!("Unsupported asset format at `{}` (expected PNG or WAV).", inp.path),
                "Provide 8-bit PNG images or PCM/float RIFF/WAVE audio files.",
            ));
        }
    }

    // Preserve any standalone artist `*_n.png` overrides that had no matching albedo in this batch.
    for (ov_path, &ov_inp) in &normal_overrides {
        if consumed_overrides.contains(ov_path) {
            continue;
        }
        let ov_img = decode_png_rgba(&ov_inp.bytes).map_err(IngestError::InvalidPng)?;
        let ov_bytes = encode_png_rgba(&ov_img)?;
        let ov_hash = StateHash::from(blake3::hash(&ov_bytes)).to_hex();
        let ov_id = ov_inp.id.clone().unwrap_or_else(|| derive_asset_id(ov_path));
        manifest.upsert_entry(AssetEntry {
            id: ov_id.clone(),
            path: ov_path.clone(),
            kind: "normal_map".to_string(),
            blake3: ov_hash.clone(),
            width_px: ov_img.width,
            height_px: ov_img.height,
            frame_count: 1,
            bytes: ov_bytes.len() as u64,
        });
        out_files.insert(ov_path.clone(), ov_bytes.clone());
        processed.push(ProcessedAsset {
            id: ov_id,
            path: ov_path.clone(),
            kind: "normal_map".to_string(),
            blake3: ov_hash,
            bytes: ov_bytes.len() as u64,
            width_px: ov_img.width,
            height_px: ov_img.height,
            frame_count: 1,
            normal_map_id: None,
            normal_overridden: true,
            cleared_stray_pixels: 0,
            palette_stats: None,
            colliders: Vec::new(),
            audio_stats: None,
        });
    }

    // Enforce aggregate asset memory budget from game.toml.
    let total_bytes: u64 = manifest
        .asset
        .iter()
        .fold(0u64, |acc, e| acc.saturating_add(e.bytes));
    if total_bytes > config.budgets.max_asset_memory_bytes {
        diagnostics.push(Diagnostic::new(
            "assets/manifest.toml",
            1,
            1,
            "asset_memory_budget_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Total asset bytes {total_bytes} exceed max_asset_memory_bytes = {}.",
                config.budgets.max_asset_memory_bytes
            ),
            "Optimize asset sizes or raise [budgets].max_asset_memory_bytes in game.toml.",
        ));
    }

    manifest.sort_canonical();
    processed.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
    normal_links.sort_by(|a, b| a.sprite_id.cmp(&b.sprite_id));
    diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

    let manifest_toml = manifest
        .to_canonical_toml()
        .map_err(|e| IngestError::Serialize(e.to_string()))?;
    let manifest_hash = StateHash::from(blake3::hash(manifest_toml.as_bytes()));
    out_files.insert("assets/manifest.toml".to_string(), manifest_toml.as_bytes().to_vec());

    Ok(IngestOutput {
        files: out_files,
        processed,
        normal_links,
        manifest,
        manifest_toml,
        manifest_hash,
        diagnostics,
    })
}

/// Canonicalizes `rel_path` strictly underneath `project_root`, rejecting any traversal or
/// symlink escape with [`IngestError::PathEscape`] (`ERR_PATH_ESCAPE`).
#[cfg(not(target_arch = "wasm32"))]
pub fn canonicalize_under_root(
    project_root: &std::path::Path,
    rel_path: &str,
) -> Result<std::path::PathBuf, IngestError> {
    validate_path_safe(rel_path)?;
    let canon_root = std::fs::canonicalize(project_root)
        .map_err(|e| IngestError::Io(format!("canonicalize root failed: {e}")))?;

    let candidate = canon_root.join(rel_path);
    // Walk up to the deepest existing ancestor so we can canonicalize symlinked directories
    // even when the target file does not yet exist.
    let mut existing = candidate.as_path();
    let mut missing_parts: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(IngestError::PathEscape(rel_path.to_string()));
        };
        missing_parts.push(name.to_os_string());
        existing = existing
            .parent()
            .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    }

    let mut resolved = std::fs::canonicalize(existing)
        .map_err(|e| IngestError::Io(format!("canonicalize `{rel_path}` failed: {e}")))?;
    for part in missing_parts.into_iter().rev() {
        resolved.push(part);
    }

    if !resolved.starts_with(&canon_root) {
        return Err(IngestError::PathEscape(rel_path.to_string()));
    }
    Ok(resolved)
}

/// Atomically writes `bytes` to `rel_path` inside `project_root` via sibling temp file,
/// `sync_all`, and `rename`, enforcing [`canonicalize_under_root`] (`ERR_PATH_ESCAPE`).
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file_atomic(
    project_root: &std::path::Path,
    rel_path: &str,
    bytes: &[u8],
) -> Result<std::path::PathBuf, IngestError> {
    use std::io::Write;

    let target = canonicalize_under_root(project_root, rel_path)?;
    let parent = target
        .parent()
        .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| IngestError::Io(format!("create_dir_all failed: {e}")))?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    let tmp_path = parent.join(format!(".{file_name}.aetheria.tmp"));

    let mut file = std::fs::File::create(&tmp_path)
        .map_err(|e| IngestError::Io(format!("create temp file failed: {e}")))?;
    file.write_all(bytes)
        .map_err(|e| IngestError::Io(format!("write temp file failed: {e}")))?;
    file.sync_all()
        .map_err(|e| IngestError::Io(format!("sync temp file failed: {e}")))?;
    drop(file);

    std::fs::rename(&tmp_path, &target)
        .map_err(|e| IngestError::Io(format!("atomic rename failed: {e}")))?;
    Ok(target)
}

/// Atomically writes all emitted files in [`IngestOutput`] beneath `project_root`,
/// committing `assets/manifest.toml` last so readers never observe half-written manifests.
#[cfg(not(target_arch = "wasm32"))]
pub fn commit_ingest_outputs_atomic(
    project_root: &std::path::Path,
    output: &IngestOutput,
) -> Result<Vec<std::path::PathBuf>, IngestError> {
    let mut written = Vec::with_capacity(output.files.len());
    for (rel_path, bytes) in &output.files {
        if rel_path == "assets/manifest.toml" {
            continue;
        }
        written.push(write_file_atomic(project_root, rel_path, bytes)?);
    }
    if let Some(manifest_bytes) = output.files.get("assets/manifest.toml") {
        written.push(write_file_atomic(
            project_root,
            "assets/manifest.toml",
            manifest_bytes,
        )?);
    }
    Ok(written)
}
